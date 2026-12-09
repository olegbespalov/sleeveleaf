use super::Mcp;
use crate::{
    catalog::{Catalog, Entry, NumberedEntry, Printing, language_key, number_key},
    decks::DeckTarget,
    deep_link::DeepLink,
    sources,
    store::{MAX_BATCH, MAX_QUANTITY, SavedSet, Store},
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
    /// Reviewed cards. Entries may come from different sets.
    #[schemars(length(min = 1, max = MAX_BATCH))]
    entries: Vec<NumberedEntry>,
}

#[derive(Serialize)]
struct Position<'a> {
    set: &'a str,
    collector_number: &'a str,
    name: &'a str,
    language: &'a str,
    finish: &'static str,
    quantity: u32,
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
    let mut languages = numbers.filter(|p| p.lang == row.language).peekable();
    if languages.peek().is_none() {
        return Err(Unmatched::LanguageNotFound);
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

    pub(super) async fn add_numbered(&self, input: AddCardsByNumber) -> Result<Value> {
        ensure!(
            (1..=MAX_BATCH).contains(&input.entries.len()),
            "invalid batch size"
        );
        let id = if input.preview {
            None
        } else {
            Some(
                input
                    .batch_id
                    .context("batch_id is required to save copies")?,
            )
        };

        let mut rows = Vec::with_capacity(input.entries.len());
        let mut issues = Vec::new();
        for (i, row) in input.entries.iter().enumerate() {
            match normalize_row(row) {
                Ok(row) => rows.push(row),
                Err(reason) => issues.push(json!({"row": i + 1, "reason": reason, "entry": row})),
            }
        }
        if !issues.is_empty() {
            return Ok(review(issues));
        }

        let codes: BTreeSet<_> = rows.iter().map(|row| row.set.clone()).collect();
        let path = self.db.clone();
        let submitted = input.entries.clone();
        let deck = input.deck.clone();
        let cached = tokio::task::spawn_blocking(move || -> Result<_> {
            let mut cached = HashMap::new();
            if path.try_exists()? {
                let db = Store::open_existing(&path, false)?;
                if let Some(id) = id
                    && db.has_numbered_receipt(
                        id,
                        &submitted,
                        deck.as_deref().map(DeckTarget::Name),
                    )?
                {
                    return Ok(None);
                }
                for code in codes {
                    if let Some(set) = db.set_catalog(&code)? {
                        cached.insert(code, set);
                    }
                }
            }
            Ok(Some(cached))
        })
        .await??;
        let Some(mut cached) = cached else {
            return Ok(duplicate(id.context("missing batch ID for receipt")?));
        };

        let missing: BTreeSet<_> = rows
            .iter()
            .filter(|row| {
                let set = cached.get(&row.set);
                !set.is_some_and(|s| s.complete) && resolve(set, row).is_err()
            })
            .map(|row| row.set.clone())
            .collect();
        let mut failed = BTreeSet::new();
        let mut downloads = Vec::new();
        for code in missing {
            match self.lookup_numbered_catalog(code.clone()).await {
                Ok(Some(catalog)) => downloads.push(catalog),
                Ok(None) => (),
                Err(_) => {
                    failed.insert(code);
                }
            }
        }
        if !downloads.is_empty() {
            cached.extend(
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

        let mut groups = HashMap::new();
        let mut positions = Vec::<Entry>::new();
        let mut details = Vec::new();
        for (i, (row, submitted)) in rows.iter().zip(&input.entries).enumerate() {
            match resolve(cached.get(&row.set), row) {
                Ok(p) => {
                    let finish = row.finish.key();
                    let next = positions.len();
                    let index = *groups
                        .entry((p.id.as_str(), row.language.as_str(), finish))
                        .or_insert(next);
                    if index == next {
                        positions.push(Entry {
                            printing_id: p.id.clone(),
                            language: row.language.clone(),
                            finish: finish.into(),
                            quantity: 0,
                        });
                        details.push(Position {
                            set: &row.set,
                            collector_number: &p.number,
                            name: p.display_name(),
                            language: &row.language,
                            finish,
                            quantity: 0,
                            owned_quantity: None,
                            card_url: id.and_then(|_| {
                                DeepLink::variant_url(
                                    &row.set,
                                    &p.number,
                                    row.finish,
                                    &row.language,
                                )
                            }),
                        });
                    }
                    let quantity = &mut positions
                        .get_mut(index)
                        .context("unresolved position")?
                        .quantity;
                    if row.quantity > MAX_QUANTITY - *quantity {
                        issues.push(
                            json!({"row": i + 1, "reason": "invalid_quantity", "entry": submitted}),
                        );
                    } else {
                        *quantity += row.quantity;
                    }
                }
                Err(reason) => {
                    let reason = if failed.contains(&row.set) {
                        Unmatched::CatalogUnavailable
                    } else {
                        reason
                    };
                    issues.push(json!({"row": i + 1, "reason": reason.key(), "entry": submitted}));
                }
            }
        }
        if !issues.is_empty() {
            return Ok(review(issues));
        }
        let copies: u64 = positions.iter().map(|p| u64::from(p.quantity)).sum();
        for (detail, position) in details.iter_mut().zip(&positions) {
            detail.quantity = position.quantity;
        }
        let Some(id) = id else {
            return Ok(
                json!({"status": "preview", "copies_added": 0, "copies": copies, "positions": details}),
            );
        };
        let totals = self
            .write_collection(move |db| {
                db.apply_numbered_batch(
                    id,
                    &input.entries,
                    &positions,
                    input.deck.as_deref().map(DeckTarget::Name),
                )
            })
            .await?;
        let Some(totals) = totals else {
            return Ok(duplicate(id));
        };
        for (detail, total) in details.iter_mut().zip(totals) {
            detail.owned_quantity = Some(total);
        }
        Ok(json!({"status": "added", "batch_id": id, "copies_added": copies, "positions": details}))
    }
}
