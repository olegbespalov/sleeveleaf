use super::{PriceTotals, SavedPrices, Store};
use crate::catalog::{CollectionSummary, Entry, Printing};
use anyhow::Result;
use rusqlite::{Connection, TransactionBehavior, params};
use std::collections::HashMap;
use uuid::Uuid;

pub(super) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS addition_batches(
    id INTEGER PRIMARY KEY,
    added_at INTEGER NOT NULL,
    source TEXT NOT NULL,
    undone INTEGER NOT NULL DEFAULT 0);
CREATE INDEX IF NOT EXISTS addition_batches_active ON addition_batches(id) WHERE undone=0;
CREATE TABLE IF NOT EXISTS addition_positions(
    batch_id INTEGER NOT NULL REFERENCES addition_batches(id),
    printing_id TEXT NOT NULL, language TEXT NOT NULL, finish TEXT NOT NULL,
    added INTEGER NOT NULL, before_quantity INTEGER NOT NULL,
    before_date INTEGER, before_revision BLOB, after_revision BLOB, attached_deck TEXT,
    PRIMARY KEY(batch_id,printing_id,language,finish)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS inventory_revisions(
    printing_id TEXT NOT NULL, language TEXT NOT NULL, finish TEXT NOT NULL,
    revision BLOB NOT NULL,
    PRIMARY KEY(printing_id,language,finish),
    FOREIGN KEY(printing_id,language,finish)
        REFERENCES inventory(printing_id,language,finish) ON DELETE CASCADE
) WITHOUT ROWID;
CREATE TRIGGER IF NOT EXISTS inventory_revision_insert AFTER INSERT ON inventory
BEGIN
    INSERT INTO inventory_revisions VALUES(NEW.printing_id,NEW.language,NEW.finish,randomblob(16))
    ON CONFLICT(printing_id,language,finish) DO UPDATE SET revision=excluded.revision;
END;
CREATE TRIGGER IF NOT EXISTS inventory_revision_quantity
AFTER UPDATE OF quantity ON inventory WHEN NEW.quantity<>OLD.quantity
BEGIN
    INSERT INTO inventory_revisions VALUES(NEW.printing_id,NEW.language,NEW.finish,randomblob(16))
    ON CONFLICT(printing_id,language,finish) DO UPDATE SET revision=excluded.revision;
END;
CREATE TRIGGER IF NOT EXISTS inventory_revision_attach AFTER INSERT ON deck_members
BEGIN
    UPDATE inventory_revisions SET revision=randomblob(16)
    WHERE printing_id=NEW.printing_id AND language=NEW.language AND finish=NEW.finish;
END;
CREATE TRIGGER IF NOT EXISTS inventory_revision_detach AFTER DELETE ON deck_members
BEGIN
    UPDATE inventory_revisions SET revision=randomblob(16)
    WHERE printing_id=OLD.printing_id AND language=OLD.language AND finish=OLD.finish;
END;";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdditionSource {
    Desktop,
    Csv,
    Android,
    Mcp,
    McpCsv,
}

impl AdditionSource {
    const fn key(self) -> &'static str {
        match self {
            Self::Desktop => "desktop",
            Self::Csv => "csv",
            Self::Android => "android",
            Self::Mcp => "mcp",
            Self::McpCsv => "mcp-csv",
        }
    }

    fn from_key(key: &str) -> rusqlite::Result<Self> {
        match key {
            "desktop" => Ok(Self::Desktop),
            "csv" => Ok(Self::Csv),
            "android" => Ok(Self::Android),
            "mcp" => Ok(Self::Mcp),
            "mcp-csv" => Ok(Self::McpCsv),
            _ => Err(rusqlite::Error::InvalidQuery),
        }
    }
}

#[derive(Clone, Debug)]
pub struct AdditionBatch {
    pub id: i64,
    pub local_time: String,
    pub source: AdditionSource,
    pub undone: bool,
    pub latest: bool,
    pub positions: usize,
    pub copies: u64,
}

#[derive(Debug)]
pub struct AdditionPosition {
    pub entry: Entry,
    pub before_quantity: u32,
}

pub(super) struct Recorder<'a> {
    tx: &'a rusqlite::Transaction<'a>,
    id: i64,
}

impl<'a> Recorder<'a> {
    pub(super) fn start(tx: &'a rusqlite::Transaction<'_>, source: AdditionSource) -> Result<Self> {
        let id = tx.query_row(
            "INSERT INTO addition_batches(added_at,source)
             VALUES(CAST(round(unixepoch('subsec') * 1000) AS INTEGER),?) RETURNING id",
            [source.key()],
            |row| row.get(0),
        )?;
        Ok(Self { tx, id })
    }

    pub(super) fn connection(&self) -> &Connection {
        self.tx
    }

    pub(super) fn record_before(&self, item: &Entry, language: &str) -> Result<()> {
        // Several submitted rows can resolve to the same owned position.
        // Keep the first state and sum their additions for the review.
        self.tx.prepare_cached(
            "INSERT INTO addition_positions(
                batch_id,printing_id,language,finish,added,before_quantity,before_date,before_revision)
             SELECT ?1,?2,?3,?4,?5,coalesce(i.quantity,0),d.last_added_at,r.revision
             FROM (SELECT ?2 AS printing_id,?3 AS language,?4 AS finish)
             LEFT JOIN inventory i USING(printing_id,language,finish)
             LEFT JOIN inventory_dates d USING(printing_id,language,finish)
             LEFT JOIN inventory_revisions r USING(printing_id,language,finish)
             WHERE true
             ON CONFLICT(batch_id,printing_id,language,finish)
             DO UPDATE SET added=added+excluded.added",
        )?.execute(params![self.id, item.printing_id, language, item.finish, item.quantity])?;
        Ok(())
    }

    pub(super) fn record_deck(&self, item: &Entry, language: &str, deck: Uuid) -> Result<()> {
        self.tx
            .prepare_cached(
                "UPDATE addition_positions SET attached_deck=?5
             WHERE batch_id=?1 AND printing_id=?2 AND language=?3 AND finish=?4",
            )?
            .execute(params![
                self.id,
                item.printing_id,
                language,
                item.finish,
                deck.to_string()
            ])?;
        Ok(())
    }

    pub(super) fn finish(self) -> Result<()> {
        self.tx.execute(
            "UPDATE addition_positions AS p SET after_revision=r.revision
             FROM inventory_revisions r WHERE p.batch_id=? AND
             (p.printing_id,p.language,p.finish)=(r.printing_id,r.language,r.finish)",
            [self.id],
        )?;
        Ok(())
    }
}

pub struct AdditionSummary {
    pub cards: CollectionSummary,
    pub value: PriceTotals,
}

impl Store {
    pub fn inventory_activity(&self, limit: usize) -> Result<Vec<AdditionBatch>> {
        let mut query = self.0.prepare(
            "SELECT b.id,strftime('%Y-%m-%d %H:%M:%S',b.added_at/1000.0,'unixepoch','localtime'),
                    b.source,b.undone,coalesce(b.id=latest.id,0),count(*),sum(p.added)
             FROM (SELECT * FROM addition_batches ORDER BY id DESC LIMIT ?) b
             JOIN addition_positions p ON p.batch_id=b.id
             CROSS JOIN (SELECT max(id) AS id FROM addition_batches WHERE undone=0) latest
             GROUP BY b.id ORDER BY b.id DESC",
        )?;
        Ok(query
            .query_map([limit], |row| {
                Ok(AdditionBatch {
                    id: row.get(0)?,
                    local_time: row.get(1)?,
                    source: AdditionSource::from_key(&row.get::<_, String>(2)?)?,
                    undone: row.get(3)?,
                    latest: row.get(4)?,
                    positions: row.get(5)?,
                    copies: row.get(6)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn addition_positions(
        &self,
        id: i64,
        offset: usize,
        limit: usize,
    ) -> Result<Vec<AdditionPosition>> {
        let mut query = self.0.prepare(
            "SELECT printing_id,language,finish,added,before_quantity
             FROM addition_positions WHERE batch_id=?
             ORDER BY printing_id,language,finish LIMIT ? OFFSET ?",
        )?;
        Ok(query
            .query_map(params![id, limit, offset], |row| {
                Ok(AdditionPosition {
                    entry: Entry {
                        printing_id: row.get(0)?,
                        language: row.get(1)?,
                        finish: row.get(2)?,
                        quantity: row.get(3)?,
                    },
                    before_quantity: row.get(4)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// Include the entire receipt even when copies were removed or the detail view is paged.
    pub fn addition_summaries<'a>(
        &self,
        batches: impl IntoIterator<Item = (i64, usize)>,
        prices: &SavedPrices,
        printing: impl Fn(&str) -> Option<&'a Printing>,
    ) -> Result<HashMap<i64, AdditionSummary>> {
        let mut summaries = HashMap::new();
        for (id, count) in batches {
            let entries: Vec<_> = self
                .addition_positions(id, 0, count)?
                .into_iter()
                .map(|p| p.entry)
                .collect();
            let mut value = PriceTotals::default();
            for entry in &entries {
                let unit = printing(&entry.printing_id)
                    .and_then(|p| prices.finish_cents(p, &entry.finish));
                value.add_copies(entry.quantity, unit);
            }
            let cards = CollectionSummary::from_printings(
                entries.iter().filter_map(|e| printing(&e.printing_id)),
                &entries,
            );
            summaries.insert(id, AdditionSummary { cards, value });
        }
        Ok(summaries)
    }

    pub fn can_undo_addition(&self, id: i64) -> Result<bool> {
        can_undo(&self.0, id)
    }

    /// The preview identifies a specific batch. Keep its original receipt so
    /// that an Android or MCP retry still acknowledges the original request.
    pub fn undo_latest_addition(&mut self, id: i64) -> Result<bool> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !can_undo(&tx, id)? {
            return Ok(false);
        }

        // Revert a deck link added by this batch before restoring the position's
        // earlier revision. Links added or removed since the batch block undo.
        tx.execute(
            "DELETE FROM deck_members WHERE (deck_id,printing_id,language,finish) IN
                (SELECT attached_deck,printing_id,language,finish FROM addition_positions
                 WHERE batch_id=? AND attached_deck IS NOT NULL)",
            [id],
        )?;
        let removed = tx.execute(
            "DELETE FROM inventory WHERE (printing_id,language,finish) IN
                (SELECT printing_id,language,finish FROM addition_positions
                 WHERE batch_id=? AND before_quantity=0)",
            [id],
        )?;
        if removed > 0 {
            super::storage::prune_locations(&tx)?;
        }
        tx.execute(
            "UPDATE inventory AS i SET quantity=p.before_quantity
             FROM addition_positions p WHERE p.batch_id=? AND p.before_quantity>0 AND
             (i.printing_id,i.language,i.finish)=(p.printing_id,p.language,p.finish)",
            [id],
        )?;

        // Restore the previous sort dates and revision tokens. This makes an
        // earlier batch eligible again after undoing an overlapping addition.
        for (table, column, previous) in [
            ("inventory_dates", "last_added_at", "before_date"),
            ("inventory_revisions", "revision", "before_revision"),
        ] {
            tx.execute(
                &format!(
                    "DELETE FROM {table} WHERE (printing_id,language,finish) IN
                    (SELECT printing_id,language,finish FROM addition_positions
                     WHERE batch_id=? AND before_quantity>0 AND {previous} IS NULL)"
                ),
                [id],
            )?;
            tx.execute(
                &format!(
                    "UPDATE {table} AS t SET {column}=p.{previous}
                 FROM addition_positions p WHERE p.batch_id=? AND p.before_quantity>0
                 AND p.{previous} IS NOT NULL AND
                 (t.printing_id,t.language,t.finish)=(p.printing_id,p.language,p.finish)"
                ),
                [id],
            )?;
        }
        tx.execute("UPDATE addition_batches SET undone=1 WHERE id=?", [id])?;
        tx.commit()?;
        Ok(true)
    }
}

fn can_undo(conn: &Connection, id: i64) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT coalesce(?1=(SELECT max(id) FROM addition_batches WHERE undone=0),0)
         AND NOT EXISTS (
            SELECT 1 FROM addition_positions p
            LEFT JOIN inventory i USING(printing_id,language,finish)
            LEFT JOIN inventory_revisions r USING(printing_id,language,finish)
            WHERE p.batch_id=?1 AND (
                i.quantity IS NOT (p.before_quantity+p.added) OR
                p.after_revision IS NULL OR r.revision IS NOT p.after_revision))",
        [id],
        |row| row.get(0),
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        catalog::{Batch, fixture},
        collection_csv::CollectionCsv,
        decks::{DeckEdit, DeckTarget},
        store::{MAX_QUANTITY, Receipt},
    };

    fn entry(id: &str, language: &str, finish: &str, quantity: u32) -> Entry {
        Entry {
            printing_id: id.into(),
            language: language.into(),
            finish: finish.into(),
            quantity,
        }
    }

    #[test]
    fn undo_restores_quantities_dates_and_deck_links_without_replaying_receipts() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("collection.sqlite3");
        let mut store = Store::open(&path)?;
        let catalog = fixture::catalog();
        store.cache_full_set(catalog.clone())?;
        let older = store.create_deck("Older deck")?;
        let new = store.create_deck("New deck")?;
        let original = entry("en-47a", "en", "nonfoil", 3);
        store.apply_album_batch_to(
            &catalog,
            Batch {
                id: Uuid::new_v4(),
                set: catalog.code.clone(),
                entries: vec![original.clone()],
            },
            Some(DeckTarget::Existing(older.id)),
        )?;
        let old_dates = store.latest_finish_additions()?;
        let batch = Batch {
            id: Uuid::new_v4(),
            set: catalog.code.clone(),
            entries: vec![
                entry("en-47a", "EN", "nonfoil", 1),
                entry("en-47a", "en", "nonfoil", 2),
                entry("de-47a", "de", "foil", 4),
            ],
        };
        assert_eq!(
            store.apply_album_batch_to(
                &catalog,
                batch.clone(),
                Some(DeckTarget::Existing(new.id))
            )?,
            Receipt::Added
        );
        let history = store.inventory_activity(10)?;
        let [latest, previous] = history.as_slice() else {
            anyhow::bail!("expected two additions");
        };
        assert!(latest.latest && !latest.local_time.is_empty());
        assert_eq!(
            (latest.source, latest.positions, latest.copies),
            (AdditionSource::Desktop, 2, 7)
        );
        let positions = store.addition_positions(latest.id, 0, 10)?;
        let german = &positions[0];
        let english = &positions[1];
        assert_eq!(german.entry, entry("de-47a", "de", "foil", 4));
        assert_eq!(german.before_quantity, 0);
        assert_eq!(english.entry, original);
        assert_eq!(english.before_quantity, 3);

        store.set_card_note("demo", "47a", "foil", "Keep this note")?;
        assert!(store.can_undo_addition(latest.id)?);
        assert_eq!(store.copies()?.len(), 2);
        assert!(!store.undo_latest_addition(previous.id)?);
        assert!(store.undo_latest_addition(latest.id)?);
        assert!(!store.undo_latest_addition(latest.id)?);
        assert_eq!(store.copies()?, std::slice::from_ref(&original));
        assert_eq!(store.latest_finish_additions()?, old_dates);
        assert_eq!(store.deck_named("Older deck")?.entries, [original]);
        assert!(store.deck_named("New deck")?.entries.is_empty());
        assert_eq!(
            store.card_note("demo", "47a", "foil")?.as_deref(),
            Some("Keep this note")
        );

        drop(store);
        let mut store = Store::open(&path)?;
        assert_eq!(
            store.apply_album_batch_to(&catalog, batch, Some(DeckTarget::Existing(new.id)))?,
            Receipt::Duplicate
        );
        let history = store.inventory_activity(10)?;
        assert_eq!(history.len(), 2);
        assert!(history[0].undone && history[1].latest);
        assert!(store.undo_latest_addition(previous.id)?);
        assert!(store.copies()?.is_empty());
        Ok(())
    }

    #[test]
    fn undo_rechecks_quantity_revisions_and_deck_edits_from_another_connection() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("collection.sqlite3");
        let mut store = Store::open(&path)?;
        let mut other = Store::open(&path)?;
        let catalog = fixture::catalog();
        store.cache_full_set(catalog.clone())?;
        let first = entry("en-47a", "en", "nonfoil", 2);
        let second = entry("de-47a", "de", "foil", 3);
        let third = entry("en-122", "en", "nonfoil", 4);
        let batch = |entries| Batch {
            id: Uuid::new_v4(),
            set: catalog.code.clone(),
            entries,
        };

        store.apply(&catalog, &batch(vec![first.clone(), second.clone()]))?;
        let original = store.inventory_activity(1)?[0].id;
        assert!(store.can_undo_addition(original)?);

        other.apply(&catalog, &batch(vec![third.clone()]))?;
        assert!(!store.undo_latest_addition(original)?);
        let newer = store.inventory_activity(1)?[0].id;
        assert!(store.undo_latest_addition(newer)?);
        assert!(store.can_undo_addition(original)?);

        let deck = other.create_deck("Later edit")?;
        other.edit_deck(
            deck.id,
            &DeckEdit::Attach {
                positions: vec![(&second).into()],
            },
        )?;
        let unchanged = store.copies()?;
        assert!(!store.undo_latest_addition(original)?);
        assert_eq!(store.copies()?, unchanged);
        assert_eq!(store.deck_named("Later edit")?.entries, [second]);

        store.apply(&catalog, &batch(vec![first.clone(), third]))?;
        let reviewed = store.inventory_activity(1)?[0].id;
        assert!(store.can_undo_addition(reviewed)?);
        // An older writer edits the row and returns it to the same quantity
        // without creating another activity batch.
        for change in [-1, 1] {
            other.0.execute(
                "UPDATE inventory SET quantity=quantity+? WHERE printing_id=?",
                params![change, first.printing_id],
            )?;
        }
        let unchanged = store.copies()?;
        assert!(!store.undo_latest_addition(reviewed)?);
        assert_eq!(store.copies()?, unchanged);
        assert!(!store.inventory_activity(1)?[0].undone);
        Ok(())
    }

    #[test]
    fn csv_rollback_and_detail_quantity_changes_record_only_successful_additions() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let mut store = Store::open(&temp.path().join("collection.sqlite3"))?;
        let csv = CollectionCsv::parse(
            b"name,language,finish,quantity\nExample,en,nonfoil,2\nOther,fr,foil,3\n",
        )?;
        let id = Uuid::new_v4();
        assert_eq!(store.import_collection_csv(id, &csv)?, Receipt::Added);
        assert_eq!(store.import_collection_csv(id, &csv)?, Receipt::Duplicate);
        let overflow = CollectionCsv::parse(
            format!("name,language,finish,quantity\nNew,de,foil,1\nOther,fr,foil,{MAX_QUANTITY}\n")
                .as_bytes(),
        )?;
        let copies = store.copies()?;
        assert!(
            store
                .import_collection_csv(Uuid::new_v4(), &overflow)
                .is_err()
        );
        assert_eq!(store.copies()?, copies);
        let history = store.inventory_activity(10)?;
        assert_eq!(history.len(), 1);
        assert_eq!(
            (history[0].source, history[0].positions, history[0].copies),
            (AdditionSource::Csv, 2, 5)
        );

        let copy = &copies[0];
        store.adjust_quantity(copy, true)?;
        let history = store.inventory_activity(10)?;
        assert_eq!(
            (history[0].source, history[0].positions, history[0].copies),
            (AdditionSource::Desktop, 1, 1)
        );
        assert!(store.undo_latest_addition(history[0].id)?);
        assert_eq!(store.copies()?, copies);
        assert!(store.undo_latest_addition(history[1].id)?);
        store.adjust_quantity(copy, true)?;
        assert!(store.copies()?.is_empty());
        assert_eq!(store.inventory_activity(10)?.len(), 2);
        Ok(())
    }

    #[test]
    fn version_two_copies_keep_their_quantity_and_original_date_without_inventing_history()
    -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("collection.sqlite3");
        let store = Store::open(&path)?;
        let copy = entry("en-47a", "en", "nonfoil", 6);
        store.0.execute_batch(
            "DROP TRIGGER inventory_revision_insert;
             DROP TRIGGER inventory_revision_quantity;
             DROP TRIGGER inventory_revision_attach;
             DROP TRIGGER inventory_revision_detach;
             DROP TABLE inventory_revisions;
             DROP TABLE addition_positions;
             DROP TABLE addition_batches;
             INSERT INTO inventory VALUES('en-47a','en','nonfoil',6);
             UPDATE inventory_dates SET last_added_at=123;
             PRAGMA user_version=2;",
        )?;
        drop(store);
        let mut store = Store::open_existing(&path, true)?;
        assert!(store.inventory_activity(10)?.is_empty());
        assert_eq!(store.copies()?, std::slice::from_ref(&copy));
        let original_dates = store.latest_finish_additions()?;
        store.adjust_quantity(&copy, true)?;
        let batch = store.inventory_activity(1)?[0].id;
        assert!(store.undo_latest_addition(batch)?);
        assert_eq!(store.copies()?, [copy]);
        assert_eq!(store.latest_finish_additions()?, original_dates);
        Ok(())
    }
}
