use crate::catalog::{
    CardColor, CardType, Catalog, ClassifiedFace, Entry, Printing, Rarity, SearchNames,
    is_foil_finish, normalize, number_key,
};
use crate::store::storage::{StorageLocations, location_matches};
use crate::universe::UniverseFilter;
use schemars::JsonSchema;
use serde::Deserialize;
use std::{
    cmp::Reverse,
    collections::{BTreeMap, HashMap, HashSet},
};

mod properties;
pub use properties::{CardProperties, NumberRange, StatFilter};

pub type FactionOverrides = HashMap<String, HashMap<String, String>>;
pub type FinishDates = HashMap<String, HashMap<String, HashMap<String, i64>>>;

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
    pub fn accepts(self, types: &[CardType]) -> bool {
        match self {
            Self::Any => true,
            Self::InstantOrSorcery => {
                types.contains(&CardType::Instant) || types.contains(&CardType::Sorcery)
            }
            Self::Exact(t) => types.contains(&t),
        }
    }

    pub fn accepts_face(self, face: &ClassifiedFace) -> bool {
        self == Self::Any
            || face.types.as_ref().is_some_and(|types| {
                self.accepts(&CardType::from_type_lines([types.type_line.as_str()]))
            })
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
    pub oracle_text: String,
    pub rarity: Option<Rarity>,
    pub tokens_only: bool,
    pub card_type: TypeFilter,
    pub properties: CardProperties,
    pub color: ColorFilter,
    pub faction: FactionFilter,
    pub universe: UniverseFilter,
    /// Normalized exact artist name, including face-specific credits.
    pub artist: Option<String>,
    pub release_year: Option<u16>,
    /// Actual owned-copy language, not the language of its cached printing.
    pub language: Option<String>,
    /// Only owned Foil and Etched copies.
    pub foils_only: bool,
}

impl Filters {
    pub fn active(&self) -> bool {
        !self.query.trim().is_empty()
            || !self.oracle_text.trim().is_empty()
            || self.rarity.is_some()
            || self.tokens_only
            || self.card_type != TypeFilter::Any
            || self.properties.active()
            || self.color != ColorFilter::Any
            || self.faction != FactionFilter::Any
            || self.universe != UniverseFilter::Any
            || self.artist.is_some()
            || self.release_year.is_some()
            || self.has_copy_filter()
    }

    pub fn matches_artist(&self, printing: &Printing) -> bool {
        self.artist
            .as_ref()
            .is_none_or(|key| printing.artists.iter().any(|a| normalize(&a.name) == *key))
    }

    pub(crate) fn matches_release_year(&self, printing: &Printing) -> bool {
        self.release_year
            .is_none_or(|year| printing.release_year == Some(year))
    }

    pub fn matches_language(&self, entry: &Entry) -> bool {
        self.language
            .as_ref()
            .is_none_or(|key| entry.language == *key)
    }

    pub(crate) fn matches_copy(&self, entry: &Entry) -> bool {
        self.matches_language(entry) && (!self.foils_only || is_foil_finish(&entry.finish))
    }

    fn has_copy_filter(&self) -> bool {
        self.language.is_some() || self.foils_only
    }

    pub fn cards<'a>(
        &self,
        catalog: &'a Catalog,
        owned: &HashMap<String, u32>,
        overrides: &HashMap<String, String>,
    ) -> Vec<&'a Printing> {
        let oracle = self.oracle_matches(catalog.printings.iter());
        self.cards_with_oracle(catalog, owned, overrides, &oracle)
    }

    pub(crate) fn cards_with_oracle<'a>(
        &self,
        catalog: &'a Catalog,
        owned: &HashMap<String, u32>,
        overrides: &HashMap<String, String>,
        oracle: &OracleMatches<'_>,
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
        self.cards_matching(
            catalog.printings.iter(),
            owned,
            overrides,
            matching.as_ref(),
            oracle,
        )
    }

    pub(crate) fn oracle_matches<'a>(
        &self,
        printings: impl Iterator<Item = &'a Printing> + Clone,
    ) -> OracleMatches<'a> {
        let phrase = normalize_oracle_phrase(&self.oracle_text);
        if phrase.is_empty() {
            return OracleMatches(None);
        }

        let mut matches = HashSet::new();
        let mut references = HashMap::<_, Vec<_>>::new();
        for printing in printings.clone() {
            if printing
                .oracle_text
                .iter()
                .flatten()
                .any(|section| normalize_oracle_phrase(&section.text).contains(&phrase))
            {
                matches.insert(printing.id.as_str());
                if !printing.is_manual() {
                    references
                        .entry(localization_key(printing))
                        .or_default()
                        .push(printing.classification.oracle_id);
                }
            }
        }

        // A missing localization can use saved English rules for the same
        // catalog printing. A manual entry or conflicting Oracle ID cannot.
        for printing in printings.filter(|p| !p.is_manual() && p.oracle_text.is_none()) {
            if references
                .get(&localization_key(printing))
                .is_some_and(|ids| {
                    ids.iter().any(|id| {
                        id.is_none()
                            || printing.classification.oracle_id.is_none()
                            || *id == printing.classification.oracle_id
                    })
                })
            {
                matches.insert(printing.id.as_str());
            }
        }
        OracleMatches(Some(matches))
    }

    fn cards_matching<'a, 'b>(
        &self,
        printings: impl Iterator<Item = &'a Printing> + Clone,
        owned: &HashMap<String, u32>,
        overrides: &'b HashMap<String, String>,
        matching: Option<&HashSet<&str>>,
        oracle: &OracleMatches<'_>,
    ) -> Vec<&'a Printing>
    where
        'a: 'b,
    {
        let factions = (self.faction != FactionFilter::Any).then(|| {
            printing_factions(printings.clone().map(|p| -> &'b Printing { p }), overrides)
        });
        Catalog::representative_numbers(
            "en",
            printings.filter(|p| {
                let labels = factions
                    .as_ref()
                    .and_then(|rows| rows.get(p.number.as_str()));
                let faction_matches = match &self.faction {
                    FactionFilter::Any => true,
                    FactionFilter::Unassigned => labels.is_none(),
                    FactionFilter::Named(key) => labels
                        .is_some_and(|names| names.iter().any(|label| normalize(label) == *key)),
                };
                let has = owned.contains_key(&p.number);
                let scope_matches = match (self.scope, self.has_copy_filter()) {
                    (Scope::Owned, _) | (Scope::All, true) => has,
                    (Scope::All, false) => true,
                    (Scope::Missing, false) => !has && !p.is_manual(),
                    (Scope::Missing, true) => false,
                };
                scope_matches
                    && matching
                        .as_ref()
                        .is_none_or(|m| m.contains(p.number.as_str()))
                    && (!self.tokens_only || p.token_status() == Some(true))
                    && self.rarity.is_none_or(|r| p.non_token_rarity() == Some(r))
                    && self.card_type.accepts(&p.card_types)
                    && self.properties.matches(&p.classification, self.card_type)
                    && self.color.accepts(p.colors.as_deref())
                    && faction_matches
                    && self.universe.accepts(p)
                    && self.matches_artist(p)
                    && oracle.contains(&p.id)
            }),
        )
    }
}

pub(crate) struct OracleMatches<'a>(Option<HashSet<&'a str>>);

impl OracleMatches<'_> {
    pub(crate) fn contains(&self, id: &str) -> bool {
        self.0.as_ref().is_none_or(|ids| ids.contains(id))
    }
}

fn localization_key(printing: &Printing) -> (&str, &str, &str) {
    (&printing.set, &printing.number, &printing.name)
}

fn normalize_oracle_phrase(text: &str) -> String {
    let normalized = normalize(text);
    normalized.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn set_progress(catalog: &Catalog, owned: &HashMap<String, u32>) -> (usize, usize) {
    official_set_progress(catalog, |number| owned.contains_key(number))
}

fn official_set_progress(catalog: &Catalog, owns: impl Fn(&str) -> bool) -> (usize, usize) {
    let official: HashSet<_> = catalog
        .printings
        .iter()
        .filter(|p| !p.is_manual())
        .map(|p| p.number.as_str())
        .collect();
    let count = official.iter().filter(|number| owns(number)).count();
    (count, official.len())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetCoverage {
    Known { owned: usize, total: usize },
    Unknown { owned: usize },
}

impl SetCoverage {
    pub fn from_catalog(
        catalog: &Catalog,
        complete: bool,
        set_numbers: Option<&HashSet<String>>,
        owned_ids: &HashSet<&str>,
    ) -> Self {
        Self::from_owned_printings(
            catalog,
            complete,
            set_numbers,
            catalog
                .printings
                .iter()
                .filter(|p| owned_ids.contains(p.id.as_str())),
        )
    }

    pub fn from_owned_printings<'a>(
        catalog: &Catalog,
        complete: bool,
        set_numbers: Option<&HashSet<String>>,
        printings: impl Iterator<Item = &'a Printing>,
    ) -> Self {
        let owned_numbers: HashSet<_> = printings.map(|p| p.number.as_str()).collect();
        let (owned, total) = if let Some(set_numbers) = set_numbers {
            (
                owned_numbers
                    .iter()
                    .filter(|number| set_numbers.contains(**number))
                    .count(),
                set_numbers.len(),
            )
        } else if complete {
            official_set_progress(catalog, |number| owned_numbers.contains(number))
        } else {
            (0, 0)
        };
        if total > 0 {
            return Self::Known { owned, total };
        }
        Self::Unknown {
            owned: owned_numbers.len(),
        }
    }

    pub fn fraction(self) -> Option<(usize, usize)> {
        match self {
            Self::Known { owned, total } => Some((owned, total)),
            Self::Unknown { .. } => None,
        }
    }
}

pub fn owned_by_number<'a>(
    catalog: &Catalog,
    entries: impl IntoIterator<Item = &'a Entry>,
) -> HashMap<String, u32> {
    let mut owned = HashMap::<String, u32>::new();
    for e in entries {
        if let Some(p) = catalog.printing(&e.printing_id) {
            let count = owned.entry(p.number.clone()).or_default();
            *count = count.saturating_add(e.quantity);
        }
    }
    owned
}

pub struct FinishCard<'a> {
    pub catalog: &'a Catalog,
    pub printing: &'a Printing,
    /// Position of the representative printing in this catalog.
    pub printing_index: usize,
    pub finish: &'a str,
    pub language: &'a str,
    pub quantity: u32,
    pub last_added_at: Option<i64>,
    pub reference_art: bool,
}

impl<'a> FinishCard<'a> {
    pub fn display_name(&self) -> &'a str {
        if self.reference_art {
            &self.printing.name
        } else {
            self.printing.display_name()
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReleaseYearSort {
    YearAsc,
    YearDesc,
}

impl ReleaseYearSort {
    pub fn key(self, year: Option<u16>) -> (bool, Option<u16>) {
        let order = match self {
            Self::YearAsc => year,
            Self::YearDesc => year.map(|year| u16::MAX - year),
        };
        (year.is_none(), order)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GallerySort {
    #[default]
    Default,
    Name,
    YearAsc,
    YearDesc,
    PriceAsc,
    PriceDesc,
    QuantityAsc,
    QuantityDesc,
}

impl GallerySort {
    pub fn by_price(self) -> bool {
        matches!(self, Self::PriceAsc | Self::PriceDesc)
    }

    pub fn by_year(self) -> bool {
        matches!(self, Self::YearAsc | Self::YearDesc)
    }

    /// Keep the gallery's established order for ties. Missing values sort last.
    pub fn apply(
        self,
        rows: &mut [FinishCard<'_>],
        quote: impl Fn(&FinishCard<'_>) -> Option<i64>,
    ) {
        match self {
            Self::Default => {}
            Self::Name => rows.sort_by_cached_key(|row| normalize(row.display_name())),
            Self::YearAsc => {
                rows.sort_by_key(|row| ReleaseYearSort::YearAsc.key(row.printing.release_year))
            }
            Self::YearDesc => {
                rows.sort_by_key(|row| ReleaseYearSort::YearDesc.key(row.printing.release_year))
            }
            Self::PriceAsc => rows.sort_by_cached_key(|row| {
                let price = quote(row);
                (price.is_none(), price)
            }),
            Self::PriceDesc => rows.sort_by_cached_key(|row| {
                let price = quote(row);
                (price.is_none(), Reverse(price))
            }),
            Self::QuantityAsc => rows.sort_by_key(|row| row.quantity),
            Self::QuantityDesc => rows.sort_by_key(|row| Reverse(row.quantity)),
        }
    }
}

pub(crate) type Inventory<'a> = HashMap<&'a str, Vec<&'a Entry>>;

pub(crate) fn index_inventory<'a>(entries: &'a [Entry], filters: &Filters) -> Inventory<'a> {
    let mut inventory = Inventory::new();
    for entry in entries.iter().filter(|e| filters.matches_copy(e)) {
        inventory.entry(&entry.printing_id).or_default().push(entry);
    }
    inventory
}

pub fn finish_cards<'a>(
    catalog: &'a Catalog,
    filters: &Filters,
    entries: &'a [Entry],
    dates: &FinishDates,
    overrides: &HashMap<String, String>,
) -> Vec<FinishCard<'a>> {
    let index = OwnedPrintings::new(std::iter::once(catalog), entries);
    index.set_cards(catalog, filters, entries, dates, overrides)
}

/// One entry per cached language/printing of an owned collector number.
/// Search can match a localized alias even when only another language is owned.
#[derive(Default)]
pub struct OwnedPrintings {
    sets: HashMap<String, Vec<(usize, SearchNames)>>,
}

impl OwnedPrintings {
    pub fn new<'a>(catalogs: impl IntoIterator<Item = &'a Catalog>, entries: &[Entry]) -> Self {
        let owned: HashSet<_> = entries
            .iter()
            .filter(|e| e.quantity > 0)
            .map(|e| e.printing_id.as_str())
            .collect();
        let mut sets = HashMap::new();
        for catalog in catalogs {
            let numbers: HashSet<_> = catalog
                .printings
                .iter()
                .filter(|p| owned.contains(p.id.as_str()))
                .map(|p| p.number.as_str())
                .collect();
            if !numbers.is_empty() {
                let variants = catalog
                    .printings
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| numbers.contains(p.number.as_str()))
                    .map(|(i, p)| (i, SearchNames::new(p)))
                    .collect();
                sets.insert(catalog.code.clone(), variants);
            }
        }
        Self { sets }
    }

    pub fn has_set(&self, code: &str) -> bool {
        self.sets.contains_key(code)
    }

    fn positions(&self, catalog: &Catalog) -> &[(usize, SearchNames)] {
        self.sets
            .get(catalog.code.as_str())
            .map_or(&[], Vec::as_slice)
    }

    pub fn printings<'a>(
        &'a self,
        catalog: &'a Catalog,
    ) -> impl Iterator<Item = &'a Printing> + Clone {
        self.positions(catalog)
            .iter()
            .filter_map(|(i, _)| catalog.printings.get(*i))
    }

    pub fn set_cards<'a>(
        &self,
        catalog: &'a Catalog,
        filters: &Filters,
        entries: &'a [Entry],
        dates: &FinishDates,
        overrides: &HashMap<String, String>,
    ) -> Vec<FinishCard<'a>> {
        let query = normalize(&filters.query);
        let number = number_key(&query);
        finish_cards_indexed(
            catalog,
            filters,
            &index_inventory(entries, filters),
            dates,
            overrides,
            self.positions(catalog),
            (&query, &number, None),
        )
    }

    pub fn collection_cards<'a>(
        &self,
        catalogs: impl IntoIterator<Item = &'a Catalog>,
        set: Option<&str>,
        filters: &Filters,
        entries: &'a [Entry],
        dates: &FinishDates,
        overrides: &FactionOverrides,
    ) -> Vec<FinishCard<'a>> {
        self.collection_cards_with_locations(
            catalogs,
            set,
            (filters, None),
            entries,
            dates,
            overrides,
        )
    }

    pub fn collection_cards_with_locations<'a>(
        &self,
        catalogs: impl IntoIterator<Item = &'a Catalog>,
        set: Option<&str>,
        (filters, locations): (&Filters, Option<&StorageLocations>),
        entries: &'a [Entry],
        dates: &FinishDates,
        overrides: &FactionOverrides,
    ) -> Vec<FinishCard<'a>> {
        let empty = HashMap::new();
        let inventory = index_inventory(entries, filters);
        let query = normalize(&filters.query);
        let number = number_key(&query);
        let mut rows: Vec<_> = catalogs
            .into_iter()
            .filter(|c| set.is_none_or(|s| s == c.code))
            .flat_map(|c| {
                finish_cards_indexed(
                    c,
                    filters,
                    &inventory,
                    dates,
                    overrides.get(&c.code).unwrap_or(&empty),
                    self.positions(c),
                    (&query, &number, locations),
                )
            })
            .collect();
        // The album's collector-number order breaks ties inside a set.
        rows.sort_by_key(|row| (Reverse(row.last_added_at), row.catalog.code.as_str()));
        rows
    }
}

/// Owned gallery rows distinguish the actual language and finish of each
/// copy. Collector-number search and set progress still work across variants.
fn finish_cards_indexed<'a>(
    catalog: &'a Catalog,
    filters: &Filters,
    inventory: &Inventory<'a>,
    dates: &FinishDates,
    overrides: &HashMap<String, String>,
    printings: &[(usize, SearchNames)],
    (query, number, locations): (&str, &str, Option<&StorageLocations>),
) -> Vec<FinishCard<'a>> {
    let mut quantities = HashMap::<String, u32>::new();
    let mut groups = HashMap::<&str, BTreeMap<(&str, &str), FinishCard<'_>>>::new();
    let variants = printings
        .iter()
        .filter_map(|(i, _)| catalog.printings.get(*i));
    let oracle = filters.oracle_matches(variants.clone());
    let rank =
        |p: &Printing, language: &str| (p.lang != language, p.image.is_none(), p.lang != "en");
    for &(printing_index, _) in printings {
        let Some(printing) = catalog.printings.get(printing_index) else {
            continue;
        };
        let Some(copies) = inventory
            .get(printing.id.as_str())
            .filter(|_| oracle.contains(&printing.id))
        else {
            continue;
        };
        for copy in copies.iter().copied().filter(|copy| copy.quantity > 0) {
            let quantity = quantities.entry(printing.number.clone()).or_default();
            *quantity = quantity.saturating_add(copy.quantity);
            if !filters.matches_artist(printing) || !filters.matches_release_year(printing) {
                continue;
            }
            let (finish, language) = (copy.finish.as_str(), copy.language.as_str());
            let last_added_at = dates
                .get(&printing.id)
                .and_then(|d| d.get(finish))
                .and_then(|d| d.get(language))
                .copied();
            let row = groups
                .entry(&printing.number)
                .or_default()
                .entry((finish, language))
                .or_insert(FinishCard {
                    catalog,
                    printing,
                    printing_index,
                    finish,
                    language,
                    quantity: 0,
                    last_added_at,
                    reference_art: language != printing.lang,
                });
            row.last_added_at = row.last_added_at.max(last_added_at);
            if rank(printing, language) < rank(row.printing, language) {
                row.printing = printing;
                row.printing_index = printing_index;
                row.reference_art = language != printing.lang;
            }
            row.quantity = row.quantity.saturating_add(copy.quantity);
        }
    }
    if groups.is_empty() {
        return Vec::new();
    }
    let matching = (!query.is_empty()).then(|| {
        printings
            .iter()
            .filter_map(|(i, key)| {
                let p = catalog.printings.get(*i)?;
                (quantities.contains_key(p.number.as_str()) && key.matches(query, number).is_some())
                    .then_some(p.number.as_str())
            })
            .collect::<HashSet<_>>()
    });
    filters
        .cards_matching(
            variants,
            &quantities,
            overrides,
            matching.as_ref().filter(|_| locations.is_none()),
            &oracle,
        )
        .into_iter()
        .filter_map(|p| groups.remove(p.number.as_str()))
        .flat_map(|group| {
            let mut rows: Vec<_> = group
                .into_values()
                .filter(|row| {
                    matching
                        .as_ref()
                        .is_none_or(|numbers| numbers.contains(row.printing.number.as_str()))
                        || locations.is_some_and(|locations| {
                            location_matches(
                                locations.get(row.printing, row.language, row.finish),
                                query,
                            )
                        })
                })
                .collect();
            rows.sort_by_key(|row| match row.finish {
                "nonfoil" => 0,
                "foil" => 1,
                _ => 2,
            });
            rows
        })
        .collect()
}

pub fn collection_cards<'a>(
    catalogs: impl IntoIterator<Item = &'a Catalog>,
    set: Option<&str>,
    filters: &Filters,
    entries: &'a [Entry],
    dates: &FinishDates,
    overrides: &FactionOverrides,
) -> Vec<FinishCard<'a>> {
    let catalogs: Vec<_> = catalogs
        .into_iter()
        .filter(|c| set.is_none_or(|s| s == c.code))
        .collect();
    OwnedPrintings::new(catalogs.iter().copied(), entries)
        .collection_cards(catalogs, None, filters, entries, dates, overrides)
}

pub fn factions_by_number<'a>(
    catalog: &'a Catalog,
    overrides: &'a HashMap<String, String>,
) -> HashMap<&'a str, Vec<&'a str>> {
    printing_factions(catalog.printings.iter(), overrides)
}

fn printing_factions<'a>(
    printings: impl Iterator<Item = &'a Printing>,
    overrides: &'a HashMap<String, String>,
) -> HashMap<&'a str, Vec<&'a str>> {
    let mut by_number: HashMap<&str, Vec<&str>> = overrides
        .iter()
        .map(|(number, label)| (number.as_str(), vec![label.as_str()]))
        .collect();
    for p in printings {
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
