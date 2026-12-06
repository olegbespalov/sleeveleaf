use crate::catalog::{Batch, Catalog, Entry, language_key};
use anyhow::{Context, Result, bail, ensure};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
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
        let c = Self::connect(path, OpenFlags::default())?;
        c.execute_batch(
            "CREATE TABLE IF NOT EXISTS settings(key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS catalog(slot INTEGER PRIMARY KEY CHECK(slot=1), body TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS inventory(
                 printing_id TEXT NOT NULL, language TEXT NOT NULL, finish TEXT NOT NULL,
                 quantity INTEGER NOT NULL CHECK(quantity BETWEEN 1 AND 1000000),
                 PRIMARY KEY(printing_id,language,finish));
             CREATE TABLE IF NOT EXISTS receipts(id TEXT PRIMARY KEY, hash BLOB NOT NULL);
             CREATE TABLE IF NOT EXISTS faction_labels(
                 set_code TEXT NOT NULL, collector_number TEXT NOT NULL, label TEXT NOT NULL,
                 PRIMARY KEY(set_code,collector_number));
             CREATE TABLE IF NOT EXISTS quotes(
                 product_id INTEGER NOT NULL, finish TEXT NOT NULL, recorded_at TEXT NOT NULL,
                 cents INTEGER NOT NULL CHECK(cents > 0),
                 PRIMARY KEY(product_id,finish,recorded_at));"
        )?;
        Ok(Self(c))
    }

    pub fn open_existing(path: &Path, write: bool) -> Result<Self> {
        let mode = if write {
            OpenFlags::SQLITE_OPEN_READ_WRITE
        } else {
            OpenFlags::SQLITE_OPEN_READ_ONLY
        };
        Ok(Self(Self::connect(
            path,
            mode | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?))
    }

    fn connect(path: &Path, flags: OpenFlags) -> Result<Connection> {
        let c = Connection::open_with_flags(path, flags)?;
        c.busy_timeout(Duration::from_secs(3))?;
        c.pragma_update(None, "foreign_keys", true)?;
        Ok(c)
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

    pub fn refresh_card_details(&self, fetched: &Catalog) -> Result<Catalog> {
        let mut cached = self.catalog()?.context("no loaded catalog")?;
        ensure!(cached.code == fetched.code, "wrong set for refresh");
        let by_id: HashMap<_, _> = fetched.printings.iter().map(|p| (&p.id, p)).collect();
        let mut found = false;
        // Only enrich the already stored printings, so this cannot remove a
        // printing referenced by the user's collection or Android outbox.
        for old in &mut cached.printings {
            if let Some(new) = by_id.get(&old.id) {
                if new.oracle_text.is_some() {
                    old.oracle_text.clone_from(&new.oracle_text);
                    found = true;
                }
                if let Some(rarity) = new.rarity {
                    old.rarity = Some(rarity);
                    found = true;
                }
                if let Some(colors) = &new.colors {
                    old.colors = Some(colors.clone());
                    found = true;
                }
                if !new.factions.is_empty() {
                    old.factions.clone_from(&new.factions);
                    found = true;
                }
                if !new.card_types.is_empty() {
                    old.card_types.clone_from(&new.card_types);
                    found = true;
                }
            }
        }
        ensure!(
            found,
            "fetched catalog did not contain details for cached printings"
        );
        self.0.execute(
            "UPDATE catalog SET body=? WHERE slot=1",
            [serde_json::to_string(&cached)?],
        )?;
        Ok(cached)
    }

    pub fn faction_labels(&self, set: &str) -> Result<HashMap<String, String>> {
        let mut stmt = self
            .0
            .prepare("SELECT collector_number,label FROM faction_labels WHERE set_code=?")?;
        let labels = stmt
            .query_map([set], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(labels)
    }

    pub fn set_faction_label(&self, set: &str, number: &str, label: &str) -> Result<()> {
        let label = label.trim();
        ensure!(
            label.chars().count() <= 64 && !label.chars().any(char::is_control),
            "invalid faction label"
        );
        if label.is_empty() {
            self.0.execute(
                "DELETE FROM faction_labels WHERE set_code=? AND collector_number=?",
                params![set, number],
            )?;
        } else {
            self.0.execute(
                "INSERT INTO faction_labels VALUES(?,?,?) ON CONFLICT(set_code,collector_number)
                 DO UPDATE SET label=excluded.label",
                params![set, number, label],
            )?;
        }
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

    pub fn data_version(&self) -> Result<i64> {
        Ok(self
            .0
            .pragma_query_value(None, "data_version", |r| r.get(0))?)
    }

    pub fn adjust_quantity(&mut self, entry: &Entry, increase: bool) -> Result<()> {
        let key = params![entry.printing_id, entry.language, entry.finish];
        if increase {
            self.0.execute(
                "UPDATE inventory SET quantity=quantity+1
                 WHERE printing_id=? AND language=? AND finish=? AND quantity<?",
                params![
                    entry.printing_id,
                    entry.language,
                    entry.finish,
                    MAX_QUANTITY
                ],
            )?;
        } else {
            // Read the current quantity in SQLite so an agent's concurrent
            // addition cannot be overwritten by the desktop's cached row.
            let tx = self
                .0
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let removed = tx.execute(
                "DELETE FROM inventory WHERE printing_id=? AND language=? AND finish=? AND quantity=1",
                key,
            )?;
            if removed == 0 {
                tx.execute(
                    "UPDATE inventory SET quantity=quantity-1
                     WHERE printing_id=? AND language=? AND finish=?",
                    key,
                )?;
            }
            tx.commit()?;
        }
        Ok(())
    }

    pub fn apply_album_batch(&mut self, catalog: &Catalog, mut batch: Batch) -> Result<Receipt> {
        ensure!(batch.entries.len() <= MAX_BATCH, "invalid batch");
        for entry in &mut batch.entries {
            // Use an exact localization when it supports the chosen finish.
            // Otherwise retain the reference printing and the actual copy language.
            if let Some(p) = catalog.printing(&entry.printing_id)
                && let Some(lang) = language_key(&entry.language)
                && let Some(local) = catalog.printings.iter().find(|q| {
                    q.number == p.number
                        && q.name == p.name
                        && q.lang == lang
                        && q.finishes.contains(&entry.finish)
                })
            {
                entry.printing_id = local.id.clone();
            }
        }
        self.apply(catalog, &batch)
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
    fn legacy_catalog_refresh_keeps_inventory_receipts_and_unmatched_printings() -> Result<()> {
        use crate::catalog::{CardType, Rarity};

        let mut old = catalog();
        for p in &mut old.printings {
            p.rarity = None;
            p.card_types.clear();
            p.colors = None;
            p.factions.clear();
            p.oracle_text = None;
        }
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("collection.sqlite3");
        let mut store = Store::open(&path)?;
        let legacy_json = serde_json::to_string(&old)?;
        assert!(
            !legacy_json.contains("rarity")
                && !legacy_json.contains("card_types")
                && !legacy_json.contains("oracle_text")
        );
        store.save_catalog(&serde_json::from_str(&legacy_json)?)?;
        let batch = Batch {
            id: uuid::Uuid::new_v4(),
            set: old.code.clone(),
            entries: vec![Entry {
                printing_id: "ja-47a".into(),
                language: "ja".into(),
                finish: "foil".into(),
                quantity: 2,
            }],
        };
        assert_eq!(store.apply(&old, &batch)?, Receipt::Added);
        let mut fresh = catalog();
        fresh.printings.retain(|p| p.id != "ja-47a");
        fresh.printings[0].rarity = Some(Rarity::Uncommon);
        fresh.printings[0].card_types = vec![CardType::Artifact, CardType::Creature];
        fresh.printings[0].image = Some("not a metadata field being refreshed".into());
        let refreshed = store.refresh_card_details(&fresh)?;
        assert_eq!(refreshed.printings.len(), old.printings.len());
        let en = refreshed.printing("en-47a").unwrap();
        assert_eq!(en.rarity, Some(Rarity::Uncommon));
        assert_eq!(en.card_types, vec![CardType::Artifact, CardType::Creature]);
        assert!(en.image.is_none());
        assert_eq!(en.oracle_text, fresh.printings[0].oracle_text);
        assert!(en.oracle_text.is_some());
        assert_eq!(refreshed.printing("ja-47a"), old.printing("ja-47a"));
        fresh.code = "wrong".into();
        assert!(store.refresh_card_details(&fresh).is_err());
        let mut reopened = Store::open(&path)?;
        assert_eq!(reopened.catalog()?, Some(refreshed.clone()));
        assert_eq!(reopened.apply(&refreshed, &batch)?, Receipt::Duplicate);
        assert_eq!(reopened.copies()?, batch.entries);
        assert_eq!(progress(&refreshed, &batch.entries), (1, 2));
        Ok(())
    }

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
