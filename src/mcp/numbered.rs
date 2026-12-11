use super::Mcp;
use crate::{
    catalog::{Catalog, Entry, ManualCard, NumberedEntry, Printing, language_key, number_key},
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
    /// Reviewed cards from any set. May be empty when manual entries are supplied.
    #[schemars(length(max = MAX_BATCH))]
    entries: Vec<NumberedEntry>,
    /// Reviewed cards without a matching catalog reference. Saved with the numbered rows.
    #[serde(default)]
    #[schemars(length(max = MAX_BATCH))]
    manual_entries: Vec<ManualCard>,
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

        let codes: BTreeSet<_> = rows.iter().map(|row| row.set.clone()).collect();
        let path = self.db.clone();
        let cached = tokio::task::spawn_blocking(move || -> Result<_> {
            let mut cached = HashMap::new();
            if path.try_exists()? {
                let db = Store::open_existing(&path, false)?;
                if let Some((id, hash)) = receipt
                    && db.has_numbered_receipt(id, &hash)?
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
            return Ok(duplicate(
                receipt.context("missing batch ID for receipt")?.0,
            ));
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
                            reference_language: (p.lang != row.language).then_some(p.lang.as_str()),
                            finish,
                            quantity: 0,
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
        let copies: u64 = positions.iter().map(|p| u64::from(p.quantity)).sum::<u64>()
            + manual.iter().map(|p| u64::from(p.quantity())).sum::<u64>();
        for (detail, position) in details.iter_mut().zip(&positions) {
            detail.quantity = position.quantity;
        }
        let mut result = if let Some((id, hash)) = receipt {
            let totals = self
                .write_collection(move |db| {
                    db.apply_numbered_batch(
                        id,
                        &hash,
                        &positions,
                        manual,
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
            json!({"status": "added", "batch_id": id, "copies_added": copies, "positions": details})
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
