use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use unicode_normalization::UnicodeNormalization;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Printing {
    pub id: String,
    pub set: String,
    pub number: String,
    pub name: String,
    pub printed_name: Option<String>,
    pub lang: String,
    pub finishes: Vec<String>,
    pub image: Option<String>,
    pub marketplace_id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rarity: Option<Rarity>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub card_types: Vec<CardType>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub colors: Option<Vec<CardColor>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub factions: Vec<String>,
    /// Missing on legacy or incomplete imports, present and empty for cards
    /// that have no rules text. Desktop cache only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oracle_text: Option<Vec<OracleSection>>,
    /// Ordered Scryfall costs, one per face. An empty string is no cost,
    /// distinct from an explicit {0} and from unavailable metadata.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mana_costs: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "CardClassification::is_empty")]
    pub classification: CardClassification,
    /// Direct Scryfall relationships. An empty list means the source has none;
    /// None means this printing has not been checked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub related_parts: Option<Vec<RelatedPart>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub artists: Vec<ArtistCredit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_year: Option<u16>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum PartKind {
    Token,
    MeldPart,
    MeldResult,
    ComboPiece,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct RelatedPart {
    pub id: uuid::Uuid,
    pub component: PartKind,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ArtistCredit {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub face: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct OracleSection {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heading: Option<String>,
    pub text: String,
}

/// Catalog facts used for grouping cards and printings, separate from owned
/// copies. A missing source field stays unknown, not zero, empty or false.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct CardClassification {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oracle_id: Option<uuid::Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mana_value: Option<serde_json::Number>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_identity: Option<Vec<CardColor>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keywords: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub faces: Option<Vec<ClassifiedFace>>,
    #[serde(default, skip_serializing_if = "PrintTreatment::is_empty")]
    pub treatment: PrintTreatment,
}

impl CardClassification {
    pub fn is_empty(&self) -> bool {
        self.oracle_id.is_none()
            && self.mana_value.is_none()
            && self.color_identity.is_none()
            && self.keywords.is_none()
            && self.faces.is_none()
            && self.treatment.is_empty()
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ClassifiedFace {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oracle_id: Option<uuid::Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mana_value: Option<serde_json::Number>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub types: Option<ClassifiedTypes>,
    /// Printed values may be numeric or expressions such as "*" or "1+*".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub power: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub toughness: Option<String>,
}

impl ClassifiedFace {
    pub fn missing_combat_stats(&self) -> bool {
        (self.power.is_none() || self.toughness.is_none())
            && self.types.as_ref().is_some_and(|types| {
                CardType::from_type_lines([types.type_line.as_str()]).contains(&CardType::Creature)
                    || types
                        .subtypes
                        .iter()
                        .any(|kind| matches!(kind.as_str(), "Vehicle" | "Spacecraft"))
            })
    }
}

/// Keep the canonical line alongside the derived facet values.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ClassifiedTypes {
    pub type_line: String,
    pub supertypes: Vec<String>,
    pub subtypes: Vec<String>,
}

impl ClassifiedTypes {
    pub fn from_type_line(line: &str) -> Option<Self> {
        let line = line.trim();
        if line.is_empty() {
            return None;
        }
        let (prefix, subtypes) = line
            .split_once(['—', '–'])
            .or_else(|| line.split_once(" - "))
            .map_or((line, ""), |(prefix, rest)| (prefix, rest.trim()));
        let supertypes = prefix
            .split_whitespace()
            .filter(|&word| matches!(word, "Basic" | "Legendary" | "Ongoing" | "Snow" | "World"))
            .map(str::to_owned)
            .collect();
        let subtypes = if subtypes.is_empty() {
            Vec::new()
        } else if prefix.split_whitespace().any(|word| word == "Plane") {
            vec![subtypes.to_owned()]
        } else {
            let creature_types = prefix
                .split_whitespace()
                .any(|word| matches!(word, "Creature" | "Kindred" | "Tribal"));
            let mut words = subtypes.split_whitespace().peekable();
            let mut types = Vec::new();
            while let Some(word) = words.next() {
                // Comprehensive Rules 205.3b and 205.3m treat Time Lord as one type.
                if creature_types && word == "Time" && words.next_if_eq(&"Lord").is_some() {
                    types.push("Time Lord".into());
                } else {
                    types.push(word.to_owned());
                }
            }
            types
        };
        Some(Self {
            type_line: line.into(),
            supertypes,
            subtypes,
        })
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct PrintTreatment {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub set_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border_color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame_effects: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full_art: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub promo: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub promo_types: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reprint: Option<bool>,
}

impl PrintTreatment {
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Rarity {
    Common,
    Uncommon,
    Rare,
    Mythic,
    Special,
    Bonus,
}

impl Rarity {
    pub fn from_scryfall(value: &str) -> Option<Self> {
        Some(match value {
            "common" => Self::Common,
            "uncommon" => Self::Uncommon,
            "rare" => Self::Rare,
            "mythic" => Self::Mythic,
            "special" => Self::Special,
            "bonus" => Self::Bonus,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CardType {
    Artifact,
    Battle,
    Conspiracy,
    Creature,
    Dungeon,
    Enchantment,
    Instant,
    Kindred,
    Land,
    Phenomenon,
    Plane,
    Planeswalker,
    Scheme,
    Sorcery,
    Vanguard,
}

impl CardType {
    pub fn from_type_lines<'a>(lines: impl IntoIterator<Item = &'a str>) -> Vec<Self> {
        let mut types = Vec::new();
        for face in lines.into_iter().flat_map(|line| line.split("//")) {
            let category = face.split(['—', '–']).next().unwrap_or_default();
            for word in category.split_whitespace() {
                let t = match word {
                    "Artifact" => Self::Artifact,
                    "Battle" => Self::Battle,
                    "Conspiracy" => Self::Conspiracy,
                    "Creature" => Self::Creature,
                    "Dungeon" => Self::Dungeon,
                    "Enchantment" => Self::Enchantment,
                    "Instant" => Self::Instant,
                    "Kindred" | "Tribal" => Self::Kindred,
                    "Land" => Self::Land,
                    "Phenomenon" => Self::Phenomenon,
                    "Plane" => Self::Plane,
                    "Planeswalker" => Self::Planeswalker,
                    "Scheme" => Self::Scheme,
                    "Sorcery" => Self::Sorcery,
                    "Vanguard" => Self::Vanguard,
                    _ => continue,
                };
                if !types.contains(&t) {
                    types.push(t);
                }
            }
        }
        types
    }
}

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum CardColor {
    White,
    Blue,
    Black,
    Red,
    Green,
}

impl CardColor {
    pub const ALL: [Self; 5] = [Self::White, Self::Blue, Self::Black, Self::Red, Self::Green];

    pub fn from_scryfall(code: &str) -> Option<Self> {
        Some(match code {
            "W" => Self::White,
            "U" => Self::Blue,
            "B" => Self::Black,
            "R" => Self::Red,
            "G" => Self::Green,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Catalog {
    pub code: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_year: Option<u16>,
    pub printings: Vec<Printing>,
}

/// Missing offline gallery fields, keyed by exact Scryfall printing ID.
#[derive(Clone, Debug, Default)]
pub struct GalleryMetadata {
    pub release_year: Option<u16>,
    pub printings: HashMap<String, GalleryFields>,
}

#[derive(Clone, Debug, Default)]
pub struct GalleryFields {
    pub mana_costs: Option<Vec<String>>,
    pub classification: CardClassification,
    pub related_parts: Option<Vec<RelatedPart>>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, JsonSchema)]
pub struct Entry {
    pub printing_id: String,
    /// Actual language of the owned copy, including manual language labels.
    pub language: String,
    pub finish: String,
    #[schemars(range(min = 1))]
    pub quantity: u32,
}

/// A paper copy identified by the markings on the card, not a catalog ID.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct NumberedEntry {
    /// Printed set code.
    pub set: String,
    /// Printed collector number, including any suffix.
    pub collector_number: String,
    /// Actual copy language, such as en or de.
    pub language: String,
    pub finish: ManualFinish,
    #[schemars(range(min = 1, max = crate::store::MAX_QUANTITY))]
    pub quantity: u32,
}

/// A reviewed paper copy when a catalog printing ID is not available.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ManualCard {
    /// Name as entered. It may be the name printed on the card.
    pub name: String,
    /// Set code when known, without any requirement to have loaded the set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub set: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub set_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collector_number: Option<String>,
    pub language: String,
    pub finish: ManualFinish,
    #[schemars(range(min = 1))]
    pub quantity: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ManualFinish {
    #[default]
    Nonfoil,
    Foil,
    Etched,
}

impl ManualFinish {
    pub const ALL: [Self; 3] = [Self::Nonfoil, Self::Foil, Self::Etched];

    pub fn key(self) -> &'static str {
        match self {
            Self::Nonfoil => "nonfoil",
            Self::Foil => "foil",
            Self::Etched => "etched",
        }
    }
}

pub(crate) fn is_foil_finish(finish: &str) -> bool {
    matches!(finish, "foil" | "etched")
}

/// The album's owned copies, independently of gallery filters or set progress.
#[derive(Debug, Default, Serialize)]
pub struct CollectionSummary {
    pub unique_cards: u64,
    pub copies: u64,
    pub foils: u64,
    pub tokens: u64,
    pub instants_or_sorceries: u64,
    pub unknown_type: u64,
    pub unknown_rarity: u64,
    pub multicolor: u64,
    pub colorless: u64,
    pub unknown_color: u64,
    pub by_language: HashMap<String, u64>,
    by_type: HashMap<CardType, u64>,
    by_rarity: HashMap<Rarity, u64>,
    by_color: HashMap<CardColor, u64>,
}

impl CollectionSummary {
    pub fn from_entries(catalog: &Catalog, entries: &[Entry]) -> Self {
        Self::from_printings(catalog.printings.iter(), entries)
    }

    pub fn from_printings<'a>(
        printings: impl IntoIterator<Item = &'a Printing>,
        entries: &[Entry],
    ) -> Self {
        let printings: HashMap<_, _> = printings.into_iter().map(|p| (p.id.as_str(), p)).collect();
        let mut summary = Self::default();
        let mut unique = HashSet::new();
        for entry in entries {
            let quantity = u64::from(entry.quantity);
            if quantity == 0 {
                continue;
            }
            summary.copies += quantity;
            *summary
                .by_language
                .entry(entry.language.clone())
                .or_default() += quantity;
            if is_foil_finish(&entry.finish) {
                summary.foils += quantity;
            }
            let printing = printings.get(entry.printing_id.as_str());
            // Use the gallery's set/number grouping across languages and finishes.
            // Manual cards with no collector number already have an internal number.
            let key = printing
                .filter(|p| !p.number.is_empty())
                .map_or((None, entry.printing_id.as_str()), |p| {
                    (Some(p.set.as_str()), p.number.as_str())
                });
            if unique.insert(key) {
                summary.unique_cards += 1;
            }
            if printing.is_some_and(|p| p.token_status() == Some(true)) {
                summary.tokens += quantity;
            } else if let Some(rarity) = printing.and_then(|p| p.rarity) {
                *summary.by_rarity.entry(rarity).or_default() += quantity;
            } else {
                summary.unknown_rarity += quantity;
            }
            match printing.and_then(|p| p.colors.as_deref()) {
                None => summary.unknown_color += quantity,
                Some([]) => summary.colorless += quantity,
                Some([color]) => *summary.by_color.entry(*color).or_default() += quantity,
                Some(_) => summary.multicolor += quantity,
            }
            let types = printing.map_or(&[][..], |p| p.card_types.as_slice());
            if types.is_empty() {
                summary.unknown_type += quantity;
            }
            if types.contains(&CardType::Instant) || types.contains(&CardType::Sorcery) {
                summary.instants_or_sorceries += quantity;
            }
            // An artifact creature contributes to both categories, but each
            // type counts once even if it is repeated on a card's other face.
            for (index, &kind) in types.iter().enumerate() {
                if !types.iter().take(index).any(|&earlier| earlier == kind) {
                    *summary.by_type.entry(kind).or_default() += quantity;
                }
            }
        }
        summary
    }

    pub fn of_type(&self, kind: CardType) -> u64 {
        self.by_type.get(&kind).copied().unwrap_or_default()
    }

    pub fn of_rarity(&self, rarity: Rarity) -> u64 {
        self.by_rarity.get(&rarity).copied().unwrap_or_default()
    }

    pub fn of_color(&self, color: CardColor) -> u64 {
        self.by_color.get(&color).copied().unwrap_or_default()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Batch {
    pub id: uuid::Uuid,
    pub set: String,
    pub entries: Vec<Entry>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Match {
    ExactNumber,
    ExactName,
    PartialName,
}

pub(crate) struct SearchNames {
    name: String,
    printed: Option<String>,
    number: Option<String>,
}

impl SearchNames {
    pub(crate) fn new(printing: &Printing) -> Self {
        Self {
            name: normalize(&printing.name),
            printed: printing.printed_name.as_deref().map(normalize),
            number: printing.collector_number().map(number_key),
        }
    }

    pub(crate) fn matches(&self, query: &str, number: &str) -> Option<Match> {
        if self.number.as_deref() == Some(number) {
            Some(Match::ExactNumber)
        } else if self.name == query || self.printed.as_deref() == Some(query) {
            Some(Match::ExactName)
        } else if self.name.contains(query)
            || self.printed.as_ref().is_some_and(|p| p.contains(query))
        {
            Some(Match::PartialName)
        } else {
            None
        }
    }
}

pub fn normalize(s: &str) -> String {
    s.trim().nfkc().flat_map(char::to_lowercase).collect()
}

pub fn language_key(s: &str) -> Option<String> {
    let v = normalize(s);
    (!v.is_empty() && v.chars().count() <= 64 && !v.chars().any(char::is_control)).then_some(v)
}

pub(crate) fn number_key(s: &str) -> String {
    let n = normalize(s);
    let n = n.trim_start_matches('#');
    let digits = n.bytes().take_while(u8::is_ascii_digit).count();
    let zeroes = n.bytes().take_while(|&b| b == b'0').count();
    n[zeroes.min(digits.saturating_sub(1))..].to_owned()
}

pub fn number_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    fn parts(n: &str) -> (Option<u32>, &str) {
        let i = n.bytes().take_while(u8::is_ascii_digit).count();
        (n[..i].parse().ok(), &n[i..])
    }
    let (a_num, a_end) = parts(a);
    let (b_num, b_end) = parts(b);
    a_num.cmp(&b_num).then_with(|| a_end.cmp(b_end))
}

impl Printing {
    pub(crate) const MANUAL_PREFIX: &str = "manual:";

    /// The catalog layout identifies tokens independently of source rarity.
    /// Older cache entries and manual cards may not have a known layout.
    pub fn token_status(&self) -> Option<bool> {
        self.classification
            .treatment
            .layout
            .as_deref()
            .map(|layout| matches!(layout, "token" | "double_faced_token"))
    }

    pub fn non_token_rarity(&self) -> Option<Rarity> {
        if self.token_status() == Some(true) {
            None
        } else {
            self.rarity
        }
    }

    pub fn is_manual(&self) -> bool {
        self.id.starts_with(Self::MANUAL_PREFIX)
    }

    pub fn collector_number(&self) -> Option<&str> {
        // A distinct internal key keeps unnumbered local cards apart in album
        // grouping without making up a number that appears on the card.
        if self.number.starts_with(Self::MANUAL_PREFIX) {
            return self.number.split_once('|').map(|(_, printed)| printed);
        }
        (!self.number.is_empty()).then_some(self.number.as_str())
    }

    pub fn display_name(&self) -> &str {
        self.printed_name.as_deref().unwrap_or(&self.name)
    }

    pub fn matches(&self, query: &str) -> Option<Match> {
        if query.is_empty() {
            return Some(Match::PartialName);
        }
        SearchNames::new(self).matches(query, &number_key(query))
    }
}

impl Catalog {
    /// Cards with no set code do not have a set-list entry.
    pub fn has_owned_printing(&self, owned_ids: &HashSet<&str>) -> bool {
        !self.code.is_empty()
            && self
                .printings
                .iter()
                .any(|printing| owned_ids.contains(printing.id.as_str()))
    }

    pub fn matches_set_query(&self, input: &str) -> bool {
        let query = normalize(input);
        query.is_empty()
            || normalize(&self.code).contains(&query)
            || normalize(&self.name).contains(&query)
    }

    pub fn printing(&self, id: &str) -> Option<&Printing> {
        self.printings.iter().find(|p| p.id == id)
    }

    // One representative per collector number. A localized exact match wins over
    // a different language; English is a predictable fallback for manual entry.
    pub fn numbers(&self, language: &str) -> Vec<&Printing> {
        self.numbers_where(language, |_| true)
    }

    pub fn numbers_where(
        &self,
        language: &str,
        include: impl Fn(&Printing) -> bool,
    ) -> Vec<&Printing> {
        Self::representative_numbers(language, self.printings.iter().filter(|p| include(p)))
    }

    pub(crate) fn representative_numbers<'a>(
        language: &str,
        printings: impl Iterator<Item = &'a Printing>,
    ) -> Vec<&'a Printing> {
        let mut best = std::collections::BTreeMap::<&str, &Printing>::new();
        let rank = |p: &Printing| (p.lang != language, p.lang != "en", p.image.is_none());
        for p in printings {
            best.entry(&p.number)
                .and_modify(|q| {
                    if rank(p) < rank(q) {
                        *q = p;
                    }
                })
                .or_insert(p);
        }
        let mut rows: Vec<_> = best.into_values().collect();
        rows.sort_by(|a, b| number_cmp(&a.number, &b.number));
        rows
    }

    pub fn candidates(&self, input: &str, language: &str) -> Vec<&Printing> {
        let query = normalize(input);
        if query.is_empty() {
            return Vec::new();
        }
        let mut scores = std::collections::HashMap::<&str, u8>::new();
        for p in &self.printings {
            let Some(m) = p.matches(&query) else { continue };
            let score = match m {
                Match::ExactNumber => 0,
                Match::ExactName => 1,
                Match::PartialName => 2,
            };
            scores
                .entry(&p.number)
                .and_modify(|q| *q = (*q).min(score))
                .or_insert(score);
        }
        let mut hits: Vec<_> = self
            .numbers(language)
            .into_iter()
            .filter_map(|p| scores.get(p.number.as_str()).map(|&score| (score, p)))
            .collect();
        let exact = hits.iter().map(|(score, _)| *score).min();
        if matches!(exact, Some(0 | 1)) {
            hits.retain(|(score, _)| Some(*score) == exact);
        }
        hits.into_iter().map(|(_, p)| p).collect()
    }
}

#[cfg(test)]
pub mod fixture {
    use super::*;
    pub fn catalog() -> Catalog {
        let make = |id: &str, lang: &str, name: &str, number: &str| Printing {
            id: id.into(),
            set: "demo".into(),
            number: number.into(),
            name: "Paper Lantern".into(),
            printed_name: Some(name.into()),
            lang: lang.into(),
            finishes: vec!["nonfoil".into(), "foil".into()],
            image: None,
            marketplace_id: Some(19),
            rarity: Some(Rarity::Rare),
            card_types: vec![CardType::Artifact],
            colors: Some(vec![]),
            factions: vec!["Izzet".into()],
            oracle_text: Some(vec![OracleSection {
                heading: None,
                text: "Synthetic Oracle text for a card fixture.".into(),
            }]),
            mana_costs: None,
            classification: CardClassification::default(),
            related_parts: None,
            artists: vec![ArtistCredit {
                name: "Example Artist".into(),
                face: None,
            }],
            release_year: Some(2001),
        };
        Catalog {
            code: "demo".into(),
            name: "Paper Garden".into(),
            release_year: None,
            printings: vec![
                make("en-47a", "en", "Paper Lantern", "47a"),
                make("ja-47a", "ja", "紙のランタン", "47a"),
                make("de-47a", "de", "Papierlaterne", "47a"),
                make("en-122", "en", "Winter Lantern", "122"),
            ],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collection_summary_counts_copies_and_deduplicates_types_per_copy() {
        let mut c = fixture::catalog();
        c.printings[0].card_types =
            vec![CardType::Artifact, CardType::Creature, CardType::Artifact];
        c.printings[1].card_types = vec![CardType::Artifact, CardType::Creature];
        c.printings[2].number = "84".into();
        c.printings[2].card_types = vec![CardType::Instant, CardType::Sorcery];
        c.printings[2].rarity = Some(Rarity::Uncommon);
        c.printings[3].card_types = vec![CardType::Enchantment];
        c.printings[3].rarity = None;
        let entry = |id: &str, language: &str, finish: &str, quantity| Entry {
            printing_id: id.into(),
            language: language.into(),
            finish: finish.into(),
            quantity,
        };
        let copies = [
            entry("en-47a", "en", "nonfoil", 2),
            entry("en-47a", "en", "foil", 1),
            entry("ja-47a", "ja", "foil", 3),
            entry("de-47a", "de", "nonfoil", 4),
            entry("en-122", "en", "nonfoil", 5),
            entry("unlisted", "en", "nonfoil", 1),
        ];
        let s = CollectionSummary::from_entries(&c, &copies);
        assert_eq!(s.copies, 16);
        assert_eq!(s.of_type(CardType::Artifact), 6);
        assert_eq!(s.of_type(CardType::Creature), 6);
        assert_eq!(s.of_type(CardType::Enchantment), 5);
        assert_eq!(s.instants_or_sorceries, 4);
        assert_eq!(s.of_type(CardType::Battle), 0);
        assert_eq!(s.unknown_type, 1);
        assert_eq!(s.of_rarity(Rarity::Rare), 6);
        assert_eq!(s.of_rarity(Rarity::Uncommon), 4);
        assert_eq!(s.unknown_rarity, 6);
        assert_eq!(CollectionSummary::from_entries(&c, &[]).copies, 0);
    }

    #[test]
    fn summary_counts_unique_cards_and_distributes_copies_by_color() -> anyhow::Result<()> {
        let printings: Vec<Printing> = serde_json::from_value(serde_json::json!([
            {"id":"en-1","set":"demo","number":"1","name":"Flame","lang":"en","finishes":["nonfoil","foil"],"colors":["red"]},
            {"id":"de-1","set":"demo","number":"1","name":"Flame","lang":"de","finishes":["etched"],"colors":["red"]},
            {"id":"other-1","set":"other","number":"1","name":"Flame","lang":"en","finishes":["nonfoil"],"colors":["red"]},
            {"id":"en-2","set":"demo","number":"2","name":"Steam","lang":"en","finishes":["nonfoil"],"colors":["blue","red"]},
            {"id":"en-3","set":"demo","number":"3","name":"Glass","lang":"en","finishes":["nonfoil"],"colors":[]},
            {"id":"manual:1","set":"demo","number":"manual:1","name":"Found Card","lang":"en","finishes":[]}
        ]))?;
        let entries = [
            ("en-1", "en", "nonfoil", 2),
            ("en-1", "en", "foil", 1),
            ("de-1", "de", "etched", 3),
            ("other-1", "en", "nonfoil", 1),
            ("en-2", "en", "nonfoil", 4),
            ("en-3", "en", "nonfoil", 1),
            ("manual:1", "en", "nonfoil", 2),
        ]
        .map(|(id, lang, finish, quantity)| Entry {
            printing_id: id.into(),
            language: lang.into(),
            finish: finish.into(),
            quantity,
        });
        let summary = CollectionSummary::from_printings(&printings, &entries);
        assert_eq!(
            (summary.unique_cards, summary.copies, summary.foils),
            (5, 14, 4)
        );
        assert_eq!(CardColor::ALL.map(|c| summary.of_color(c)), [0, 0, 0, 7, 0]);
        assert_eq!(
            (summary.multicolor, summary.colorless, summary.unknown_color),
            (4, 1, 2)
        );
        Ok(())
    }

    #[test]
    fn types_include_each_face_and_exclude_supertypes_and_subtypes() {
        use CardType::*;
        assert_eq!(
            CardType::from_type_lines([
                "Legendary Artifact Creature — Construct // Basic Land — Forest",
                "Tribal Instant — Elf",
                "Creature — Cleric",
            ]),
            vec![Artifact, Creature, Land, Kindred, Instant]
        );
        assert_eq!(
            CardType::from_type_lines([
                "Enchantment — Saga // Legendary Enchantment Creature — Spirit"
            ]),
            vec![Enchantment, Creature]
        );
        assert_eq!(CardType::from_type_lines([""]), Vec::<CardType>::new());
    }

    #[test]
    fn multilingual_search_and_exact_suffix() {
        let c = fixture::catalog();
        assert_eq!(c.numbers("ja").len(), 2);
        assert_eq!(c.candidates("#００４７ａ", "ja")[0].id, "ja-47a");
        assert_eq!(c.candidates("紙のランタン", "de")[0].id, "de-47a");
        assert!(c.candidates("47", "en").is_empty());
        assert_eq!(c.candidates("lantern", "en").len(), 2);
        assert_eq!(
            language_key("  Ancient Greek  ").as_deref(),
            Some("ancient greek")
        );
    }
}
#[test]
fn a_planar_subtype_is_one_whole_name() -> anyhow::Result<()> {
    let types = ClassifiedTypes::from_type_line("Plane — Northern Cloud Realm")
        .ok_or_else(|| anyhow::anyhow!("no type line"))?;
    assert_eq!(types.subtypes, ["Northern Cloud Realm"]);
    Ok(())
}
