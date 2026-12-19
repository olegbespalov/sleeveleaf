use crate::{catalog::Catalog, decks};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

const VERSION: u32 = 6;

pub(super) fn initialize(connection: &mut Connection) -> Result<()> {
    if is_current(connection)? {
        return Ok(());
    }

    let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    // Another desktop or MCP writer may have upgraded while we waited.
    let version = version(&tx)?;
    if version != VERSION {
        create_collection_tables(&tx)?;
        if version < 2 {
            migrate_single_set(&tx)?;
        }
        super::sync::initialize(&tx)?;
        tx.pragma_update(None, "user_version", VERSION)?;
    }
    tx.commit()?;
    Ok(())
}

// Backup files share the collection schema but have no local sync identity or revisions.
pub(super) fn create_collection_tables(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch(&format!(
        r#"
CREATE TABLE IF NOT EXISTS settings(key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS set_catalogs(
    code TEXT PRIMARY KEY, body TEXT NOT NULL, complete INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS gallery_cache(
    code TEXT PRIMARY KEY REFERENCES set_catalogs(code) ON DELETE CASCADE,
    body TEXT NOT NULL, numbers TEXT NOT NULL, omitted TEXT NOT NULL);
CREATE TRIGGER IF NOT EXISTS invalidate_gallery AFTER UPDATE ON set_catalogs
BEGIN
    DELETE FROM gallery_cache WHERE code=OLD.code;
END;
CREATE TABLE IF NOT EXISTS set_numbers(code TEXT PRIMARY KEY, body TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS inventory(
    printing_id TEXT NOT NULL, language TEXT NOT NULL, finish TEXT NOT NULL,
    quantity INTEGER NOT NULL CHECK(quantity BETWEEN 1 AND 1000000),
    PRIMARY KEY(printing_id,language,finish));
CREATE TABLE IF NOT EXISTS receipts(id TEXT PRIMARY KEY, hash BLOB NOT NULL);
CREATE TABLE IF NOT EXISTS faction_labels(
    set_code TEXT NOT NULL, collector_number TEXT NOT NULL, label TEXT NOT NULL,
    PRIMARY KEY(set_code,collector_number));
CREATE TABLE IF NOT EXISTS card_notes(
    set_code TEXT NOT NULL, collector_number TEXT NOT NULL, finish TEXT NOT NULL,
    body TEXT NOT NULL, PRIMARY KEY(set_code,collector_number,finish));
CREATE TABLE IF NOT EXISTS quotes(
    product_id INTEGER NOT NULL, finish TEXT NOT NULL, recorded_at TEXT NOT NULL,
    cents INTEGER NOT NULL CHECK(cents > 0),
    PRIMARY KEY(product_id,finish,recorded_at));
CREATE TABLE IF NOT EXISTS scryfall_quotes(
    printing_id BLOB NOT NULL, finish TEXT NOT NULL,
    cents INTEGER NOT NULL CHECK(cents > 0),
    PRIMARY KEY(printing_id,finish)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS inventory_dates(
    printing_id TEXT NOT NULL, language TEXT NOT NULL, finish TEXT NOT NULL,
    last_added_at INTEGER NOT NULL,
    PRIMARY KEY(printing_id,language,finish),
    FOREIGN KEY(printing_id,language,finish)
        REFERENCES inventory(printing_id,language,finish) ON DELETE CASCADE);
CREATE TRIGGER IF NOT EXISTS inventory_dates_insert AFTER INSERT ON inventory
BEGIN
    INSERT INTO inventory_dates VALUES(
        NEW.printing_id, NEW.language, NEW.finish,
        CAST(round(unixepoch('subsec') * 1000) AS INTEGER));
END;
CREATE TRIGGER IF NOT EXISTS inventory_dates_increase
AFTER UPDATE OF quantity ON inventory WHEN NEW.quantity > OLD.quantity
BEGIN
    INSERT INTO inventory_dates VALUES(
        NEW.printing_id, NEW.language, NEW.finish,
        CAST(round(unixepoch('subsec') * 1000) AS INTEGER))
    ON CONFLICT(printing_id,language,finish)
    DO UPDATE SET last_added_at=excluded.last_added_at;
END;
{decks}
"#,
        decks = decks::SCHEMA
    ))?;
    tx.execute_batch(super::activity::SCHEMA)?;
    tx.execute_batch(super::storage::SCHEMA)?;
    Ok(())
}

fn is_current(connection: &Connection) -> Result<bool> {
    Ok(version(connection)? == VERSION)
}

fn version(connection: &Connection) -> Result<u32> {
    let version: u32 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
    ensure!(
        version <= VERSION,
        "collection was created by a newer version"
    );
    Ok(version)
}

fn migrate_single_set(tx: &Transaction<'_>) -> Result<()> {
    let has_single_set_table: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='catalog')",
        [],
        |row| row.get(0),
    )?;
    if !has_single_set_table {
        return Ok(());
    }
    let raw: Option<String> = tx
        .query_row("SELECT body FROM catalog WHERE slot=1", [], |row| {
            row.get(0)
        })
        .optional()?;
    if let Some(raw) = raw {
        let catalog: Catalog = serde_json::from_str(&raw).context("invalid stored catalog")?;
        // A later catalog wins when both versions exist. Keep the old row
        // untouched so an earlier development build can still be reopened.
        tx.execute(
            "INSERT INTO set_catalogs(code, body, complete) VALUES(?, ?, 1)
             ON CONFLICT(code) DO NOTHING",
            params![catalog.code, raw],
        )?;
        tx.execute(
            "INSERT INTO settings(key, value) VALUES('default-catalog', ?)
             ON CONFLICT(key) DO NOTHING",
            [&catalog.code],
        )?;
    }
    Ok(())
}
