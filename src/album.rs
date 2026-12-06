use crate::catalog::{CardColor, CardType, Catalog, Entry, Printing, Rarity, normalize};
use schemars::JsonSchema;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};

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
