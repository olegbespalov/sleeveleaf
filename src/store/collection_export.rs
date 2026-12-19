use super::Store;
use crate::{
    album::SetCoverage,
    catalog::{Entry, ManualFinish, Printing},
    collection_sync::{Position, PositionKey, PreparedSnapshot},
};
use anyhow::{Context, Result};
use std::collections::{BTreeSet, HashMap, HashSet};

struct InventoryRow {
    entry: Entry,
    revision: String,
    last_added_at: Option<i64>,
    in_deck: bool,
}

// Match the desktop's per-catalog number groups and keep local cards without
// a set or printed number distinct. These keys never target inventory edits.
fn gallery_group(printing: &Printing) -> (&str, Option<&str>) {
    if printing.set.is_empty() || printing.collector_number().is_none() {
        (&printing.id, None)
    } else {
        (&printing.set, Some(&printing.number))
    }
}

impl Store {
    /// Freeze the data in a single SQLite read, then release it before encoding.
    pub fn prepare_collection_snapshot(&self) -> Result<PreparedSnapshot> {
        let (source, positions) =
            self.read_snapshot(|db| Ok((db.sync_source()?, db.collection_positions()?)))?;
        PreparedSnapshot::new(source, positions)
    }

    fn sync_inventory(&self) -> Result<Vec<InventoryRow>> {
        let mut query = self.0.prepare(
            "SELECT i.printing_id, i.language, i.finish, i.quantity, hex(r.revision), d.last_added_at,
                    EXISTS(SELECT 1 FROM deck_members m
                           WHERE (m.printing_id,m.language,m.finish)=(i.printing_id,i.language,i.finish))
             FROM inventory i
             LEFT JOIN sync_revisions r USING(printing_id,language,finish)
             LEFT JOIN inventory_dates d USING(printing_id,language,finish)
             ORDER BY i.printing_id, i.language, i.finish",
        )?;
        Ok(query
            .query_map([], |row| {
                Ok(InventoryRow {
                    entry: Entry {
                        printing_id: row.get(0)?,
                        language: row.get(1)?,
                        finish: row.get(2)?,
                        quantity: row.get(3)?,
                    },
                    revision: row.get(4)?,
                    last_added_at: row.get(5)?,
                    in_deck: row.get(6)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    fn collection_positions(&self) -> Result<Vec<Position>> {
        let inventory = self.sync_inventory()?;
        if inventory.is_empty() {
            return Ok(Vec::new());
        }
        let owned_ids: HashSet<_> = inventory
            .iter()
            .map(|row| row.entry.printing_id.as_str())
            .collect();
        let sets = self.sets()?;
        let set_numbers = self.set_numbers()?;
        let locations = self.storage_locations()?;
        let mut metadata = HashMap::new();
        let mut aliases = HashMap::<_, BTreeSet<&str>>::new();
        for saved in &sets {
            let catalog = &saved.catalog;
            let owned: Vec<_> = catalog
                .printings
                .iter()
                .filter(|p| owned_ids.contains(p.id.as_str()))
                .collect();
            if owned.is_empty() {
                continue;
            }
            let coverage = SetCoverage::from_owned_printings(
                catalog,
                saved.complete,
                set_numbers.get(&catalog.code),
                owned.iter().copied(),
            );
            for printing in owned {
                metadata.insert(printing.id.as_str(), (printing, catalog, coverage));
                aliases.entry(gallery_group(printing)).or_default();
            }
            for printing in &catalog.printings {
                if let Some(names) = aliases.get_mut(&gallery_group(printing)) {
                    names.insert(&printing.name);
                    names.extend(printing.printed_name.as_deref());
                }
            }
        }

        inventory
            .into_iter()
            .map(|row| {
                let entry = row.entry;
                let &(printing, catalog, coverage) = metadata
                    .get(entry.printing_id.as_str())
                    .context("owned printing is missing from its catalog")?;
                let finish = ManualFinish::ALL
                    .into_iter()
                    .find(|finish| finish.key() == entry.finish)
                    .context("invalid owned finish")?;
                let revision = (!row.revision.is_empty())
                    .then_some(row.revision)
                    .context("missing inventory sync revision")?;
                let group = gallery_group(printing);
                let group_id = match group {
                    (set, Some(number)) => format!("set:{}:{set}{number}", set.len()),
                    (id, None) => format!("printing:{id}"),
                };
                let search_names = aliases
                    .get(&group)
                    .into_iter()
                    .flatten()
                    .map(|name| (*name).to_owned())
                    .collect();
                let set = (!catalog.code.is_empty()).then(|| catalog.code.clone());
                let set_name = (!catalog.name.is_empty()).then(|| catalog.name.clone());
                let (set_owned, set_size) = match coverage {
                    SetCoverage::Known { owned, total } => (owned, Some(u32::try_from(total)?)),
                    SetCoverage::Unknown { owned } => (owned, None),
                };
                let set_owned = set.as_ref().map(|_| u32::try_from(set_owned)).transpose()?;
                let location = locations
                    .get(printing, &entry.language, &entry.finish)
                    .map(str::to_owned);
                let reference_art = printing.lang != entry.language;
                Ok(Position {
                    key: PositionKey {
                        printing_id: entry.printing_id,
                        language: entry.language,
                        finish,
                    },
                    revision,
                    group_id,
                    quantity: entry.quantity,
                    in_deck: row.in_deck,
                    name: printing.name.clone(),
                    printed_name: (!reference_art)
                        .then(|| printing.printed_name.clone())
                        .flatten(),
                    search_names,
                    set,
                    set_name,
                    set_size,
                    set_owned,
                    collector_number: printing.collector_number().map(str::to_owned),
                    release_year: printing.release_year,
                    last_added_at: row.last_added_at,
                    location,
                    reference_art,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        catalog::{Batch, ManualCard, fixture},
        decks::{DeckEdit, DeckPosition},
        store::activity::AdditionSource,
    };
    use flate2::read::GzDecoder;
    use std::io::Read;
    use uuid::Uuid;

    fn decode(snapshot: &PreparedSnapshot) -> Result<Vec<Position>> {
        let manifest = &snapshot.manifest().body;
        manifest.validate()?;
        let mut positions = Vec::new();
        for (index, descriptor) in manifest.chunks.iter().enumerate() {
            let body = snapshot.gzip_chunk(index).context("missing chunk")?;
            let mut raw = Vec::new();
            GzDecoder::new(body).read_to_end(&mut raw)?;
            positions.extend(descriptor.decode(&raw)?);
        }
        assert!(snapshot.gzip_chunk(manifest.chunks.len()).is_none());
        assert_eq!(positions.len(), usize::try_from(manifest.position_count)?);
        Ok(positions)
    }

    #[test]
    fn empty_collection_has_a_stable_manifest_with_no_chunks() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("collection.sqlite3");
        let mut store = Store::open(&path)?;
        let empty = store.prepare_collection_snapshot()?;
        assert_eq!(empty.manifest().body.source, store.sync_source()?);
        assert!(decode(&empty)?.is_empty());
        assert!(empty.manifest().body.chunks.is_empty());
        store.cache_full_set(fixture::catalog())?;
        let reopened = Store::open_existing(&path, false)?.prepare_collection_snapshot()?;
        assert_eq!(
            empty.manifest().body.snapshot_id,
            reopened.manifest().body.snapshot_id
        );
        let tx = store.0.transaction()?;
        super::super::sync::rotate_generation(&tx)?;
        tx.commit()?;
        let restored = store.prepare_collection_snapshot()?;
        assert_ne!(
            empty.manifest().body.snapshot_id,
            restored.manifest().body.snapshot_id
        );
        assert!(decode(&restored)?.is_empty());
        Ok(())
    }

    #[test]
    fn exports_exact_positions_and_only_their_display_data() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut store = Store::open(&dir.path().join("collection.sqlite3"))?;
        let mut catalog = fixture::catalog();
        catalog.printings[3].name = "Unowned Card Example".into();
        let copies = [
            Entry {
                printing_id: "en-47a".into(),
                language: "ancient greek".into(),
                finish: "nonfoil".into(),
                quantity: 2,
            },
            Entry {
                printing_id: "de-47a".into(),
                language: "de".into(),
                finish: "foil".into(),
                quantity: 1,
            },
        ];
        store.cache_full_set(catalog.clone())?;
        store.apply(
            &catalog,
            &Batch {
                id: Uuid::new_v4(),
                set: catalog.code.clone(),
                entries: copies.to_vec(),
            },
        )?;
        store.add_manual_cards(
            Uuid::new_v4(),
            &[
                ManualCard {
                    name: "Folded Kite".into(),
                    language: "en".into(),
                    quantity: 1,
                    ..ManualCard::default()
                },
                ManualCard {
                    name: "Cloud Ledger".into(),
                    language: "en".into(),
                    quantity: 1,
                    ..ManualCard::default()
                },
                ManualCard {
                    name: "Local Insert".into(),
                    set: Some(catalog.code.clone()),
                    collector_number: Some("99b".into()),
                    language: "en".into(),
                    finish: ManualFinish::Etched,
                    quantity: 1,
                    ..ManualCard::default()
                },
            ],
        )?;
        store
            .0
            .execute("DELETE FROM inventory_dates WHERE printing_id='de-47a'", [])?;
        let deck = store.create_deck("Private Deck Example")?;
        store.edit_deck(
            deck.id,
            &DeckEdit::Attach {
                positions: vec![DeckPosition::from(&copies[1])],
            },
        )?;
        store.set_storage_location("demo", "en-47a", "ancient greek", "nonfoil", Some("Box A"))?;
        let snapshot = store.prepare_collection_snapshot()?;
        store.set_card_note("demo", "47a", "nonfoil", "Private Card Note Example")?;
        assert_eq!(
            snapshot.manifest().body.snapshot_id,
            store
                .prepare_collection_snapshot()?
                .manifest()
                .body
                .snapshot_id
        );

        let rows = decode(&snapshot)?;
        assert_eq!(rows.len(), 5);
        let greek = rows
            .iter()
            .find(|row| row.key.language == "ancient greek")
            .context("Greek copy")?;
        let german = rows
            .iter()
            .find(|row| row.key.language == "de")
            .context("German copy")?;
        assert_eq!(greek.group_id, german.group_id);
        assert_ne!(greek.key, german.key);
        assert_eq!(greek.key.printing_id, copies[0].printing_id);
        assert_eq!(greek.key.finish, ManualFinish::Nonfoil);
        assert_eq!(greek.quantity, 2);
        assert_eq!(greek.name, "Paper Lantern");
        assert_eq!(
            greek.search_names,
            ["Paper Lantern", "Papierlaterne", "紙のランタン"]
        );
        assert_eq!(greek.search_names, german.search_names);
        assert!(greek.reference_art);
        assert_eq!(greek.printed_name, None);
        assert_eq!(greek.location.as_deref(), Some("Box A"));
        assert!(greek.last_added_at.is_some());
        assert!(!greek.in_deck);
        assert_eq!(german.key.finish, ManualFinish::Foil);
        assert!(!german.reference_art);
        assert_eq!(german.printed_name.as_deref(), Some("Papierlaterne"));
        assert!(german.in_deck);
        assert_eq!(german.last_added_at, None);
        assert_eq!(german.collector_number.as_deref(), Some("47a"));
        assert_eq!(german.release_year, Some(2001));
        assert_eq!(german.set_name.as_deref(), Some("Paper Garden"));
        assert_eq!(
            store.sync_revision(&german.key)?.as_deref(),
            Some(german.revision.as_str())
        );
        let set_rows: Vec<_> = rows
            .iter()
            .filter(|row| row.set.as_deref() == Some("demo"))
            .collect();
        assert_eq!(set_rows.len(), 3);
        assert!(
            set_rows
                .iter()
                .all(|row| row.set_owned == Some(1) && row.set_size == Some(2))
        );
        let unnumbered: Vec<_> = rows.iter().filter(|row| row.set.is_none()).collect();
        assert_eq!(unnumbered.len(), 2);
        assert!(
            unnumbered
                .iter()
                .all(|row| row.collector_number.is_none() && row.set_owned.is_none())
        );
        assert_ne!(unnumbered[0].group_id, unnumbered[1].group_id);
        let json = serde_json::to_string(&rows)?;
        for excluded in [
            "Private Card Note Example",
            "Private Deck Example",
            "Unowned Card Example",
            "oracle_text",
            "image",
        ] {
            assert!(!json.contains(excluded), "export contains {excluded}");
        }
        Ok(())
    }

    #[test]
    fn large_collection_round_trips_in_bounded_chunks() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut store = Store::open(&dir.path().join("collection.sqlite3"))?;
        let mut catalog = fixture::catalog();
        let sample = catalog.printings[0].clone();
        catalog.printings = (0..1000)
            .map(|index| Printing {
                id: format!("paper-{index:04}"),
                number: index.to_string(),
                name: format!("{} {index}", "紙".repeat(150)),
                printed_name: None,
                ..sample.clone()
            })
            .collect();
        store.cache_full_set(catalog.clone())?;
        store.apply(
            &catalog,
            &Batch {
                id: Uuid::new_v4(),
                set: catalog.code.clone(),
                entries: catalog
                    .printings
                    .iter()
                    .map(|p| Entry {
                        printing_id: p.id.clone(),
                        language: p.lang.clone(),
                        finish: "nonfoil".into(),
                        quantity: 1,
                    })
                    .collect(),
            },
        )?;
        let snapshot = store.prepare_collection_snapshot()?;
        assert!(snapshot.manifest().body.chunks.len() > 1);
        let rows = decode(&snapshot)?;
        assert_eq!(rows.len(), catalog.printings.len());
        for (row, printing) in rows.iter().zip(&catalog.printings) {
            assert_eq!(row.key.printing_id, printing.id);
            assert_eq!(row.name, printing.name);
        }
        let again = store.prepare_collection_snapshot()?;
        assert_eq!(
            snapshot.manifest().body.snapshot_id,
            again.manifest().body.snapshot_id
        );
        Ok(())
    }

    #[test]
    fn concurrent_mcp_edits_only_affect_the_next_snapshot() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("collection.sqlite3");
        let mut writer = Store::open(&path)?.with_addition_source(AdditionSource::Mcp);
        // WAL lets the second connection commit after the first read, without
        // making this test depend on thread scheduling or a lock timeout.
        writer.0.pragma_update(None, "journal_mode", "WAL")?;
        let mut catalog = fixture::catalog();
        let entry = Entry {
            printing_id: "en-47a".into(),
            language: "en".into(),
            finish: "nonfoil".into(),
            quantity: 1,
        };
        writer.cache_full_set(catalog.clone())?;
        writer.apply(
            &catalog,
            &Batch {
                id: Uuid::new_v4(),
                set: catalog.code.clone(),
                entries: vec![entry.clone()],
            },
        )?;
        let reader = Store::open_existing(&path, false)?;
        let before = reader.prepare_collection_snapshot()?;
        let frozen = reader.read_snapshot(|db| {
            assert_eq!(db.sync_source()?, before.manifest().body.source);
            catalog.name = "Updated Set Name".into();
            writer.cache_full_set(catalog.clone())?;
            writer.adjust_quantity(&entry, true)?;
            writer.set_storage_location("demo", "en-47a", "en", "nonfoil", Some("Binder B"))?;
            db.prepare_collection_snapshot()
        })?;
        let next = reader.prepare_collection_snapshot()?;
        assert_eq!(
            before.manifest().body.snapshot_id,
            frozen.manifest().body.snapshot_id
        );
        assert_ne!(
            frozen.manifest().body.snapshot_id,
            next.manifest().body.snapshot_id
        );
        let previous = decode(&frozen)?;
        let updated = decode(&next)?;
        assert_eq!(previous, decode(&before)?);
        assert_eq!(previous[0].set_name.as_deref(), Some("Paper Garden"));
        assert_eq!(previous[0].quantity, 1);
        assert_eq!(previous[0].location, None);
        assert_eq!(updated[0].set_name.as_deref(), Some("Updated Set Name"));
        assert_eq!(updated[0].quantity, 2);
        assert_eq!(updated[0].location.as_deref(), Some("Binder B"));
        assert_ne!(previous[0].revision, updated[0].revision);

        catalog.name = "Metadata Only".into();
        writer.cache_full_set(catalog)?;
        let renamed = reader.prepare_collection_snapshot()?;
        assert_ne!(
            next.manifest().body.snapshot_id,
            renamed.manifest().body.snapshot_id
        );
        assert_eq!(updated[0].revision, decode(&renamed)?[0].revision);
        Ok(())
    }
}
