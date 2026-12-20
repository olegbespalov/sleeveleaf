use super::Store;
use crate::{
    catalog::{CardType, Entry, Printing},
    collection_sync::{ActivityRecord, CardDetails, Face, Library, PreparedSnapshot, Quote},
    relations::{OwnedRelations, Relation},
};
use anyhow::{Context, Result};
use std::collections::{BTreeMap, HashMap};

impl Store {
    pub(crate) fn prepare_library_snapshot(&self) -> Result<PreparedSnapshot> {
        let (source, rows, library, activity) = self.read_snapshot(|db| {
            let sets = db.sets()?;
            let mut rows = db.export_positions(true, None, Some(&sets))?;
            let printings: HashMap<_, _> = sets
                .iter()
                .flat_map(|s| &s.catalog.printings)
                .map(|p| (p.id.as_str(), p))
                .collect();
            let lookup = |id: &str| printings.get(id).copied();
            let source = db.price_source()?;
            let prices = db.prices_for_printings(
                source,
                rows.iter().filter_map(|row| lookup(&row.key.printing_id)),
            )?;
            let mut library = Library {
                market: source.setting().into(),
                decks: BTreeMap::new(),
                history: vec![],
            };
            let mut members = HashMap::<_, Vec<_>>::new();
            for deck in db.decks()? {
                library.decks.insert(deck.deck.id, deck.deck.name);
                for e in deck.entries {
                    members
                        .entry((e.printing_id, e.language, e.finish))
                        .or_default()
                        .push(deck.deck.id);
                }
            }
            let entries: Vec<_> = rows
                .iter()
                .map(|row| Entry {
                    printing_id: row.key.printing_id.clone(),
                    language: row.key.language.clone(),
                    finish: row.key.finish.key().into(),
                    quantity: row.quantity,
                })
                .collect();
            let relations = OwnedRelations::new(sets.iter().map(|s| &s.catalog), &entries);
            for (row, entry) in rows.iter_mut().zip(entries) {
                let key = (entry.printing_id, entry.language, entry.finish);
                let mut details = CardDetails {
                    decks: members.remove(&key).unwrap_or_default(),
                    ..Default::default()
                };
                details.decks.sort_unstable();
                if let Some(p) = lookup(&row.key.printing_id) {
                    let finish = row.key.finish;
                    details.quote =
                        prices
                            .printing_quote(p, finish.key())
                            .map(|(cents, date)| Quote {
                                cents,
                                date: date.into(),
                                market: source.setting().into(),
                                currency: source.currency().into(),
                            });
                    details.describe(p);
                    if p.oracle_text.is_none()
                        && !p.is_manual()
                        && let Some(s) = sets.iter().find(|s| s.catalog.code == p.set)
                    {
                        details.rules = reference_rules(p, &s.catalog.printings);
                    }
                    for other in relations
                        .for_card(&p.set, &p.number, finish)
                        .into_iter()
                        .flatten()
                    {
                        let code = &other.card.set;
                        let group = format!("set:{}:{code}{}", code.len(), other.card.number);
                        if other.relation == Relation::OtherPrinting {
                            details.reprints.push(group);
                        } else {
                            details.linked.push(group);
                        }
                    }
                }
                row.details_v1 = Some(details);
            }
            // Read original receipts independently of inventory, including after the last removal.
            let batches = db.inventory_activity(i32::MAX as usize)?;
            let mut summaries = db.addition_summaries(
                batches.iter().map(|b| (b.id, b.positions)),
                &prices,
                lookup,
            )?;
            let mut activity = Vec::with_capacity(batches.len());
            for batch in batches {
                let summary = summaries
                    .remove(&batch.id)
                    .context("missing addition summary")?;
                let mut counts = serde_json::to_value(summary.cards)?;
                // Hash map iteration order must not affect the snapshot digest.
                counts.sort_all_objects();
                activity.push(ActivityRecord {
                    id: batch.id,
                    time: batch.local_time,
                    undone: batch.undone,
                    positions: batch.positions,
                    counts,
                });
            }
            Ok((db.sync_source()?, rows, library, activity))
        })?;
        PreparedSnapshot::new(source, rows, Some((library, activity)))
    }
}

impl CardDetails {
    fn describe(&mut self, p: &Printing) {
        self.rules = p.oracle_text.clone().unwrap_or_default();
        self.costs = p.mana_costs.clone().unwrap_or_default();
        self.artists.clone_from(&p.artists);
        self.keywords = p.classification.keywords.clone().unwrap_or_default();
        self.mana.clone_from(&p.classification.mana_value);
        self.faces = p
            .classification
            .faces
            .iter()
            .flatten()
            .map(|face| {
                let line = face.types.as_ref().map(|t| t.type_line.clone());
                Face {
                    name: face.name.clone(),
                    types: CardType::from_type_lines(line.as_deref()),
                    line,
                    subtypes: face
                        .types
                        .as_ref()
                        .map(|t| t.subtypes.clone())
                        .unwrap_or_default(),
                    power: face.power.clone(),
                    toughness: face.toughness.clone(),
                }
            })
            .collect();
    }
}

fn reference_rules(p: &Printing, candidates: &[Printing]) -> Vec<crate::catalog::OracleSection> {
    candidates
        .iter()
        .filter(|other| {
            !other.is_manual()
                && other.number == p.number
                && other.name == p.name
                && other.oracle_text.is_some()
                && p.classification
                    .oracle_id
                    .zip(other.classification.oracle_id)
                    .is_none_or(|(a, b)| a == b)
        })
        .min_by_key(|other| (other.lang != "en", &other.id))
        .and_then(|other| other.oracle_text.clone())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        catalog::{Batch, ClassifiedFace, ClassifiedTypes, PartKind, RelatedPart, fixture},
        decks::{DeckEdit, DeckPosition},
        pricing::PriceSource,
        sources::{PriceSnapshot, UsdQuote, UsdSnapshot},
    };
    use flate2::read::GzDecoder;
    use std::{io::Read, path::Path};
    use uuid::Uuid;

    fn read_chunk(snapshot: &PreparedSnapshot, index: usize) -> Result<Vec<u8>> {
        let mut bytes = vec![];
        GzDecoder::new(snapshot.gzip_chunk(index).context("missing chunk")?)
            .read_to_end(&mut bytes)?;
        Ok(bytes)
    }

    fn details(snapshot: &PreparedSnapshot) -> Result<Vec<CardDetails>> {
        let items = snapshot.manifest().body.chunks[0].decode(&read_chunk(snapshot, 0)?)?;
        items
            .into_iter()
            .map(|p| p.details_v1.context("missing details"))
            .collect()
    }

    #[test]
    fn split_card_filters_agree_with_the_android_fixture() -> Result<()> {
        use crate::album::{Filters, TypeFilter};

        let split: CardDetails = serde_json::from_str(include_str!(
            "../../fixtures/collection-sync/split-details.json"
        ))?;
        let mut catalog = fixture::catalog();
        catalog.printings.truncate(1);
        let card = &mut catalog.printings[0];
        card.name = "Air // Sea".into();
        card.card_types = vec![CardType::Creature, CardType::Artifact];
        card.oracle_text = Some(split.rules);
        card.classification.mana_value = split.mana;
        card.classification.keywords = Some(split.keywords);
        card.classification.faces = Some(
            split
                .faces
                .into_iter()
                .map(|f| ClassifiedFace {
                    name: f.name,
                    types: f.line.as_deref().and_then(ClassifiedTypes::from_type_line),
                    power: f.power,
                    toughness: f.toughness,
                    ..Default::default()
                })
                .collect(),
        );
        let mut filters = Filters {
            card_type: TypeFilter::Exact(CardType::Creature),
            oracle_text: "draw  TWO".into(),
            properties: serde_json::from_value(serde_json::json!({
                "subtype":"Kite", "keyword":"Sailing", "mana_value":{"min":2.5,"max":2.5},
                "power":"variable", "toughness":{"min":2,"max":2}
            }))?,
            ..Default::default()
        };
        let matches = |f: &Filters| f.cards(&catalog, &HashMap::new(), &HashMap::new()).len();
        assert_eq!(matches(&filters), 1);
        filters.properties.subtype = Some("Boat".into());
        assert_eq!(matches(&filters), 0);
        filters.properties = Default::default();
        filters.oracle_text = "{X} Then".into();
        assert_eq!(matches(&filters), 0);
        Ok(())
    }

    #[test]
    fn library_tracks_exact_decks_faces_and_one_market_at_a_time() -> Result<()> {
        let mut db = Store::open(Path::new(":memory:"))?;
        let mut catalog = fixture::catalog();
        let id = Uuid::new_v4();
        let p = &mut catalog.printings[0];
        p.id = id.to_string();
        p.classification.faces = Some(vec![ClassifiedFace {
            types: ClassifiedTypes::from_type_line("Artifact Creature — Kite"),
            power: Some("*".into()),
            toughness: Some("2".into()),
            ..Default::default()
        }]);
        p.classification.keywords = Some(vec!["Hover".into()]);
        p.classification.mana_value = Some(2.into());
        let foil = Entry {
            printing_id: id.to_string(),
            language: "en".into(),
            finish: "foil".into(),
            quantity: 2,
        };
        let plain = Entry {
            finish: "nonfoil".into(),
            ..foil.clone()
        };
        db.cache_full_set(catalog.clone())?;
        db.apply(
            &catalog,
            &Batch {
                id: Uuid::new_v4(),
                set: catalog.code.clone(),
                entries: vec![foil.clone(), plain],
            },
        )?;
        let empty = db.create_deck("Empty")?;
        for name in ["East", "West"] {
            let deck = db.create_deck(name)?;
            db.edit_deck(
                deck.id,
                &DeckEdit::Attach {
                    positions: vec![DeckPosition::from(&foil)],
                },
            )?;
        }
        db.save_prices(&PriceSnapshot {
            date: "2021-10-10".into(),
            quotes: vec![crate::sources::Quote {
                id: 19,
                finish: "foil",
                cents: 345,
            }],
        })?;
        let eur = db.prepare_library_snapshot()?;
        let body = &eur.manifest().body;
        assert_eq!(body.library_v1.as_ref().unwrap().decks[&empty.id], "Empty");
        assert_eq!(
            body.snapshot_id,
            db.prepare_library_snapshot()?.manifest().body.snapshot_id
        );
        let rows = details(&eur)?;
        assert_eq!(rows[0].decks.len(), 2);
        assert!(rows[1].decks.is_empty());
        assert_eq!(rows[0].faces[0].subtypes, ["Kite"]);
        assert_eq!(rows[0].faces[0].power.as_deref(), Some("*"));
        assert_eq!(rows[0].keywords, ["Hover"]);
        assert_eq!(rows[0].quote.as_ref().unwrap().cents, 345);
        assert!(rows[1].quote.is_none());
        db.set_setting("price-sync", "on")?;
        db.set_price_source(PriceSource::Scryfall)?;
        db.finish_usd_sync(
            &UsdSnapshot {
                date: "2022-10-10".into(),
                quotes: vec![UsdQuote {
                    id,
                    finish: "nonfoil",
                    cents: 42,
                }],
            },
            None,
        )?;
        let usd = db.prepare_library_snapshot()?;
        assert_ne!(body.snapshot_id, usd.manifest().body.snapshot_id);
        let updated = details(&usd)?;
        assert!(updated[0].quote.is_none());
        let quote = updated[1].quote.as_ref().unwrap();
        assert_eq!(
            (quote.currency.as_str(), quote.cents, quote.date.as_str()),
            ("USD", 42, "2022-10-10")
        );
        assert!(
            db.prepare_collection_snapshot()?
                .manifest()
                .body
                .library_v1
                .is_none()
        );
        Ok(())
    }

    #[test]
    fn links_are_owned_only_and_history_survives_undo_and_removal() -> Result<()> {
        let mut db = Store::open(Path::new(":memory:"))?;
        let mut catalog = fixture::catalog();
        let oracle = Uuid::new_v4();
        let token = Uuid::new_v4();
        let mut linked = catalog.printings[3].clone();
        linked.id = token.to_string();
        linked.number = "3".into();
        catalog.printings.push(linked);
        catalog.printings[0].classification.oracle_id = Some(oracle);
        catalog.printings[3].classification.oracle_id = Some(oracle);
        catalog.printings[0].related_parts = Some(vec![RelatedPart {
            id: token,
            component: PartKind::Token,
        }]);
        db.cache_full_set(catalog.clone())?;
        for id in ["en-47a", "en-122", &token.to_string()] {
            db.apply(
                &catalog,
                &Batch {
                    id: Uuid::new_v4(),
                    set: catalog.code.clone(),
                    entries: vec![Entry {
                        printing_id: id.into(),
                        language: "en".into(),
                        finish: "foil".into(),
                        quantity: 2,
                    }],
                },
            )?;
        }
        let rows = details(&db.prepare_library_snapshot()?)?;
        assert!(
            rows.iter()
                .any(|d| d.reprints == ["set:4:demo122"] && d.linked == ["set:4:demo3"])
        );
        assert!(db.undo_latest_addition(db.inventory_activity(1)?[0].id)?);
        assert!(
            details(&db.prepare_library_snapshot()?)?
                .iter()
                .all(|d| d.linked.is_empty())
        );
        for e in db.copies()? {
            db.adjust_quantity(&e, false)?;
            db.adjust_quantity(&e, false)?;
        }
        let snapshot = db.prepare_library_snapshot()?;
        assert_eq!(snapshot.manifest().body.position_count, 0);
        let history: Vec<ActivityRecord> = serde_json::from_slice(&read_chunk(&snapshot, 0)?)?;
        assert_eq!(history.len(), 3);
        assert!(history[0].undone);
        for batch in history {
            assert_eq!(batch.counts["foils"], 2);
            assert_eq!(batch.counts["by_type"]["artifact"], 2);
            assert_eq!(batch.counts["by_language"]["en"], 2);
        }
        Ok(())
    }
}
