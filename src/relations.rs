use crate::{
    catalog::{Catalog, Entry, ManualFinish, PartKind, Printing, number_cmp},
    deep_link::DeepLink,
};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use uuid::Uuid;

pub struct OwnedVariant<'a> {
    pub printing: &'a Printing,
    pub language: &'a str,
    pub finish: ManualFinish,
    pub quantity: u64,
}

/// Group owned copies of a set/number by actual language and finish. The
/// representative printing is only for artwork and cached display metadata.
pub fn owned_variants<'a>(
    catalog: &'a Catalog,
    number: &str,
    copies: &'a [Entry],
) -> Vec<OwnedVariant<'a>> {
    let printings: HashMap<_, _> = catalog
        .printings
        .iter()
        .filter(|p| p.collector_number() == Some(number))
        .map(|p| (p.id.as_str(), p))
        .collect();
    let mut variants = BTreeMap::<_, OwnedVariant<'a>>::new();
    for copy in copies.iter().filter(|copy| copy.quantity > 0) {
        let Some(&printing) = printings.get(copy.printing_id.as_str()) else {
            continue;
        };
        let Some((order, finish)) = ManualFinish::ALL
            .into_iter()
            .enumerate()
            .find(|(_, finish)| finish.key() == copy.finish)
        else {
            continue;
        };
        let language = copy.language.as_str();
        let variant = variants.entry((language, order)).or_insert(OwnedVariant {
            printing,
            language,
            finish,
            quantity: 0,
        });
        variant.quantity += u64::from(copy.quantity);
        let rank = |p: &'a Printing| {
            (
                p.lang != language,
                p.image.is_none(),
                p.is_manual(),
                p.id.as_str(),
            )
        };
        if rank(printing) < rank(variant.printing) {
            variant.printing = printing;
        }
    }
    variants.into_values().collect()
}

/// A finish-only view has a current language only if it represents one
/// language. When it represents several, show all of them as choices.
pub fn other_variants<'a>(
    variants: Vec<OwnedVariant<'a>>,
    finish: ManualFinish,
    language: Option<&str>,
) -> Vec<OwnedVariant<'a>> {
    let mut current = variants.iter().filter(|item| item.finish == finish);
    let language = if let Some(language) = language {
        if !current.any(|item| item.language == language) {
            return vec![];
        }
        Some(language)
    } else {
        let Some(first) = current.next() else {
            return vec![];
        };
        current.next().is_none().then_some(first.language)
    };
    variants
        .into_iter()
        .filter(|item| item.finish != finish || Some(item.language) != language)
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Relation {
    OtherPrinting,
    Token,
    TokenSource,
    Meld,
    Linked,
}

pub struct OwnedCard {
    pub set: String,
    pub set_name: String,
    pub number: String,
    pub name: String,
    pub release_year: Option<u16>,
    pub finishes: Vec<ManualFinish>,
}

pub struct RelatedCard<'a> {
    pub relation: Relation,
    pub card: &'a OwnedCard,
}

struct Position {
    card: OwnedCard,
    oracles: HashSet<Uuid>,
    links: HashMap<usize, Relation>,
}

/// A projection of one collection snapshot, independent of gallery filters
/// and decks. Catalog-only printings can resolve an identity, not become rows.
#[derive(Default)]
pub struct OwnedRelations {
    by_set: HashMap<String, HashMap<String, usize>>,
    positions: Vec<Position>,
    by_oracle: HashMap<Uuid, HashSet<usize>>,
}

impl OwnedRelations {
    pub fn new<'a>(catalogs: impl IntoIterator<Item = &'a Catalog>, copies: &[Entry]) -> Self {
        let mut inventory = HashMap::<&str, Vec<ManualFinish>>::new();
        for copy in copies.iter().filter(|copy| copy.quantity > 0) {
            if let Some(finish) = ManualFinish::ALL
                .into_iter()
                .find(|f| f.key() == copy.finish)
            {
                inventory.entry(&copy.printing_id).or_default().push(finish);
            }
        }

        let mut result = Self::default();
        let mut known = HashMap::new();
        for catalog in catalogs {
            for p in catalog.printings.iter().filter(|p| !p.is_manual()) {
                known.insert(p.id.as_str(), p);
                let Some((number, finishes)) =
                    p.collector_number().zip(inventory.get(p.id.as_str()))
                else {
                    continue;
                };
                if DeepLink::card_url(&catalog.code, number, ManualFinish::Nonfoil.key()).is_none()
                {
                    continue;
                }
                let index = *result
                    .by_set
                    .entry(catalog.code.clone())
                    .or_default()
                    .entry(number.to_owned())
                    .or_insert_with(|| {
                        let index = result.positions.len();
                        result.positions.push(Position {
                            card: OwnedCard {
                                set: catalog.code.clone(),
                                set_name: catalog.name.clone(),
                                number: number.to_owned(),
                                name: p.name.clone(),
                                release_year: None,
                                finishes: vec![],
                            },
                            oracles: HashSet::new(),
                            links: HashMap::new(),
                        });
                        index
                    });
                if let Some(position) = result.positions.get_mut(index) {
                    position.card.finishes.extend(finishes);
                    // This row represents a set and collector number. If owned
                    // localizations have different dates, use the earliest
                    // known year of the owned printings.
                    position.card.release_year = position
                        .card
                        .release_year
                        .into_iter()
                        .chain(p.release_year)
                        .min();
                }
            }
        }

        let position = |p: &Printing| result.by_set.get(&p.set)?.get(&p.number).copied();
        for p in known.values() {
            if let (Some(index), Some(oracle)) = (position(p), p.classification.oracle_id)
                && let Some(row) = result.positions.get_mut(index)
            {
                result.by_oracle.entry(oracle).or_default().insert(index);
                row.oracles.insert(oracle);
            }
        }

        for p in known.values() {
            let Some(from) = position(p) else { continue };
            for part in p.related_parts.iter().flatten() {
                let mut id = Uuid::encode_buffer();
                let Some(target) = known.get(part.id.hyphenated().encode_lower(&mut id) as &str)
                else {
                    continue;
                };
                let reprints = target
                    .classification
                    .oracle_id
                    .and_then(|oracle| result.by_oracle.get(&oracle));
                let candidates = position(target)
                    .into_iter()
                    .chain(reprints.into_iter().flatten().copied());
                for to in candidates.filter(|&to| from != to) {
                    let Some((source, target)) =
                        result.positions.get(from).zip(result.positions.get(to))
                    else {
                        continue;
                    };
                    if !source.oracles.is_disjoint(&target.oracles) {
                        continue;
                    }
                    let (forward, reverse) = match part.component {
                        PartKind::Token => (Relation::Token, Relation::TokenSource),
                        PartKind::MeldPart | PartKind::MeldResult => {
                            (Relation::Meld, Relation::Meld)
                        }
                        PartKind::ComboPiece => (Relation::Linked, Relation::Linked),
                    };
                    for (left, right, relation) in [(from, to, forward), (to, from, reverse)] {
                        if let Some(position) = result.positions.get_mut(left) {
                            position
                                .links
                                .entry(right)
                                .and_modify(|saved| *saved = (*saved).min(relation))
                                .or_insert(relation);
                        }
                    }
                }
            }
        }
        for position in &mut result.positions {
            position.card.finishes = ManualFinish::ALL
                .into_iter()
                .filter(|f| position.card.finishes.contains(f))
                .collect();
        }
        result
    }

    pub fn for_card(
        &self,
        set: &str,
        number: &str,
        finish: ManualFinish,
    ) -> Option<Vec<RelatedCard<'_>>> {
        let &from = self.by_set.get(set)?.get(number)?;
        let source = self.positions.get(from)?;
        if !source.card.finishes.contains(&finish) {
            return None;
        }
        let mut matches = source.links.clone();
        for to in source
            .oracles
            .iter()
            .filter_map(|oracle| self.by_oracle.get(oracle))
            .flatten()
            .copied()
            .filter(|&to| to != from)
        {
            matches.insert(to, Relation::OtherPrinting);
        }
        let mut rows: Vec<_> = matches
            .into_iter()
            .filter_map(|(index, relation)| {
                Some(RelatedCard {
                    relation,
                    card: &self.positions.get(index)?.card,
                })
            })
            .collect();
        rows.sort_by(|a, b| {
            a.relation
                .cmp(&b.relation)
                .then_with(|| {
                    if a.relation == Relation::OtherPrinting {
                        b.card.release_year.cmp(&a.card.release_year)
                    } else {
                        std::cmp::Ordering::Equal
                    }
                })
                .then_with(|| a.card.name.cmp(&b.card.name))
                .then_with(|| a.card.set_name.cmp(&b.card.set_name))
                .then_with(|| a.card.set.cmp(&b.card.set))
                .then_with(|| number_cmp(&a.card.number, &b.card.number))
        });
        Some(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{RelatedPart, fixture};

    #[test]
    fn groups_reprints_and_explicit_links_without_matching_names_or_unowned_copies() {
        let oracle = Uuid::from_u128(1);
        let token_id = Uuid::from_u128(2);
        let token_oracle = Uuid::from_u128(3);
        let meld_id = Uuid::from_u128(4);
        let mut source = fixture::catalog();
        let (en, de) = (0, 2);
        // The extra language variant is not itself owned, but represents the
        // same printing and has the catalog relationship metadata.
        source.printings[en].classification.oracle_id = Some(oracle);
        source.printings[en].related_parts = Some(vec![
            RelatedPart {
                id: token_id,
                component: PartKind::Token,
            },
            RelatedPart {
                id: meld_id,
                component: PartKind::MeldPart,
            },
        ]);
        source.printings[de].classification.oracle_id = Some(oracle);
        source.printings[3].classification.oracle_id = Some(oracle);

        let other = |id: &str, number: &str, name: &str, oracle_id| {
            let mut p = source.printings[0].clone();
            p.id = id.into();
            p.set = "tsmp".into();
            p.number = number.into();
            p.name = name.into();
            p.lang = "en".into();
            p.classification.oracle_id = oracle_id;
            p.related_parts = None;
            p
        };
        let other_set = Catalog {
            code: "tsmp".into(),
            name: "Paper Workshop".into(),
            release_year: None,
            printings: vec![
                other("reprint", "5", "Paper Lantern", Some(oracle)),
                other(&token_id.to_string(), "7", "Paper Coin", Some(token_oracle)),
                other("owned-token", "8", "Paper Coin", Some(token_oracle)),
                other(
                    "unrelated-token",
                    "9",
                    "Paper Coin",
                    Some(Uuid::from_u128(5)),
                ),
                other(&meld_id.to_string(), "10", "Lantern Stand", None),
                other("manual:example", "11", "Paper Lantern", Some(oracle)),
            ],
        };
        let entries = [
            ("de-47a", "foil", "de"),
            ("de-47a", "nonfoil", "de"),
            ("reprint", "foil", "en"),
            ("reprint", "nonfoil", "en"),
            ("owned-token", "etched", "en"),
            ("unrelated-token", "nonfoil", "en"),
            (&meld_id.to_string(), "nonfoil", "en"),
            ("manual:example", "nonfoil", "en"),
        ]
        .map(|(id, finish, language)| Entry {
            printing_id: id.into(),
            finish: finish.into(),
            language: language.into(),
            quantity: 1,
        });
        let index = OwnedRelations::new([&source, &other_set], &entries);
        let related = |set, number, finish| {
            index.for_card(set, number, finish).map(|rows| {
                rows.into_iter()
                    .map(|row| {
                        (
                            row.relation,
                            row.card.number.as_str(),
                            row.card.finishes.as_slice(),
                        )
                    })
                    .collect::<Vec<_>>()
            })
        };
        use ManualFinish::{Etched, Foil, Nonfoil};
        assert_eq!(
            related("demo", "47a", Foil),
            Some(vec![
                (Relation::OtherPrinting, "5", &[Nonfoil, Foil][..]),
                (Relation::Token, "8", &[Etched][..]),
                (Relation::Meld, "10", &[Nonfoil][..]),
            ])
        );
        assert_eq!(
            related("tsmp", "8", Etched),
            Some(vec![(Relation::TokenSource, "47a", &[Nonfoil, Foil][..])])
        );
        assert_eq!(related("tsmp", "9", Nonfoil), Some(vec![]));
        assert_eq!(related("demo", "47a", Etched), None);
        assert_eq!(related("tsmp", "7", Nonfoil), None);
    }
}
