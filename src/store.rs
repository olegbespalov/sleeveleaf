use crate::{
    album::FinishDates,
    catalog::{
        Batch, CardClassification, Catalog, Entry, GalleryMetadata, ManualCard, NumberedEntry,
        Printing, language_key, normalize, number_key,
    },
    collection_csv::{CollectionCsv, CsvError},
    decks::{self, Deck, DeckContents, DeckEdit, DeckName, DeckTarget},
    pricing::PriceSource,
    sources::CardMatch,
};
use anyhow::{Context, Result, ensure};
use rayon::prelude::*;
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use sha2::{Digest, Sha256};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::Duration;
use uuid::Uuid;

pub mod activity;
pub mod backup;
mod collection_export;
mod schema;
mod startup;
pub mod storage;
mod sync;
mod sync_edits;

use storage::{StorageKey, StorageLocations, parse_location};

use activity::{AdditionSource, Recorder};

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

pub struct Store(Connection, AdditionSource);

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
    source: PriceSource,
    date: String,
    products: HashMap<u64, ProductPrices>,
    printings: HashMap<Uuid, ProductPrices>,
}

#[derive(Clone, Debug, Default)]
struct ProductPrices {
    nonfoil: Option<i64>,
    foil: Option<i64>,
    etched: Option<i64>,
}

impl ProductPrices {
    fn set(&mut self, finish: &str, cents: i64) {
        match finish {
            "nonfoil" => self.nonfoil = Some(cents),
            "foil" => self.foil = Some(cents),
            "etched" => self.etched = Some(cents),
            _ => {}
        }
    }

    fn get(&self, finish: &str) -> Option<i64> {
        match finish {
            "nonfoil" => self.nonfoil,
            "foil" => self.foil,
            "etched" => self.etched,
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Default)]
pub struct PriceTotals {
    cents: u128,
    priced: u64,
    pub total: u64,
}

impl PriceTotals {
    pub(crate) fn estimated_cents(&self) -> Option<u128> {
        (self.priced > 0).then_some(self.cents)
    }

    fn add_copies(&mut self, quantity: u32, unit_cents: Option<i64>) {
        let quantity = u64::from(quantity);
        self.total += quantity;
        if let Some(unit) = unit_cents.and_then(|cents| u128::try_from(cents).ok()) {
            self.cents += unit * u128::from(quantity);
            self.priced += quantity;
        }
    }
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
    pub fn empty(source: PriceSource) -> Self {
        Self {
            source,
            ..Self::default()
        }
    }

    pub fn source(&self) -> PriceSource {
        self.source
    }

    fn tally(&self, totals: &mut PriceTotals, copy: &Entry, printing: Option<&Printing>) {
        totals.add_copies(
            copy.quantity,
            printing.and_then(|p| self.finish_cents(p, &copy.finish)),
        );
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
        totals.estimated_cents().map(|cents| ValueEstimate {
            amount: format!("{}.{:02}", cents / 100, cents % 100),
            currency: self.source.currency(),
            date: &self.date,
            priced_copies: totals.priced,
            total_copies: totals.total,
        })
    }

    pub fn finish_cents(&self, printing: &Printing, finish: &str) -> Option<i64> {
        self.printing_quote(printing, finish)
            .map(|(cents, _)| cents)
    }

    pub fn printing_quote(&self, printing: &Printing, finish: &str) -> Option<(i64, &str)> {
        if printing.is_manual() || !self.source.supports_finish(finish) {
            return None;
        }
        match self.source {
            PriceSource::Cardmarket => self.quote(printing.marketplace_id?, finish),
            PriceSource::Scryfall => {
                let id = Uuid::parse_str(&printing.id).ok()?;
                Some((self.printings.get(&id)?.get(finish)?, &self.date))
            }
        }
    }

    pub fn quote(&self, product: u64, finish: &str) -> Option<(i64, &str)> {
        Some((self.products.get(&product)?.get(finish)?, &self.date))
    }
}

#[derive(Clone, Debug)]
pub struct SavedSet {
    pub catalog: Catalog,
    pub complete: bool,
}

pub struct DesktopSnapshot {
    pub sets: Vec<SavedSet>,
    pub set_numbers: HashMap<String, HashSet<String>>,
    pub inventory: DesktopInventory,
}

pub struct DesktopInventory {
    pub copies: Vec<Entry>,
    pub decks: Vec<DeckContents>,
    pub dates: FinishDates,
    pub factions: crate::album::FactionOverrides,
    pub locations: StorageLocations,
}

pub enum DesktopCatalogs {
    All {
        sets: Vec<SavedSet>,
        deferred: HashSet<String>,
        set_numbers: HashMap<String, HashSet<String>>,
    },
    Updated {
        set: SavedSet,
        numbers: Option<HashSet<String>>,
    },
    Unchanged,
}

pub struct DesktopUpdate {
    pub data_version: i64,
    pub catalogs: DesktopCatalogs,
    pub inventory: DesktopInventory,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DetailField {
    Artists,
    ReleaseYear,
    OracleText,
    ManaCosts,
    OracleIdentity,
    RelatedParts,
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

#[derive(Clone, Copy, Default)]
enum MergeMode {
    #[default]
    Fill,
    Review,
    Replace,
}

#[derive(Default)]
struct DetailMerge {
    mode: MergeMode,
    available: bool,
    changed: bool,
    conflicts: Vec<DetailField>,
}

impl DetailMerge {
    fn new(mode: MergeMode) -> Self {
        Self {
            mode,
            ..Self::default()
        }
    }

    fn field<T: Clone + Eq>(
        &mut self,
        old: &mut T,
        new: &T,
        missing: impl Fn(&T) -> bool,
        kind: DetailField,
    ) {
        if missing(new) {
            return;
        }
        self.available = true;
        if old != new {
            if matches!(self.mode, MergeMode::Replace) || missing(old) {
                old.clone_from(new);
                self.changed = true;
            } else if matches!(self.mode, MergeMode::Review) && !self.conflicts.contains(&kind) {
                self.conflicts.push(kind);
            }
        }
    }

    fn gallery(
        &mut self,
        old: &mut Printing,
        costs: &Option<Vec<String>>,
        classification: &CardClassification,
        related_parts: &Option<Vec<crate::catalog::RelatedPart>>,
    ) {
        self.field(
            &mut old.mana_costs,
            costs,
            Option::is_none,
            DetailField::ManaCosts,
        );
        self.classification(&mut old.classification, classification);
        self.field(
            &mut old.related_parts,
            related_parts,
            Option::is_none,
            DetailField::RelatedParts,
        );
    }

    fn printing(&mut self, old: &mut Printing, new: &Printing) {
        macro_rules! field {
            ($name:ident, $kind:ident, $missing:ident) => {
                self.field(
                    &mut old.$name,
                    &new.$name,
                    |value| value.$missing(),
                    DetailField::$kind,
                );
            };
        }
        field!(artists, Artists, is_empty);
        field!(release_year, ReleaseYear, is_none);
        field!(oracle_text, OracleText, is_none);
        field!(rarity, Rarity, is_none);
        field!(colors, Colors, is_none);
        field!(factions, Factions, is_empty);
        field!(card_types, CardTypes, is_empty);
        self.gallery(
            old,
            &new.mana_costs,
            &new.classification,
            &new.related_parts,
        );
    }

    fn classification(&mut self, old: &mut CardClassification, new: &CardClassification) {
        macro_rules! field {
            ($old:ident, $new:ident, $($name:ident).+, $kind:ident) => {
                self.field(
                    &mut $old.$($name).+, &$new.$($name).+, Option::is_none,
                    DetailField::$kind,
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
                    field!(saved, source, power, ClassifiedFaces);
                    field!(saved, source, toughness, ClassifiedFaces);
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

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let mut c = Self::connect(path, OpenFlags::default())?;
        schema::initialize(&mut c)?;
        Ok(Self(c, AdditionSource::Desktop))
    }

    pub fn open_existing(path: &Path, write: bool) -> Result<Self> {
        let mode = if write {
            OpenFlags::SQLITE_OPEN_READ_WRITE
        } else {
            OpenFlags::SQLITE_OPEN_READ_ONLY
        };
        let mut connection = Self::connect(path, mode | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
        if write {
            schema::initialize(&mut connection)?;
        }
        Ok(Self(connection, AdditionSource::Desktop))
    }

    pub(crate) fn with_addition_source(mut self, source: AdditionSource) -> Self {
        self.1 = source;
        self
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

    pub fn default_set_code(&self) -> Result<Option<String>> {
        Ok(self
            .0
            .query_row(
                "SELECT code FROM set_catalogs
                 ORDER BY code IS NOT (SELECT value FROM settings WHERE key='default-catalog'),
                          code = '', code
                 LIMIT 1",
                [],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub fn catalog(&self) -> Result<Option<Catalog>> {
        let Some(code) = self.default_set_code()? else {
            return Ok(None);
        };
        Ok(self.set_catalog(&code)?.map(|set| set.catalog))
    }

    fn read_set(conn: &Connection, code: &str) -> Result<Option<SavedSet>> {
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

    pub fn set_catalog(&self, code: &str) -> Result<Option<SavedSet>> {
        Self::read_set(&self.0, code)
    }

    pub fn sets(&self) -> Result<Vec<SavedSet>> {
        Self::decode_sets(&self.0, "SELECT body, complete FROM set_catalogs")
    }

    fn decode_sets(conn: &Connection, sql: &str) -> Result<Vec<SavedSet>> {
        let mut query = conn.prepare(sql)?;
        let mut sets = Vec::new();
        let mut rows = query.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, bool>(1)?))
        })?;
        // Keep SQLite on the snapshot thread. Bound the raw JSON held alongside
        // decoded catalogs, even when the collection spans hundreds of sets.
        loop {
            let batch = rows
                .by_ref()
                .take(24)
                .collect::<rusqlite::Result<Vec<_>>>()?;
            if batch.is_empty() {
                break;
            }
            let decoded = batch
                .into_par_iter()
                .map(|(body, complete)| {
                    Ok(SavedSet {
                        catalog: serde_json::from_str(&body)?,
                        complete,
                    })
                })
                .collect::<Result<Vec<_>>>()?;
            sets.extend(decoded);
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

    fn write_set(conn: &Connection, catalog: &Catalog, complete: bool) -> Result<()> {
        conn.execute(
            "INSERT INTO set_catalogs VALUES(?,?,?) ON CONFLICT(code)
             DO UPDATE SET body=excluded.body, complete=excluded.complete",
            params![catalog.code, serde_json::to_string(catalog)?, complete],
        )?;
        Ok(())
    }

    pub fn cache_full_set(&mut self, fetched: Catalog) -> Result<()> {
        self.cache_set(fetched, false)?;
        Ok(())
    }

    pub fn complete_owned_set(&mut self, fetched: Catalog) -> Result<bool> {
        self.cache_set(fetched, true)
    }

    fn cache_set(&mut self, mut fetched: Catalog, only_incomplete_owned: bool) -> Result<bool> {
        ensure!(!fetched.printings.is_empty(), "empty catalog");
        let tx = self
            .0
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let previous = Self::read_set(&tx, &fetched.code)?;
        if only_incomplete_owned {
            let Some(previous) = previous.as_ref().filter(|set| !set.complete) else {
                return Ok(false);
            };
            let copies = Self::read_copies(&tx)?;
            let owned = copies
                .iter()
                .map(|copy| copy.printing_id.as_str())
                .collect();
            if !previous.catalog.has_owned_printing(&owned) {
                return Ok(false);
            }
            // Count the source's paper numbers, not extra cached printings
            // retained below to keep existing inventory and metadata intact.
            let mut numbers: Vec<_> = fetched
                .printings
                .iter()
                .filter(|p| !p.is_manual() && !p.number.is_empty())
                .map(|p| p.number.as_str())
                .collect();
            numbers.sort_unstable();
            numbers.dedup();
            if !numbers.is_empty() {
                tx.execute(
                    "INSERT INTO set_numbers(code, body) VALUES(?1, ?2)
                     ON CONFLICT(code) DO UPDATE SET body=excluded.body",
                    params![fetched.code, serde_json::to_string(&numbers)?],
                )?;
            }
        }
        if let Some(previous) = previous {
            fetched.release_year = previous.catalog.release_year.or(fetched.release_year);
            let mut by_id: HashMap<_, _> = fetched
                .printings
                .iter_mut()
                .map(|p| (p.id.clone(), p))
                .collect();
            let mut cached_only = Vec::new();
            for mut old in previous.catalog.printings {
                if let Some(new) = by_id.get_mut(&old.id) {
                    if only_incomplete_owned {
                        DetailMerge::default().printing(&mut old, new);
                        old.marketplace_id = old.marketplace_id.or(new.marketplace_id);
                        old.printed_name = old.printed_name.or_else(|| new.printed_name.take());
                        old.image = old.image.or_else(|| new.image.take());
                        for finish in &new.finishes {
                            if !old.finishes.contains(finish) {
                                old.finishes.push(finish.clone());
                            }
                        }
                        **new = old;
                    } else {
                        DetailMerge::default().printing(new, &old);
                        new.marketplace_id = new.marketplace_id.or(old.marketplace_id);
                    }
                } else {
                    cached_only.push(old);
                }
            }
            fetched.printings.extend(cached_only);
        }
        Self::write_set(&tx, &fetched, true)?;
        tx.commit()?;
        Ok(true)
    }

    pub fn add_printing(
        &mut self,
        card: &CardMatch,
        id: uuid::Uuid,
        entry: Entry,
    ) -> Result<Receipt> {
        self.add_printing_to(card, id, entry, None, None)
    }

    pub fn add_printing_to(
        &mut self,
        card: &CardMatch,
        id: Uuid,
        entry: Entry,
        deck: Option<DeckTarget<'_>>,
        set_year: Option<u16>,
    ) -> Result<Receipt> {
        self.add_printing_at(card, id, entry, deck, set_year, "")
    }

    pub fn add_printing_at(
        &mut self,
        card: &CardMatch,
        id: Uuid,
        entry: Entry,
        deck: Option<DeckTarget<'_>>,
        set_year: Option<u16>,
        location: &str,
    ) -> Result<Receipt> {
        let location = parse_location(location)?;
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
        let mut changed = false;
        if set.catalog.name.is_empty() && !card.set_name.is_empty() {
            set.catalog.name.clone_from(&card.set_name);
            changed = true;
        }
        if set.catalog.release_year.is_none() && set_year.is_some() {
            set.catalog.release_year = set_year;
            changed = true;
        }
        if let Some(cached) = set.catalog.printings.iter_mut().find(|row| row.id == p.id) {
            let mut merge = DetailMerge::default();
            merge.gallery(cached, &p.mana_costs, &p.classification, &p.related_parts);
            changed |= merge.changed;
            if cached.marketplace_id.is_none() && p.marketplace_id.is_some() {
                cached.marketplace_id = p.marketplace_id;
                changed = true;
            }
        } else {
            set.catalog.printings.push(p.clone());
            changed = true;
        }
        let batch = Batch {
            id,
            set: p.set.clone(),
            entries: vec![entry],
        };
        if changed {
            Self::write_set(&tx, &set.catalog, set.complete)?;
        }
        let receipt = Self::write_batch(
            &tx,
            &set.catalog,
            Cow::Borrowed(&batch),
            deck,
            false,
            (self.1, location),
        )?;
        if receipt == Receipt::Added
            && let Some(location) = location
        {
            let item = batch.entries.first().context("missing printing entry")?;
            let language = language_key(&item.language).context("invalid language")?;
            storage::write_added_location(
                &tx,
                &set,
                &StorageKey::new(p, &language, &item.finish),
                location,
            )?;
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
        self.add_manual_cards_at(id, rows, deck, "")
    }

    pub fn add_manual_cards_at(
        &mut self,
        id: Uuid,
        rows: &[ManualCard],
        deck: Option<DeckTarget<'_>>,
        location: &str,
    ) -> Result<Receipt> {
        let location = parse_location(location)?;
        ensure!((1..=MAX_BATCH).contains(&rows.len()), "invalid batch");
        let id = id.to_string();
        let hash = match location {
            Some(location) => Self::addition_hash(("manual-cards-at", rows, location), deck)?,
            None => Self::addition_hash(("manual-cards", rows), deck)?,
        };
        let tx = self
            .0
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if Self::has_receipt(&tx, &id, &hash)? {
            return Ok(Receipt::Duplicate);
        }
        let deck = deck.map(|target| target.resolve(&tx)).transpose()?;
        let activity = Recorder::start(&tx, self.1)?;
        let mut sets = HashMap::new();
        for (index, row) in rows.iter().enumerate() {
            Self::prepare_manual_card(row)
                .and_then(|row| {
                    let key =
                        StorageKey::new(&row.printing, &row.entry.language, &row.entry.finish);
                    Self::write_manual_row(&activity, &mut sets, row, None, deck)?;
                    if let Some(location) = location {
                        let set = sets.get(key.set_code()).context("missing local set")?;
                        storage::write_added_location(&tx, set, &key, location)?;
                    }
                    Ok(())
                })
                .with_context(|| format!("manual row {}", index + 1))?;
        }
        for saved in sets.values() {
            Self::write_set(&tx, &saved.catalog, saved.complete)?;
        }
        Self::record_receipt(&tx, &id, &hash)?;
        activity.finish()?;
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
        let source = if self.1 == AdditionSource::Mcp {
            AdditionSource::McpCsv
        } else {
            AdditionSource::Csv
        };
        let activity = Recorder::start(&tx, source)?;
        let mut sets = HashMap::new();
        for row in csv.rows() {
            Self::write_manual_row(&activity, &mut sets, row.addition.clone(), row.id, None)
                .with_context(|| CsvError::Row(row.line))?;
        }
        for saved in sets.values() {
            Self::write_set(&tx, &saved.catalog, saved.complete)?;
        }
        Self::record_receipt(&tx, &id, &hash)?;
        activity.finish()?;
        tx.commit()?;
        Ok(Receipt::Added)
    }

    fn write_manual_row(
        activity: &Recorder<'_>,
        sets: &mut HashMap<String, SavedSet>,
        addition: ManualAddition,
        exact: Option<Uuid>,
        deck: Option<Uuid>,
    ) -> Result<()> {
        let entry = Self::stage_manual_row(activity.connection(), sets, addition, exact)?;
        Self::write_entry(activity, &entry, deck)
    }

    fn stage_manual_row(
        conn: &Connection,
        sets: &mut HashMap<String, SavedSet>,
        addition: ManualAddition,
        exact: Option<Uuid>,
    ) -> Result<Entry> {
        let ManualAddition {
            mut printing,
            mut entry,
            set_name,
        } = addition;
        if let std::collections::hash_map::Entry::Vacant(slot) = sets.entry(printing.set.clone()) {
            let saved = Self::read_set(conn, &printing.set)?.unwrap_or_else(|| SavedSet {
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
        Ok(entry)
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
                related_parts: None,
                artists: vec![],
                release_year: None,
            },
            entry,
            set_name,
        })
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
                if !printing.is_manual()
                    && let Some(details) = fields.printings.remove(&printing.id)
                {
                    let mut merge = DetailMerge::default();
                    merge.gallery(
                        printing,
                        &details.mana_costs,
                        &details.classification,
                        &details.related_parts,
                    );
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
                let mut merge = DetailMerge::new(MergeMode::Review);
                merge.printing(old, new);
                found |= merge.available;
                changed |= merge.changed;
                if !merge.conflicts.is_empty() {
                    conflicts.push(DetailConflict {
                        previous: old.clone(),
                        proposed: (*new).clone(),
                        fields: merge.conflicts,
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
                    DetailMerge::new(MergeMode::Replace).printing(old, new);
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

    // A group of reads can reuse the connection's active transaction, or
    // take a short snapshot when called on its own. No writes in the callback.
    pub(crate) fn read_snapshot<T>(&self, read: impl FnOnce(&Self) -> Result<T>) -> Result<T> {
        if !self.0.is_autocommit() {
            return read(self);
        }
        let tx = self.0.unchecked_transaction()?;
        let value = read(self)?;
        tx.commit()?;
        Ok(value)
    }

    pub fn desktop_snapshot(&self) -> Result<DesktopSnapshot> {
        self.read_snapshot(|db| {
            Ok(DesktopSnapshot {
                sets: db.sets()?,
                set_numbers: db.set_numbers()?,
                inventory: db.read_desktop_inventory()?,
            })
        })
    }

    /// Reuse desktop catalogs after a known local write. An external writer can
    /// change any catalog, including when it uses an older Sleeveleaf version.
    pub fn desktop_update(
        &self,
        cached_version: Option<i64>,
        changed_set: Option<&str>,
    ) -> Result<DesktopUpdate> {
        let version = self.data_version()?;
        if cached_version == Some(version) {
            let (catalogs, inventory) = self.read_snapshot(|db| {
                let catalogs = match changed_set {
                    Some(code) => {
                        let numbers: Option<String> = db
                            .0
                            .query_row("SELECT body FROM set_numbers WHERE code=?", [code], |row| {
                                row.get(0)
                            })
                            .optional()?;
                        DesktopCatalogs::Updated {
                            set: db.set_catalog(code)?.context("updated set is missing")?,
                            numbers: numbers.as_deref().map(serde_json::from_str).transpose()?,
                        }
                    }
                    None => DesktopCatalogs::Unchanged,
                };
                Ok((catalogs, db.read_desktop_inventory()?))
            })?;
            // Do not mix the cached catalogs with the new inventory if another
            // connection committed between the version check and the snapshot.
            if self.data_version()? == version {
                return Ok(DesktopUpdate {
                    data_version: version,
                    catalogs,
                    inventory,
                });
            }
        }
        let data_version = self.data_version()?;
        let DesktopSnapshot {
            sets,
            set_numbers,
            inventory,
        } = self.desktop_snapshot()?;
        // If a writer committed while the snapshot was being read, the next
        // poll can see its newer version and retry.
        Ok(DesktopUpdate {
            data_version,
            catalogs: DesktopCatalogs::All {
                sets,
                set_numbers,
                deferred: HashSet::new(),
            },
            inventory,
        })
    }

    fn read_desktop_inventory(&self) -> Result<DesktopInventory> {
        Ok(DesktopInventory {
            copies: self.copies()?,
            decks: self.decks()?,
            dates: self.latest_finish_additions()?,
            factions: self.all_faction_labels()?,
            locations: self.storage_locations()?,
        })
    }

    pub(crate) fn collection_snapshot(&self) -> Result<(Vec<SavedSet>, Vec<Entry>)> {
        self.read_snapshot(|db| Ok((db.sets()?, db.copies()?)))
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
        // Use the current row so a concurrent addition cannot be overwritten
        // by a quantity cached in the desktop.
        let tx = self
            .0
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let key = params![entry.printing_id, entry.language, entry.finish];
        if increase {
            if tx.query_row(
                "SELECT quantity<?4 FROM inventory WHERE printing_id=?1 AND language=?2 AND finish=?3",
                params![entry.printing_id, entry.language, entry.finish, MAX_QUANTITY],
                |row| row.get::<_, bool>(0),
            ).optional()? == Some(true) {
                let activity = Recorder::start(&tx, self.1)?;
                Self::write_entry(&activity, &Entry { quantity: 1, ..entry.clone() }, None)?;
                activity.finish()?;
            }
        } else {
            let removed = tx.execute(
                "DELETE FROM inventory WHERE printing_id=? AND language=? AND finish=? AND quantity=1",
                key,
            )?;
            if removed > 0 {
                storage::prune_locations(&tx)?;
            } else {
                tx.execute(
                    "UPDATE inventory SET quantity=quantity-1
                     WHERE printing_id=? AND language=? AND finish=?",
                    key,
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn apply_album_batch(&mut self, catalog: &Catalog, batch: Batch) -> Result<Receipt> {
        self.apply_album_batch_to(catalog, batch, None)
    }

    pub(crate) fn numbered_batch_hash(
        submitted: &[NumberedEntry],
        manual: &[ManualCard],
        deck: Option<DeckTarget<'_>>,
    ) -> Result<[u8; 32]> {
        if manual.is_empty() {
            // Existing numbered-only batches must keep their receipts after upgrade.
            Self::addition_hash(("numbered-cards", submitted), deck)
        } else {
            Self::addition_hash(("numbered-and-manual-cards", submitted, manual), deck)
        }
    }

    pub(crate) fn has_numbered_receipt(&self, id: Uuid, hash: &[u8; 32]) -> Result<bool> {
        Self::has_receipt(&self.0, &id.to_string(), hash)
    }

    /// Commit already resolved positions across sets and return their quantities
    /// in the same transaction. The receipt is bound to the original input.
    pub(crate) fn apply_numbered_batch(
        &mut self,
        id: Uuid,
        hash: &[u8; 32],
        positions: &[(String, Entry)],
        manual: Vec<ManualAddition>,
        deck: Option<DeckTarget<'_>>,
    ) -> Result<Option<Vec<u64>>> {
        let id = id.to_string();
        let tx = self
            .0
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if Self::has_receipt(&tx, &id, hash)? {
            return Ok(None);
        }
        let mut sets = HashMap::new();
        for (code, position) in positions {
            let saved = match sets.entry(code) {
                std::collections::hash_map::Entry::Occupied(slot) => slot.into_mut(),
                std::collections::hash_map::Entry::Vacant(slot) => {
                    slot.insert(Self::read_set(&tx, code)?.context("set is no longer cached")?)
                }
            };
            Self::validate_cached_entry(&saved.catalog, position)?;
        }
        let deck = deck.map(|target| target.resolve(&tx)).transpose()?;
        let activity = Recorder::start(&tx, self.1)?;
        for (_, position) in positions {
            Self::write_entry(&activity, position, deck)?;
        }
        let mut manual_sets = HashMap::new();
        for (index, row) in manual.into_iter().enumerate() {
            Self::write_manual_row(&activity, &mut manual_sets, row, None, deck)
                .with_context(|| format!("manual row {}", index + 1))?;
        }
        for saved in manual_sets.values() {
            Self::write_set(&tx, &saved.catalog, saved.complete)?;
        }
        let mut query = tx.prepare_cached(
            "SELECT quantity FROM inventory WHERE printing_id=? AND language=? AND finish=?",
        )?;
        let totals = positions
            .iter()
            .map(|(_, p)| {
                query.query_row(params![p.printing_id, p.language, p.finish], |r| r.get(0))
            })
            .collect::<rusqlite::Result<_>>()?;
        drop(query);
        Self::record_receipt(&tx, &id, hash)?;
        activity.finish()?;
        tx.commit()?;
        Ok(Some(totals))
    }

    pub fn apply_album_batch_to(
        &mut self,
        catalog: &Catalog,
        batch: Batch,
        deck: Option<DeckTarget<'_>>,
    ) -> Result<Receipt> {
        self.apply_to(catalog, Cow::Owned(batch), deck, true)
    }

    fn localize_batch(catalog: &Catalog, batch: &mut Batch) {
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
    }

    pub fn apply(&mut self, catalog: &Catalog, batch: &Batch) -> Result<Receipt> {
        self.apply_to(catalog, Cow::Borrowed(batch), None, false)
    }

    fn apply_to(
        &mut self,
        catalog: &Catalog,
        batch: Cow<'_, Batch>,
        deck: Option<DeckTarget<'_>>,
        localize: bool,
    ) -> Result<Receipt> {
        let tx = self
            .0
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let receipt = Self::write_batch(&tx, catalog, batch, deck, localize, (self.1, None))?;
        tx.commit()?;
        Ok(receipt)
    }

    fn write_batch(
        tx: &rusqlite::Transaction<'_>,
        catalog: &Catalog,
        mut batch: Cow<'_, Batch>,
        deck: Option<DeckTarget<'_>>,
        localize: bool,
        (source, location): (AdditionSource, Option<&str>),
    ) -> Result<Receipt> {
        ensure!(
            batch.set == catalog.code
                && !batch.entries.is_empty()
                && batch.entries.len() <= MAX_BATCH,
            "invalid batch"
        );
        let digest = match location {
            Some(location) => Self::addition_hash(("printing-at", batch.as_ref(), location), deck)?,
            None => Self::addition_hash(batch.as_ref(), deck)?,
        };
        // Distinguish request-based receipts from the 32-byte hashes used by
        // earlier builds. Exact batches (including Android) keep their format.
        let mut submitted = Vec::with_capacity(digest.len() + 1);
        if localize {
            submitted.push(1);
        }
        submitted.extend_from_slice(&digest);

        let id = batch.id.to_string();
        let prior = Self::receipt_hash(tx, &id)?;
        if let Some(prior) = prior.as_deref() {
            if prior == submitted || (localize && prior == digest) {
                return Ok(Receipt::Duplicate);
            }
            ensure!(
                localize && prior.len() == digest.len(),
                "batch identifier already used"
            );
        }
        if localize {
            Self::localize_batch(catalog, batch.to_mut());
        }
        if let Some(prior) = prior {
            // Older album receipts hashed the resolved positions; keep
            // accepting those retries while their resolution still matches.
            ensure!(
                prior == Self::addition_hash(batch.as_ref(), deck)?,
                "batch identifier already used"
            );
            return Ok(Receipt::Duplicate);
        }
        // A caller can hold the pre-restore catalog. Check the exact resolved
        // keys against the current cache while holding the inventory write lock.
        let current = Self::read_set(tx, &batch.set)?.context("set is no longer cached")?;
        let deck = deck.map(|target| target.resolve(tx)).transpose()?;
        let activity = Recorder::start(tx, source)?;
        for item in &batch.entries {
            Self::validate_cached_entry(catalog, item)?;
            Self::validate_cached_entry(&current.catalog, item)?;
            Self::write_entry(&activity, item, deck)?;
        }
        Self::record_receipt(tx, &id, &submitted)?;
        activity.finish()?;
        Ok(Receipt::Added)
    }

    fn validate_cached_entry(catalog: &Catalog, entry: &Entry) -> Result<()> {
        let printing = catalog
            .printing(&entry.printing_id)
            .context("unknown printing")?;
        ensure!(
            printing.finishes.contains(&entry.finish),
            "finish not available"
        );
        Ok(())
    }

    pub(crate) fn addition_hash(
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

    fn receipt_hash(conn: &Connection, id: &str) -> Result<Option<Vec<u8>>> {
        Ok(conn
            .query_row("SELECT hash FROM receipts WHERE id=?", [id], |r| r.get(0))
            .optional()?)
    }

    fn has_receipt(conn: &Connection, id: &str, hash: &[u8]) -> Result<bool> {
        if let Some(prior) = Self::receipt_hash(conn, id)? {
            ensure!(prior == hash, "batch identifier already used");
            return Ok(true);
        }
        Ok(false)
    }

    fn record_receipt(conn: &Connection, id: &str, hash: &[u8]) -> Result<()> {
        conn.execute("INSERT INTO receipts VALUES(?,?)", params![id, hash])?;
        Ok(())
    }

    fn write_entry(activity: &Recorder<'_>, item: &Entry, deck: Option<Uuid>) -> Result<()> {
        let language = language_key(&item.language).context("invalid language")?;
        ensure!(
            (1..=MAX_QUANTITY).contains(&item.quantity),
            "invalid quantity"
        );
        let conn = activity.connection();
        activity.record_before(item, &language)?;
        conn.prepare_cached(
            "INSERT INTO inventory VALUES(?,?,?,?) ON CONFLICT(printing_id,language,finish)
             DO UPDATE SET quantity=inventory.quantity+excluded.quantity",
        )?
        .execute(params![
            item.printing_id,
            language,
            item.finish,
            item.quantity
        ])?;
        if let Some(deck) = deck
            && decks::attach(conn, deck, &item.printing_id, &language, &item.finish)?
        {
            activity.record_deck(item, &language, deck)?;
        }
        Ok(())
    }

    pub fn price_source(&self) -> Result<PriceSource> {
        Self::configured_price_source(&self.0)
    }

    pub fn set_price_source(&self, source: PriceSource) -> Result<()> {
        self.set_setting("price-source", source.setting())
    }

    fn configured_price_source(conn: &Connection) -> Result<PriceSource> {
        let value: Option<String> = conn
            .query_row(
                "SELECT value FROM settings WHERE key='price-source'",
                [],
                |row| row.get(0),
            )
            .optional()?;
        Ok(value
            .as_deref()
            .map(PriceSource::from_setting)
            .unwrap_or_default())
    }

    pub fn price_sync_active(&self, source: PriceSource) -> Result<bool> {
        Self::provider_enabled(&self.0, source)
    }

    fn provider_enabled(conn: &Connection, source: PriceSource) -> Result<bool> {
        Ok(conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM settings WHERE key='price-sync' AND value='on')",
            [],
            |row| row.get::<_, bool>(0),
        )? && Self::configured_price_source(conn)? == source)
    }

    pub fn reserve_price_sync(&mut self, now: i64, mode: PriceSync) -> Result<bool> {
        self.reserve_provider_sync(PriceSource::Cardmarket, now, mode)
    }

    pub(crate) fn reserve_provider_sync(
        &mut self,
        source: PriceSource,
        now: i64,
        mode: PriceSync,
    ) -> Result<bool> {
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
        if !Self::provider_enabled(&tx, source)? {
            return Ok(false);
        }
        let retry = get(source.retry_key())?.and_then(|s| s.parse::<i64>().ok());
        if retry.is_some_and(|retry| now < retry) {
            return Ok(false);
        }
        let interval = match mode {
            PriceSync::Automatic => DAY,
            PriceSync::Manual => MANUAL_PRICE_INTERVAL,
        };
        let last = get(source.attempt_key())?.and_then(|s| s.parse::<i64>().ok());
        if last.is_some_and(|last| now.saturating_sub(last) < interval) {
            return Ok(false);
        }
        tx.execute(
            "INSERT INTO settings VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![source.attempt_key(), now.to_string()],
        )?;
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
        if !Self::provider_enabled(&tx, PriceSource::Cardmarket)? {
            return Ok(None);
        }
        Self::replace_price_guide(&tx, new, etag)?;
        tx.commit()?;
        self.provider_prices(PriceSource::Cardmarket).map(Some)
    }

    pub(crate) fn finish_usd_sync(
        &mut self,
        new: &crate::sources::UsdSnapshot,
        validator: Option<&str>,
    ) -> Result<Option<SavedPrices>> {
        let tx = self
            .0
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if !Self::provider_enabled(&tx, PriceSource::Scryfall)? {
            return Ok(None);
        }
        ensure!(
            !new.quotes.is_empty(),
            "Scryfall export contains no USD quotes"
        );
        tx.execute("DELETE FROM scryfall_quotes", [])?;
        {
            let mut insert = tx.prepare("INSERT INTO scryfall_quotes VALUES(?,?,?)")?;
            for quote in &new.quotes {
                insert.execute(params![
                    quote.id.as_bytes().as_slice(),
                    quote.finish,
                    quote.cents
                ])?;
            }
        }
        tx.execute("INSERT INTO settings VALUES('last-scryfall-price-guide',?) ON CONFLICT(key) DO UPDATE SET value=excluded.value", [&new.date])?;
        if let Some(validator) = validator {
            tx.execute("INSERT INTO settings VALUES('scryfall-price-download',?) ON CONFLICT(key) DO UPDATE SET value=excluded.value", [validator])?;
        } else {
            tx.execute(
                "DELETE FROM settings WHERE key='scryfall-price-download'",
                [],
            )?;
        }
        tx.commit()?;
        self.provider_prices(PriceSource::Scryfall).map(Some)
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
        self.provider_prices(self.price_source()?)
    }

    pub fn provider_prices(&self, source: PriceSource) -> Result<SavedPrices> {
        match source {
            PriceSource::Cardmarket => self.read_prices(None),
            PriceSource::Scryfall => self.read_usd_prices(None),
        }
    }

    pub fn prices_for_printings<'a>(
        &self,
        source: PriceSource,
        printings: impl IntoIterator<Item = &'a Printing>,
    ) -> Result<SavedPrices> {
        match source {
            PriceSource::Cardmarket => {
                self.prices_for(printings.into_iter().filter_map(|p| p.marketplace_id))
            }
            PriceSource::Scryfall => {
                let ids: HashSet<_> = printings
                    .into_iter()
                    .filter(|p| !p.is_manual())
                    .filter_map(|p| Uuid::parse_str(&p.id).ok())
                    .collect();
                if ids.is_empty() {
                    return Ok(SavedPrices::empty(source));
                }
                self.read_usd_prices(Some(&ids))
            }
        }
    }

    pub fn prices_for(&self, products: impl IntoIterator<Item = u64>) -> Result<SavedPrices> {
        let products: HashSet<_> = products
            .into_iter()
            .filter_map(|product| i64::try_from(product).ok())
            .collect();
        if products.is_empty() {
            return Ok(SavedPrices::default());
        }
        self.read_prices(Some(&products))
    }

    pub fn saved_quote(&self, product: u64, finish: &str) -> Result<Option<(i64, String)>> {
        let Ok(product) = i64::try_from(product) else {
            return Ok(None);
        };
        Ok(self
            .0
            .query_row(
                "SELECT cents, recorded_at FROM quotes
             WHERE product_id=? AND finish=?
               AND recorded_at=(SELECT value FROM settings WHERE key='last-price-guide')",
                params![product, finish],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?)
    }

    fn read_prices(&self, products: Option<&HashSet<i64>>) -> Result<SavedPrices> {
        self.read_snapshot(|db| {
            let Some(date) = db.setting("last-price-guide")? else {
                return Ok(SavedPrices::default());
            };
            let mut saved = SavedPrices {
                date,
                ..SavedPrices::default()
            };
            if let Some(products) = products {
                let mut query = db.0.prepare(
                    "SELECT product_id,finish,cents FROM quotes WHERE product_id=? AND recorded_at=?",
                )?;
                for product in products {
                    Self::read_quotes(
                        query.query(params![product, saved.date])?,
                        &mut saved.products,
                    )?;
                }
            } else {
                let mut query = db
                    .0
                    .prepare("SELECT product_id,finish,cents FROM quotes WHERE recorded_at=?")?;
                Self::read_quotes(query.query([&saved.date])?, &mut saved.products)?;
            }
            Ok(saved)
        })
    }

    fn read_quotes(
        mut rows: rusqlite::Rows<'_>,
        products: &mut HashMap<u64, ProductPrices>,
    ) -> Result<()> {
        while let Some(row) = rows.next()? {
            let finish = row.get_ref(1)?.as_str()?;
            let prices = products.entry(row.get(0)?).or_default();
            if PriceSource::Cardmarket.supports_finish(finish) {
                prices.set(finish, row.get(2)?);
            }
        }
        Ok(())
    }

    fn read_usd_prices(&self, ids: Option<&HashSet<Uuid>>) -> Result<SavedPrices> {
        self.read_snapshot(|db| {
            let source = PriceSource::Scryfall;
            let Some(date) = db.setting("last-scryfall-price-guide")? else {
                return Ok(SavedPrices::empty(source));
            };
            let mut saved = SavedPrices {
                date,
                ..SavedPrices::empty(source)
            };
            let mut read = |mut rows: rusqlite::Rows<'_>| -> Result<()> {
                while let Some(row) = rows.next()? {
                    let id = Uuid::from_slice(row.get_ref(0)?.as_blob()?)?;
                    saved
                        .printings
                        .entry(id)
                        .or_default()
                        .set(row.get_ref(1)?.as_str()?, row.get(2)?);
                }
                Ok(())
            };
            if let Some(ids) = ids {
                let mut query = db.0.prepare(
                    "SELECT printing_id,finish,cents FROM scryfall_quotes WHERE printing_id=?",
                )?;
                for id in ids {
                    read(query.query([id.as_bytes().as_slice()])?)?;
                }
            } else {
                let mut query =
                    db.0.prepare("SELECT printing_id,finish,cents FROM scryfall_quotes")?;
                read(query.query([])?)?;
            }
            Ok(saved)
        })
    }
}

pub fn progress(catalog: &Catalog, entries: &[Entry]) -> (usize, usize) {
    crate::album::set_progress(catalog, &crate::album::owned_by_number(catalog, entries))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_keeps_all_catalogs_in_name_and_code_order_with_their_completion_flags() -> Result<()>
    {
        let tmp = tempfile::tempdir()?;
        let db = Store::open(&tmp.path().join("collection.sqlite3"))?;
        let mut expected = Vec::new();
        for i in 0..53 {
            let catalog = Catalog {
                code: format!("s{i:02}"),
                name: format!("Set {}", i % 3),
                release_year: None,
                printings: vec![],
            };
            let complete = i % 2 == 0;
            Store::write_set(&db.0, &catalog, complete)?;
            expected.push((catalog.name, catalog.code, complete));
        }
        expected.sort();
        let actual: Vec<_> = db
            .desktop_snapshot()?
            .sets
            .into_iter()
            .map(|s| (s.catalog.name, s.catalog.code, s.complete))
            .collect();
        assert_eq!(actual, expected);
        db.0.execute(
            "UPDATE set_catalogs SET body='invalid' WHERE code='s52'",
            [],
        )?;
        assert!(db.desktop_snapshot().is_err());
        Ok(())
    }

    #[test]
    fn desktop_update_returns_only_the_catalogs_invalidated_by_the_write() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("collection.sqlite3");
        let mut desktop = Store::open(&path)?;
        let mut external = Store::open(&path)?;
        let mut demo = crate::catalog::fixture::catalog();
        desktop.cache_full_set(demo.clone())?;
        let entry = Entry {
            printing_id: "en-47a".into(),
            language: "en".into(),
            finish: "nonfoil".into(),
            quantity: 1,
        };
        desktop.apply(
            &demo,
            &Batch {
                id: Uuid::new_v4(),
                set: demo.code.clone(),
                entries: vec![entry.clone()],
            },
        )?;
        let loaded = desktop.desktop_update(None, None)?;

        desktop.adjust_quantity(&entry, true)?;
        let copies = desktop.desktop_update(Some(loaded.data_version), None)?;
        assert!(matches!(copies.catalogs, DesktopCatalogs::Unchanged));
        assert_eq!(copies.inventory.copies[0].quantity, 2);

        demo.name = "Revised Paper Garden".into();
        desktop.cache_full_set(demo.clone())?;
        let metadata = desktop.desktop_update(Some(copies.data_version), Some(&demo.code))?;
        assert!(matches!(metadata.catalogs,
            DesktopCatalogs::Updated { set, .. } if set.catalog.name == "Revised Paper Garden"));

        demo.name = "External Paper Garden".into();
        external.cache_full_set(demo)?;
        external.adjust_quantity(&entry, true)?;
        let refreshed = desktop.desktop_update(Some(metadata.data_version), None)?;
        assert!(matches!(refreshed.catalogs,
            DesktopCatalogs::All { sets, .. } if sets[0].catalog.name == "External Paper Garden"));
        assert_eq!(refreshed.inventory.copies[0].quantity, 3);
        Ok(())
    }

    #[test]
    fn read_snapshot_keeps_catalog_inventory_and_targeted_quotes_on_one_version() -> Result<()> {
        use crate::sources::{PriceSnapshot, Quote};

        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("collection.sqlite3");
        let mut writer = Store::open(&path)?;
        // Let the test commit between the reader's queries without a thread or
        // timeout. This doesn't change journal mode in the application.
        writer.0.pragma_update(None, "journal_mode", "WAL")?;
        let price = |date: &str, cents| PriceSnapshot {
            date: date.into(),
            quotes: vec![Quote {
                id: 19,
                finish: "nonfoil",
                cents,
            }],
        };
        writer.save_prices(&price("2026-01-01", 100))?;
        let reader = Store::open_existing(&path, false)?;
        reader.read_snapshot(|db| {
            assert!(db.sets()?.is_empty());
            let catalog = crate::catalog::fixture::catalog();
            writer.cache_full_set(catalog.clone())?;
            writer.apply(
                &catalog,
                &Batch {
                    id: Uuid::new_v4(),
                    set: catalog.code.clone(),
                    entries: vec![Entry {
                        printing_id: "en-47a".into(),
                        language: "en".into(),
                        finish: "nonfoil".into(),
                        quantity: 1,
                    }],
                },
            )?;
            writer.save_prices(&price("2026-01-02", 200))?;
            assert!(db.copies()?.is_empty());
            assert_eq!(
                db.prices_for([19])?.quote(19, "nonfoil"),
                Some((100, "2026-01-01"))
            );
            Ok(())
        })?;
        assert_eq!(reader.sets()?.len(), 1);
        assert_eq!(reader.copies()?.len(), 1);
        assert_eq!(
            reader.prices_for([19])?.quote(19, "nonfoil"),
            Some((200, "2026-01-02"))
        );
        Ok(())
    }

    #[test]
    fn adding_usd_to_existing_database_preserves_eur_and_keeps_each_cache_independent() -> Result<()>
    {
        use crate::sources::{PriceSnapshot, Quote, UsdQuote, UsdSnapshot};
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("v1.sqlite3");
        let mut db = Store::open(&path)?;
        db.save_prices(&PriceSnapshot {
            date: "2026-01-01".into(),
            quotes: vec![Quote {
                id: 21,
                finish: "nonfoil",
                cents: 100,
            }],
        })?;
        db.set_setting("price-sync", "on")?;
        db.0.execute_batch("DROP TABLE scryfall_quotes; PRAGMA user_version=1;")?;
        drop(db);

        let mut db = Store::open(&path)?;
        let id = Uuid::new_v4();
        let printing: Printing = serde_json::from_value(serde_json::json!({
            "id": id, "set": "demo", "number": "12", "name": "Test Card", "lang": "en",
            "marketplace_id": 21, "finishes": ["nonfoil", "etched"]
        }))?;
        assert_eq!(db.price_source()?, PriceSource::Cardmarket);
        assert!(db.reserve_price_sync(0, PriceSync::Automatic)?);
        assert_eq!(
            db.prices()?.printing_quote(&printing, "nonfoil"),
            Some((100, "2026-01-01"))
        );
        let snapshot = UsdSnapshot {
            date: "2026-01-02".into(),
            quotes: vec![UsdQuote {
                id,
                finish: "etched",
                cents: 723,
            }],
        };
        assert!(db.finish_usd_sync(&snapshot, Some("guide-1"))?.is_none());
        db.set_price_source(PriceSource::Scryfall)?;
        assert!(PriceSource::Scryfall.reserve(&mut db, 0, PriceSync::Automatic)?);
        let prices = db
            .finish_usd_sync(&snapshot, Some("guide-1"))?
            .context("active USD source")?;
        assert_eq!(prices.printing_quote(&printing, "nonfoil"), None);
        assert_eq!(
            prices.printing_quote(&printing, "etched"),
            Some((723, "2026-01-02"))
        );

        let invalid = UsdSnapshot {
            date: "2026-01-03".into(),
            quotes: vec![UsdQuote {
                id,
                finish: "etched",
                cents: 0,
            }],
        };
        assert!(db.finish_usd_sync(&invalid, Some("guide-2")).is_err());
        assert_eq!(
            db.prices()?.printing_quote(&printing, "etched"),
            Some((723, "2026-01-02"))
        );
        assert_eq!(
            db.setting("scryfall-price-download")?.as_deref(),
            Some("guide-1")
        );

        db.set_price_source(PriceSource::Cardmarket)?;
        assert!(!db.reserve_price_sync(1, PriceSync::Automatic)?);
        assert_eq!(
            db.prices()?.printing_quote(&printing, "nonfoil"),
            Some((100, "2026-01-01"))
        );
        assert_eq!(db.prices()?.printing_quote(&printing, "etched"), None);
        db.set_price_source(PriceSource::Scryfall)?;
        db.set_setting("price-sync", "off")?;
        assert!(db.finish_usd_sync(&snapshot, Some("guide-3"))?.is_none());
        assert_eq!(
            db.prices()?.printing_quote(&printing, "etched"),
            Some((723, "2026-01-02"))
        );
        Ok(())
    }
    use crate::catalog::fixture::catalog;

    fn single_set_fixture(path: &Path, body: &str) -> Result<()> {
        let conn = Store::connect(path, OpenFlags::default())?;
        conn.execute_batch(
            "PRAGMA user_version=0;
             CREATE TABLE catalog(slot INTEGER PRIMARY KEY CHECK(slot=1), body TEXT NOT NULL);",
        )?;
        conn.execute("INSERT INTO catalog VALUES(1, ?)", [body])?;
        Ok(())
    }

    #[test]
    fn catalog_migration_keeps_the_original_default_without_replacing_newer_data() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("collection.sqlite3");
        let original = catalog();
        let body = serde_json::to_string(&original)?;
        let mut current = original.clone();
        current.name = "Updated Catalog".into();
        let mut earlier = catalog();
        earlier.code = "aaa".into();
        for p in &mut earlier.printings {
            p.set.clone_from(&earlier.code);
            p.id = format!("another-{}", p.id);
        }
        let mut store = Store::open(&path)?;
        store.cache_full_set(current.clone())?;
        store.cache_full_set(earlier)?;
        drop(store);
        single_set_fixture(&path, &body)?;

        for _ in 0..2 {
            drop(Store::open(&path)?);
            let store = Store::open_existing(&path, false)?;
            assert_eq!(store.catalog()?, Some(current.clone()));
            assert_eq!(store.sets()?.len(), 2);
            let archived: String = store
                .0
                .query_row("SELECT body FROM catalog", [], |row| row.get(0))?;
            assert_eq!(archived, body);
        }
        Ok(())
    }

    #[test]
    fn malformed_catalog_migration_does_not_commit_a_partial_schema() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("collection.sqlite3");
        single_set_fixture(&path, "!broken!")?;
        assert!(Store::open(&path).is_err());
        let conn = Store::connect(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let version: u32 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
        assert_eq!(version, 0);
        let new_table_count: u32 = conn.query_row(
            "SELECT count(*) FROM sqlite_schema WHERE name='set_catalogs'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(new_table_count, 0);
        Ok(())
    }

    #[test]
    fn an_existing_resolved_receipt_is_still_accepted() -> Result<()> {
        let catalog = catalog();
        let mut store = Store::open(Path::new(":memory:"))?;
        store.cache_full_set(catalog.clone())?;
        let mut batch = Batch {
            id: Uuid::new_v4(),
            set: catalog.code.clone(),
            entries: vec![Entry {
                printing_id: "de-47a".into(),
                language: "de".into(),
                finish: "foil".into(),
                quantity: 1,
            }],
        };
        // Earlier album batches were indistinguishable from exact batches
        // after their submitted printing IDs were localized.
        assert_eq!(store.apply(&catalog, &batch)?, Receipt::Added);
        let original = batch.entries.clone();
        batch.entries[0].printing_id = "en-47a".into();
        assert_eq!(
            store.apply_album_batch(&catalog, batch)?,
            Receipt::Duplicate
        );
        assert_eq!(store.copies()?, original);
        Ok(())
    }

    #[test]
    fn selected_prices_only_return_requested_products_in_the_active_guide() -> Result<()> {
        use crate::sources::{PriceSnapshot, Quote};

        let mut store = Store::open(Path::new(":memory:"))?;
        store.save_prices(&PriceSnapshot {
            date: "2001-01-02".into(),
            quotes: vec![
                Quote {
                    id: 19,
                    finish: "nonfoil",
                    cents: 100,
                },
                Quote {
                    id: 19,
                    finish: "foil",
                    cents: 200,
                },
                Quote {
                    id: 20,
                    finish: "nonfoil",
                    cents: 300,
                },
            ],
        })?;
        let prices = store.prices_for([19, 19, 999])?;
        assert_eq!(prices.quote(19, "nonfoil"), Some((100, "2001-01-02")));
        assert_eq!(prices.quote(19, "foil"), Some((200, "2001-01-02")));
        assert_eq!(prices.quote(20, "nonfoil"), None);
        assert_eq!(prices.quote(999, "nonfoil"), None);
        assert_eq!(
            store.saved_quote(19, "foil")?,
            Some((200, "2001-01-02".into()))
        );
        assert_eq!(store.saved_quote(20, "foil")?, None);
        Ok(())
    }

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
        let mut pre_deck = Store::open(&path)?;
        pre_deck.cache_full_set(catalog.clone())?;
        pre_deck.0.execute_batch(
            "PRAGMA user_version=0;
             DROP TABLE deck_members; DROP TABLE decks;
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

        store.cache_full_set(catalog())?;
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
        store.cache_full_set(official.clone())?;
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
        let legacy = catalog();
        single_set_fixture(&path, &serde_json::to_string(&legacy)?)?;
        let mut store = Store::open(&path)?;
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
    fn loading_a_full_set_keeps_enrichment_for_existing_copies_if_omitted() -> Result<()> {
        let mut store = Store::open(Path::new(":memory:"))?;
        let mut full_set = catalog();
        let mut exact = full_set.printings[0].clone();
        exact.marketplace_id = Some(42);
        exact.mana_costs = Some(vec!["{U}".into()]);
        let card = CardMatch {
            printing: exact.clone(),
            set_name: full_set.name.clone(),
        };
        let entry = Entry {
            printing_id: exact.id.clone(),
            language: exact.lang.clone(),
            finish: "nonfoil".into(),
            quantity: 2,
        };
        let id = Uuid::new_v4();
        let mut invalid = entry.clone();
        invalid.quantity = 0;
        assert!(
            store
                .add_printing_to(&card, id, invalid, None, Some(2001))
                .is_err()
        );
        assert!(store.set_catalog(&full_set.code)?.is_none());
        assert_eq!(
            store.add_printing_to(&card, id, entry.clone(), None, Some(2001))?,
            Receipt::Added
        );
        assert_eq!(
            store.add_printing_to(&card, id, entry.clone(), None, Some(2002))?,
            Receipt::Duplicate
        );
        full_set.printings[0].marketplace_id = None;
        full_set.printings[0].mana_costs = None;
        // A known incoming value still wins over an older downloaded one.
        full_set.printings[0].release_year = Some(2003);
        store.cache_full_set(full_set.clone())?;
        let saved = store.set_catalog(&full_set.code)?.context("loaded set")?;
        assert!(saved.complete);
        assert_eq!(saved.catalog.release_year, Some(2001));
        let p = saved
            .catalog
            .printing(&exact.id)
            .context("owned printing")?;
        assert_eq!(p.marketplace_id, Some(42));
        assert_eq!(p.mana_costs, exact.mana_costs);
        assert_eq!(p.release_year, Some(2003));
        assert_eq!(store.copies()?, [entry]);
        Ok(())
    }

    #[test]
    fn background_completion_keeps_saved_details_and_skips_sets_no_longer_owned() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let mut store = Store::open(&tmp.path().join("collection.sqlite3"))?;
        let mut fetched = catalog();
        let owned = fetched
            .printing("en-47a")
            .context("fixture printing")?
            .clone();
        let entry = Entry {
            printing_id: owned.id.clone(),
            language: owned.lang.clone(),
            finish: "nonfoil".into(),
            quantity: 1,
        };
        let card = CardMatch {
            set_name: fetched.name.clone(),
            printing: owned.clone(),
        };
        store.add_printing(&card, Uuid::new_v4(), entry.clone())?;
        store.adjust_quantity(&entry, false)?;
        assert!(!store.complete_owned_set(fetched.clone())?);
        assert!(
            !store
                .set_catalog(&fetched.code)?
                .context("saved set")?
                .complete
        );

        store.add_printing(&card, Uuid::new_v4(), entry.clone())?;
        let new = fetched
            .printings
            .iter_mut()
            .find(|p| p.id == owned.id)
            .context("fixture")?;
        new.release_year = Some(2020);
        new.mana_costs = Some(vec!["{1}".into()]);
        assert!(store.complete_owned_set(fetched.clone())?);
        let saved = store.set_catalog(&fetched.code)?.context("completed set")?;
        assert!(saved.complete);
        let printing = saved
            .catalog
            .printing(&owned.id)
            .context("owned printing")?;
        assert_eq!(printing.release_year, owned.release_year);
        assert_eq!(printing.mana_costs.as_deref(), Some(&["{1}".into()][..]));
        assert_eq!(store.copies()?, [entry]);
        Ok(())
    }

    #[test]
    fn cached_card_links_are_filled_retained_and_reviewed_without_changing_copies() -> Result<()> {
        use crate::catalog::{GalleryFields, PartKind, RelatedPart};
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("collection.sqlite3");
        let mut store = Store::open(&path)?;
        let old = catalog();
        store.cache_full_set(old.clone())?;
        let entries = vec![Entry {
            printing_id: "en-47a".into(),
            language: "en".into(),
            finish: "nonfoil".into(),
            quantity: 1,
        }];
        store.apply(
            &old,
            &Batch {
                id: uuid::Uuid::new_v4(),
                set: old.code.clone(),
                entries: entries.clone(),
            },
        )?;
        let relation = RelatedPart {
            id: uuid::Uuid::from_u128(1),
            component: PartKind::Token,
        };
        assert!(store.fill_gallery_metadata(HashMap::from([(
            old.code.clone(),
            GalleryMetadata {
                printings: HashMap::from([(
                    "en-47a".into(),
                    GalleryFields {
                        related_parts: Some(vec![relation]),
                        ..GalleryFields::default()
                    },
                )]),
                ..GalleryMetadata::default()
            },
        )]))?);
        store.cache_full_set(old.clone())?;
        let mut fresh = old;
        fresh.printings[0].related_parts = Some(vec![]);
        let review = store.refresh_card_details(&fresh)?;
        let [conflict] = review.conflicts.as_slice() else {
            anyhow::bail!("expected review of the removed catalog link");
        };
        assert_eq!(conflict.fields, [DetailField::RelatedParts]);
        assert_eq!(
            conflict.previous.related_parts.as_deref(),
            Some(&[relation][..])
        );
        assert!(
            store
                .replace_card_details(&fresh, &review.conflicts)?
                .conflicts
                .is_empty()
        );
        assert_eq!(
            Store::open(&path)?
                .set_catalog(&fresh.code)?
                .context("saved set")?
                .catalog
                .printing("en-47a")
                .context("saved printing")?
                .related_parts,
            Some(vec![]),
        );
        assert_eq!(store.copies()?, entries);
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
        let legacy_json = serde_json::to_string(&old)?;
        assert!(
            !legacy_json.contains("rarity")
                && !legacy_json.contains("card_types")
                && !legacy_json.contains("oracle_text")
                && !legacy_json.contains("artists")
                && !legacy_json.contains("release_year")
        );
        single_set_fixture(&path, &legacy_json)?;
        let mut store = Store::open(&path)?;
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
        store.cache_full_set(old.clone())?;
        let fields = |release_year| {
            HashMap::from([(
                old.code.clone(),
                GalleryMetadata {
                    release_year: Some(release_year),
                    ..GalleryMetadata::default()
                },
            )])
        };
        assert!(store.fill_gallery_metadata(fields(1996))?);
        assert!(!store.fill_gallery_metadata(fields(2001))?);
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
        store.cache_full_set(saved.clone())?;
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
        store.cache_full_set(imported.clone())?;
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
        store.cache_full_set(example.clone())?;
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
