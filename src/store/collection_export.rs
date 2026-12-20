use super::Store;
use crate::{
    album::{SetCoverage, factions_by_number},
    catalog::{Entry, ManualFinish, Printing},
    collection_sync::{GalleryFields, Position, PositionKey, PreparedSnapshot},
};
use anyhow::{Context, Result};
use rusqlite::OptionalExtension;
use std::collections::{BTreeSet, HashMap, HashSet};

// Even if every byte needs JSON escaping, extra names stay well below 1 MiB.
const MAX_EXTRA_SEARCH_NAME_BYTES: usize = 16 * 1024;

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
        self.prepare_sync_snapshot(true)
    }

    pub(crate) fn prepare_sync_snapshot(&self, gallery: bool) -> Result<PreparedSnapshot> {
        let (source, positions) = self.read_snapshot(|db| {
            Ok((db.sync_source()?, db.export_positions(gallery, None, None)?))
        })?;
        PreparedSnapshot::new(source, positions, None)
    }

    fn sync_inventory(&self, target: Option<&PositionKey>) -> Result<Vec<InventoryRow>> {
        let mut sql = String::from(
            "SELECT i.printing_id, i.language, i.finish, i.quantity, hex(r.revision), d.last_added_at,
                    EXISTS(SELECT 1 FROM deck_members m
                           WHERE (m.printing_id,m.language,m.finish)=(i.printing_id,i.language,i.finish))
             FROM inventory i
             LEFT JOIN sync_revisions r USING(printing_id,language,finish)
             LEFT JOIN inventory_dates d USING(printing_id,language,finish)",
        );
        let args = if let Some(key) = target {
            sql.push_str(" WHERE (i.printing_id,i.language,i.finish)=(?,?,?)");
            vec![
                key.printing_id.as_str(),
                key.language.as_str(),
                key.finish.key(),
            ]
        } else {
            sql.push_str(" ORDER BY i.printing_id, i.language, i.finish");
            Vec::new()
        };
        let mut query = self.0.prepare(&sql)?;
        Ok(query
            .query_map(rusqlite::params_from_iter(args), |row| {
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

    #[cfg(test)]
    pub(super) fn collection_positions(&self) -> Result<Vec<Position>> {
        self.export_positions(false, None, None)
    }

    pub(super) fn conflict_position(&self, key: &PositionKey) -> Result<Option<Position>> {
        Ok(self.export_positions(false, Some(key), None)?.pop())
    }

    pub(super) fn export_positions(
        &self,
        gallery: bool,
        target: Option<&PositionKey>,
        saved_sets: Option<&[super::SavedSet]>,
    ) -> Result<Vec<Position>> {
        let inventory = self.sync_inventory(target)?;
        if inventory.is_empty() {
            return Ok(Vec::new());
        }
        // A conflict needs one position, but its set progress and localized
        // aliases still depend on the other owned printings of that set.
        let mut related_ids = Vec::new();
        let (loaded, set_numbers, locations) = if let Some(key) = target {
            let code: Option<String> = self
                .0
                .query_row(
                    "SELECT code FROM sync_printings WHERE printing_id=?",
                    [&key.printing_id],
                    |row| row.get(0),
                )
                .optional()?;
            let mut numbers = HashMap::new();
            let mut sets = Vec::new();
            if let Some(code) = code {
                related_ids = self
                    .0
                    .prepare(
                        "SELECT p.printing_id FROM sync_printings p WHERE p.code=?
                     AND EXISTS(SELECT 1 FROM inventory i WHERE i.printing_id=p.printing_id)",
                    )?
                    .query_map([&code], |row| row.get::<_, String>(0))?
                    .collect::<rusqlite::Result<_>>()?;
                sets.extend(self.set_catalog(&code)?);
                if let Some(saved) = self.set_numbers_for(&code)? {
                    numbers.insert(code, saved);
                }
            }
            (sets, numbers, None)
        } else {
            (
                if saved_sets.is_some() {
                    vec![]
                } else {
                    self.sets()?
                },
                self.set_numbers()?,
                Some(self.storage_locations()?),
            )
        };
        let sets = saved_sets.unwrap_or(&loaded);
        let owned_ids: HashSet<_> = inventory
            .iter()
            .map(|row| row.entry.printing_id.as_str())
            .chain(related_ids.iter().map(String::as_str))
            .collect();
        let mut metadata = HashMap::new();
        let mut display = HashMap::new();
        let overrides = gallery.then(|| self.all_faction_labels()).transpose()?;
        let empty = HashMap::new();
        let mut aliases = HashMap::<_, BTreeSet<&str>>::new();
        for saved in sets {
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
            if let Some(overrides) = &overrides {
                let factions =
                    factions_by_number(catalog, overrides.get(&catalog.code).unwrap_or(&empty));
                let official: HashSet<_> = catalog
                    .printings
                    .iter()
                    .filter(|p| !p.is_manual())
                    .map(|p| p.number.as_str())
                    .collect();
                for &p in &owned {
                    let counts_for_progress = match coverage {
                        SetCoverage::Unknown { .. } => p.collector_number().is_some(),
                        SetCoverage::Known { .. } => set_numbers.get(&catalog.code).map_or_else(
                            || official.contains(p.number.as_str()),
                            |numbers| numbers.contains(&p.number),
                        ),
                    };
                    display.insert(
                        p.id.as_str(),
                        GalleryFields {
                            types: p.card_types.clone(),
                            colors: p.colors.clone(),
                            rarity: p.non_token_rarity(),
                            token: p.token_status() == Some(true),
                            factions: factions
                                .get(p.number.as_str())
                                .into_iter()
                                .flatten()
                                .map(|&name| name.to_owned())
                                .collect(),
                            artists: p.artists.iter().map(|a| a.name.clone()).collect(),
                            universe: crate::universe::classify(p),
                            set_year: catalog.release_year,
                            counts_for_progress,
                        },
                    );
                }
            }
            for printing in owned {
                if target.is_some_and(|key| key.printing_id != printing.id) {
                    continue;
                }
                metadata.insert(printing.id.as_str(), (printing, catalog, coverage));
                aliases.entry(gallery_group(printing)).or_default();
            }
            for printing in &catalog.printings {
                if printing.is_manual() && !owned_ids.contains(printing.id.as_str()) {
                    continue;
                }
                if let Some(names) = aliases.get_mut(&gallery_group(printing)) {
                    names.insert(&printing.name);
                    names.extend(printing.printed_name.as_deref());
                }
            }
        }
        for names in aliases.values_mut() {
            let mut remaining = MAX_EXTRA_SEARCH_NAME_BYTES;
            names.retain(|name| {
                if let Some(next) = remaining.checked_sub(name.len() + 3) {
                    remaining = next;
                    true
                } else {
                    false
                }
            });
        }

        inventory
            .into_iter()
            .map(|row| {
                let entry = row.entry;
                let finish = ManualFinish::ALL
                    .into_iter()
                    .find(|finish| finish.key() == entry.finish)
                    .context("invalid owned finish")?;
                let revision = (!row.revision.is_empty())
                    .then_some(row.revision)
                    .context("missing inventory sync revision")?;
                // Old writes can leave a valid inventory key without display
                // data. Preserve it and let a later metadata refresh fill it in.
                let mut position = Position {
                    key: PositionKey {
                        printing_id: entry.printing_id.clone(),
                        language: entry.language,
                        finish,
                    },
                    revision,
                    group_id: format!("printing:{}", entry.printing_id),
                    quantity: entry.quantity,
                    in_deck: row.in_deck,
                    details_v1: None,
                    gallery_v1: display.get(entry.printing_id.as_str()).cloned(),
                    name: entry.printing_id,
                    printed_name: None,
                    search_names: Vec::new(),
                    set: None,
                    set_name: None,
                    set_size: None,
                    set_owned: None,
                    collector_number: None,
                    release_year: None,
                    last_added_at: row.last_added_at,
                    location: None,
                    reference_art: false,
                };
                if let Some(&(printing, catalog, coverage)) =
                    metadata.get(position.key.printing_id.as_str())
                {
                    let group = gallery_group(printing);
                    if let (set, Some(number)) = group {
                        position.group_id = format!("set:{}:{set}{number}", set.len());
                    }
                    let mut names = BTreeSet::from([printing.name.as_str()]);
                    names.extend(printing.printed_name.as_deref());
                    names.extend(aliases.get(&group).into_iter().flatten().copied());
                    position.search_names = names.into_iter().map(str::to_owned).collect();
                    position.name.clone_from(&printing.name);
                    position.reference_art = printing.lang != position.key.language;
                    if !position.reference_art {
                        position.printed_name.clone_from(&printing.printed_name);
                    }
                    if !catalog.code.is_empty() {
                        position.set = Some(catalog.code.clone());
                        let owned = match coverage {
                            SetCoverage::Known { owned, total } => {
                                position.set_size = Some(u32::try_from(total)?);
                                owned
                            }
                            SetCoverage::Unknown { owned } => owned,
                        };
                        position.set_owned = Some(u32::try_from(owned)?);
                    }
                    position.set_name = (!catalog.name.is_empty()).then(|| catalog.name.clone());
                    position.collector_number = printing.collector_number().map(str::to_owned);
                    position.release_year = printing.release_year;
                    let language = &position.key.language;
                    let finish = position.key.finish.key();
                    position.location = match &locations {
                        Some(all) => all.get(printing, language, finish).map(str::to_owned),
                        None => self.storage_location(printing, language, finish)?,
                    };
                }
                Ok(position)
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
        store::{Receipt, activity::AdditionSource, backup},
    };
    use flate2::read::GzDecoder;
    use rusqlite::trace::{TraceEvent, TraceEventCodes};
    use std::io::Read;
    use std::sync::mpsc;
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
    fn a_restore_rejects_resolved_keys_missing_from_the_new_catalog() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("collection.sqlite3");
        let backup_db = dir.path().join("other.sqlite3");
        let archive = dir.path().join("other.sleeveleaf-backup");
        let mut writer = Store::open(&path)?.with_addition_source(AdditionSource::Mcp);
        let catalog = fixture::catalog();
        writer.cache_full_set(catalog.clone())?;
        let restored = crate::catalog::Catalog {
            printings: vec![
                catalog
                    .printing("en-122")
                    .context("saved printing")?
                    .clone(),
            ],
            ..catalog.clone()
        };
        Store::open(&backup_db)?.cache_full_set(restored)?;
        backup::export_file(&backup_db, &archive)?;
        backup::ReviewedBackup::from_file(&archive)?.restore(&path)?;

        let batch = Batch {
            id: Uuid::new_v4(),
            set: catalog.code.clone(),
            entries: ["en-122", "en-47a"]
                .into_iter()
                .map(|id| Entry {
                    printing_id: id.into(),
                    language: "en".into(),
                    finish: "nonfoil".into(),
                    quantity: 1,
                })
                .collect(),
        };
        assert!(writer.apply(&catalog, &batch).is_err());
        assert!(writer.apply_album_batch(&catalog, batch.clone()).is_err());
        let numbered: Vec<_> = batch
            .entries
            .iter()
            .cloned()
            .map(|entry| (batch.set.clone(), entry))
            .collect();
        let numbered_id = Uuid::new_v4();
        let hash = [7; 32];
        assert!(
            writer
                .apply_numbered_batch(numbered_id, &hash, &numbered, Vec::new(), None)
                .is_err()
        );
        assert!(writer.copies()?.is_empty());
        assert!(writer.inventory_activity(1)?.is_empty());
        assert!(decode(&writer.prepare_collection_snapshot()?)?.is_empty());

        writer.cache_full_set(catalog.clone())?;
        assert_eq!(writer.apply_album_batch(&catalog, batch)?, Receipt::Added);
        assert_eq!(
            writer.apply_numbered_batch(numbered_id, &hash, &numbered, Vec::new(), None)?,
            Some(vec![2, 2])
        );
        Ok(())
    }

    #[test]
    fn conflict_uses_only_the_affected_set_after_upgrade_and_restore() -> Result<()> {
        use crate::collection_sync::{Change, Edit, Outcome};

        let temp = tempfile::tempdir()?;
        let path = temp.path().join("collection.sqlite3");
        let archive = temp.path().join("collection.sleeveleaf-backup");
        let key = PositionKey {
            printing_id: "de-47a".into(),
            language: "de".into(),
            finish: ManualFinish::Foil,
        };
        // Seed an existing catalog before the printing lookup is introduced.
        let mut connection = rusqlite::Connection::open(&path)?;
        let tx = connection.transaction()?;
        crate::store::schema::create_collection_tables(&tx)?;
        Store::write_set(&tx, &fixture::catalog(), true)?;
        tx.execute_batch(
            "INSERT INTO inventory VALUES('de-47a','de','foil',2),('en-122','en','nonfoil',1);
             INSERT INTO storage_locations VALUES('demo','47a','de','foil','Binder B');
             PRAGMA user_version=8;",
        )?;
        tx.commit()?;
        drop(connection);

        let store = Store::open(&path)?;
        let expected = store
            .collection_positions()?
            .into_iter()
            .find(|row| row.key == key)
            .context("missing foil")?;
        assert_eq!(expected.set_owned, Some(2));
        assert_eq!(expected.location.as_deref(), Some("Binder B"));
        assert_eq!(store.conflict_position(&key)?.as_ref(), Some(&expected));
        backup::export_file(&path, &archive)?;
        let mut changed = fixture::catalog();
        changed.printings.retain(|p| p.id != key.printing_id);
        Store::write_set(&store.0, &changed, true)?;
        assert_eq!(store.conflict_position(&key)?.unwrap().set, None);
        backup::ReviewedBackup::from_file(&archive)?.restore(&path)?;

        let hash = [7; 32];
        let source = store.grant_sync_device(Uuid::new_v4(), "Phone", &hash)?;
        // An unrelated catalog that cannot be decoded must not break review.
        store.0.execute_batch(
            "INSERT INTO set_catalogs VALUES('other','invalid',0);
             INSERT INTO set_numbers VALUES('other','invalid');",
        )?;
        let edit = Edit {
            source,
            operation_id: Uuid::new_v4(),
            change: Change::Remove {
                key: key.clone(),
                revision: expected.revision.clone(),
            },
        };
        let reply = store.apply_sync_edit(&hash, edit)?.unwrap();
        let Outcome::Conflict { current: Some(row) } = reply.outcome else {
            anyhow::bail!("missing conflict position")
        };
        let mut restored = expected;
        restored.revision = store.sync_revision(&key)?.unwrap();
        assert_eq!(*row, restored);
        Ok(())
    }

    #[test]
    fn exports_legacy_positions_without_catalog_metadata() -> Result<()> {
        let mut store = Store::open(std::path::Path::new(":memory:"))?;
        // Older versions accepted a cached batch even after its catalog disappeared.
        store.0.execute(
            "INSERT INTO inventory VALUES('en-47a', 'en', 'nonfoil', 3)",
            [],
        )?;
        let missing = store.prepare_collection_snapshot()?;
        let rows = decode(&missing)?;
        let [row] = rows.as_slice() else {
            anyhow::bail!("expected one owned position")
        };
        assert_eq!(row.name, "en-47a");
        assert_eq!(row.set, None);
        assert_eq!(row.collector_number, None);
        assert_eq!(row.quantity, 3);

        store.cache_full_set(fixture::catalog())?;
        let recovered = store.prepare_collection_snapshot()?;
        let recovered_rows = decode(&recovered)?;
        let [card] = recovered_rows.as_slice() else {
            anyhow::bail!("expected one recovered position")
        };
        assert_eq!(card.key, row.key);
        assert_eq!(card.revision, row.revision);
        assert_eq!(card.name, "Paper Lantern");
        assert_ne!(
            recovered.manifest().body.snapshot_id,
            missing.manifest().body.snapshot_id
        );
        Ok(())
    }

    #[test]
    fn search_aliases_stay_bounded_and_exclude_deleted_manual_names() -> Result<()> {
        let mut store = Store::open(std::path::Path::new(":memory:"))?;
        store.add_manual_cards(
            Uuid::new_v4(),
            &[ManualCard {
                name: "0 Former local title".into(),
                set: Some("demo".into()),
                collector_number: Some("47a".into()),
                language: "en".into(),
                quantity: 1,
                ..ManualCard::default()
            }],
        )?;
        let added = store.inventory_activity(1)?[0].id;
        assert!(store.undo_latest_addition(added)?);

        let mut catalog = fixture::catalog();
        let mut owned = catalog.printing("en-47a").context("owned fixture")?.clone();
        owned.name = "Z Paper Lantern".into();
        owned.printed_name = Some("灯籠".into());
        let prefix = "あ".repeat(150);
        catalog.printings = (0..2400)
            .map(|i| Printing {
                id: format!("alias-{i}"),
                name: format!("A {prefix} {i}"),
                printed_name: None,
                ..owned.clone()
            })
            .collect();
        catalog.printings.push(owned.clone());
        store.cache_full_set(catalog.clone())?;
        store.apply(
            &catalog,
            &Batch {
                id: Uuid::new_v4(),
                set: catalog.code.clone(),
                entries: vec![Entry {
                    printing_id: owned.id,
                    language: "en".into(),
                    finish: "nonfoil".into(),
                    quantity: 1,
                }],
            },
        )?;
        let rows = decode(&store.prepare_collection_snapshot()?)?;
        let [row] = rows.as_slice() else {
            anyhow::bail!("expected one owned position")
        };
        assert!(row.search_names.contains(&"Z Paper Lantern".to_owned()));
        assert!(row.search_names.contains(&"灯籠".to_owned()));
        assert!(
            !row.search_names
                .contains(&"0 Former local title".to_owned())
        );
        assert!(row.search_names.iter().any(|name| name.starts_with("A ")));
        assert!(row.search_names.len() < catalog.printings.len());
        Ok(())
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
    fn gallery_fields_follow_desktop_badges_and_leave_legacy_rows_unchanged() -> Result<()> {
        use crate::catalog::{CardColor, CardType, CollectionSummary};
        use crate::universe::{Franchise, Universe};

        let mut store = Store::open(std::path::Path::new(":memory:"))?;
        let mut catalog = fixture::catalog();
        catalog.code = "iko".into();
        catalog.release_year = Some(1999);
        for p in &mut catalog.printings {
            p.set.clone_from(&catalog.code);
            if p.number == "47a" {
                p.number = "275".into();
                p.classification.treatment.layout = Some("token".into());
                p.colors = Some(vec![CardColor::Red, CardColor::Blue]);
                p.card_types.push(CardType::Creature);
            }
        }
        let batch = Batch {
            id: Uuid::new_v4(),
            set: catalog.code.clone(),
            entries: vec![Entry {
                printing_id: "en-47a".into(),
                language: "en".into(),
                finish: "foil".into(),
                quantity: 2,
            }],
        };
        store.cache_full_set(catalog.clone())?;
        store.apply(&catalog, &batch)?;
        let legacy = store.prepare_sync_snapshot(false)?;
        assert!(decode(&legacy)?[0].gallery_v1.is_none());
        let before = store.prepare_collection_snapshot()?;
        store.set_faction_label("iko", "275", "Sailmakers")?;
        let snapshot = store.prepare_collection_snapshot()?;
        assert_ne!(
            before.manifest().body.snapshot_id,
            snapshot.manifest().body.snapshot_id
        );
        assert_eq!(
            legacy.manifest().body.snapshot_id,
            store
                .prepare_sync_snapshot(false)?
                .manifest()
                .body
                .snapshot_id
        );
        let rows = decode(&snapshot)?;
        let fields = rows[0].gallery_v1.as_ref().context("missing gallery")?;
        let totals = CollectionSummary::from_entries(&catalog, &batch.entries);
        assert_eq!((totals.tokens, totals.multicolor, totals.foils), (2, 2, 2));
        assert!(fields.token && fields.rarity.is_none());
        assert_eq!(fields.types, [CardType::Artifact, CardType::Creature]);
        assert_eq!(fields.colors, Some(vec![CardColor::Red, CardColor::Blue]));
        assert_eq!(fields.factions, ["Sailmakers"]);
        assert_eq!(fields.artists, ["Example Artist"]);
        assert_eq!(fields.universe, Universe::Crossover(Franchise::Godzilla));
        assert_eq!(fields.set_year, Some(1999));
        assert_eq!(rows[0].release_year, Some(2001));
        assert!(fields.counts_for_progress);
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
    fn phone_snapshot_tracks_scanner_retries_mcp_and_undo() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("collection.sqlite3");
        let mut desktop = Store::open(&path)?;
        let catalog = fixture::catalog();
        desktop.cache_full_set(catalog.clone())?;
        let reader = Store::open_existing(&path, false)?;
        let mut scanner =
            Store::open_existing(&path, true)?.with_addition_source(AdditionSource::Android);
        let batch = Batch {
            id: Uuid::new_v4(),
            set: catalog.code.clone(),
            entries: vec![Entry {
                printing_id: "de-47a".into(),
                language: "de".into(),
                finish: "foil".into(),
                quantity: 1,
            }],
        };
        scanner.apply(&catalog, &batch)?;
        let scanned = decode(&reader.prepare_collection_snapshot()?)?;
        assert_eq!(scanned[0].quantity, 1);
        assert_eq!(scanner.apply(&catalog, &batch)?, Receipt::Duplicate);
        assert_eq!(decode(&reader.prepare_collection_snapshot()?)?, scanned);

        let mut mcp = Store::open_existing(&path, true)?.with_addition_source(AdditionSource::Mcp);
        mcp.adjust_quantity(&batch.entries[0], true)?;
        let increased = decode(&reader.prepare_collection_snapshot()?)?;
        assert_eq!(increased[0].quantity, 2);
        let latest = desktop.inventory_activity(1)?[0].id;
        assert!(desktop.undo_latest_addition(latest)?);
        let after = decode(&reader.prepare_collection_snapshot()?)?;
        assert_eq!(after[0].quantity, 1);
        assert_ne!(after[0].revision, scanned[0].revision);
        assert_ne!(after[0].revision, increased[0].revision);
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
        let mut reader = Store::open_existing(&path, false)?;
        let before = reader.prepare_collection_snapshot()?;
        let mut updated_catalog = catalog.clone();
        updated_catalog.name = "Updated Set Name".into();
        let mut edit = Some((writer, entry, updated_catalog));
        let (send, receive) = mpsc::channel::<Result<()>>();
        // Commit from the other connection after the exporter's first row.
        // The exporter must start its own transaction to keep reading that version.
        reader.0.trace_v2(
            TraceEventCodes::SQLITE_TRACE_ROW,
            Some(move |event: TraceEvent<'_>| {
                if let TraceEvent::Row(statement) = event
                    && statement.sql().contains("FROM sync_source")
                    && let Some((mut writer, entry, catalog)) = edit.take()
                {
                    let result = (|| {
                        writer.cache_full_set(catalog)?;
                        writer.adjust_quantity(&entry, true)?;
                        writer.set_storage_location(
                            "demo",
                            "en-47a",
                            "en",
                            "nonfoil",
                            Some("Binder B"),
                        )?;
                        Ok(())
                    })();
                    send.send(result).expect("test receives the write result");
                }
            }),
        )?;
        let frozen = reader.prepare_collection_snapshot()?;
        receive
            .try_recv()
            .context("concurrent write did not run inside export")??;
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
        let mut writer = Store::open_existing(&path, true)?;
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
