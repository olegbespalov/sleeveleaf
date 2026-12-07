use crate::{
    album::FinishDates,
    catalog::{
        Batch, CardClassification, Catalog, Entry, GalleryMetadata, ManualCard, Printing,
        language_key, normalize, number_key,
    },
    collection_csv::{CollectionCsv, CsvError},
    decks::{self, Deck, DeckContents, DeckEdit, DeckName, DeckTarget},
    sources::CardMatch,
};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::Duration;
use uuid::Uuid;

pub const MAX_QUANTITY: u32 = 1_000_000;
pub const MAX_BATCH: usize = 1000;
const DAY: i64 = 86_400;
const MANUAL_PRICE_INTERVAL: i64 = 60;

#[derive(Clone, Copy)]
pub enum PriceSync {
    Automatic,
    Manual,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Receipt {
    Added,
    Duplicate,
}

pub struct Store(Connection);

#[derive(Clone, Debug)]
pub(crate) struct ManualAddition {
    printing: Printing,
    entry: Entry,
    set_name: Option<String>,
}

impl ManualAddition {
    pub(crate) fn quantity(&self) -> u32 {
        self.entry.quantity
    }

    pub(crate) fn has_set(&self) -> bool {
        !self.printing.set.is_empty()
    }
}

#[derive(Clone, Debug, Default)]
pub struct SavedPrices {
    date: String,
    products: HashMap<u64, ProductPrices>,
}

#[derive(Clone, Debug, Default)]
struct ProductPrices {
    nonfoil: Option<i64>,
    foil: Option<i64>,
}

#[derive(Default)]
pub struct PriceTotals {
    cents: u128,
    priced: u64,
    pub total: u64,
}

#[derive(serde::Serialize)]
pub struct ValueEstimate<'a> {
    pub amount: String,
    pub currency: &'static str,
    pub date: &'a str,
    pub priced_copies: u64,
    pub total_copies: u64,
}

impl SavedPrices {
    fn tally(&self, totals: &mut PriceTotals, copy: &Entry, printing: Option<&Printing>) {
        let quantity = u64::from(copy.quantity);
        totals.total += quantity;
        if let Some(unit) = printing
            .and_then(|p| self.finish_cents(p, &copy.finish))
            .and_then(|cents| u128::try_from(cents).ok())
        {
            totals.cents += unit * u128::from(quantity);
            totals.priced += quantity;
        }
    }

    pub fn total<'a>(
        &self,
        copies: &[Entry],
        printing: impl Fn(&str) -> Option<&'a Printing>,
    ) -> PriceTotals {
        let mut totals = PriceTotals::default();
        for copy in copies {
            self.tally(&mut totals, copy, printing(&copy.printing_id));
        }
        totals
    }

    /// Build a single printing index and visit each owned position once.
    pub fn totals_by_set<'a>(
        &self,
        catalogs: impl IntoIterator<Item = &'a Catalog>,
        copies: &[Entry],
    ) -> HashMap<&'a str, PriceTotals> {
        let printings: HashMap<_, _> = catalogs
            .into_iter()
            .flat_map(|catalog| {
                catalog
                    .printings
                    .iter()
                    .map(move |p| (p.id.as_str(), (catalog.code.as_str(), p)))
            })
            .collect();
        let mut totals = HashMap::new();
        for copy in copies {
            if let Some(&(set, printing)) = printings.get(copy.printing_id.as_str()) {
                self.tally(totals.entry(set).or_default(), copy, Some(printing));
            }
        }
        totals
    }

    pub fn estimate(&self, totals: PriceTotals) -> Option<ValueEstimate<'_>> {
        (totals.priced > 0).then(|| ValueEstimate {
            amount: format!("{}.{:02}", totals.cents / 100, totals.cents % 100),
            currency: "EUR",
            date: &self.date,
            priced_copies: totals.priced,
            total_copies: totals.total,
        })
    }

    pub fn finish_cents(&self, printing: &Printing, finish: &str) -> Option<i64> {
        self.quote(printing.marketplace_id?, finish)
            .map(|(cents, _)| cents)
    }

    pub fn quote(&self, product: u64, finish: &str) -> Option<(i64, &str)> {
        let prices = self.products.get(&product)?;
        let cents = match finish {
            "nonfoil" => prices.nonfoil?,
            "foil" => prices.foil?,
            _ => return None,
        };
        Some((cents, &self.date))
    }
}

#[derive(Clone, Debug)]
pub struct SavedSet {
    pub catalog: Catalog,
    pub complete: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DetailField {
    Artists,
    ReleaseYear,
    OracleText,
    ManaCosts,
    OracleIdentity,
    ManaValue,
    ColorIdentity,
    Keywords,
    ClassifiedFaces,
    PrintTreatment,
    Rarity,
    Colors,
    Factions,
    CardTypes,
}

#[derive(Debug, PartialEq, Eq)]
pub struct DetailConflict {
    pub previous: Printing,
    pub proposed: Printing,
    pub fields: Vec<DetailField>,
}

#[derive(Debug)]
pub struct DetailRefresh {
    pub catalog: Catalog,
    pub changed: bool,
    pub conflicts: Vec<DetailConflict>,
}

#[derive(Default)]
struct DetailMerge {
    available: bool,
    changed: bool,
    conflicts: Vec<DetailField>,
}

impl DetailMerge {
    fn field<T: Clone + Eq>(
        &mut self,
        old: &mut T,
        new: &T,
        missing: impl Fn(&T) -> bool,
        kind: DetailField,
        overwrite: bool,
    ) {
        if missing(new) {
            return;
        }
        self.available = true;
        if old != new {
            if overwrite || missing(old) {
                old.clone_from(new);
                self.changed = true;
            } else if !self.conflicts.contains(&kind) {
                self.conflicts.push(kind);
            }
        }
    }

    fn classification(
        &mut self,
        old: &mut CardClassification,
        new: &CardClassification,
        overwrite: bool,
    ) {
        macro_rules! field {
            ($old:ident, $new:ident, $($name:ident).+, $kind:ident) => {
                self.field(
                    &mut $old.$($name).+, &$new.$($name).+, Option::is_none,
                    DetailField::$kind, overwrite,
                );
            };
            ($($name:ident).+, $kind:ident) => {
                field!(old, new, $($name).+, $kind);
            };
        }
        field!(oracle_id, OracleIdentity);
        field!(mana_value, ManaValue);
        field!(color_identity, ColorIdentity);
        field!(keywords, Keywords);
        match (&mut old.faces, &new.faces) {
            (Some(saved), Some(source)) if saved.len() == source.len() => {
                for (saved, source) in saved.iter_mut().zip(source) {
                    field!(saved, source, name, ClassifiedFaces);
                    field!(saved, source, oracle_id, ClassifiedFaces);
                    field!(saved, source, mana_value, ClassifiedFaces);
                    field!(saved, source, types, ClassifiedFaces);
                }
            }
            _ => {
                field!(faces, ClassifiedFaces);
            }
        }
        field!(treatment.layout, PrintTreatment);
        field!(treatment.set_type, PrintTreatment);
        field!(treatment.frame, PrintTreatment);
        field!(treatment.border_color, PrintTreatment);
        field!(treatment.frame_effects, PrintTreatment);
        field!(treatment.full_art, PrintTreatment);
        field!(treatment.promo, PrintTreatment);
        field!(treatment.promo_types, PrintTreatment);
        field!(treatment.reprint, PrintTreatment);
    }
}

fn merge_details(
    old: &mut Printing,
    new: &Printing,
    overwrite: bool,
) -> (bool, bool, Vec<DetailField>) {
    let mut merge = DetailMerge::default();
    macro_rules! field {
        ($name:ident, $kind:ident, $missing:ident) => {
            merge.field(
                &mut old.$name,
                &new.$name,
                |value| value.$missing(),
                DetailField::$kind,
                overwrite,
            );
        };
    }
    field!(artists, Artists, is_empty);
    field!(release_year, ReleaseYear, is_none);
    field!(oracle_text, OracleText, is_none);
    field!(mana_costs, ManaCosts, is_none);
    field!(rarity, Rarity, is_none);
    field!(colors, Colors, is_none);
    field!(factions, Factions, is_empty);
    field!(card_types, CardTypes, is_empty);
    merge.classification(&mut old.classification, &new.classification, overwrite);
    (merge.available, merge.changed, merge.conflicts)
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let c = Self::connect(path, OpenFlags::default())?;
        // Keep the original inventory column layout writable by older builds.
        // Triggers date real additions from every writer in the same transaction.
        c.execute_batch(&format!(
            "BEGIN IMMEDIATE;
             CREATE TABLE IF NOT EXISTS settings(key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS catalog(slot INTEGER PRIMARY KEY CHECK(slot=1), body TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS set_catalogs(
                 code TEXT PRIMARY KEY, body TEXT NOT NULL, complete INTEGER NOT NULL);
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
             {}
             COMMIT;",
            decks::SCHEMA
        ))?;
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

    pub fn decks(&self) -> Result<Vec<DeckContents>> {
        decks::contents(&self.0, None)
    }

    pub fn deck_named(&self, name: &str) -> Result<DeckContents> {
        let name = DeckName::parse(name)?;
        decks::contents(&self.0, Some(&name.key))?
            .pop()
            .context("unknown deck")
    }

    pub fn create_deck(&mut self, name: &str) -> Result<Deck> {
        let name = DeckName::parse(name)?;
        let tx = self
            .0
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let deck = name.get_or_create(&tx)?;
        tx.commit()?;
        Ok(deck)
    }

    pub fn edit_deck(&mut self, id: Uuid, edit: &DeckEdit) -> Result<()> {
        let tx = self
            .0
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        decks::edit(&tx, id, edit)?;
        tx.commit()?;
        Ok(())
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

    fn legacy_catalog(conn: &Connection) -> Result<Option<Catalog>> {
        let raw: Option<String> = conn
            .query_row("SELECT body FROM catalog WHERE slot=1", [], |r| r.get(0))
            .optional()?;
        raw.map(|s| serde_json::from_str(&s).context("invalid stored catalog"))
            .transpose()
    }

    pub fn catalog(&self) -> Result<Option<Catalog>> {
        if let Some(legacy) = Self::legacy_catalog(&self.0)? {
            return Ok(Self::cached_set(&self.0, &legacy.code)?
                .map(|set| set.catalog)
                .or(Some(legacy)));
        }
        let body: Option<String> = self
            .0
            .query_row(
                "SELECT body FROM set_catalogs ORDER BY code = '', code LIMIT 1",
                [],
                |row| row.get(0),
            )
            .optional()?;
        body.map(|raw| serde_json::from_str(&raw).context("invalid stored catalog"))
            .transpose()
    }

    fn cached_set(conn: &Connection, code: &str) -> Result<Option<SavedSet>> {
        let row: Option<(String, bool)> = conn
            .query_row(
                "SELECT body, complete FROM set_catalogs WHERE code=?",
                [code],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        row.map(|(body, complete)| {
            Ok(SavedSet {
                catalog: serde_json::from_str(&body)?,
                complete,
            })
        })
        .transpose()
    }

    fn read_set(conn: &Connection, code: &str) -> Result<Option<SavedSet>> {
        if let Some(set) = Self::cached_set(conn, code)? {
            return Ok(Some(set));
        }
        Ok(Self::legacy_catalog(conn)?
            .filter(|legacy| legacy.code == code)
            .map(|catalog| SavedSet {
                catalog,
                complete: true,
            }))
    }

    pub fn set_catalog(&self, code: &str) -> Result<Option<SavedSet>> {
        Self::read_set(&self.0, code)
    }

    pub fn sets(&self) -> Result<Vec<SavedSet>> {
        Self::read_sets(&self.0)
    }

    fn read_sets(conn: &Connection) -> Result<Vec<SavedSet>> {
        let mut query = conn.prepare("SELECT body, complete FROM set_catalogs ORDER BY code")?;
        let mut sets = Vec::new();
        let mut rows = query.query([])?;
        while let Some(row) = rows.next()? {
            sets.push(SavedSet {
                catalog: serde_json::from_str(&row.get::<_, String>(0)?)?,
                complete: row.get(1)?,
            });
        }
        // Keep the original table as a read fallback. Upgrading an existing
        // collection does not rewrite it or change its inventory or receipts.
        if let Some(catalog) = Self::legacy_catalog(conn)?
            && !sets.iter().any(|set| set.catalog.code == catalog.code)
        {
            sets.push(SavedSet {
                catalog,
                complete: true,
            });
        }
        sets.sort_by(|a, b| {
            a.catalog
                .name
                .cmp(&b.catalog.name)
                .then(a.catalog.code.cmp(&b.catalog.code))
        });
        Ok(sets)
    }

    pub fn set_numbers(&self) -> Result<HashMap<String, HashSet<String>>> {
        let mut query = self.0.prepare("SELECT code, body FROM set_numbers")?;
        let mut rows = query.query([])?;
        let mut sets = HashMap::new();
        while let Some(row) = rows.next()? {
            sets.insert(
                row.get(0)?,
                serde_json::from_str(&row.get::<_, String>(1)?)?,
            );
        }
        Ok(sets)
    }

    pub fn save_set_numbers(&self, code: &str, numbers: &HashSet<String>) -> Result<bool> {
        if numbers.is_empty() {
            return Ok(false);
        }
        let mut numbers: Vec<_> = numbers.iter().collect();
        numbers.sort_unstable();
        Ok(self.0.execute(
            "INSERT INTO set_numbers(code, body)
             SELECT ?1, ?2 WHERE EXISTS(
                 SELECT 1 FROM set_catalogs WHERE code=?1 AND complete=0
             ) ON CONFLICT(code) DO NOTHING",
            params![code, serde_json::to_string(&numbers)?],
        )? > 0)
    }

    fn write_set(conn: &Connection, catalog: &Catalog, complete: bool) -> Result<()> {
        conn.execute(
            "INSERT INTO set_catalogs VALUES(?,?,?) ON CONFLICT(code)
             DO UPDATE SET body=excluded.body, complete=excluded.complete",
            params![catalog.code, serde_json::to_string(catalog)?, complete],
        )?;
        Ok(())
    }

    pub fn cache_full_set(&mut self, mut fetched: Catalog) -> Result<()> {
        ensure!(!fetched.printings.is_empty(), "empty catalog");
        let tx = self
            .0
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if let Some(previous) = Self::read_set(&tx, &fetched.code)? {
            fetched.release_year = previous.catalog.release_year.or(fetched.release_year);
            let existing: HashSet<_> = fetched.printings.iter().map(|p| p.id.clone()).collect();
            fetched.printings.extend(
                previous
                    .catalog
                    .printings
                    .into_iter()
                    .filter(|old| !existing.contains(&old.id)),
            );
        }
        Self::write_set(&tx, &fetched, true)?;
        tx.commit()?;
        Ok(())
    }

    pub fn add_printing(
        &mut self,
        card: &CardMatch,
        id: uuid::Uuid,
        entry: Entry,
    ) -> Result<Receipt> {
        self.add_printing_to(card, id, entry, None)
    }

    pub fn add_printing_to(
        &mut self,
        card: &CardMatch,
        id: Uuid,
        entry: Entry,
        deck: Option<DeckTarget<'_>>,
    ) -> Result<Receipt> {
        let p = &card.printing;
        ensure!(
            p.id == entry.printing_id && p.finishes.contains(&entry.finish),
            "invalid printing or finish"
        );
        let tx = self
            .0
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let mut set = Self::read_set(&tx, &p.set)?.unwrap_or_else(|| SavedSet {
            catalog: Catalog {
                code: p.set.clone(),
                name: card.set_name.clone(),
                release_year: None,
                printings: vec![],
            },
            complete: false,
        });
        let mut changed_printing = false;
        let add_set_name = set.catalog.name.is_empty() && !card.set_name.is_empty();
        if add_set_name {
            set.catalog.name.clone_from(&card.set_name);
        }
        if let Some(cached) = set.catalog.printings.iter_mut().find(|row| row.id == p.id) {
            let mut merge = DetailMerge::default();
            merge.classification(&mut cached.classification, &p.classification, false);
            changed_printing |= merge.changed;
            if cached.mana_costs.is_none() && p.mana_costs.is_some() {
                cached.mana_costs.clone_from(&p.mana_costs);
                changed_printing = true;
            }
            if cached.marketplace_id.is_none() && p.marketplace_id.is_some() {
                cached.marketplace_id = p.marketplace_id;
                changed_printing = true;
            }
        } else {
            set.catalog.printings.push(p.clone());
            changed_printing = true;
        }
        let batch = Batch {
            id,
            set: p.set.clone(),
            entries: vec![entry],
        };
        let receipt = Self::write_batch(&tx, &set.catalog, &batch, deck)?;
        if changed_printing || add_set_name {
            Self::write_set(&tx, &set.catalog, set.complete)?;
        }
        tx.commit()?;
        Ok(receipt)
    }

    /// An optional price lookup can finish after the selected copy was saved.
    pub fn fill_marketplace_id(
        &mut self,
        set: &str,
        printing_id: &str,
        product: u64,
    ) -> Result<bool> {
        let tx = self
            .0
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let Some(mut set) = Self::read_set(&tx, set)? else {
            return Ok(false);
        };
        let Some(p) = set
            .catalog
            .printings
            .iter_mut()
            .find(|p| p.id == printing_id && p.marketplace_id.is_none())
        else {
            return Ok(false);
        };
        p.marketplace_id = Some(product);
        Self::write_set(&tx, &set.catalog, set.complete)?;
        tx.commit()?;
        Ok(true)
    }

    pub fn add_manual_cards(&mut self, id: uuid::Uuid, rows: &[ManualCard]) -> Result<Receipt> {
        self.add_manual_cards_to(id, rows, None)
    }

    pub fn add_manual_cards_to(
        &mut self,
        id: Uuid,
        rows: &[ManualCard],
        deck: Option<DeckTarget<'_>>,
    ) -> Result<Receipt> {
        ensure!((1..=MAX_BATCH).contains(&rows.len()), "invalid batch");
        let id = id.to_string();
        let hash = Self::addition_hash(("manual-cards", rows), deck)?;
        let tx = self
            .0
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if Self::has_receipt(&tx, &id, &hash)? {
            return Ok(Receipt::Duplicate);
        }
        let deck = deck.map(|target| target.resolve(&tx)).transpose()?;
        let mut sets = HashMap::new();
        for (index, row) in rows.iter().enumerate() {
            Self::prepare_manual_card(row)
                .and_then(|row| Self::write_manual_row(&tx, &mut sets, row, None, deck))
                .with_context(|| format!("manual row {}", index + 1))?;
        }
        for saved in sets.values() {
            Self::write_set(&tx, &saved.catalog, saved.complete)?;
        }
        Self::record_receipt(&tx, &id, &hash)?;
        tx.commit()?;
        Ok(Receipt::Added)
    }

    pub fn import_collection_csv(&mut self, id: Uuid, csv: &CollectionCsv) -> Result<Receipt> {
        ensure!(!csv.rows().is_empty(), "CSV contains no copies");
        let id = id.to_string();
        let hash = Self::addition_hash(("collection-csv", csv.digest()), None)?;
        let tx = self
            .0
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if Self::has_receipt(&tx, &id, &hash)? {
            return Ok(Receipt::Duplicate);
        }
        let mut sets = HashMap::new();
        for row in csv.rows() {
            Self::write_manual_row(&tx, &mut sets, row.addition.clone(), row.id, None)
                .with_context(|| CsvError::Row(row.line))?;
        }
        for saved in sets.values() {
            Self::write_set(&tx, &saved.catalog, saved.complete)?;
        }
        Self::record_receipt(&tx, &id, &hash)?;
        tx.commit()?;
        Ok(Receipt::Added)
    }

    fn write_manual_row(
        tx: &rusqlite::Transaction<'_>,
        sets: &mut HashMap<String, SavedSet>,
        addition: ManualAddition,
        exact: Option<Uuid>,
        deck: Option<Uuid>,
    ) -> Result<()> {
        let ManualAddition {
            mut printing,
            mut entry,
            set_name,
        } = addition;
        if let std::collections::hash_map::Entry::Vacant(slot) = sets.entry(printing.set.clone()) {
            let saved = Self::read_set(tx, &printing.set)?.unwrap_or_else(|| SavedSet {
                catalog: Catalog {
                    code: printing.set.clone(),
                    name: String::new(),
                    release_year: None,
                    printings: vec![],
                },
                complete: false,
            });
            slot.insert(saved);
        }
        let saved = sets
            .get_mut(&printing.set)
            .context("could not load local set")?;
        if saved.catalog.name.is_empty()
            && let Some(name) = set_name
        {
            saved.catalog.name = name;
        }
        if let Some(id) = exact {
            if let Some(known) = saved.catalog.printing(&id.to_string()) {
                ensure!(
                    known.finishes.contains(&entry.finish)
                        && printing.collector_number().is_none_or(|number| {
                            known
                                .collector_number()
                                .is_some_and(|other| number_key(number) == number_key(other))
                        }),
                    "CSV printing does not match the saved collector number or finish"
                );
                entry.printing_id.clone_from(&known.id);
            }
            // An ID without cached metadata stays a manual copy. Do not guess
            // another catalog reference based on its name or owned language.
        } else if !printing.set.is_empty()
            && let Some(number) = printing.collector_number()
        {
            let mut matching = saved.catalog.printings.iter().filter(|old| {
                !old.is_manual()
                    && old.lang == entry.language
                    && old.finishes.contains(&entry.finish)
                    && old
                        .collector_number()
                        .is_some_and(|s| number_key(s) == number_key(number))
                    && [old.name.as_str(), old.display_name()]
                        .into_iter()
                        .any(|title| normalize(title) == normalize(&printing.name))
            });
            if let Some(known) = matching.next()
                && matching.next().is_none()
            {
                entry.printing_id.clone_from(&known.id);
            }
        }
        if entry.printing_id == printing.id {
            if let Some(known) = saved
                .catalog
                .printings
                .iter_mut()
                .find(|p| p.id == printing.id)
            {
                if !known.finishes.contains(&entry.finish) {
                    known.finishes.push(entry.finish.clone());
                }
            } else {
                printing.finishes.push(entry.finish.clone());
                saved.catalog.printings.push(printing);
            }
        }
        Self::write_entry(tx, &entry, deck)
    }

    pub(crate) fn prepare_manual_card(row: &ManualCard) -> Result<ManualAddition> {
        let field = |value: &str, max| -> Result<String> {
            let value = value.trim();
            ensure!(
                value.chars().count() <= max && !value.chars().any(char::is_control),
                "invalid text field"
            );
            Ok(value.to_owned())
        };
        let name = field(&row.name, 160).context("invalid card name")?;
        ensure!(!name.is_empty(), "card name required");
        let set = row.set.as_deref().unwrap_or("").trim().to_ascii_lowercase();
        ensure!(
            set.is_empty()
                || ((2..=8).contains(&set.len()) && set.bytes().all(|b| b.is_ascii_alphanumeric())),
            "invalid set code"
        );
        let set_name = row
            .set_name
            .as_deref()
            .map(|name| field(name, 160))
            .transpose()?
            .filter(|s| !s.is_empty());
        ensure!(
            set_name.is_none() || !set.is_empty(),
            "set name requires a set code"
        );
        let number = field(
            row.collector_number
                .as_deref()
                .unwrap_or("")
                .trim()
                .trim_start_matches('#'),
            64,
        )
        .context("invalid collector number")?;
        ensure!(
            !number.starts_with(Printing::MANUAL_PREFIX),
            "invalid collector number"
        );
        let language = language_key(&row.language).context("invalid language")?;
        ensure!(
            (1..=MAX_QUANTITY).contains(&row.quantity),
            "invalid quantity"
        );
        let identity =
            serde_json::to_vec(&(&set, number_key(&number), normalize(&name), &language))?;
        let id = format!("{}{:x}", Printing::MANUAL_PREFIX, Sha256::digest(identity));
        let number = if number.is_empty() {
            id.clone()
        } else if set.is_empty() {
            format!("{id}|{number}")
        } else {
            number
        };
        let entry = Entry {
            printing_id: id.clone(),
            language: language.clone(),
            finish: row.finish.key().to_owned(),
            quantity: row.quantity,
        };
        Ok(ManualAddition {
            printing: Printing {
                id,
                set,
                number,
                name,
                printed_name: None,
                lang: language,
                finishes: vec![],
                image: None,
                marketplace_id: None,
                rarity: None,
                card_types: vec![],
                colors: None,
                factions: vec![],
                oracle_text: None,
                mana_costs: None,
                classification: CardClassification::default(),
                artists: vec![],
                release_year: None,
            },
            entry,
            set_name,
        })
    }

    pub fn save_catalog(&self, catalog: &Catalog) -> Result<()> {
        ensure!(!catalog.printings.is_empty(), "empty catalog");
        self.0.execute(
            "INSERT INTO catalog VALUES(1,?)",
            [serde_json::to_string(catalog)?],
        )?;
        Ok(())
    }

    pub fn refresh_card_details(&mut self, fetched: &Catalog) -> Result<DetailRefresh> {
        self.update_card_details(fetched, None)
    }

    pub fn fill_gallery_metadata(
        &mut self,
        updates: HashMap<String, GalleryMetadata>,
    ) -> Result<bool> {
        if updates.is_empty() {
            return Ok(false);
        }
        let tx = self
            .0
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let mut changed = false;
        for (code, mut fields) in updates {
            let Some(mut set) = Self::read_set(&tx, &code)? else {
                continue;
            };
            let catalog = &mut set.catalog;
            let mut filled = catalog.release_year.is_none() && fields.release_year.is_some();
            if filled {
                catalog.release_year = fields.release_year;
            }
            for printing in &mut catalog.printings {
                if printing.is_manual() {
                    continue;
                }
                if printing.mana_costs.is_none()
                    && let Some(costs) = fields.mana_costs.remove(&printing.id)
                {
                    printing.mana_costs = Some(costs);
                    filled = true;
                }
                if let Some(new) = fields.classifications.remove(&printing.id) {
                    let mut merge = DetailMerge::default();
                    merge.classification(&mut printing.classification, &new, false);
                    filled |= merge.changed;
                }
            }
            if filled {
                Self::write_set(&tx, catalog, set.complete)?;
                changed = true;
            }
        }
        tx.commit()?;
        Ok(changed)
    }

    pub fn fill_set_year(&mut self, code: &str, year: u16) -> Result<bool> {
        self.fill_gallery_metadata(HashMap::from([(
            code.to_owned(),
            GalleryMetadata {
                release_year: Some(year),
                ..GalleryMetadata::default()
            },
        )]))
    }

    pub fn replace_card_details(
        &mut self,
        fetched: &Catalog,
        reviewed: &[DetailConflict],
    ) -> Result<DetailRefresh> {
        self.update_card_details(fetched, Some(reviewed))
    }

    fn update_card_details(
        &mut self,
        fetched: &Catalog,
        reviewed: Option<&[DetailConflict]>,
    ) -> Result<DetailRefresh> {
        let tx = self
            .0
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let SavedSet {
            catalog: mut cached,
            complete,
        } = Self::read_set(&tx, &fetched.code)?.context("no loaded catalog")?;
        let by_id: HashMap<_, _> = fetched.printings.iter().map(|p| (&p.id, p)).collect();
        let mut changed = cached.release_year.is_none() && fetched.release_year.is_some();
        if changed {
            cached.release_year = fetched.release_year;
        }
        let mut found = changed;
        let mut conflicts = Vec::new();
        // Only enrich the already stored printings, so this cannot remove a
        // printing referenced by the user's collection or Android outbox.
        for old in &mut cached.printings {
            if let Some(new) = by_id.get(&old.id).filter(|_| !old.is_manual()) {
                let (available, filled, fields) = merge_details(old, new, false);
                found |= available;
                changed |= filled;
                if !fields.is_empty() {
                    conflicts.push(DetailConflict {
                        previous: old.clone(),
                        proposed: (*new).clone(),
                        fields,
                    });
                }
            }
        }
        ensure!(
            found,
            "fetched catalog did not contain details for cached printings"
        );
        // Confirm only the differences that were shown. If another writer
        // changed them, keep its values and return the new review instead.
        if !conflicts.is_empty() && reviewed == Some(conflicts.as_slice()) {
            for old in &mut cached.printings {
                if let Some(new) = by_id.get(&old.id).filter(|_| !old.is_manual()) {
                    merge_details(old, new, true);
                }
            }
            changed = true;
            conflicts.clear();
        }
        if changed {
            Self::write_set(&tx, &cached, complete)?;
        }
        tx.commit()?;
        Ok(DetailRefresh {
            catalog: cached,
            changed,
            conflicts,
        })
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

    pub fn all_faction_labels(&self) -> Result<crate::album::FactionOverrides> {
        let mut stmt = self
            .0
            .prepare("SELECT set_code,collector_number,label FROM faction_labels")?;
        let mut rows = stmt.query([])?;
        let mut overrides = crate::album::FactionOverrides::new();
        while let Some(row) = rows.next()? {
            overrides
                .entry(row.get(0)?)
                .or_default()
                .insert(row.get(1)?, row.get(2)?);
        }
        Ok(overrides)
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

    pub fn card_note(&self, set: &str, number: &str, finish: &str) -> Result<Option<String>> {
        Ok(self
            .0
            .query_row(
                "SELECT body FROM card_notes WHERE set_code=? AND collector_number=? AND finish=?",
                params![set, number, finish],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// Notes belong to the gallery entry, even if its representative printing
    /// changes or its last copy is removed.
    pub fn set_card_note(
        &self,
        set: &str,
        number: &str,
        finish: &str,
        body: &str,
    ) -> Result<Option<String>> {
        let body = body.trim();
        if body.is_empty() {
            self.0.execute(
                "DELETE FROM card_notes WHERE set_code=? AND collector_number=? AND finish=?",
                params![set, number, finish],
            )?;
            Ok(None)
        } else {
            self.0.execute(
                "INSERT INTO card_notes VALUES(?,?,?,?) ON CONFLICT(set_code,collector_number,finish)
                 DO UPDATE SET body=excluded.body",
                params![set, number, finish, body],
            )?;
            Ok(Some(body.to_owned()))
        }
    }

    pub(crate) fn collection_snapshot(&mut self) -> Result<(Vec<SavedSet>, Vec<Entry>)> {
        let tx = self.0.transaction()?;
        let sets = Self::read_sets(&tx)?;
        let copies = Self::read_copies(&tx)?;
        tx.commit()?;
        Ok((sets, copies))
    }

    pub fn copies(&self) -> Result<Vec<Entry>> {
        Self::read_copies(&self.0)
    }

    fn read_copies(conn: &Connection) -> Result<Vec<Entry>> {
        let mut s = conn.prepare(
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

    /// UTC Unix milliseconds for the latest addition to each owned printing.
    /// Copies already in the database on upgrade have no known date.
    pub fn latest_additions(&self) -> Result<HashMap<String, i64>> {
        let mut stmt = self.0.prepare(
            "SELECT printing_id,MAX(last_added_at) FROM inventory_dates GROUP BY printing_id",
        )?;
        Ok(stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// UTC Unix milliseconds for each printing, finish and owned-copy language.
    pub fn latest_finish_additions(&self) -> Result<FinishDates> {
        let mut stmt = self
            .0
            .prepare("SELECT printing_id,finish,language,last_added_at FROM inventory_dates")?;
        let mut dates = FinishDates::new();
        for row in stmt.query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })? {
            let (id, finish, language, date) = row?;
            dates
                .entry(id)
                .or_default()
                .entry(finish)
                .or_default()
                .insert(language, date);
        }
        Ok(dates)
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

    pub fn apply_album_batch(&mut self, catalog: &Catalog, batch: Batch) -> Result<Receipt> {
        self.apply_album_batch_to(catalog, batch, None)
    }

    pub fn apply_album_batch_to(
        &mut self,
        catalog: &Catalog,
        mut batch: Batch,
        deck: Option<DeckTarget<'_>>,
    ) -> Result<Receipt> {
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
        self.apply_to(catalog, &batch, deck)
    }

    pub fn apply(&mut self, catalog: &Catalog, batch: &Batch) -> Result<Receipt> {
        self.apply_to(catalog, batch, None)
    }

    fn apply_to(
        &mut self,
        catalog: &Catalog,
        batch: &Batch,
        deck: Option<DeckTarget<'_>>,
    ) -> Result<Receipt> {
        let tx = self
            .0
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let receipt = Self::write_batch(&tx, catalog, batch, deck)?;
        tx.commit()?;
        Ok(receipt)
    }

    fn write_batch(
        tx: &rusqlite::Transaction<'_>,
        catalog: &Catalog,
        batch: &Batch,
        deck: Option<DeckTarget<'_>>,
    ) -> Result<Receipt> {
        ensure!(
            batch.set == catalog.code
                && !batch.entries.is_empty()
                && batch.entries.len() <= MAX_BATCH,
            "invalid batch"
        );
        let hash = Self::addition_hash(batch, deck)?;
        let id = batch.id.to_string();
        if Self::has_receipt(tx, &id, &hash)? {
            return Ok(Receipt::Duplicate);
        }
        let deck = deck.map(|target| target.resolve(tx)).transpose()?;
        for item in &batch.entries {
            let p = catalog
                .printing(&item.printing_id)
                .context("unknown printing")?;
            ensure!(p.finishes.contains(&item.finish), "finish not available");
            Self::write_entry(tx, item, deck)?;
        }
        Self::record_receipt(tx, &id, &hash)?;
        Ok(Receipt::Added)
    }

    fn addition_hash(
        payload: impl serde::Serialize,
        deck: Option<DeckTarget<'_>>,
    ) -> Result<[u8; 32]> {
        // Keep pre-upgrade receipts valid for untagged adds, including Android batches.
        let raw = match deck {
            None => serde_json::to_vec(&payload)?,
            Some(deck) => serde_json::to_vec(&("deck-target", deck.receipt_key()?, payload))?,
        };
        Ok(Sha256::digest(raw).into())
    }

    fn has_receipt(conn: &Connection, id: &str, hash: &[u8]) -> Result<bool> {
        let prior: Option<Vec<u8>> = conn
            .query_row("SELECT hash FROM receipts WHERE id=?", [id], |r| r.get(0))
            .optional()?;
        if let Some(prior) = prior {
            ensure!(prior == hash, "batch identifier already used");
            return Ok(true);
        }
        Ok(false)
    }

    fn record_receipt(conn: &Connection, id: &str, hash: &[u8]) -> Result<()> {
        conn.execute("INSERT INTO receipts VALUES(?,?)", params![id, hash])?;
        Ok(())
    }

    fn write_entry(conn: &Connection, item: &Entry, deck: Option<Uuid>) -> Result<()> {
        let language = language_key(&item.language).context("invalid language")?;
        ensure!(
            (1..=MAX_QUANTITY).contains(&item.quantity),
            "invalid quantity"
        );
        conn.execute(
            "INSERT INTO inventory VALUES(?,?,?,?) ON CONFLICT(printing_id,language,finish)
             DO UPDATE SET quantity=inventory.quantity+excluded.quantity",
            params![item.printing_id, language, item.finish, item.quantity],
        )?;
        if let Some(deck) = deck {
            decks::attach(conn, deck, &item.printing_id, &language, &item.finish)?;
        }
        Ok(())
    }

    pub fn reserve_price_sync(&mut self, now: i64, mode: PriceSync) -> Result<bool> {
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
        let retry = get("price-retry-not-before")?.and_then(|s| s.parse::<i64>().ok());
        if retry.is_some_and(|retry| now < retry) {
            return Ok(false);
        }
        let interval = match mode {
            PriceSync::Automatic => DAY,
            PriceSync::Manual => MANUAL_PRICE_INTERVAL,
        };
        let last = get("last-price-attempt")?.and_then(|s| s.parse::<i64>().ok());
        if last.is_some_and(|last| now.saturating_sub(last) < interval) {
            return Ok(false);
        }
        tx.execute("INSERT INTO settings VALUES('last-price-attempt',?) ON CONFLICT(key) DO UPDATE SET value=excluded.value", [now.to_string()])?;
        tx.commit()?;
        Ok(true)
    }

    pub fn save_prices(&mut self, new: &crate::sources::PriceSnapshot) -> Result<()> {
        let tx = self.0.transaction()?;
        Self::replace_price_guide(&tx, new, None)?;
        tx.commit()?;
        Ok(())
    }

    pub fn finish_price_sync(
        &mut self,
        new: &crate::sources::PriceSnapshot,
        etag: Option<&str>,
    ) -> Result<Option<SavedPrices>> {
        let tx = self
            .0
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let enabled: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM settings WHERE key='price-sync' AND value='on')",
            [],
            |r| r.get(0),
        )?;
        if !enabled {
            return Ok(None);
        }
        Self::replace_price_guide(&tx, new, etag)?;
        tx.commit()?;
        self.prices().map(Some)
    }

    fn replace_price_guide(
        tx: &rusqlite::Transaction<'_>,
        new: &crate::sources::PriceSnapshot,
        etag: Option<&str>,
    ) -> Result<()> {
        ensure!(!new.quotes.is_empty(), "price guide contains no quotes");
        // Only the active guide is used. Keep one snapshot even when the price
        // guide includes products not in the local collection yet.
        tx.execute("DELETE FROM quotes", [])?;
        {
            let mut insert = tx.prepare("INSERT OR REPLACE INTO quotes VALUES(?,?,?,?)")?;
            for q in &new.quotes {
                insert.execute(params![q.id, q.finish, new.date, q.cents])?;
            }
        }
        tx.execute("INSERT INTO settings VALUES('last-price-guide',?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            [&new.date])?;
        if let Some(etag) = etag {
            tx.execute("INSERT INTO settings VALUES('price-guide-etag',?) ON CONFLICT(key) DO UPDATE SET value=excluded.value", [etag])?;
        } else {
            tx.execute("DELETE FROM settings WHERE key='price-guide-etag'", [])?;
        }
        Ok(())
    }

    pub fn prices(&self) -> Result<SavedPrices> {
        let Some(date) = self.setting("last-price-guide")? else {
            return Ok(Default::default());
        };
        let mut query = self
            .0
            .prepare("SELECT product_id,finish,cents FROM quotes WHERE recorded_at=?")?;
        let mut rows = query.query([&date])?;
        let mut products = HashMap::<u64, ProductPrices>::new();
        while let Some(row) = rows.next()? {
            let finish = row.get_ref(1)?.as_str()?;
            let prices = products.entry(row.get(0)?).or_default();
            match finish {
                "nonfoil" => prices.nonfoil = Some(row.get(2)?),
                "foil" => prices.foil = Some(row.get(2)?),
                _ => {}
            }
        }
        Ok(SavedPrices { date, products })
    }
}

pub fn progress(catalog: &Catalog, entries: &[Entry]) -> (usize, usize) {
    crate::album::set_progress(catalog, &crate::album::owned_by_number(catalog, entries))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::fixture::catalog;

    #[test]
    fn deck_migration_preserves_pre_deck_inventory_and_receipts() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("collection.sqlite3");
        let catalog = catalog();
        let batch = Batch {
            id: Uuid::new_v4(),
            set: catalog.code.clone(),
            entries: vec![Entry {
                printing_id: "en-47a".into(),
                language: "en".into(),
                finish: "nonfoil".into(),
                quantity: 3,
            }],
        };
        let pre_deck = Store::open(&path)?;
        pre_deck.save_catalog(&catalog)?;
        pre_deck.0.execute_batch(
            "DROP TABLE deck_members; DROP TABLE decks;
             INSERT INTO inventory VALUES('en-47a','en','nonfoil',3);",
        )?;
        let legacy_hash = Sha256::digest(serde_json::to_vec(&batch)?);
        pre_deck.0.execute(
            "INSERT INTO receipts VALUES(?,?)",
            params![batch.id.to_string(), &legacy_hash[..]],
        )?;
        let dates = pre_deck.latest_finish_additions()?;
        drop(pre_deck);
        let mut upgraded = Store::open(&path)?;
        assert!(upgraded.decks()?.is_empty());
        assert_eq!(upgraded.copies()?, batch.entries);
        assert_eq!(upgraded.latest_finish_additions()?, dates);
        assert_eq!(upgraded.apply(&catalog, &batch)?, Receipt::Duplicate);
        assert_eq!(upgraded.copies()?, batch.entries);
        let deck = upgraded.create_deck("Removed")?;
        upgraded.edit_deck(deck.id, &DeckEdit::Delete)?;
        let new_batch = Batch {
            id: Uuid::new_v4(),
            ..batch.clone()
        };
        assert!(
            upgraded
                .apply_album_batch_to(&catalog, new_batch, Some(DeckTarget::Existing(deck.id)))
                .is_err()
        );
        assert_eq!(upgraded.copies()?, batch.entries);
        assert!(upgraded.decks()?.is_empty());
        Ok(())
    }

    #[test]
    fn dates_only_record_committed_additions_and_preserve_legacy_copies() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("collection.sqlite3");
        let legacy = Store::connect(&path, OpenFlags::default())?;
        legacy.execute_batch(
            "CREATE TABLE inventory(
                printing_id TEXT NOT NULL, language TEXT NOT NULL, finish TEXT NOT NULL,
                quantity INTEGER NOT NULL CHECK(quantity BETWEEN 1 AND 1000000),
                PRIMARY KEY(printing_id,language,finish));
             INSERT INTO inventory VALUES('en-47a','en','nonfoil',2);",
        )?;
        let mut store = Store::open(&path)?;
        let [legacy_copy] = store.copies()?.try_into().ok().context("legacy copy")?;
        let legacy_copy: Entry = legacy_copy;
        assert_eq!(legacy_copy.quantity, 2);
        assert!(store.latest_additions()?.is_empty());
        store.adjust_quantity(&legacy_copy, false)?;
        assert!(store.latest_additions()?.is_empty());

        let mut batch = Batch {
            id: uuid::Uuid::new_v4(),
            set: "demo".into(),
            entries: vec![
                Entry {
                    printing_id: "de-47a".into(),
                    language: "de".into(),
                    finish: "foil".into(),
                    quantity: 2,
                },
                Entry {
                    printing_id: "not-cached".into(),
                    ..legacy_copy.clone()
                },
            ],
        };
        assert!(store.apply(&catalog(), &batch).is_err());
        assert!(store.latest_additions()?.is_empty());
        batch.entries.pop();
        assert_eq!(store.apply(&catalog(), &batch)?, Receipt::Added);
        assert!(
            store
                .latest_additions()?
                .get("de-47a")
                .is_some_and(|&date| date > 0)
        );
        legacy.execute("UPDATE inventory_dates SET last_added_at=1", [])?;
        assert_eq!(store.apply(&catalog(), &batch)?, Receipt::Duplicate);
        let copy = batch.entries.first().context("date test copy")?;
        store.adjust_quantity(copy, false)?;
        assert_eq!(store.latest_additions()?.get("de-47a"), Some(&1));
        store.adjust_quantity(copy, true)?;
        assert!(
            store
                .latest_additions()?
                .get("de-47a")
                .is_some_and(|&date| date > 1)
        );
        store.adjust_quantity(copy, false)?;
        store.adjust_quantity(copy, false)?;
        assert!(store.latest_additions()?.is_empty());

        // The pre-upgrade writer's positional INSERT still works and is dated.
        legacy.execute("INSERT INTO inventory VALUES('ja-47a','ja','foil',1)", [])?;
        let reopened = Store::open(&path)?;
        let dates = reopened.latest_additions()?;
        assert!(dates.get("ja-47a").is_some_and(|&date| date > 0));
        assert!(!dates.contains_key("en-47a"));
        assert_eq!(reopened.copies()?.len(), 2);
        Ok(())
    }

    #[test]
    fn manual_add_reuses_exact_cached_printing_and_keeps_unconfirmed_numbers_out_of_progress()
    -> Result<()> {
        use crate::catalog::ManualFinish;

        let dir = tempfile::tempdir()?;
        let mut store = Store::open(&dir.path().join("collection.sqlite3"))?;
        let official = catalog();
        let cached = official.printing("de-47a").context("fixture")?;
        store.save_catalog(&official)?;
        let reviewed = ManualCard {
            name: cached.display_name().into(),
            set: Some(official.code.clone()),
            collector_number: Some("#047a".into()),
            language: cached.lang.clone(),
            finish: ManualFinish::Foil,
            quantity: 1,
            ..ManualCard::default()
        };
        let unconfirmed = ManualCard {
            name: "Out of Catalog".into(),
            collector_number: Some("999".into()),
            ..reviewed.clone()
        };
        store.add_manual_cards(uuid::Uuid::new_v4(), &[reviewed, unconfirmed.clone()])?;
        store.add_manual_cards(
            uuid::Uuid::new_v4(),
            &[ManualCard {
                finish: ManualFinish::Etched,
                ..unconfirmed
            }],
        )?;
        let current = store.catalog()?.context("local catalog")?;
        let copies = store.copies()?;
        assert!(copies.iter().any(|entry| entry.printing_id == cached.id));
        let manual: Vec<_> = current.printings.iter().filter(|p| p.is_manual()).collect();
        let [printing] = manual.as_slice() else {
            anyhow::bail!("one manual printing expected")
        };
        assert_eq!(printing.finishes, ["foil", "etched"]);
        assert_eq!(progress(&current, &copies), (1, 2));
        Ok(())
    }

    #[test]
    fn adding_another_set_keeps_legacy_copies_and_upgrading_the_cache_keeps_new_copies()
    -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("collection.sqlite3");
        let mut store = Store::open(&path)?;
        let legacy = catalog();
        store.save_catalog(&legacy)?;
        let owned = Entry {
            printing_id: "en-47a".into(),
            language: "en".into(),
            finish: "nonfoil".into(),
            quantity: 3,
        };
        let legacy_batch = Batch {
            id: uuid::Uuid::new_v4(),
            set: legacy.code.clone(),
            entries: vec![owned.clone()],
        };
        store.apply(&legacy, &legacy_batch)?;
        let mut p = legacy.printing("de-47a").context("fixture")?.clone();
        p.set = "new".into();
        p.id = "new-de".into();
        let card = CardMatch {
            printing: p,
            set_name: "New Set".into(),
        };
        let mut entry = Entry {
            printing_id: card.printing.id.clone(),
            language: "de".into(),
            finish: "foil".into(),
            quantity: 0,
        };
        let batch_id = uuid::Uuid::new_v4();
        assert!(store.add_printing(&card, batch_id, entry.clone()).is_err());
        assert!(store.set_catalog("new")?.is_none());
        assert_eq!(store.copies()?, std::slice::from_ref(&owned));
        entry.quantity = 2;
        assert_eq!(
            store.add_printing(&card, batch_id, entry.clone())?,
            Receipt::Added
        );
        assert!(!store.set_catalog("new")?.context("partial set")?.complete);
        let mut fetched_printing = card.printing.clone();
        fetched_printing.id = "new-en".into();
        fetched_printing.lang = "en".into();
        store.cache_full_set(Catalog {
            code: "new".into(),
            name: card.set_name.clone(),
            release_year: None,
            printings: vec![fetched_printing],
        })?;
        let mut reopened = Store::open(&path)?;
        let complete = reopened.set_catalog("new")?.context("complete set")?;
        assert!(complete.complete);
        assert!(complete.catalog.printing("new-de").is_some());
        assert!(complete.catalog.printing("new-en").is_some());
        assert_eq!(reopened.catalog()?, Some(legacy.clone()));
        assert_eq!(reopened.apply(&legacy, &legacy_batch)?, Receipt::Duplicate);
        assert_eq!(
            reopened.add_printing(&card, batch_id, entry.clone())?,
            Receipt::Duplicate
        );
        let inventory = reopened.copies()?;
        assert_eq!(inventory.len(), 2);
        assert!(inventory.contains(&owned));
        assert!(inventory.contains(&entry));
        Ok(())
    }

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
            p.artists.clear();
            p.release_year = None;
        }
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("collection.sqlite3");
        let mut store = Store::open(&path)?;
        let legacy_json = serde_json::to_string(&old)?;
        assert!(
            !legacy_json.contains("rarity")
                && !legacy_json.contains("card_types")
                && !legacy_json.contains("oracle_text")
                && !legacy_json.contains("artists")
                && !legacy_json.contains("release_year")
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
        let result = store.refresh_card_details(&fresh)?;
        assert!(result.conflicts.is_empty());
        let refreshed = result.catalog;
        assert_eq!(refreshed.printings.len(), old.printings.len());
        let en = refreshed.printing("en-47a").unwrap();
        assert_eq!(en.rarity, Some(Rarity::Uncommon));
        assert_eq!(en.card_types, vec![CardType::Artifact, CardType::Creature]);
        assert!(en.image.is_none());
        assert_eq!(en.oracle_text, fresh.printings[0].oracle_text);
        assert!(en.oracle_text.is_some());
        assert_eq!(en.artists, fresh.printings[0].artists);
        assert_eq!(en.release_year, Some(2001));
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
    fn set_year_survives_reopen_and_a_reload_without_set_metadata() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("collection.sqlite3");
        let mut store = Store::open(&path)?;
        let old = catalog();
        store.save_catalog(&old)?;
        assert!(store.fill_set_year(&old.code, 1996)?);
        assert!(!store.fill_set_year(&old.code, 2001)?);
        store.cache_full_set(old.clone())?;
        let reopened = Store::open(&path)?.catalog()?.context("saved set")?;
        assert_eq!(reopened.release_year, Some(1996));
        assert_eq!(reopened.printings, old.printings);
        Ok(())
    }

    #[test]
    fn classification_refresh_fills_gaps_and_reviews_saved_differences() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("collection.sqlite3");
        let mut store = Store::open(&path)?;
        let mut saved = catalog();
        saved.printings[0].classification = serde_json::from_value(serde_json::json!({
            "keywords": ["Flying"],
            "faces": [{"name": "First", "types": {
                "type_line": "Creature — Wizard", "supertypes": [], "subtypes": ["Wizard"]
            }}],
            "treatment": {"full_art": false, "frame_effects": ["showcase"]},
        }))?;
        store.save_catalog(&saved)?;
        let mut newer = saved.clone();
        newer.printings[0].classification = serde_json::from_value(serde_json::json!({
            "mana_value": 2,
            "keywords": ["Crew"],
            "faces": [{"name": "First", "mana_value": 2}],
            "treatment": {"full_art": true, "border_color": "borderless"},
        }))?;
        let review = store.refresh_card_details(&newer)?;
        let cached = &review.catalog.printings[0].classification;
        assert_eq!(
            cached
                .mana_value
                .as_ref()
                .and_then(serde_json::Number::as_u64),
            Some(2)
        );
        assert_eq!(cached.keywords, Some(vec!["Flying".into()]));
        assert_eq!(cached.treatment.full_art, Some(false));
        let face = cached
            .faces
            .as_ref()
            .and_then(|faces| faces.first())
            .context("classified face")?;
        assert_eq!(
            face.mana_value
                .as_ref()
                .and_then(serde_json::Number::as_u64),
            Some(2)
        );
        assert!(face.types.is_some());
        assert_eq!(
            review.conflicts[0].fields,
            [DetailField::Keywords, DetailField::PrintTreatment]
        );
        let confirmed = store.replace_card_details(&newer, &review.conflicts)?;
        let cached = &confirmed.catalog.printings[0].classification;
        assert!(confirmed.conflicts.is_empty());
        assert_eq!(cached.keywords, Some(vec!["Crew".into()]));
        assert_eq!(cached.treatment.full_art, Some(true));
        assert_eq!(
            cached.treatment.frame_effects,
            Some(vec!["showcase".into()])
        );
        assert_eq!(cached.treatment.border_color.as_deref(), Some("borderless"));
        assert_eq!(Store::open(&path)?.catalog()?, Some(confirmed.catalog));
        Ok(())
    }

    #[test]
    fn refresh_caches_new_mana_costs_but_reviews_differences() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("collection.sqlite3");
        let mut store = Store::open(&path)?;
        let mut imported = catalog();
        store.save_catalog(&imported)?;
        imported.printings[0].mana_costs = Some(vec!["{0}".into()]);
        imported.printings[1].mana_costs = Some(vec![String::new()]);
        assert!(store.refresh_card_details(&imported)?.conflicts.is_empty());

        let cached = Store::open(&path)?.catalog()?.context("saved costs")?;
        assert_eq!(
            cached.printings[0].mana_costs,
            imported.printings[0].mana_costs
        );
        assert_eq!(
            cached.printings[1].mana_costs,
            imported.printings[1].mana_costs
        );
        imported.printings[0].mana_costs = None;
        imported.printings[1].mana_costs = Some(vec!["{2}".into()]);
        let review = store.refresh_card_details(&imported)?;
        assert_eq!(review.catalog, cached);
        assert_eq!(review.conflicts.len(), 1);
        assert_eq!(review.conflicts[0].fields, [DetailField::ManaCosts]);
        let replaced = store.replace_card_details(&imported, &review.conflicts)?;
        assert_eq!(
            replaced.catalog.printings[0].mana_costs,
            cached.printings[0].mana_costs
        );
        assert_eq!(
            replaced.catalog.printings[1].mana_costs,
            imported.printings[1].mana_costs
        );
        Ok(())
    }

    #[test]
    fn refresh_fills_gaps_but_requires_current_review_to_replace_saved_details() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("collection.sqlite3");
        let mut store = Store::open(&path)?;
        let mut cached = catalog();
        cached.printings[0].artists.clear();
        store.cache_full_set(cached.clone())?;
        store.set_faction_label(&cached.code, "47a", "Custom label")?;

        let mut fetched = catalog();
        fetched.printings.truncate(1);
        fetched.printings[0].release_year = Some(2002);
        fetched.printings[0].oracle_text = Some(vec![]);
        fetched.printings[0].colors = None;
        let review = store.refresh_card_details(&fetched)?;
        let after_fill = Store::open(&path)?.catalog()?.context("saved catalog")?;
        let card = after_fill
            .printing("en-47a")
            .context("refreshed printing")?;
        assert_eq!(card.artists, fetched.printings[0].artists);
        assert_eq!(card.release_year, Some(2001));
        assert_eq!(card.oracle_text, cached.printings[0].oracle_text);
        assert_eq!(card.colors, Some(vec![]));
        assert_eq!(review.conflicts.len(), 1);
        assert_eq!(
            review.conflicts[0].fields,
            [DetailField::ReleaseYear, DetailField::OracleText]
        );

        let mut newer_source = fetched.clone();
        newer_source.printings[0].release_year = Some(2004);
        let unreviewed = store.replace_card_details(&newer_source, &review.conflicts)?;
        assert!(!unreviewed.changed);
        assert_eq!(unreviewed.catalog.printings[0].release_year, Some(2001));
        assert_eq!(unreviewed.conflicts[0].proposed.release_year, Some(2004));

        // A second local process updates a detail before the first approval.
        let mut other = Store::open(&path)?;
        let mut later = after_fill;
        later.printings[0].release_year = Some(2003);
        other.cache_full_set(later)?;
        let stale = store.replace_card_details(&fetched, &review.conflicts)?;
        assert!(!stale.changed);
        assert_eq!(stale.conflicts[0].previous.release_year, Some(2003));
        assert_eq!(
            stale.catalog.printings[0].oracle_text,
            cached.printings[0].oracle_text
        );

        let confirmed = store.replace_card_details(&fetched, &stale.conflicts)?;
        assert!(confirmed.conflicts.is_empty());
        assert_eq!(confirmed.catalog.printings[0].release_year, Some(2002));
        assert_eq!(confirmed.catalog.printings[0].oracle_text, Some(vec![]));
        assert_eq!(confirmed.catalog.printings[0].colors, Some(vec![]));
        assert_eq!(confirmed.catalog.printings[1..], cached.printings[1..]);
        assert_eq!(
            store
                .faction_labels(&cached.code)?
                .get("47a")
                .map(String::as_str),
            Some("Custom label")
        );

        let repeated = store.refresh_card_details(&fetched)?;
        assert!(!repeated.changed);
        assert!(repeated.conflicts.is_empty());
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
    fn refresh_retains_one_guide_and_preserves_quotes_on_failed_or_disabled_sync() -> Result<()> {
        use crate::sources::{PriceSnapshot, Quote};

        let mut db = Store::open(Path::new(":memory:"))?;
        db.save_prices(&PriceSnapshot {
            date: "2001-01-01".into(),
            quotes: vec![Quote {
                id: 12,
                finish: "nonfoil",
                cents: 100,
            }],
        })?;
        let fresh = PriceSnapshot {
            date: "2001-01-02".into(),
            quotes: vec![
                Quote {
                    id: 23,
                    finish: "nonfoil",
                    cents: 250,
                },
                Quote {
                    id: 23,
                    finish: "foil",
                    cents: 500,
                },
            ],
        };
        assert!(db.finish_price_sync(&fresh, Some("\"fresh\""))?.is_none());
        db.set_setting("price-sync", "on")?;
        let mut invalid = fresh.clone();
        invalid.quotes[1].cents = 0;
        assert!(db.finish_price_sync(&invalid, Some("\"bad\"")).is_err());
        assert!(db.setting("price-guide-etag")?.is_none());
        assert_eq!(db.prices()?.quote(12, "nonfoil"), Some((100, "2001-01-01")));
        let saved = db
            .finish_price_sync(&fresh, Some("\"fresh\""))?
            .context("saved guide")?;
        assert_eq!(
            db.setting("price-guide-etag")?.as_deref(),
            Some("\"fresh\"")
        );
        assert_eq!(saved.quote(23, "nonfoil"), Some((250, "2001-01-02")));
        assert_eq!(saved.quote(23, "foil"), Some((500, "2001-01-02")));
        assert_eq!(saved.quote(23, "etched"), None);
        assert_eq!(saved.quote(12, "nonfoil"), None);
        assert_eq!(
            db.0.query_row("SELECT COUNT(*) FROM quotes", [], |r| r.get::<_, u32>(0))?,
            2
        );
        Ok(())
    }

    #[test]
    fn price_sync_is_opt_in_and_attempts_are_durable() -> Result<()> {
        let mut db = Store::open(Path::new(":memory:"))?;
        assert!(!db.reserve_price_sync(0, PriceSync::Automatic)?);
        db.set_setting("price-sync", "on")?;
        assert!(db.reserve_price_sync(0, PriceSync::Automatic)?);
        assert!(!db.reserve_price_sync(86_399, PriceSync::Automatic)?);
        assert!(db.reserve_price_sync(86_400, PriceSync::Automatic)?);
        db.set_setting("price-sync", "off")?;
        assert!(!db.reserve_price_sync(i64::MAX, PriceSync::Automatic)?);
        Ok(())
    }

    #[test]
    fn manual_price_checks_can_retry_today_but_respect_spacing_and_server_delays() -> Result<()> {
        let mut db = Store::open(Path::new(":memory:"))?;
        assert!(!db.reserve_price_sync(0, PriceSync::Manual)?);
        db.set_setting("price-sync", "on")?;
        assert!(db.reserve_price_sync(0, PriceSync::Automatic)?);
        assert!(!db.reserve_price_sync(59, PriceSync::Manual)?);
        assert!(db.reserve_price_sync(60, PriceSync::Manual)?);
        assert!(!db.reserve_price_sync(120, PriceSync::Automatic)?);
        db.set_setting("price-retry-not-before", "600")?;
        assert!(!db.reserve_price_sync(599, PriceSync::Manual)?);
        assert!(db.reserve_price_sync(600, PriceSync::Manual)?);
        Ok(())
    }
}
