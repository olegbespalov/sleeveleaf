use super::Store;
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OpenFlags, Transaction, TransactionBehavior};
use std::{collections::HashSet, fmt, path::Path};
use tempfile::{NamedTempFile, TempPath};

const APPLICATION_ID: u32 = u32::from_be_bytes(*b"SLBK");
const FORMAT_VERSION: u32 = 2;
const STORAGE_TABLE: &str = "storage_locations";

// Keep the backup format independent of database migrations and copy only
// collection data. Parents precede children; trigger-owned rows come last.
const TABLES: &[(&str, &str)] = &[
    ("set_catalogs", "code,body,complete"),
    ("set_numbers", "code,body"),
    ("inventory", "printing_id,language,finish,quantity"),
    (
        STORAGE_TABLE,
        "set_code,collector_key,language,finish,location",
    ),
    ("decks", "id,name,name_key"),
    ("deck_members", "deck_id,printing_id,language,finish"),
    ("card_notes", "set_code,collector_number,finish,body"),
    ("faction_labels", "set_code,collector_number,label"),
    ("receipts", "id,hash"),
    ("addition_batches", "id,added_at,source,undone"),
    (
        "addition_positions",
        "batch_id,printing_id,language,finish,added,before_quantity,before_date,\
         before_revision,after_revision,attached_deck",
    ),
    (
        "inventory_dates",
        "printing_id,language,finish,last_added_at",
    ),
    (
        "inventory_revisions",
        "printing_id,language,finish,revision",
    ),
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BackupSummary {
    pub copies: u64,
    pub positions: usize,
    pub decks: usize,
    pub notes: u64,
    pub faction_overrides: u64,
    pub dated_positions: u64,
    pub addition_batches: u64,
}

#[derive(Debug)]
pub struct ReviewedBackup {
    snapshot: TempPath,
    summary: BackupSummary,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackupError {
    Invalid,
    UnsupportedVersion,
}

impl fmt::Display for BackupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Invalid => "invalid Sleeveleaf backup",
            Self::UnsupportedVersion => "unsupported Sleeveleaf backup version",
        })
    }
}

impl std::error::Error for BackupError {}

/// Publish a consistent standalone snapshot after all its writes succeed.
pub fn export_file(collection: &Path, destination: &Path) -> Result<()> {
    let collection = collection.canonicalize()?;
    let parent = destination
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .canonicalize()?;
    let name = destination
        .file_name()
        .context("missing backup file name")?;
    let destination = parent.join(name);
    let existing_destination = destination.canonicalize().ok();
    for suffix in ["", "-journal", "-wal", "-shm"] {
        let mut protected = collection.as_os_str().to_owned();
        protected.push(suffix);
        let protected = Path::new(&protected);
        ensure!(
            destination != protected && existing_destination.as_deref() != Some(protected),
            "destination is part of the active collection"
        );
    }
    let file = NamedTempFile::new_in(&parent)?;
    let mut backup = Store::connect(file.path(), OpenFlags::default())?;
    copy_collection(&mut backup, &collection, CopyPurpose::Export)?;
    backup.pragma_update(None, "application_id", APPLICATION_ID)?;
    backup.pragma_update(None, "user_version", FORMAT_VERSION)?;
    drop(backup);
    file.as_file().sync_all()?;
    file.persist(destination)?;
    Ok(())
}

impl ReviewedBackup {
    /// Materialize a validated copy using Sleeveleaf's schema. Confirmation
    /// restores this exact snapshot even if the selected file later changes.
    pub fn from_file(path: &Path) -> Result<Self> {
        ensure!(path.metadata()?.is_file(), BackupError::Invalid);
        let snapshot = NamedTempFile::new()?.into_temp_path();
        let mut db = Store(
            Store::connect(&snapshot, OpenFlags::default())?,
            super::AdditionSource::Desktop,
        );
        copy_collection(&mut db.0, path, CopyPurpose::Review)?;
        let summary = summarize(&db)?;
        Ok(Self { snapshot, summary })
    }

    pub fn summary(&self) -> BackupSummary {
        self.summary
    }

    pub fn restore(&self, collection: &Path) -> Result<()> {
        // Keep the database and its open connections in place. Readers see
        // either the old or the restored collection, and writers serialize.
        let mut db = Store::open_existing(collection, true)?;
        copy_collection(&mut db.0, &self.snapshot, CopyPurpose::Restore)
    }
}

enum CopyPurpose {
    Export,
    Review,
    Restore,
}

fn copy_collection(db: &mut Connection, source: &Path, purpose: CopyPurpose) -> Result<()> {
    let absolute = std::path::absolute(source)?;
    let mut uri = reqwest::Url::from_file_path(absolute)
        .map_err(|()| anyhow::anyhow!("invalid collection file path"))?;
    uri.set_query(Some("mode=ro"));
    db.pragma_update(None, "trusted_schema", false)?;
    db.execute("ATTACH DATABASE ? AS incoming", [uri.as_str()])?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if matches!(purpose, CopyPurpose::Restore) {
        super::sync::rotate_generation(&tx)?;
    } else {
        super::schema::create_collection_tables(&tx)?;
    }
    let incoming_has_storage = if matches!(purpose, CopyPurpose::Review) {
        check_backup_format(&tx)? >= 2
    } else {
        has_table(&tx, STORAGE_TABLE)?
    };
    for (table, _) in TABLES.iter().rev() {
        tx.execute(&format!("DELETE FROM main.{table}"), [])?;
    }
    for &(table, columns) in TABLES {
        if table == STORAGE_TABLE && !incoming_has_storage {
            continue;
        }
        // The inventory and membership triggers create fresh dates/revisions.
        // Replace those rows as a whole, including historically absent rows.
        if matches!(table, "inventory_dates" | "inventory_revisions") {
            tx.execute(&format!("DELETE FROM main.{table}"), [])?;
        }
        tx.execute(
            &format!("INSERT INTO main.{table}({columns}) SELECT {columns} FROM incoming.{table}"),
            [],
        )?;
    }
    tx.commit()?;
    Ok(())
}

fn check_backup_format(tx: &Transaction<'_>) -> Result<u32> {
    let id: u32 = tx.query_row("PRAGMA incoming.application_id", [], |row| row.get(0))?;
    ensure!(id == APPLICATION_ID, BackupError::Invalid);
    let version: u32 = tx.query_row("PRAGMA incoming.user_version", [], |row| row.get(0))?;
    ensure!(
        (1..=FORMAT_VERSION).contains(&version),
        BackupError::UnsupportedVersion
    );
    for &(name, _) in TABLES {
        if name != STORAGE_TABLE || version >= 2 {
            ensure!(has_table(tx, name)?, BackupError::Invalid);
        }
    }
    Ok(version)
}

fn has_table(tx: &Transaction<'_>, name: &str) -> Result<bool> {
    Ok(tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_list WHERE schema='incoming'
         AND name=? AND type='table')",
        [name],
        |row| row.get(0),
    )?)
}

fn summarize(db: &Store) -> Result<BackupSummary> {
    let snapshot = db.desktop_snapshot()?;
    let printing_ids: HashSet<_> = snapshot
        .sets
        .iter()
        .flat_map(|set| {
            set.catalog
                .printings
                .iter()
                .map(|printing| printing.id.as_str())
        })
        .collect();
    let copies = &snapshot.inventory.copies;
    ensure!(
        copies
            .iter()
            .all(|copy| printing_ids.contains(copy.printing_id.as_str())
                && matches!(copy.finish.as_str(), "nonfoil" | "foil" | "etched")),
        BackupError::Invalid
    );
    let count = |table| {
        db.0.query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
            row.get(0)
        })
    };
    Ok(BackupSummary {
        copies: copies.iter().map(|copy| u64::from(copy.quantity)).sum(),
        positions: copies.len(),
        decks: snapshot.inventory.decks.len(),
        notes: count("card_notes")?,
        faction_overrides: count("faction_labels")?,
        dated_positions: count("inventory_dates")?,
        addition_batches: count("addition_batches")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        catalog::{ManualCard, ManualFinish},
        decks::DeckTarget,
        store::Receipt,
    };
    use uuid::Uuid;

    fn card(name: &str) -> ManualCard {
        ManualCard {
            name: name.into(),
            language: "en".into(),
            quantity: 1,
            ..ManualCard::default()
        }
    }

    #[test]
    fn restores_reviewed_collection_with_its_offline_details_and_history() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let source = tmp.path().join("source #1.sqlite3");
        let destination = tmp.path().join("target.sqlite3");
        let archive = tmp.path().join("my backup.sleeveleaf-backup");
        let mut original = Store::open(&source)?;
        original.0.pragma_update(None, "journal_mode", "WAL")?;
        original.set_setting("test-local-preference", "source only")?;
        original.create_deck("Empty deck")?;
        original.add_manual_cards(Uuid::new_v4(), &[card("Unknown set")])?;
        original.0.execute("DELETE FROM inventory_dates", [])?;
        let saved_card = ManualCard {
            set: Some("example".into()),
            collector_number: Some("16a".into()),
            language: "Custom language".into(),
            finish: ManualFinish::Etched,
            quantity: 3,
            ..card("Paper lantern")
        };
        let batch = Uuid::new_v4();
        let deck = Some(DeckTarget::Name("Travel deck"));
        let cards = [saved_card];
        original.add_manual_cards_to(batch, &cards, deck)?;
        original.set_card_note("example", "16a", "etched", "Bought while traveling")?;
        original.set_faction_label("example", "16a", "Lantern Guild")?;
        let expected = original.desktop_snapshot()?;

        export_file(&source, &archive)?;
        assert_eq!(
            Store::open_existing(&archive, false)?.setting("test-local-preference")?,
            None
        );
        let reviewed = ReviewedBackup::from_file(&archive)?;
        assert_eq!(
            reviewed.summary(),
            BackupSummary {
                copies: 4,
                positions: 2,
                decks: 2,
                notes: 1,
                faction_overrides: 1,
                dated_positions: 1,
                addition_batches: 2,
            }
        );
        std::fs::write(&archive, b"changed after review")?;
        let mut target = Store::open(&destination)?;
        target.add_manual_cards(Uuid::new_v4(), &[card("Replaced card")])?;
        target.create_deck("Replaced deck")?;
        target.set_setting("test-local-preference", "destination only")?;
        let version = target.data_version()?;

        reviewed.restore(&destination)?;
        assert_ne!(target.data_version()?, version);
        assert_eq!(target.copies()?, expected.inventory.copies);
        assert_eq!(target.latest_finish_additions()?, expected.inventory.dates);
        assert_eq!(target.all_faction_labels()?, expected.inventory.factions);
        assert_eq!(
            target.card_note("example", "16a", "etched")?.as_deref(),
            Some("Bought while traveling")
        );
        assert_eq!(
            target.setting("test-local-preference")?.as_deref(),
            Some("destination only")
        );
        assert!(target.deck_named("Replaced deck").is_err());
        assert!(target.deck_named("Empty deck")?.entries.is_empty());
        let deck_entries = target.deck_named("Travel deck")?.entries;
        assert_eq!(deck_entries, original.deck_named("Travel deck")?.entries);
        assert_eq!(
            target.set_catalog("example")?.map(|saved| saved.catalog),
            original.set_catalog("example")?.map(|saved| saved.catalog)
        );
        assert_eq!(
            target.add_manual_cards_to(batch, &cards, deck)?,
            Receipt::Duplicate
        );
        let history = target.inventory_activity(10)?;
        assert_eq!(history.len(), 2);
        let latest = history.first().context("missing latest backup activity")?;
        assert!(target.undo_latest_addition(latest.id)?);
        assert!(target.deck_named("Travel deck")?.entries.is_empty());
        assert!(target.latest_finish_additions()?.is_empty());
        Ok(())
    }

    #[test]
    fn a_failed_restore_rolls_back_after_replacing_rows() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let source = tmp.path().join("source.sqlite3");
        let archive = tmp.path().join("backup.sleeveleaf-backup");
        let destination = tmp.path().join("target.sqlite3");
        let mut original = Store::open(&source)?;
        original.add_manual_cards(Uuid::new_v4(), &[card("Incoming card")])?;
        original.set_card_note("demo", "1", "nonfoil", "Incoming note")?;
        export_file(&source, &archive)?;
        let reviewed = ReviewedBackup::from_file(&archive)?;
        let mut target = Store::open(&destination)?;
        target.add_manual_cards(Uuid::new_v4(), &[card("Existing card")])?;
        target.create_deck("Existing deck")?;
        target.set_card_note("demo", "1", "nonfoil", "Existing note")?;
        target.0.execute_batch(
            "CREATE TRIGGER fail_restore BEFORE INSERT ON card_notes
             BEGIN SELECT RAISE(ABORT, 'test write failure'); END;",
        )?;
        let copies = target.copies()?;

        assert!(reviewed.restore(&destination).is_err());
        assert_eq!(target.copies()?, copies);
        assert!(target.deck_named("Existing deck").is_ok());
        assert_eq!(
            target.card_note("demo", "1", "nonfoil")?.as_deref(),
            Some("Existing note")
        );
        Ok(())
    }

    #[test]
    fn rejects_invalid_backups_and_protects_the_live_database_from_export() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let source = tmp.path().join("source.sqlite3");
        let archive = tmp.path().join("backup.sleeveleaf-backup");
        let mut original = Store::open(&source)?;
        original.add_manual_cards(Uuid::new_v4(), &[card("Paper fox")])?;
        assert!(export_file(&source, &source).is_err());
        assert!(ReviewedBackup::from_file(&source).is_err());
        std::fs::write(&archive, b"not a database")?;
        assert!(ReviewedBackup::from_file(&archive).is_err());
        export_file(&source, &archive)?;
        let db = Connection::open(&archive)?;
        db.pragma_update(None, "user_version", FORMAT_VERSION + 1)?;
        let result = ReviewedBackup::from_file(&archive);
        assert!(
            matches!(result, Err(error) if error.downcast_ref() == Some(&BackupError::UnsupportedVersion))
        );
        db.pragma_update(None, "user_version", FORMAT_VERSION)?;
        db.execute("DELETE FROM set_catalogs", [])?;
        assert!(ReviewedBackup::from_file(&archive).is_err());
        assert_eq!(original.copies()?.len(), 1);
        Ok(())
    }

    #[test]
    fn an_empty_backup_can_replace_a_collection() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let source = tmp.path().join("empty.sqlite3");
        let archive = tmp.path().join("empty.sleeveleaf-backup");
        let target_path = tmp.path().join("target.sqlite3");
        let _empty = Store::open(&source)?;
        let mut target = Store::open(&target_path)?;
        target.add_manual_cards(Uuid::new_v4(), &[card("Existing card")])?;
        export_file(&source, &archive)?;
        let backup = ReviewedBackup::from_file(&archive)?;
        assert_eq!(backup.summary(), BackupSummary::default());
        backup.restore(&target_path)?;
        assert!(target.copies()?.is_empty());
        assert!(target.inventory_activity(10)?.is_empty());
        Ok(())
    }
}
