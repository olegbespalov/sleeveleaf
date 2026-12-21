use super::{Mcp, price_quote};
use crate::{
    catalog::{
        Catalog, Entry, ManualCard, NumberedEntry, Printing, Rarity, language_key, number_key,
    },
    decks::DeckTarget,
    deep_link::DeepLink,
    sources,
    store::{
        MAX_BATCH, MAX_QUANTITY, PriceTotals, SavedSet, Store,
        storage::{OrganizeCard, OrganizeMode, parse_location},
    },
};
use anyhow::{Context, Result, ensure};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap};
use uuid::Uuid;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct AddCardsByNumber {
    /// Required to save. Omit in preview. Reuse unchanged input on retry.
    batch_id: Option<Uuid>,
    /// Resolve and optionally cache references without saving copies.
    #[serde(default)]
    preview: bool,
    /// Optional deck to attach the added positions to. Created only on save.
    deck: Option<String>,
    /// Reviewed cards from any set. May be empty when manual entries are supplied.
    #[schemars(length(max = MAX_BATCH))]
    entries: Vec<NumberedEntry>,
    /// Reviewed cards without a matching catalog reference. Saved with the numbered rows.
    #[serde(default)]
    #[schemars(length(max = MAX_BATCH))]
    manual_entries: Vec<ManualCard>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct OrganizeByNumber {
    /// Required for save. Retry with the same ID and unchanged input.
    batch_id: Option<Uuid>,
    /// Review copy changes and previous locations without writing inventory or locations.
    #[serde(default)]
    preview: bool,
    /// Shared location, such as a binder name and page.
    storage_location: String,
    /// Exact photographed variants from any set.
    #[schemars(length(max = MAX_BATCH))]
    entries: Vec<OrganizeNumberedRow>,
    /// Confirmed variants without a catalog match.
    #[serde(default)]
    #[schemars(length(max = MAX_BATCH))]
    manual_entries: Vec<OrganizeManualRow>,
}

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct OrganizeNumberedRow {
    card: NumberedEntry,
    /// Reconcile visible copies by default. Use add for explicitly new copies.
    #[serde(default)]
    mode: OrganizeMode,
}

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct OrganizeManualRow {
    card: ManualCard,
    #[serde(default)]
    mode: OrganizeMode,
}

type NumberedReceipt = (Uuid, [u8; 32]);

#[derive(Default)]
struct NumberedSets {
    saved: HashMap<String, SavedSet>,
    failed: BTreeSet<String>,
    owned: Vec<Entry>,
}

impl NumberedSets {
    fn resolve(&self, row: &NumberedEntry) -> Result<&Printing, Unmatched> {
        let set = self.saved.get(&row.set);
        resolve(set, row).or_else(|reason| {
            let set = set.ok_or(reason)?;
            let mut candidates = set.catalog.printings.iter().filter(|printing| {
                printing
                    .collector_number()
                    .is_some_and(|number| number_key(number) == row.collector_number)
                    && self.owned.iter().any(|entry| {
                        entry.printing_id == printing.id
                            && entry.language == row.language
                            && entry.finish == row.finish.key()
                    })
            });
            let printing = candidates.next().ok_or(reason)?;
            if candidates.next().is_some() {
                return Err(Unmatched::Ambiguous);
            }
            Ok(printing)
        })
    }

    fn failure(&self, row: &NumberedEntry, reason: Unmatched) -> &'static str {
        if self.failed.contains(&row.set) {
            Unmatched::CatalogUnavailable.key()
        } else {
            reason.key()
        }
    }
}

#[derive(Serialize)]
struct Position<'a> {
    set: &'a str,
    collector_number: &'a str,
    name: &'a str,
    language: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    reference_language: Option<&'a str>,
    finish: &'static str,
    quantity: u32,
    rarity: Option<Rarity>,
    is_token: Option<bool>,
    unit_price: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    owned_quantity: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    card_url: Option<String>,
}

#[cfg(test)]
pub(super) type CatalogLookup = fn(String) -> Result<Option<Catalog>>;

#[derive(Clone, Copy)]
enum Unmatched {
    SetNotFound,
    CatalogUnavailable,
    NumberNotFound,
    LanguageNotFound,
    FinishNotAvailable,
    Ambiguous,
}

impl Unmatched {
    fn key(self) -> &'static str {
        match self {
            Self::SetNotFound => "set_not_found",
            Self::CatalogUnavailable => "catalog_unavailable",
            Self::NumberNotFound => "number_not_found",
            Self::LanguageNotFound => "language_not_found",
            Self::FinishNotAvailable => "finish_not_available",
            Self::Ambiguous => "ambiguous",
        }
    }
}

fn resolve<'a>(
    set: Option<&'a SavedSet>,
    row: &NumberedEntry,
) -> std::result::Result<&'a Printing, Unmatched> {
    let set = set.ok_or(Unmatched::SetNotFound)?;
    let mut numbers = set
        .catalog
        .printings
        .iter()
        .filter(|p| !p.is_manual() && number_key(&p.number) == row.collector_number)
        .peekable();
    if numbers.peek().is_none() {
        return Err(Unmatched::NumberNotFound);
    }
    let mut languages = numbers
        .clone()
        .filter(|p| p.lang == row.language)
        .peekable();
    if languages.peek().is_none() {
        // A partial catalog cannot establish that the exact localization is absent.
        if !set.complete {
            return Err(Unmatched::LanguageNotFound);
        }
        let mut english = numbers.filter(|p| p.lang == "en");
        let reference = english
            .next()
            .filter(|p| p.token_status() == Some(true))
            .ok_or(Unmatched::LanguageNotFound)?;
        if english.next().is_some() {
            return Err(Unmatched::Ambiguous);
        }
        return reference
            .finishes
            .iter()
            .any(|f| f == row.finish.key())
            .then_some(reference)
            .ok_or(Unmatched::FinishNotAvailable);
    }
    let mut finishes = languages.filter(|p| p.finishes.iter().any(|f| f == row.finish.key()));
    let exact = finishes.next().ok_or(Unmatched::FinishNotAvailable)?;
    if finishes.next().is_some() {
        return Err(Unmatched::Ambiguous);
    }
    Ok(exact)
}

fn normalize_row(row: &NumberedEntry) -> Result<NumberedEntry, &'static str> {
    let set = row.set.trim().to_ascii_lowercase();
    if !sources::valid_set_code(&set) {
        return Err("invalid_set");
    }
    let collector_number = number_key(&row.collector_number);
    if collector_number.is_empty()
        || collector_number.chars().count() > 64
        || collector_number
            .chars()
            .any(|c| c.is_control() || c.is_whitespace())
    {
        return Err("invalid_collector_number");
    }
    let language = language_key(&row.language).ok_or("invalid_language")?;
    if !(1..=MAX_QUANTITY).contains(&row.quantity) {
        return Err("invalid_quantity");
    }
    Ok(NumberedEntry {
        set,
        collector_number,
        language,
        ..row.clone()
    })
}

fn review(issues: Vec<Value>) -> Value {
    json!({"status": "needs_review", "copies_added": 0, "issues": issues})
}

fn duplicate(id: Uuid) -> Value {
    json!({"status": "duplicate", "batch_id": id, "copies_added": 0})
}

impl Mcp {
    async fn lookup_numbered_catalog(&self, set: String) -> Result<Option<Catalog>> {
        #[cfg(test)]
        if let Some(lookup) = self.catalog_lookup {
            return lookup(set);
        }
        sources::fetch_catalog_if_available(set).await
    }

    async fn numbered_sets(
        &self,
        rows: &[NumberedEntry],
        receipt: Option<NumberedReceipt>,
        include_owned: bool,
    ) -> Result<Option<NumberedSets>> {
        let codes: BTreeSet<_> = rows.iter().map(|row| row.set.clone()).collect();
        let path = self.db.clone();
        let cached = tokio::task::spawn_blocking(move || -> Result<_> {
            if !path.try_exists()? {
                return Ok(Some(NumberedSets::default()));
            }
            let db = Store::open_existing(&path, false)?;
            db.read_snapshot(|db| {
                if let Some((id, hash)) = receipt
                    && db.has_numbered_receipt(id, &hash)?
                {
                    return Ok(None);
                }
                let mut sets = NumberedSets::default();
                if include_owned && !codes.is_empty() {
                    sets.owned = db.copies()?;
                }
                for code in codes {
                    if let Some(set) = db.set_catalog(&code)? {
                        sets.saved.insert(code, set);
                    }
                }
                Ok(Some(sets))
            })
        })
        .await??;
        let Some(mut cached) = cached else {
            return Ok(None);
        };

        let missing: BTreeSet<_> = rows
            .iter()
            .filter(|row| {
                !cached.saved.get(&row.set).is_some_and(|s| s.complete)
                    && cached.resolve(row).is_err()
            })
            .map(|row| row.set.clone())
            .collect();
        let mut downloads = Vec::new();
        for code in missing {
            match self.lookup_numbered_catalog(code.clone()).await {
                Ok(Some(catalog)) => downloads.push(catalog),
                Ok(None) => (),
                Err(_) => {
                    cached.failed.insert(code);
                }
            }
        }
        if !downloads.is_empty() {
            cached.saved.extend(
                self.write_collection(move |db| {
                    let mut saved = HashMap::new();
                    for catalog in downloads {
                        let code = catalog.code.clone();
                        db.cache_full_set(catalog)?;
                        let set = db.set_catalog(&code)?.context("set was not cached")?;
                        saved.insert(code, set);
                    }
                    Ok(saved)
                })
                .await?,
            );
        }

        Ok(Some(cached))
    }

    pub(super) async fn organize_numbered(&self, input: OrganizeByNumber) -> Result<Value> {
        ensure!(
            (1..=MAX_BATCH).contains(&(input.entries.len() + input.manual_entries.len())),
            "invalid batch size"
        );
        let location =
            parse_location(&input.storage_location)?.context("storage location is required")?;
        let receipt = if input.preview {
            None
        } else {
            let id = input
                .batch_id
                .context("batch_id is required to save storage locations")?;
            Some((
                id,
                Store::addition_hash(
                    (
                        "organize-cards-by-number",
                        &input.storage_location,
                        &input.entries,
                        &input.manual_entries,
                    ),
                    None,
                )?,
            ))
        };

        let mut rows = Vec::new();
        let mut manual = Vec::new();
        let mut issues = Vec::new();
        for (i, row) in input.entries.iter().enumerate() {
            match normalize_row(&row.card) {
                Ok(card) => rows.push(card),
                Err(reason) => issues.push(json!({"row": i + 1, "reason": reason, "entry": row})),
            }
        }
        for (i, row) in input.manual_entries.iter().enumerate() {
            match Store::prepare_manual_card(&row.card) {
                Ok(card) => manual.push((OrganizeCard::Manual(card), row.mode)),
                Err(error) => issues.push(json!({
                    "input": "manual_entries", "row": i + 1, "entry": row,
                    "reason": "invalid_manual_entry", "detail": error.to_string(),
                })),
            }
        }
        if !issues.is_empty() {
            return Ok(review(issues));
        }
        let Some(cached) = self.numbered_sets(&rows, receipt, true).await? else {
            return Ok(duplicate(
                receipt.context("missing batch ID for receipt")?.0,
            ));
        };
        let mut cards = Vec::new();
        for (i, (row, submitted)) in rows.into_iter().zip(&input.entries).enumerate() {
            match cached.resolve(&row) {
                Ok(printing) => cards.push((
                    OrganizeCard::Numbered(
                        printing.clone(),
                        Entry {
                            printing_id: printing.id.clone(),
                            language: row.language,
                            finish: row.finish.key().to_owned(),
                            quantity: row.quantity,
                        },
                    ),
                    submitted.mode,
                )),
                Err(reason) => {
                    issues.push(json!({"row": i + 1, "reason": cached.failure(&row, reason), "entry": submitted}));
                }
            }
        }
        if !issues.is_empty() {
            return Ok(review(issues));
        }
        cards.extend(manual);
        let location = location.to_owned();
        let positions = if receipt.is_some() {
            self.write_collection(move |db| db.organize(cards, &location, receipt))
                .await?
        } else {
            let path = self.db.clone();
            tokio::task::spawn_blocking(move || {
                let mut db = if path.try_exists()? {
                    Store::open_existing(&path, false)?
                } else {
                    Store::open(std::path::Path::new(":memory:"))?
                };
                db.organize(cards, &location, None)
            })
            .await??
        };
        match (positions, receipt) {
            (None, Some((id, _))) => Ok(duplicate(id)),
            (Some(positions), Some((id, _))) => {
                let copies: u64 = positions
                    .iter()
                    .map(|pos| u64::from(pos.copies_added))
                    .sum();
                Ok(
                    json!({"status": "organized", "batch_id": id, "copies_added": copies, "positions": positions}),
                )
            }
            (Some(positions), None) => {
                let copies: u64 = positions
                    .iter()
                    .map(|pos| u64::from(pos.copies_to_add))
                    .sum();
                Ok(
                    json!({"status": "preview", "copies_added": 0, "copies_to_add": copies, "positions": positions}),
                )
            }
            (None, None) => anyhow::bail!("missing storage preview"),
        }
    }

    pub(super) async fn add_numbered(&self, input: AddCardsByNumber) -> Result<Value> {
        ensure!(
            (1..=MAX_BATCH).contains(
                &input
                    .entries
                    .len()
                    .saturating_add(input.manual_entries.len())
            ),
            "invalid batch size"
        );
        let receipt = if input.preview {
            None
        } else {
            let id = input
                .batch_id
                .context("batch_id is required to save copies")?;
            let hash = Store::numbered_batch_hash(
                &input.entries,
                &input.manual_entries,
                input.deck.as_deref().map(DeckTarget::Name),
            )?;
            Some((id, hash))
        };

        let mut rows = Vec::with_capacity(input.entries.len());
        let mut issues = Vec::new();
        for (i, row) in input.entries.iter().enumerate() {
            match normalize_row(row) {
                Ok(row) => rows.push(row),
                Err(reason) => issues.push(json!({"row": i + 1, "reason": reason, "entry": row})),
            }
        }
        let mut manual = Vec::with_capacity(input.manual_entries.len());
        for (i, row) in input.manual_entries.iter().enumerate() {
            match Store::prepare_manual_card(row) {
                Ok(addition) => manual.push(addition),
                Err(error) => issues.push(json!({
                    "input": "manual_entries", "row": i + 1, "entry": row,
                    "reason": "invalid_manual_entry", "detail": error.to_string(),
                })),
            }
        }
        if !issues.is_empty() {
            return Ok(review(issues));
        }

        let Some(cached) = self.numbered_sets(&rows, receipt, false).await? else {
            return Ok(duplicate(
                receipt.context("missing batch ID for receipt")?.0,
            ));
        };

        let mut groups = HashMap::new();
        let mut positions = Vec::<(String, Entry)>::new();
        let mut printings = Vec::new();
        let mut details = Vec::new();
        for (i, (row, submitted)) in rows.iter().zip(&input.entries).enumerate() {
            match cached.resolve(row) {
                Ok(p) => {
                    let finish = row.finish.key();
                    let next = positions.len();
                    let index = *groups
                        .entry((p.id.as_str(), row.language.as_str(), finish))
                        .or_insert(next);
                    if index == next {
                        if receipt.is_some() {
                            printings.push(p.clone());
                        }
                        positions.push((
                            row.set.clone(),
                            Entry {
                                printing_id: p.id.clone(),
                                language: row.language.clone(),
                                finish: finish.into(),
                                quantity: 0,
                            },
                        ));
                        details.push(Position {
                            set: &row.set,
                            collector_number: &p.number,
                            name: p.display_name(),
                            language: &row.language,
                            reference_language: (p.lang != row.language).then_some(p.lang.as_str()),
                            finish,
                            quantity: 0,
                            rarity: p.rarity,
                            is_token: p.token_status(),
                            unit_price: None,
                            owned_quantity: None,
                            card_url: receipt.and_then(|_| {
                                DeepLink::variant_url(
                                    &row.set,
                                    &p.number,
                                    row.finish,
                                    &row.language,
                                )
                            }),
                        });
                    }
                    let (_, position) = positions.get_mut(index).context("unresolved position")?;
                    if row.quantity > MAX_QUANTITY - position.quantity {
                        issues.push(
                            json!({"row": i + 1, "reason": "invalid_quantity", "entry": submitted}),
                        );
                    } else {
                        position.quantity += row.quantity;
                    }
                }
                Err(reason) => {
                    issues.push(json!({"row": i + 1, "reason": cached.failure(row, reason), "entry": submitted}));
                }
            }
        }
        if !issues.is_empty() {
            return Ok(review(issues));
        }
        let copies: u64 = positions
            .iter()
            .map(|(_, p)| u64::from(p.quantity))
            .sum::<u64>()
            + manual.iter().map(|p| u64::from(p.quantity())).sum::<u64>();
        for (detail, (_, position)) in details.iter_mut().zip(&positions) {
            detail.quantity = position.quantity;
        }
        let mut result = if let Some((id, hash)) = receipt {
            let saved = self
                .write_collection(move |db| {
                    let Some(totals) = db.apply_numbered_batch(
                        id,
                        &hash,
                        &positions,
                        manual,
                        input.deck.as_deref().map(DeckTarget::Name),
                    )?
                    else {
                        return Ok(None);
                    };
                    // A missing or unreadable price snapshot must never invalidate a save.
                    let prices = db
                        .read_snapshot(|db| db.prices_for_printings(db.price_source()?, &printings))
                        .ok();
                    Ok(Some((totals, printings, prices)))
                })
                .await?;
            let Some((totals, printings, prices)) = saved else {
                return Ok(duplicate(id));
            };
            let mut value = PriceTotals::default();
            for ((detail, total), printing) in details.iter_mut().zip(totals).zip(printings) {
                detail.owned_quantity = Some(total);
                if let Some(prices) = &prices {
                    let quote = prices.printing_quote(&printing, detail.finish);
                    detail.unit_price = quote.map(|(cents, date)| {
                        price_quote(prices.source(), detail.finish, cents, date)
                    });
                    value.add_copies(detail.quantity, quote.map(|(cents, _)| cents));
                }
            }
            for row in &input.manual_entries {
                value.add_copies(row.quantity, None);
            }
            let estimate = prices.as_ref().and_then(|prices| prices.estimate(value));
            json!({"status": "added", "batch_id": id, "copies_added": copies, "positions": details, "estimate": estimate})
        } else {
            json!({"status": "preview", "copies_added": 0, "copies": copies, "positions": details})
        };
        if !input.manual_entries.is_empty() {
            result
                .as_object_mut()
                .context("expected a numbered batch result object")?
                .insert("manual_entries".into(), json!(input.manual_entries));
        }
        Ok(result)
    }
}
