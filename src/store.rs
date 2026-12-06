use crate::catalog::{Batch, Catalog, Entry, language_key};
use anyhow::{Context, Result, bail, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::path::Path;
use std::time::Duration;

pub const MAX_QUANTITY: u32 = 1_000_000;
pub const MAX_BATCH: usize = 1000;
const DAY: i64 = 86_400;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Receipt {
    Added,
    Duplicate,
}

pub struct Store(Connection);

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let c = Connection::open(path)?;
        c.busy_timeout(Duration::from_secs(3))?;
        c.execute_batch(
            "PRAGMA foreign_keys=ON;
             CREATE TABLE IF NOT EXISTS settings(key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS catalog(slot INTEGER PRIMARY KEY CHECK(slot=1), body TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS inventory(
                 printing_id TEXT NOT NULL, language TEXT NOT NULL, finish TEXT NOT NULL,
                 quantity INTEGER NOT NULL CHECK(quantity BETWEEN 1 AND 1000000),
                 PRIMARY KEY(printing_id,language,finish));
             CREATE TABLE IF NOT EXISTS receipts(id TEXT PRIMARY KEY, hash BLOB NOT NULL);
             CREATE TABLE IF NOT EXISTS quotes(
                 product_id INTEGER NOT NULL, finish TEXT NOT NULL, recorded_at TEXT NOT NULL,
                 cents INTEGER NOT NULL CHECK(cents > 0),
                 PRIMARY KEY(product_id,finish,recorded_at));"
        )?;
        Ok(Self(c))
    }

    pub fn setting(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .0
            .query_row("SELECT value FROM settings WHERE key=?", [key], |r| {
                r.get(0)
            })
            .optional()?)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.0.execute(
            "INSERT INTO settings VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn catalog(&self) -> Result<Option<Catalog>> {
        let raw: Option<String> = self
            .0
            .query_row("SELECT body FROM catalog WHERE slot=1", [], |r| r.get(0))
            .optional()?;
        raw.map(|s| serde_json::from_str(&s).context("invalid stored catalog"))
            .transpose()
    }

    pub fn save_catalog(&self, catalog: &Catalog) -> Result<()> {
        ensure!(!catalog.printings.is_empty(), "empty catalog");
        self.0.execute(
            "INSERT INTO catalog VALUES(1,?)",
            [serde_json::to_string(catalog)?],
        )?;
        Ok(())
    }

    pub fn copies(&self) -> Result<Vec<Entry>> {
        let mut s = self.0.prepare(
            "SELECT printing_id,language,finish,quantity FROM inventory
             ORDER BY printing_id,language,finish",
        )?;
        let rows = s
            .query_map([], |r| {
                Ok(Entry {
                    printing_id: r.get(0)?,
                    language: r.get(1)?,
                    finish: r.get(2)?,
                    quantity: r.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    pub fn set_quantity(&self, entry: &Entry, quantity: u32) -> Result<()> {
        if quantity == 0 {
            self.0.execute(
                "DELETE FROM inventory WHERE printing_id=? AND language=? AND finish=?",
                params![entry.printing_id, entry.language, entry.finish],
            )?;
        } else {
            self.0.execute(
                "UPDATE inventory SET quantity=? WHERE printing_id=? AND language=? AND finish=?",
                params![quantity, entry.printing_id, entry.language, entry.finish],
            )?;
        }
        Ok(())
    }

    pub fn apply(&mut self, catalog: &Catalog, batch: &Batch) -> Result<Receipt> {
        ensure!(
            batch.set == catalog.code
                && !batch.entries.is_empty()
                && batch.entries.len() <= MAX_BATCH,
            "invalid batch"
        );
        let raw = serde_json::to_vec(batch)?;
        let hash = Sha256::digest(raw);
        let id = batch.id.to_string();
        let tx = self
            .0
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let prior: Option<Vec<u8>> = tx
            .query_row("SELECT hash FROM receipts WHERE id=?", [&id], |r| r.get(0))
            .optional()?;
        if let Some(prior) = prior {
            if prior.as_slice() != hash.as_slice() {
                bail!("batch identifier already used");
            }
            return Ok(Receipt::Duplicate);
        }
        for item in &batch.entries {
            let p = catalog
                .printing(&item.printing_id)
                .context("unknown printing")?;
            ensure!(p.finishes.contains(&item.finish), "finish not available");
            let language = language_key(&item.language).context("invalid language")?;
            ensure!(
                (1..=MAX_QUANTITY).contains(&item.quantity),
                "invalid quantity"
            );
            tx.execute(
                "INSERT INTO inventory VALUES(?,?,?,?) ON CONFLICT(printing_id,language,finish)
                 DO UPDATE SET quantity=inventory.quantity+excluded.quantity",
                params![item.printing_id, language, item.finish, item.quantity],
            )?;
        }
        tx.execute(
            "INSERT INTO receipts VALUES(?,?)",
            params![id, hash.as_slice()],
        )?;
        tx.commit()?;
        Ok(Receipt::Added)
    }

    pub fn reserve_price_sync(&mut self, now: i64) -> Result<bool> {
        let tx = self
            .0
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let get = |key| -> Result<Option<String>> {
            Ok(tx
                .query_row("SELECT value FROM settings WHERE key=?", [key], |r| {
                    r.get(0)
                })
                .optional()?)
        };
        if get("price-sync")?.as_deref() != Some("on") {
            return Ok(false);
        }
        let last = get("last-price-attempt")?.and_then(|s| s.parse::<i64>().ok());
        if last.is_some_and(|last| now.saturating_sub(last) < DAY) {
            return Ok(false);
        }
        tx.execute("INSERT INTO settings VALUES('last-price-attempt',?) ON CONFLICT(key) DO UPDATE SET value=excluded.value", [now.to_string()])?;
        tx.commit()?;
        Ok(true)
    }

    pub fn save_prices(&mut self, new: &crate::sources::PriceSnapshot) -> Result<()> {
        let tx = self.0.transaction()?;
        for q in &new.quotes {
            tx.execute(
                "INSERT OR REPLACE INTO quotes VALUES(?,?,?,?)",
                params![q.id, q.finish, new.date, q.cents],
            )?;
        }
        tx.execute("INSERT INTO settings VALUES('last-price-guide',?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            [&new.date])?;
        tx.commit()?;
        Ok(())
    }

    pub fn prices(&self) -> Result<std::collections::HashMap<(u64, String), (i64, String)>> {
        let Some(date) = self.setting("last-price-guide")? else {
            return Ok(Default::default());
        };
        let mut query = self
            .0
            .prepare("SELECT product_id,finish,cents FROM quotes WHERE recorded_at=?")?;
        let result = query
            .query_map([&date], |r| {
                Ok(((r.get(0)?, r.get(1)?), (r.get(2)?, date.clone())))
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(result)
    }
}

pub fn progress(catalog: &Catalog, entries: &[Entry]) -> (usize, usize) {
    let numbers: HashSet<_> = entries
        .iter()
        .filter_map(|e| catalog.printing(&e.printing_id).map(|p| &p.number))
        .collect();
    (numbers.len(), catalog.numbers("en").len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::fixture::catalog;

    #[test]
    fn commit_retry_reopen_and_language_are_independent() -> Result<()> {
        let example = catalog();
        let tmp = tempfile::tempdir()?;
        let file = tmp.path().join("test.sqlite3");
        let mut store = Store::open(&file)?;
        store.save_catalog(&example)?;
        let make = |printing: &str, lang: &str, finish: &str| Entry {
            printing_id: printing.into(),
            language: lang.into(),
            finish: finish.into(),
            quantity: 1,
        };
        let mut batch = Batch {
            id: uuid::Uuid::new_v4(),
            set: example.code.clone(),
            entries: vec![
                make("en-47a", "en", "nonfoil"),
                make("ja-47a", "ja", "foil"),
                make("de-47a", "de", "foil"),
                make("en-47a", "古代ギリシャ語", "nonfoil"),
            ],
        };
        assert_eq!(store.apply(&example, &batch)?, Receipt::Added);
        drop(store);
        let mut store = Store::open(&file)?;
        assert_eq!(store.apply(&example, &batch)?, Receipt::Duplicate);
        assert_eq!(store.copies()?.len(), 4);
        assert_eq!(progress(&example, &store.copies()?), (1, 2));
        batch.entries[0].quantity = 2;
        assert!(store.apply(&example, &batch).is_err());
        batch.id = uuid::Uuid::new_v4();
        batch.entries[1].printing_id = "bad-id".into();
        assert!(store.apply(&example, &batch).is_err());
        assert!(store.copies()?.iter().all(|e| e.quantity == 1));
        assert_eq!(store.catalog()?, Some(example));
        Ok(())
    }

    #[test]
    fn price_sync_is_opt_in_and_attempts_are_durable() -> Result<()> {
        let mut db = Store::open(Path::new(":memory:"))?;
        assert!(!db.reserve_price_sync(0)?);
        db.set_setting("price-sync", "on")?;
        assert!(db.reserve_price_sync(0)?);
        assert!(!db.reserve_price_sync(86_399)?);
        assert!(db.reserve_price_sync(86_400)?);
        db.set_setting("price-sync", "off")?;
        assert!(!db.reserve_price_sync(i64::MAX)?);
        Ok(())
    }
}
