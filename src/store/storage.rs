use super::{MAX_QUANTITY, ManualAddition, Recorder, SavedSet, Store};
use crate::{
    catalog::{Entry, ManualFinish, Printing, language_key, normalize, number_key},
    deep_link::DeepLink,
};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

pub(super) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS storage_locations(
        set_code TEXT NOT NULL, collector_key TEXT NOT NULL,
        language TEXT NOT NULL, finish TEXT NOT NULL, location TEXT NOT NULL,
        PRIMARY KEY(set_code,collector_key,language,finish)
    ) WITHOUT ROWID;";

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct StorageKey(String, String, String, String);

impl StorageKey {
    pub(crate) fn new(printing: &Printing, language: &str, finish: &str) -> Self {
        Self(
            printing.set.clone(),
            number_key(&printing.number),
            language.to_owned(),
            finish.to_owned(),
        )
    }

    fn params(&self) -> [&str; 4] {
        [&self.0, &self.1, &self.2, &self.3]
    }

    pub(super) fn set_code(&self) -> &str {
        &self.0
    }
}

#[derive(Default)]
pub struct StorageLocations(HashMap<StorageKey, String>);

impl StorageLocations {
    pub fn get(&self, printing: &Printing, language: &str, finish: &str) -> Option<&str> {
        self.0
            .get(&StorageKey::new(printing, language, finish))
            .map(String::as_str)
    }
}

pub(crate) fn parse_location(text: &str) -> Result<Option<&str>> {
    let text = text.trim();
    ensure!(
        text.chars().count() <= 160 && !text.chars().any(char::is_control),
        "invalid storage location"
    );
    Ok((!text.is_empty()).then_some(text))
}

pub(crate) fn location_matches(location: Option<&str>, query: &str) -> bool {
    location.is_some_and(|location| normalize(location).contains(query))
}

// Add flows have the updated catalog in memory, including any newly staged printing.
pub(super) fn write_added_location(
    conn: &Connection,
    set: &SavedSet,
    key: &StorageKey,
    location: &str,
) -> Result<()> {
    let matching = set
        .catalog
        .printings
        .iter()
        .filter(|p| number_key(&p.number) == key.1)
        .map(|p| p.id.as_str());
    write_location(conn, key, Some(location), matching)
}

fn write_location<'a>(
    conn: &Connection,
    key: &StorageKey,
    location: Option<&str>,
    printing_ids: impl IntoIterator<Item = &'a str>,
) -> Result<()> {
    let [set, number, language, finish] = key.params();
    let changed = if let Some(location) = location {
        conn.execute(
            "INSERT INTO storage_locations VALUES(?,?,?,?,?)
             ON CONFLICT(set_code,collector_key,language,finish)
             DO UPDATE SET location=excluded.location WHERE location<>excluded.location",
            params![set, number, language, finish, location],
        )?
    } else {
        conn.execute(
            "DELETE FROM storage_locations
             WHERE (set_code,collector_key,language,finish)=(?,?,?,?)",
            key.params(),
        )?
    };
    // One storage location can cover multiple exact inventory keys, including
    // copies backed by a reference printing in a different language.
    if changed != 0 {
        let mut update = conn.prepare_cached(
            "UPDATE sync_revisions SET revision=randomblob(16)
             WHERE printing_id=? AND language=? AND finish=?",
        )?;
        for id in printing_ids {
            update.execute(params![id, language, finish])?;
        }
    }
    Ok(())
}

fn read_locations(conn: &Connection) -> Result<StorageLocations> {
    if !conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='storage_locations' AND type='table')",
        [],
        |row| row.get::<_, bool>(0),
    )? {
        return Ok(StorageLocations::default());
    }
    let mut statement = conn
        .prepare("SELECT set_code,collector_key,language,finish,location FROM storage_locations")?;
    let locations = statement
        .query_map([], |r| {
            Ok((
                StorageKey(r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?),
                r.get(4)?,
            ))
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(StorageLocations(locations))
}

struct LocatedCopy {
    entry: Entry,
    collector_number: Option<String>,
}

fn read_sets(
    conn: &Connection,
    codes: impl IntoIterator<Item = String>,
) -> Result<HashMap<String, SavedSet>> {
    let mut sets = HashMap::new();
    for code in codes {
        if let Some(set) = Store::read_set(conn, &code)? {
            sets.insert(code, set);
        }
    }
    Ok(sets)
}

fn inventory_in_sets<'a>(
    conn: &Connection,
    sets: impl IntoIterator<Item = &'a SavedSet>,
) -> Result<HashMap<StorageKey, Vec<LocatedCopy>>> {
    let printings: HashMap<_, _> = sets
        .into_iter()
        .flat_map(|set| &set.catalog.printings)
        .map(|printing| (printing.id.as_str(), printing))
        .collect();
    let mut inventory = HashMap::<_, Vec<_>>::new();
    if !printings.is_empty() {
        for entry in Store::read_copies(conn)? {
            if let Some(printing) = printings.get(entry.printing_id.as_str()) {
                inventory
                    .entry(StorageKey::new(printing, &entry.language, &entry.finish))
                    .or_default()
                    .push(LocatedCopy {
                        entry,
                        collector_number: printing.collector_number().map(str::to_owned),
                    });
            }
        }
    }
    Ok(inventory)
}

pub(super) fn prune_locations(conn: &Connection) -> Result<()> {
    let locations = read_locations(conn)?;
    let codes: HashSet<_> = locations.0.keys().map(|key| key.0.clone()).collect();
    let sets = read_sets(conn, codes)?;
    let inventory = inventory_in_sets(conn, sets.values())?;
    for key in locations
        .0
        .keys()
        .filter(|key| !inventory.contains_key(*key))
    {
        write_location(conn, key, None, [])?;
    }
    Ok(())
}

#[derive(Clone, Copy, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum OrganizeMode {
    #[default]
    Reconcile,
    Add,
}

pub(crate) enum OrganizeCard {
    Numbered(Printing, Entry),
    Manual(ManualAddition),
}

impl OrganizeCard {
    fn parts(&self) -> (&Printing, &Entry) {
        match self {
            Self::Numbered(printing, entry) => (printing, entry),
            Self::Manual(card) => (&card.printing, &card.entry),
        }
    }
}

#[derive(Serialize)]
pub(crate) struct OrganizedPosition {
    set: Option<String>,
    collector_number: Option<String>,
    name: String,
    language: String,
    finish: String,
    storage_location: String,
    previous_location: Option<String>,
    pub copies_to_add: u32,
    pub copies_added: u32,
    owned_quantity: u64,
    card_url: Option<String>,
}

impl Store {
    pub(super) fn storage_location(
        &self,
        printing: &Printing,
        language: &str,
        finish: &str,
    ) -> Result<Option<String>> {
        Ok(self
            .0
            .query_row(
                "SELECT location FROM storage_locations
             WHERE (set_code,collector_key,language,finish)=(?,?,?,?)",
                StorageKey::new(printing, language, finish).params(),
                |row| row.get(0),
            )
            .optional()?)
    }

    pub fn storage_locations(&self) -> Result<StorageLocations> {
        read_locations(&self.0)
    }

    pub fn set_storage_location(
        &mut self,
        set: &str,
        printing_id: &str,
        language: &str,
        finish: &str,
        location: Option<&str>,
    ) -> Result<()> {
        let language = language_key(language).context("invalid language")?;
        let location = location.map(parse_location).transpose()?.flatten();
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let saved = Self::read_set(&tx, set)?.context("unknown set")?;
        let printing = saved
            .catalog
            .printing(printing_id)
            .context("unknown printing")?;
        let key = StorageKey::new(printing, &language, finish);
        let owned = inventory_in_sets(&tx, [&saved])?;
        let copies = owned.get(&key).context("variant is not owned")?;
        write_location(
            &tx,
            &key,
            location,
            copies.iter().map(|c| c.entry.printing_id.as_str()),
        )?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn organize(
        &mut self,
        cards: Vec<(OrganizeCard, OrganizeMode)>,
        location: &str,
        receipt: Option<(Uuid, [u8; 32])>,
    ) -> Result<Option<Vec<OrganizedPosition>>> {
        let source = self.1;
        let tx = self.0.transaction_with_behavior(if receipt.is_some() {
            TransactionBehavior::Immediate
        } else {
            TransactionBehavior::Deferred
        })?;
        let saved_id = receipt.map(|(id, hash)| (id.to_string(), hash));
        if let Some((id, hash)) = &saved_id
            && Self::has_receipt(&tx, id, hash)?
        {
            return Ok(None);
        }

        let mut indices = HashMap::new();
        let mut groups = Vec::new();
        for (card, mode) in cards {
            let (printing, entry) = card.parts();
            let key = StorageKey::new(printing, &entry.language, &entry.finish);
            let quantity = entry.quantity;
            let next = groups.len();
            let index = *indices.entry(key.clone()).or_insert(next);
            if index == next {
                groups.push((key, card, 0_u64, 0_u64));
            }
            let (_, _, observed, additional) =
                groups.get_mut(index).context("missing storage position")?;
            match mode {
                OrganizeMode::Reconcile => *observed += u64::from(quantity),
                OrganizeMode::Add => *additional += u64::from(quantity),
            }
        }
        let codes: HashSet<_> = groups.iter().map(|(key, ..)| key.0.clone()).collect();
        let mut sets = read_sets(&tx, codes)?;
        let inventory = inventory_in_sets(&tx, sets.values())?;
        let locations = read_locations(&tx)?;
        let mut activity = None;
        let mut changed_sets = HashSet::new();
        let mut results = Vec::with_capacity(groups.len());
        for (key, card, observed, additional) in groups {
            let (printing, entry) = card.parts();
            let owned = inventory.get(&key).map_or(&[][..], Vec::as_slice);
            let owned_quantity: u64 = owned.iter().map(|e| u64::from(e.entry.quantity)).sum();
            let added = observed.saturating_sub(owned_quantity) + additional;
            let exact = owned
                .iter()
                .find(|e| e.entry.printing_id == entry.printing_id);
            let target = match &card {
                OrganizeCard::Numbered(..) => exact,
                OrganizeCard::Manual(_) => exact.or(owned.first()),
            };
            let remaining = MAX_QUANTITY - target.map_or(0, |e| e.entry.quantity);
            ensure!(
                added <= u64::from(remaining),
                "quantity exceeds limit for {}",
                printing.name
            );
            let added = u32::try_from(added)?;
            let finish = ManualFinish::ALL
                .into_iter()
                .find(|f| f.key() == entry.finish)
                .context("invalid finish")?;
            let linked_copy = if saved_id.is_none() || added == 0 {
                target.or(owned.first())
            } else {
                target
            };
            let number = linked_copy
                .and_then(|copy| copy.collector_number.as_deref())
                .or_else(|| printing.collector_number());
            let mut result = OrganizedPosition {
                set: (!printing.set.is_empty()).then(|| printing.set.clone()),
                collector_number: number.map(str::to_owned),
                name: if printing.lang == entry.language {
                    printing.display_name()
                } else {
                    &printing.name
                }
                .to_owned(),
                language: entry.language.clone(),
                finish: entry.finish.clone(),
                storage_location: location.to_owned(),
                previous_location: locations.0.get(&key).cloned(),
                copies_to_add: added,
                copies_added: if saved_id.is_some() { added } else { 0 },
                owned_quantity: owned_quantity + u64::from(added),
                card_url: number
                    .and_then(|number| {
                        DeepLink::variant_url(&printing.set, number, finish, &entry.language)
                    })
                    .filter(|_| saved_id.is_some() || owned_quantity > 0),
            };
            if saved_id.is_none() {
                results.push(result);
                continue;
            }
            if added > 0 {
                let mut addition = if let Some(target) = target {
                    target.entry.clone()
                } else {
                    match card {
                        OrganizeCard::Numbered(printing, entry) => {
                            let saved = sets.get(&printing.set).context("resolved set changed")?;
                            ensure!(
                                saved
                                    .catalog
                                    .printing(&printing.id)
                                    .is_some_and(|p| p.finishes.contains(&entry.finish)
                                        && StorageKey::new(p, &entry.language, &entry.finish)
                                            == key),
                                "resolved printing changed"
                            );
                            entry
                        }
                        OrganizeCard::Manual(row) => {
                            let code = row.printing.set.clone();
                            let entry = Self::stage_manual_row(&tx, &mut sets, row, None)?;
                            if let Some(number) = sets
                                .get(&code)
                                .and_then(|set| set.catalog.printing(&entry.printing_id))
                                .and_then(Printing::collector_number)
                            {
                                result.collector_number = Some(number.to_owned());
                                result.card_url =
                                    DeepLink::variant_url(&code, number, finish, &entry.language);
                            }
                            changed_sets.insert(code);
                            entry
                        }
                    }
                };
                addition.quantity = added;
                let recorder = match &activity {
                    Some(recorder) => recorder,
                    None => activity.insert(Recorder::start(&tx, source)?),
                };
                Self::write_entry(recorder, &addition, None)?;
            }
            write_location(
                &tx,
                &key,
                Some(location),
                owned.iter().map(|c| c.entry.printing_id.as_str()),
            )?;
            results.push(result);
        }
        for code in changed_sets {
            let saved = sets.get(&code).context("missing changed set")?;
            Self::write_set(&tx, &saved.catalog, saved.complete)?;
        }
        if let Some(activity) = activity {
            activity.finish()?;
        }
        if let Some((id, hash)) = saved_id {
            Self::record_receipt(&tx, &id, &hash)?;
        }
        tx.commit()?;
        Ok(Some(results))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        catalog::{Batch, ManualCard, fixture},
        store::backup,
    };

    #[test]
    fn storage_reconciles_against_a_second_writers_current_quantity() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("collection.sqlite3");
        let mut desktop = Store::open(&path)?;
        let mut agent = Store::open(&path)?;
        let catalog = fixture::catalog();
        desktop.cache_full_set(catalog.clone())?;
        let printing = catalog.printings[0].clone();
        let entry = Entry {
            printing_id: printing.id.clone(),
            language: "en".into(),
            finish: "foil".into(),
            quantity: 1,
        };
        let observed = || {
            vec![(
                OrganizeCard::Numbered(printing.clone(), entry.clone()),
                OrganizeMode::Reconcile,
            )]
        };
        let preview = agent
            .organize(observed(), "Box", None)?
            .context("preview")?;
        assert_eq!(preview[0].copies_to_add, 1);
        desktop.apply_album_batch(
            &catalog,
            Batch {
                id: Uuid::new_v4(),
                set: catalog.code.clone(),
                entries: vec![entry.clone()],
            },
        )?;
        let result = agent
            .organize(observed(), "Box", Some((Uuid::new_v4(), [1; 32])))?
            .context("saved")?;
        assert_eq!(result[0].copies_added, 0);
        assert_eq!(desktop.inventory_activity(10)?.len(), 1);
        assert_eq!(
            desktop.storage_locations()?.get(&printing, "en", "foil"),
            Some("Box")
        );
        let latest = desktop.inventory_activity(1)?[0].id;
        assert!(desktop.undo_latest_addition(latest)?);
        assert_eq!(
            desktop.storage_locations()?.get(&printing, "en", "foil"),
            None
        );
        Ok(())
    }

    #[test]
    fn organize_uses_current_catalog_for_all_rows_and_rolls_back_a_stale_match() -> Result<()> {
        let mut store = Store::open(std::path::Path::new(":memory:"))?;
        let catalog = fixture::catalog();
        let first = catalog.printing("en-47a").context("fixture printing")?;
        let second = catalog.printing("en-122").context("fixture printing")?;
        store.cache_full_set(catalog.clone())?;
        let manual = Store::prepare_manual_card(&ManualCard {
            set: Some(catalog.code.clone()),
            collector_number: Some("319".into()),
            name: "Paper Counter".into(),
            language: "en".into(),
            quantity: 1,
            ..ManualCard::default()
        })?;
        let numbered = |printing: &Printing| {
            (
                OrganizeCard::Numbered(
                    printing.clone(),
                    Entry {
                        printing_id: printing.id.clone(),
                        language: "en".into(),
                        finish: "nonfoil".into(),
                        quantity: 1,
                    },
                ),
                OrganizeMode::Reconcile,
            )
        };
        let batch = |last: &Printing| {
            vec![
                (
                    OrganizeCard::Manual(manual.clone()),
                    OrganizeMode::Reconcile,
                ),
                numbered(first),
                numbered(last),
            ]
        };
        let receipt = Some((Uuid::new_v4(), [1; 32]));
        let mut stale = second.clone();
        stale.id = "removed-printing".into();
        assert!(store.organize(batch(&stale), "Binder", receipt).is_err());
        assert!(store.copies()?.is_empty());
        assert!(store.inventory_activity(10)?.is_empty());
        assert_eq!(store.storage_locations()?.get(first, "en", "nonfoil"), None);

        let saved = store
            .organize(batch(second), "Binder", receipt)?
            .context("saved")?;
        assert_eq!(saved.iter().map(|pos| pos.copies_added).sum::<u32>(), 3);
        assert_eq!(store.copies()?.len(), 3);
        let set = store.set_catalog(&catalog.code)?.context("saved catalog")?;
        assert!(set.complete);
        assert!(
            set.catalog
                .printings
                .iter()
                .any(|p| p.name == "Paper Counter")
        );
        assert_eq!(
            store.storage_locations()?.get(second, "en", "nonfoil"),
            Some("Binder")
        );
        Ok(())
    }

    #[test]
    fn storage_is_restored_with_the_backup_and_legacy_backups_clear_it() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let live = temp.path().join("live.sqlite3");
        let backup_path = temp.path().join("backup.sleeveleaf");
        let mut store = Store::open(&live)?;
        let catalog = fixture::catalog();
        let printing = catalog.printings[0].clone();
        store.add_printing_at(
            &crate::sources::CardMatch {
                set_name: catalog.name,
                printing: printing.clone(),
            },
            Uuid::new_v4(),
            Entry {
                printing_id: printing.id.clone(),
                language: "en".into(),
                finish: "foil".into(),
                quantity: 1,
            },
            None,
            None,
            "Blue Binder",
        )?;
        backup::export_file(&live, &backup_path)?;
        store.set_storage_location("demo", &printing.id, "en", "foil", Some("New location"))?;
        backup::ReviewedBackup::from_file(&backup_path)?.restore(&live)?;
        assert_eq!(
            store.storage_locations()?.get(&printing, "en", "foil"),
            Some("Blue Binder")
        );

        let old_backup = Connection::open(&backup_path)?;
        old_backup.execute_batch("DROP TABLE storage_locations; PRAGMA user_version=1;")?;
        drop(old_backup);
        backup::ReviewedBackup::from_file(&backup_path)?.restore(&live)?;
        assert_eq!(store.copies()?[0].quantity, 1);
        assert_eq!(
            store.storage_locations()?.get(&printing, "en", "foil"),
            None
        );
        Ok(())
    }
}
