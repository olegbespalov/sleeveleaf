use crate::catalog::{CardColor, CardType, Catalog, Entry, Printing, Rarity, normalize};
use schemars::JsonSchema;
use serde::Deserialize;
use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
};

pub type FactionOverrides = HashMap<String, HashMap<String, String>>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    Owned,
    #[default]
    All,
    Missing,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TypeFilter {
    #[default]
    Any,
    InstantOrSorcery,
    #[serde(untagged)]
    Exact(CardType),
}

impl TypeFilter {
    fn accepts(self, types: &[CardType]) -> bool {
        match self {
            Self::Any => true,
            Self::InstantOrSorcery => {
                types.contains(&CardType::Instant) || types.contains(&CardType::Sorcery)
            }
            Self::Exact(t) => types.contains(&t),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ColorFilter {
    #[default]
    Any,
    Multicolor,
    Colorless,
    #[serde(untagged)]
    Includes(CardColor),
}

impl ColorFilter {
    fn accepts(self, colors: Option<&[CardColor]>) -> bool {
        self == Self::Any
            || colors.is_some_and(|colors| match self {
                Self::Includes(color) => colors.contains(&color),
                Self::Multicolor => colors.len() > 1,
                Self::Colorless => colors.is_empty(),
                Self::Any => true,
            })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum FactionFilter {
    #[default]
    Any,
    Unassigned,
    Named(String),
}

#[derive(Default)]
pub struct Filters {
    pub scope: Scope,
    pub query: String,
    pub rarity: Option<Rarity>,
    pub card_type: TypeFilter,
    pub color: ColorFilter,
    pub faction: FactionFilter,
}

impl Filters {
    pub fn active(&self) -> bool {
        !self.query.trim().is_empty()
            || self.rarity.is_some()
            || self.card_type != TypeFilter::Any
            || self.color != ColorFilter::Any
            || self.faction != FactionFilter::Any
    }

    pub fn cards<'a>(
        &self,
        catalog: &'a Catalog,
        owned: &HashMap<String, u32>,
        overrides: &HashMap<String, String>,
    ) -> Vec<&'a Printing> {
        let query = normalize(&self.query);
        let matching = (!query.is_empty()).then(|| {
            catalog
                .printings
                .iter()
                .filter(|p| p.matches(&query).is_some())
                .map(|p| p.number.as_str())
                .collect::<HashSet<_>>()
        });
        let factions =
            (self.faction != FactionFilter::Any).then(|| factions_by_number(catalog, overrides));
        catalog.numbers_where("en", |p| {
            let labels = factions
                .as_ref()
                .and_then(|rows| rows.get(p.number.as_str()));
            let faction_matches = match &self.faction {
                FactionFilter::Any => true,
                FactionFilter::Unassigned => labels.is_none(),
                FactionFilter::Named(key) => {
                    labels.is_some_and(|names| names.iter().any(|label| normalize(label) == *key))
                }
            };
            let has = owned.contains_key(&p.number);
            let scope_matches = match self.scope {
                Scope::Owned => has,
                Scope::All => true,
                Scope::Missing => !has && !p.is_manual(),
            };
            scope_matches
                && matching
                    .as_ref()
                    .is_none_or(|m| m.contains(p.number.as_str()))
                && self.rarity.is_none_or(|r| p.rarity == Some(r))
                && self.card_type.accepts(&p.card_types)
                && self.color.accepts(p.colors.as_deref())
                && faction_matches
        })
    }
}

pub fn set_progress(catalog: &Catalog, owned: &HashMap<String, u32>) -> (usize, usize) {
    let official = catalog.numbers_where("en", |p| !p.is_manual());
    let count = official
        .iter()
        .filter(|p| owned.contains_key(&p.number))
        .count();
    (count, official.len())
}

pub fn owned_by_number(catalog: &Catalog, entries: &[Entry]) -> HashMap<String, u32> {
    let mut owned = HashMap::<String, u32>::new();
    for e in entries {
        if let Some(p) = catalog.printing(&e.printing_id) {
            let count = owned.entry(p.number.clone()).or_default();
            *count = count.saturating_add(e.quantity);
        }
    }
    owned
}

pub struct CollectionCard<'a> {
    pub catalog: &'a Catalog,
    pub printing: &'a Printing,
    pub quantity: u32,
    pub last_added_at: Option<i64>,
    pub reference_art: bool,
}

/// Search each set using the album's rules before merging results. Collector
/// numbers and local faction overrides are meaningful only within a set.
pub fn collection_cards<'a>(
    catalogs: impl IntoIterator<Item = &'a Catalog>,
    set: Option<&str>,
    filters: &Filters,
    entries: &[Entry],
    dates: &HashMap<String, i64>,
    overrides: &FactionOverrides,
) -> Vec<CollectionCard<'a>> {
    let mut inventory = HashMap::<&str, Vec<&Entry>>::new();
    for entry in entries {
        inventory.entry(&entry.printing_id).or_default().push(entry);
    }
    let mut rows = Vec::new();
    let empty = HashMap::new();
    for catalog in catalogs
        .into_iter()
        .filter(|c| set.is_none_or(|s| s == c.code))
    {
        let mut quantities = HashMap::<String, u32>::new();
        let mut owned = HashMap::<&str, CollectionCard<'_>>::new();
        let rank = |p: &Printing, reference| (reference, p.image.is_none(), p.lang != "en");
        for printing in &catalog.printings {
            let Some(copies) = inventory.get(printing.id.as_str()) else {
                continue;
            };
            let quantity = quantities.entry(printing.number.clone()).or_default();
            *quantity = copies
                .iter()
                .fold(*quantity, |n, e| n.saturating_add(e.quantity));
            let last_added_at = dates.get(&printing.id).copied();
            let reference_art = !copies.iter().any(|e| e.language == printing.lang);
            let row = owned.entry(&printing.number).or_insert(CollectionCard {
                catalog,
                printing,
                quantity: 0,
                last_added_at,
                reference_art,
            });
            row.last_added_at = row.last_added_at.max(last_added_at);
            if rank(printing, reference_art) < rank(row.printing, row.reference_art) {
                row.printing = printing;
                row.reference_art = reference_art;
            }
        }
        if quantities.is_empty() {
            continue;
        }
        let labels = overrides.get(&catalog.code).unwrap_or(&empty);
        for printing in filters.cards(catalog, &quantities, labels) {
            if let (Some(mut row), Some(&quantity)) = (
                owned.remove(printing.number.as_str()),
                quantities.get(&printing.number),
            ) {
                row.quantity = quantity;
                rows.push(row);
            }
        }
    }
    // The album's collector-number order breaks ties inside a set.
    rows.sort_by_key(|row| (Reverse(row.last_added_at), row.catalog.code.as_str()));
    rows
}

pub fn factions_by_number<'a>(
    catalog: &'a Catalog,
    overrides: &'a HashMap<String, String>,
) -> HashMap<&'a str, Vec<&'a str>> {
    let mut by_number: HashMap<&str, Vec<&str>> = overrides
        .iter()
        .map(|(number, label)| (number.as_str(), vec![label.as_str()]))
        .collect();
    for p in &catalog.printings {
        if overrides.contains_key(&p.number) || p.factions.is_empty() {
            continue;
        }
        let labels = by_number.entry(&p.number).or_default();
        for label in &p.factions {
            if !labels.contains(&label.as_str()) {
                labels.push(label);
            }
        }
    }
    by_number
}
