//! Local versions for the Android collection protocol. Activity restores its own
//! revision tokens during undo, so those tokens cannot identify stale edits.
use super::Store;
use crate::collection_sync::{PositionKey, Source};
use anyhow::{Result, ensure};
use rusqlite::{OptionalExtension, Transaction, params};
use uuid::Uuid;

pub(super) fn initialize(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS sync_source(
            singleton INTEGER PRIMARY KEY CHECK(singleton=1),
            collection_id TEXT NOT NULL, generation TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS sync_revisions(
            printing_id TEXT NOT NULL, language TEXT NOT NULL, finish TEXT NOT NULL,
            revision BLOB NOT NULL,
            PRIMARY KEY(printing_id,language,finish),
            FOREIGN KEY(printing_id,language,finish)
                REFERENCES inventory(printing_id,language,finish) ON DELETE CASCADE
         ) WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS sync_receipts(
            operation_id TEXT PRIMARY KEY, request TEXT NOT NULL, outcome TEXT NOT NULL
         ) WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS sync_devices(
            id TEXT PRIMARY KEY, name TEXT NOT NULL, collection_id TEXT NOT NULL,
            credential_hash BLOB UNIQUE NOT NULL
         ) WITHOUT ROWID;
         CREATE TRIGGER IF NOT EXISTS sync_insert AFTER INSERT ON inventory
         BEGIN
            INSERT INTO sync_revisions VALUES(NEW.printing_id,NEW.language,NEW.finish,randomblob(16));
         END;
         CREATE TRIGGER IF NOT EXISTS sync_quantity
         AFTER UPDATE OF quantity ON inventory WHEN NEW.quantity<>OLD.quantity
         BEGIN
            UPDATE sync_revisions SET revision=randomblob(16)
            WHERE printing_id=NEW.printing_id AND language=NEW.language AND finish=NEW.finish;
         END;
         CREATE TRIGGER IF NOT EXISTS sync_attach AFTER INSERT ON deck_members
         BEGIN
            UPDATE sync_revisions SET revision=randomblob(16)
            WHERE printing_id=NEW.printing_id AND language=NEW.language AND finish=NEW.finish;
         END;
         CREATE TRIGGER IF NOT EXISTS sync_detach AFTER DELETE ON deck_members
         BEGIN
            UPDATE sync_revisions SET revision=randomblob(16)
            WHERE printing_id=OLD.printing_id AND language=OLD.language AND finish=OLD.finish;
         END;",
    )?;
    // Derived only from the canonical catalogs. The insert trigger also
    // rebuilds the lookup during restore without changing the backup format.
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS sync_printings(
            code TEXT NOT NULL REFERENCES set_catalogs(code) ON DELETE CASCADE,
            printing_id TEXT NOT NULL,
            PRIMARY KEY(code,printing_id)
         ) WITHOUT ROWID;
         CREATE INDEX IF NOT EXISTS sync_printing_ids ON sync_printings(printing_id);
         CREATE TRIGGER IF NOT EXISTS sync_catalog_insert AFTER INSERT ON set_catalogs
         WHEN json_valid(NEW.body)
         BEGIN
            INSERT OR IGNORE INTO sync_printings
            SELECT NEW.code, value ->> '$.id' FROM json_each(NEW.body, '$.printings');
         END;
         CREATE TRIGGER IF NOT EXISTS sync_catalog_update AFTER UPDATE OF body ON set_catalogs
         BEGIN
            DELETE FROM sync_printings WHERE code=OLD.code;
            INSERT OR IGNORE INTO sync_printings
            SELECT NEW.code, value ->> '$.id'
            FROM json_each(CASE WHEN json_valid(NEW.body) THEN NEW.body END, '$.printings');
         END;
         INSERT OR IGNORE INTO sync_printings
         SELECT s.code, p.value ->> '$.id' FROM set_catalogs s,
            json_each(CASE WHEN json_valid(s.body) THEN s.body END, '$.printings') p;",
    )?;
    tx.execute(
        "INSERT INTO sync_source VALUES(1,?,?) ON CONFLICT(singleton) DO NOTHING",
        params![Uuid::new_v4().to_string(), Uuid::new_v4().to_string()],
    )?;
    // Backfill without touching inventory, which would also fire date and Activity triggers.
    tx.execute(
        "INSERT INTO sync_revisions
         SELECT printing_id,language,finish,randomblob(16) FROM inventory WHERE true
         ON CONFLICT(printing_id,language,finish) DO NOTHING",
        [],
    )?;
    Ok(())
}

pub(super) fn rotate_generation(tx: &Transaction<'_>) -> Result<()> {
    tx.execute("DELETE FROM sync_receipts", [])?;
    let changed = tx.execute(
        "UPDATE sync_source SET generation=? WHERE singleton=1",
        [Uuid::new_v4().to_string()],
    )?;
    ensure!(changed == 1, "missing collection sync identity");
    Ok(())
}

impl Store {
    pub fn sync_source(&self) -> Result<Source> {
        let (collection, generation): (String, String) = self.0.query_row(
            "SELECT collection_id,generation FROM sync_source WHERE singleton=1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        Ok(Source {
            collection_id: collection.parse()?,
            generation: generation.parse()?,
        })
    }

    pub(crate) fn preview_ids(&self) -> Result<Vec<String>> {
        let mut query = self.0.prepare(
            "SELECT DISTINCT printing_id FROM inventory ORDER BY printing_id LIMIT 250001",
        )?;
        Ok(query
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn owns_printing(&self, id: &str) -> Result<bool> {
        Ok(self
            .0
            .prepare_cached("SELECT EXISTS(SELECT 1 FROM inventory WHERE printing_id=?)")?
            .query_row([id], |r| r.get(0))?)
    }

    pub(crate) fn grant_sync_device(
        &self,
        id: Uuid,
        name: &str,
        credential_hash: &[u8; 32],
    ) -> Result<Source> {
        let source = self.sync_source()?;
        self.0.execute(
            "INSERT INTO sync_devices(id,name,collection_id,credential_hash) VALUES(?,?,?,?)",
            params![
                id.to_string(),
                name,
                source.collection_id.to_string(),
                credential_hash
            ],
        )?;
        Ok(source)
    }

    pub(crate) fn sync_device_source(&self, credential_hash: &[u8; 32]) -> Result<Option<Source>> {
        let row: Option<(String, String)> = self
            .0
            .query_row(
                "SELECT s.collection_id,s.generation FROM sync_source s
             JOIN sync_devices d USING(collection_id)
             WHERE s.singleton=1 AND d.credential_hash=?",
                [credential_hash],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        row.map(|(collection, generation)| {
            Ok(Source {
                collection_id: collection.parse()?,
                generation: generation.parse()?,
            })
        })
        .transpose()
    }

    pub(crate) fn sync_devices(&self) -> Result<Vec<(Uuid, String)>> {
        let mut query = self.0.prepare(
            "SELECT d.id,d.name FROM sync_devices d JOIN sync_source s USING(collection_id)
             WHERE s.singleton=1 ORDER BY d.name COLLATE NOCASE,d.id",
        )?;
        query
            .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get(1)?)))?
            .map(|row| {
                let (id, name) = row?;
                Ok((id.parse()?, name))
            })
            .collect()
    }

    pub(crate) fn revoke_sync_device(&self, id: Uuid) -> Result<()> {
        self.0
            .execute("DELETE FROM sync_devices WHERE id=?", [id.to_string()])?;
        Ok(())
    }

    /// Compare only within the same source generation and database transaction.
    pub fn sync_revision(&self, key: &PositionKey) -> Result<Option<String>> {
        Ok(self
            .0
            .prepare_cached(
                "SELECT hex(revision) FROM sync_revisions
                 WHERE printing_id=? AND language=? AND finish=?",
            )?
            .query_row(
                params![key.printing_id, key.language, key.finish.key()],
                |row| row.get(0),
            )
            .optional()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        catalog::{Batch, Entry, ManualCard, ManualFinish, fixture},
        collection_csv::CollectionCsv,
        decks::{DeckEdit, DeckPosition, DeckTarget},
        store::{
            Receipt,
            activity::AdditionSource,
            backup, schema,
            storage::{OrganizeCard, OrganizeMode},
        },
    };
    use anyhow::Context;
    use rusqlite::OpenFlags;

    fn lantern() -> Entry {
        Entry {
            printing_id: "en-47a".into(),
            language: "en".into(),
            finish: "nonfoil".into(),
            quantity: 1,
        }
    }

    fn batch(entries: Vec<Entry>) -> Batch {
        Batch {
            id: Uuid::new_v4(),
            set: "demo".into(),
            entries,
        }
    }

    fn key(copy: &Entry) -> PositionKey {
        PositionKey {
            printing_id: copy.printing_id.clone(),
            language: copy.language.clone(),
            finish: ManualFinish::ALL
                .into_iter()
                .find(|f| f.key() == copy.finish)
                .expect("fixture finish"),
        }
    }

    fn revision(store: &Store, copy: &Entry) -> Result<String> {
        store
            .sync_revision(&key(copy))?
            .context("expected owned position")
    }

    #[test]
    fn upgrading_v5_preserves_copies_dates_decks_and_undo() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("collection.sqlite3");
        let mut old = Store(
            Store::connect(&path, OpenFlags::default())?,
            AdditionSource::Desktop,
        );
        let tx = old.0.transaction()?;
        schema::create_collection_tables(&tx)?;
        tx.execute_batch(
            "INSERT INTO inventory VALUES('en-47a','en','nonfoil',2);
             DELETE FROM inventory_dates;
             DELETE FROM inventory_revisions;
             PRAGMA user_version=5;",
        )?;
        tx.commit()?;
        let foil = Entry {
            finish: "foil".into(),
            ..lantern()
        };
        let catalog = fixture::catalog();
        old.cache_full_set(catalog.clone())?;
        old.apply_album_batch_to(
            &catalog,
            batch(vec![foil.clone()]),
            Some(DeckTarget::Name("Travel")),
        )?;
        let copies = old.copies()?;
        let dates = old.latest_finish_additions()?;
        let activity = old.inventory_activity(10)?;
        drop(old);

        let store = Store::open_existing(&path, true)?;
        let source = store.sync_source()?;
        assert_eq!(store.copies()?, copies);
        assert_eq!(store.latest_finish_additions()?, dates);
        assert_eq!(
            store.deck_named("Travel")?.entries,
            std::slice::from_ref(&foil)
        );
        let migrated = store.inventory_activity(10)?;
        assert_eq!(migrated.len(), activity.len());
        assert_eq!(migrated[0].id, activity[0].id);
        assert_eq!(migrated[0].copies, activity[0].copies);
        let original = revision(&store, &lantern())?;
        let linked = revision(&store, &foil)?;
        assert_ne!(original, linked);
        drop(store);

        let mut reopened = Store::open(&path)?;
        assert_eq!(reopened.sync_source()?, source);
        assert_eq!(revision(&reopened, &lantern())?, original);
        assert_eq!(revision(&reopened, &foil)?, linked);
        assert!(reopened.undo_latest_addition(activity[0].id)?);
        assert_eq!(revision(&reopened, &lantern())?, original);
        assert_eq!(reopened.sync_revision(&key(&foil))?, None);
        Ok(())
    }

    #[test]
    fn undo_and_recreation_never_reuse_an_old_sync_version() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let mut store = Store::open(&temp.path().join("collection.sqlite3"))?;
        let copy = lantern();
        let catalog = fixture::catalog();
        store.cache_full_set(catalog.clone())?;
        store.apply(&catalog, &batch(vec![copy.clone()]))?;
        let first = revision(&store, &copy)?;
        let original_batch = store.inventory_activity(1)?[0].id;
        store.adjust_quantity(&copy, true)?;
        let increased = revision(&store, &copy)?;
        assert_ne!(increased, first);
        let latest = store.inventory_activity(1)?[0].id;
        assert!(store.undo_latest_addition(latest)?);
        let undone = revision(&store, &copy)?;
        assert_ne!(undone, first);
        assert_ne!(undone, increased);
        assert!(store.can_undo_addition(original_batch)?);
        store.adjust_quantity(&copy, false)?;
        assert_eq!(store.sync_revision(&key(&copy))?, None);
        store.apply(&catalog, &batch(vec![copy.clone()]))?;
        let recreated = revision(&store, &copy)?;
        assert_ne!(recreated, first);
        assert_ne!(recreated, undone);
        assert_eq!(store.copies()?, [copy]);
        Ok(())
    }

    #[test]
    fn deck_edits_only_change_the_linked_position() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let mut store = Store::open(&temp.path().join("collection.sqlite3"))?;
        let copy = lantern();
        let other = Entry {
            language: "custom".into(),
            ..lantern()
        };
        let catalog = fixture::catalog();
        store.cache_full_set(catalog.clone())?;
        store.apply(&catalog, &batch(vec![copy.clone(), other.clone()]))?;
        let original = revision(&store, &copy)?;
        let unrelated = revision(&store, &other)?;
        let deck = store.create_deck("Travel")?;
        let attach = DeckEdit::Attach {
            positions: vec![DeckPosition::from(&copy)],
        };
        store.edit_deck(deck.id, &attach)?;
        let linked = revision(&store, &copy)?;
        assert_ne!(linked, original);
        store.edit_deck(deck.id, &attach)?;
        assert_eq!(revision(&store, &copy)?, linked);
        store.edit_deck(
            deck.id,
            &DeckEdit::Detach {
                positions: vec![DeckPosition::from(&copy)],
            },
        )?;
        let detached = revision(&store, &copy)?;
        assert_ne!(detached, linked);
        assert_ne!(detached, original);
        store.edit_deck(deck.id, &attach)?;
        let relinked = revision(&store, &copy)?;
        store.edit_deck(deck.id, &DeckEdit::Delete)?;
        assert_ne!(revision(&store, &copy)?, relinked);
        assert_eq!(revision(&store, &other)?, unrelated);
        Ok(())
    }

    #[test]
    fn moving_the_last_copy_invalidates_a_queued_removal() -> Result<()> {
        let mut store = Store::open(std::path::Path::new(":memory:"))?;
        let catalog = fixture::catalog();
        store.cache_full_set(catalog.clone())?;
        let copy = lantern();
        store.apply(&catalog, &batch(vec![copy.clone()]))?;
        let initial = revision(&store, &copy)?;
        let set_location = |store: &mut Store, location| {
            store.set_storage_location("demo", &copy.printing_id, "en", "nonfoil", location)
        };
        set_location(&mut store, Some("Box A"))?;
        let queued_removal = revision(&store, &copy)?;
        assert_ne!(queued_removal, initial);
        set_location(&mut store, Some(" Box A "))?;
        assert_eq!(revision(&store, &copy)?, queued_removal);
        set_location(&mut store, Some("Binder B"))?;
        let moved = revision(&store, &copy)?;
        assert_ne!(moved, queued_removal);
        set_location(&mut store, None)?;
        let cleared = revision(&store, &copy)?;
        assert_ne!(cleared, moved);
        assert_ne!(cleared, initial);
        set_location(&mut store, None)?;
        assert_eq!(revision(&store, &copy)?, cleared);
        assert_eq!(store.copies()?, [copy]);
        Ok(())
    }

    #[test]
    fn organize_invalidates_all_keys_sharing_a_location_only_on_commit() -> Result<()> {
        let mut store = Store::open(std::path::Path::new(":memory:"))?
            .with_addition_source(AdditionSource::Mcp);
        let catalog = fixture::catalog();
        store.cache_full_set(catalog.clone())?;
        let copy = lantern();
        let shared = Entry {
            printing_id: "de-47a".into(),
            ..lantern()
        };
        let other = Entry {
            finish: "foil".into(),
            ..lantern()
        };
        store.apply(
            &catalog,
            &batch(vec![copy.clone(), shared.clone(), other.clone()]),
        )?;
        let observed = || {
            vec![(
                OrganizeCard::Numbered(catalog.printings[0].clone(), copy.clone()),
                OrganizeMode::Reconcile,
            )]
        };
        let before = revision(&store, &copy)?;
        let also_before = revision(&store, &shared)?;
        let unaffected = revision(&store, &other)?;
        store.organize(observed(), "Box", None)?;
        assert_eq!(revision(&store, &copy)?, before);
        let receipt = Some((Uuid::new_v4(), [1; 32]));
        store.organize(observed(), "Box", receipt)?;
        let moved = revision(&store, &copy)?;
        assert_ne!(moved, before);
        assert_ne!(revision(&store, &shared)?, also_before);
        assert_eq!(revision(&store, &other)?, unaffected);
        store.organize(observed(), "Box", receipt)?;
        assert_eq!(revision(&store, &copy)?, moved);
        Ok(())
    }

    #[test]
    fn adding_another_printing_only_invalidates_the_original_if_it_moves() -> Result<()> {
        let mut store = Store::open(std::path::Path::new(":memory:"))?;
        let catalog = fixture::catalog();
        store.cache_full_set(catalog.clone())?;
        let original = Entry {
            printing_id: "de-47a".into(),
            ..lantern()
        };
        store.apply(&catalog, &batch(vec![original.clone()]))?;
        let before = revision(&store, &original)?;
        let card = crate::sources::CardMatch {
            set_name: catalog.name.clone(),
            printing: catalog.printings[0].clone(),
        };
        store.add_printing_at(&card, Uuid::new_v4(), lantern(), None, None, "Box")?;
        let in_box = revision(&store, &original)?;
        assert_ne!(in_box, before);
        let rows = [ManualCard {
            name: card.printing.name.clone(),
            set: Some(catalog.code),
            collector_number: Some("047a".into()),
            language: "en".into(),
            quantity: 1,
            ..ManualCard::default()
        }];
        store.add_manual_cards_at(Uuid::new_v4(), &rows, None, "Box")?;
        assert_eq!(revision(&store, &original)?, in_box);
        store.add_manual_cards_at(Uuid::new_v4(), &rows, None, "Binder")?;
        assert_ne!(revision(&store, &original)?, in_box);
        assert!(store.copies()?.contains(&original));
        Ok(())
    }

    #[test]
    fn external_writers_advance_only_committed_changes() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("collection.sqlite3");
        let mut desktop = Store::open(&path)?;
        let mut catalog = fixture::catalog();
        let printing_id = Uuid::new_v4().to_string();
        catalog.printings[0].id = printing_id.clone();
        let copy = Entry {
            printing_id,
            ..lantern()
        };
        let other = Entry {
            finish: "foil".into(),
            ..copy.clone()
        };
        desktop.cache_full_set(catalog.clone())?;
        desktop.apply(&catalog, &batch(vec![copy.clone(), other.clone()]))?;
        let unchanged = revision(&desktop, &other)?;
        let initial = revision(&desktop, &copy)?;
        let mut phone = Store::open(&path)?.with_addition_source(AdditionSource::Android);
        let scan = batch(vec![copy.clone()]);
        phone.apply(&catalog, &scan)?;
        let scanned = revision(&desktop, &copy)?;
        assert_ne!(scanned, initial);
        assert_eq!(phone.apply(&catalog, &scan)?, Receipt::Duplicate);
        assert_eq!(revision(&desktop, &copy)?, scanned);

        let mut agent =
            Store::open_existing(&path, true)?.with_addition_source(AdditionSource::Mcp);
        agent.apply_album_batch_to(&catalog, batch(vec![copy.clone()]), None)?;
        let agent_version = revision(&desktop, &copy)?;
        assert_ne!(agent_version, scanned);

        let data = format!(
            "name,language,finish,quantity,set,collector_number,scryfall_id\nPaper Lantern,en,nonfoil,1,demo,47a,{}\n",
            copy.printing_id
        );
        let csv = CollectionCsv::parse(data.as_bytes())?;
        desktop.import_collection_csv(Uuid::new_v4(), &csv)?;
        let imported = revision(&desktop, &copy)?;
        assert_ne!(imported, agent_version);
        let invalid = Entry {
            printing_id: "missing".into(),
            ..lantern()
        };
        assert!(
            phone
                .apply(&catalog, &batch(vec![copy.clone(), invalid]))
                .is_err()
        );
        assert_eq!(revision(&desktop, &copy)?, imported);
        assert_eq!(revision(&desktop, &other)?, unchanged);
        Ok(())
    }

    #[test]
    fn restore_keeps_local_identity_and_rotates_generation_only_on_commit() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("target.sqlite3");
        let original = temp.path().join("original.sqlite3");
        let archive = temp.path().join("archive.sleeveleaf-backup");
        let catalog = fixture::catalog();
        let copy = lantern();
        let mut from = Store::open(&original)?;
        from.cache_full_set(catalog.clone())?;
        from.apply(&catalog, &batch(vec![copy.clone()]))?;
        backup::export_file(&original, &archive)?;
        let reviewed = backup::ReviewedBackup::from_file(&archive)?;
        let mut target = Store::open(&path)?;
        target.cache_full_set(catalog.clone())?;
        target.apply(&catalog, &batch(vec![copy.clone()]))?;
        let before = target.sync_source()?;
        let initial = revision(&target, &copy)?;
        assert_ne!(from.sync_source()?.collection_id, before.collection_id);
        target.0.execute_batch(
            "CREATE TRIGGER fail_restore BEFORE INSERT ON addition_batches
             BEGIN SELECT RAISE(ABORT, 'test write failure'); END;",
        )?;
        assert!(reviewed.restore(&path).is_err());
        assert_eq!(target.sync_source()?, before);
        assert_eq!(revision(&target, &copy)?, initial);
        target.0.execute_batch("DROP TRIGGER fail_restore;")?;
        reviewed.restore(&path)?;
        let restored = target.sync_source()?;
        assert_eq!(restored.collection_id, before.collection_id);
        assert_ne!(restored.generation, before.generation);
        assert_ne!(revision(&target, &copy)?, initial);
        assert_ne!(revision(&target, &copy)?, revision(&from, &copy)?);
        reviewed.restore(&path)?;
        let reopened = Store::open_existing(&path, false)?;
        assert_eq!(reopened.sync_source()?.collection_id, before.collection_id);
        assert_ne!(reopened.sync_source()?.generation, restored.generation);
        Ok(())
    }
}
