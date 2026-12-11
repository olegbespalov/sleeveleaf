use crate::{App, Choice, FILTER_PADDING, FILTER_SIZE, Message, OptionalChild, View, brand};
use iced::{
    Alignment, Color, Element, Length, Task,
    widget::{
        button, checkbox, column, combo_box, container, mouse_area, opaque, row, rule, scrollable,
        space, stack, text_input,
    },
};
use sleeveleaf::{
    album::{CardProperties, NumberRange, StatFilter},
    catalog::normalize,
};
use std::collections::{BTreeMap, HashSet};

#[derive(Clone, Debug)]
pub(super) enum Action {
    Open,
    Close,
    Select(Label, Choice<Option<String>>),
    Bound(Measure, bool, String),
    Variable(Measure, bool),
    Clear,
    Apply,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Label {
    Subtype,
    Keyword,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Measure {
    ManaValue,
    Power,
    Toughness,
}

#[derive(Default)]
struct RangeDraft {
    min: String,
    max: String,
    variable: bool,
}

impl RangeDraft {
    fn new(filter: Option<StatFilter>) -> Self {
        match filter {
            Some(StatFilter::Variable) => Self {
                variable: true,
                ..Self::default()
            },
            Some(StatFilter::Range(bounds)) => Self {
                min: bounds.min.map(|n| n.to_string()).unwrap_or_default(),
                max: bounds.max.map(|n| n.to_string()).unwrap_or_default(),
                variable: false,
            },
            None => Self::default(),
        }
    }

    fn bounds(&self) -> Result<Option<NumberRange>, std::num::ParseFloatError> {
        let parse = |value: &str| {
            let value = value.trim();
            (!value.is_empty())
                .then(|| value.replace(',', ".").parse())
                .transpose()
        };
        let min = parse(&self.min)?;
        let max = parse(&self.max)?;
        Ok((min.is_some() || max.is_some()).then_some(NumberRange { min, max }))
    }

    fn stat(&self) -> Result<Option<StatFilter>, std::num::ParseFloatError> {
        if self.variable {
            Ok(Some(StatFilter::Variable))
        } else {
            Ok(self.bounds()?.map(StatFilter::Range))
        }
    }
}

type LabelChoices = combo_box::State<Choice<Option<String>>>;

pub(super) struct Draft {
    view: View,
    subtypes: LabelChoices,
    keywords: LabelChoices,
    subtype: Option<Choice<Option<String>>>,
    keyword: Option<Choice<Option<String>>>,
    mana_value: RangeDraft,
    power: RangeDraft,
    toughness: RangeDraft,
}

impl Draft {
    fn properties(&self) -> Option<CardProperties> {
        let selected = |choice: &Option<Choice<Option<String>>>| choice.as_ref()?.key.clone();
        let properties = CardProperties {
            subtype: selected(&self.subtype),
            keyword: selected(&self.keyword),
            mana_value: self.mana_value.bounds().ok()?,
            power: self.power.stat().ok()?,
            toughness: self.toughness.stat().ok()?,
        };
        properties.is_valid().then_some(properties)
    }

    fn range_mut(&mut self, measure: Measure) -> &mut RangeDraft {
        match measure {
            Measure::ManaValue => &mut self.mana_value,
            Measure::Power => &mut self.power,
            Measure::Toughness => &mut self.toughness,
        }
    }
}

impl App {
    fn open_card_properties(&self) -> Draft {
        let state = self.gallery_state(self.view);
        let properties = &state.filters.properties;
        let owned_ids: HashSet<_> = self
            .gallery_entries(self.view)
            .iter()
            .filter(|entry| entry.quantity > 0)
            .map(|entry| entry.printing_id.as_str())
            .collect();
        let mut subtypes = BTreeMap::new();
        let mut keywords = BTreeMap::new();
        for catalog in self
            .sets
            .iter()
            .map(|saved| &saved.catalog)
            .filter(|catalog| {
                let set = if self.view == View::Album {
                    self.selected_set.as_deref()
                } else {
                    state.set.as_deref()
                };
                set.is_none_or(|code| code == catalog.code)
            })
        {
            let owned = self.owned_printings.printings(catalog);
            let numbers: HashSet<_> = owned
                .clone()
                .filter(|p| owned_ids.contains(p.id.as_str()))
                .map(|p| p.number.as_str())
                .collect();
            for p in owned.filter(|p| {
                numbers.contains(p.number.as_str()) && state.filters.universe.accepts(p)
            }) {
                for subtype in p
                    .classification
                    .faces
                    .iter()
                    .flatten()
                    .filter_map(|face| face.types.as_ref())
                    .flat_map(|types| &types.subtypes)
                {
                    subtypes
                        .entry(normalize(subtype))
                        .or_insert(subtype.as_str());
                }
                for keyword in p.classification.keywords.iter().flatten() {
                    keywords
                        .entry(normalize(keyword))
                        .or_insert(keyword.as_str());
                }
            }
        }
        let make_choice = |label: &str| Choice {
            key: Some(label.to_owned()),
            label: label.to_owned(),
        };
        let choices = |labels: BTreeMap<String, &str>| {
            combo_box::State::new(
                std::iter::once(Choice {
                    key: None,
                    label: self.l.t("properties-any"),
                })
                .chain(labels.into_values().map(make_choice))
                .collect(),
            )
        };
        Draft {
            view: self.view,
            subtypes: choices(subtypes),
            keywords: choices(keywords),
            subtype: properties.subtype.as_deref().map(make_choice),
            keyword: properties.keyword.as_deref().map(make_choice),
            mana_value: RangeDraft::new(properties.mana_value.map(StatFilter::Range)),
            power: RangeDraft::new(properties.power),
            toughness: RangeDraft::new(properties.toughness),
        }
    }

    pub(super) fn update_card_properties(&mut self, action: Action) -> Task<Message> {
        match action {
            Action::Open if matches!(self.view, View::Collection | View::Album | View::Deck) => {
                self.card_properties = Some(self.open_card_properties());
            }
            Action::Open => {}
            Action::Close => self.card_properties = None,
            action => {
                let Some(draft) = self
                    .card_properties
                    .as_mut()
                    .filter(|draft| draft.view == self.view)
                else {
                    return Task::none();
                };
                match action {
                    Action::Select(label, choice) => {
                        let target = match label {
                            Label::Subtype => &mut draft.subtype,
                            Label::Keyword => &mut draft.keyword,
                        };
                        *target = choice.key.is_some().then_some(choice);
                    }
                    Action::Bound(measure, is_min, value) => {
                        let range = draft.range_mut(measure);
                        if is_min {
                            range.min = value;
                        } else {
                            range.max = value;
                        }
                    }
                    Action::Variable(measure, variable) => {
                        draft.range_mut(measure).variable = variable
                    }
                    Action::Clear => {
                        draft.subtype = None;
                        draft.keyword = None;
                        draft.mana_value = RangeDraft::default();
                        draft.power = RangeDraft::default();
                        draft.toughness = RangeDraft::default();
                    }
                    Action::Apply => {
                        if let Some(properties) = draft.properties() {
                            self.card_properties = None;
                            return self.apply_gallery_filter(|f| f.properties = properties);
                        }
                    }
                    Action::Open | Action::Close => {}
                }
            }
        }
        Task::none()
    }

    pub(super) fn card_properties_button(&self, active: bool) -> Element<'_, Message> {
        button(self.font.at(FILTER_SIZE, self.l.t("card-properties")))
            .padding(FILTER_PADDING)
            .style(if active {
                button::primary
            } else {
                button::secondary
            })
            .on_press(Message::CardProperties(Action::Open))
            .into()
    }

    pub(super) fn card_properties_overlay(&self) -> Option<Element<'_, Message>> {
        let draft = self
            .card_properties
            .as_ref()
            .filter(|draft| self.view == draft.view)?;
        let msg = Message::CardProperties;
        let label_picker = |label, key, placeholder, choices, selected| {
            column![
                self.font.at(14.0, self.l.t(key)),
                combo_box(choices, &self.l.t(placeholder), selected, move |choice| {
                    msg(Action::Select(label, choice))
                })
                .size(self.font.base())
                .menu_height(self.font.scale(180.0))
                .width(Length::Fill),
            ]
            .spacing(4)
            .width(Length::Fill)
        };
        let measure_row = |measure, key, range: &RangeDraft| {
            let bound = |key, is_min, value| {
                text_input(&self.l.t(key), value)
                    .size(self.font.base())
                    .width(self.font.scale(70.0))
                    .on_input_maybe(
                        (!range.variable)
                            .then_some(move |value| msg(Action::Bound(measure, is_min, value))),
                    )
            };
            let controls = row![
                self.font
                    .at(14.0, self.l.t(key))
                    .width(self.font.scale(109.0)),
                bound("properties-min", true, &range.min),
                bound("properties-max", false, &range.max),
            ];
            let controls = if matches!(measure, Measure::ManaValue) {
                controls
            } else {
                controls.push(
                    checkbox(range.variable)
                        .label(self.l.t("properties-variable"))
                        .text_size(self.font.scale(13.0))
                        .on_toggle(move |value| msg(Action::Variable(measure, value))),
                )
            };
            controls.spacing(8).align_y(Alignment::Center)
        };
        let valid = draft.properties().is_some();
        let form = column![
            row![
                self.font
                    .at(21.0, self.l.t("card-properties"))
                    .font(brand::TITLE_FONT),
                space().width(Length::Fill),
                self.quiet("close", msg(Action::Close)),
            ]
            .align_y(Alignment::Center),
            row![
                label_picker(
                    Label::Subtype,
                    "properties-subtype",
                    "properties-search-subtypes",
                    &draft.subtypes,
                    draft.subtype.as_ref()
                ),
                label_picker(
                    Label::Keyword,
                    "properties-keyword",
                    "properties-search-keywords",
                    &draft.keywords,
                    draft.keyword.as_ref()
                ),
            ]
            .spacing(12),
            rule::horizontal(1),
            measure_row(Measure::ManaValue, "detail-mana-value", &draft.mana_value),
            measure_row(Measure::Power, "properties-power", &draft.power),
            measure_row(Measure::Toughness, "properties-toughness", &draft.toughness),
        ]
        .push_maybe((!valid).then(|| self.font.at(13.0, self.l.t("properties-invalid-range"))))
        .push(row![
            self.quiet("properties-clear", msg(Action::Clear)),
            space().width(Length::Fill),
            button(self.font.at(14.0, self.l.t("properties-apply")))
                .padding([9, 14])
                .on_press_maybe(valid.then_some(msg(Action::Apply))),
        ])
        .spacing(10)
        .padding(18);
        let panel = container(scrollable(form))
            .width(Length::Fill)
            .max_width(self.font.scale(520.0))
            .style(container::rounded_box);
        let backdrop = mouse_area(
            container(space().width(Length::Fill).height(Length::Fill))
                .style(|_| container::background(Color::BLACK.scale_alpha(0.55))),
        )
        .on_press(msg(Action::Close));
        Some(
            stack![
                backdrop,
                container(opaque(panel)).padding(18).center(Length::Fill),
            ]
            .into(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use sleeveleaf::{
        catalog::{Batch, Catalog, Entry, GalleryFields, GalleryMetadata},
        store::Store,
    };
    use std::collections::HashMap;
    use uuid::Uuid;

    #[test]
    fn card_properties_use_owned_options_and_compose_with_foil_after_backfill() -> anyhow::Result<()>
    {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("collection.sqlite3");
        let owned_id = Uuid::new_v4();
        let unowned_id = Uuid::new_v4();
        let catalog: Catalog = serde_json::from_value(json!({
            "code": "demo", "name": "Paper Deck", "release_year": 2011, "printings": [
                {"id": owned_id, "number": "1", "set": "demo", "name": "Sky Scout",
                 "lang": "en", "finishes": ["foil", "nonfoil"], "card_types": ["creature"],
                 "mana_costs": ["{2}{U}"], "related_parts": [],
                 "classification": {
                    "mana_value": 3, "keywords": ["Flying"], "treatment": {"layout": "normal"},
                    "faces": [{"types": {"type_line": "Creature — Scout", "supertypes": [], "subtypes": ["Scout"]}}]
                 }},
                {"id": unowned_id, "number": "2", "set": "demo", "name": "Paper Dragon",
                 "lang": "en", "finishes": ["nonfoil"], "classification": {
                    "faces": [{"types": {"type_line": "Creature — Dragon", "supertypes": [], "subtypes": ["Dragon"]}}]
                 }}
            ]
        }))?;
        let mut store = Store::open(&path)?;
        store.cache_full_set(catalog.clone())?;
        store.apply_album_batch(
            &catalog,
            Batch {
                id: Uuid::new_v4(),
                set: "demo".into(),
                entries: ["foil", "nonfoil"]
                    .into_iter()
                    .map(|finish| Entry {
                        printing_id: owned_id.to_string(),
                        language: "en".into(),
                        finish: finish.into(),
                        quantity: 1,
                    })
                    .collect(),
            },
        )?;
        let (mut app, _) = App::open_at(path, tmp.path().join("images"), true);
        assert_eq!(app.missing_gallery_metadata(), (vec![owned_id], vec![]));
        let inventory = app.copies.clone();
        let _ = app.update(Message::GalleryMetadataFetched(HashMap::from([(
            "demo".into(),
            GalleryMetadata {
                release_year: None,
                printings: HashMap::from([(
                    owned_id.to_string(),
                    GalleryFields {
                        classification: serde_json::from_value(json!({
                            "faces": [{"power": "2", "toughness": "4"}]
                        }))?,
                        ..GalleryFields::default()
                    },
                )]),
            },
        )])));
        assert_eq!(app.missing_gallery_metadata(), (vec![], vec![]));
        assert_eq!(app.copies, inventory);

        assert_eq!(app.collection_cards().len(), 2);
        app.collection_gallery.filters.foils_only = true;
        let _ = app.update(Message::CardProperties(Action::Open));
        let draft = app.card_properties.as_ref().unwrap();
        assert_eq!(
            draft
                .subtypes
                .options()
                .iter()
                .filter_map(|c| c.key.as_deref())
                .collect::<Vec<_>>(),
            ["Scout"]
        );
        let scout = draft.subtypes.options()[1].clone();
        let flying = draft.keywords.options()[1].clone();
        for action in [
            Action::Select(Label::Subtype, scout),
            Action::Select(Label::Keyword, flying),
            Action::Bound(Measure::ManaValue, false, "3,0".into()),
            Action::Bound(Measure::Power, true, "2".into()),
            Action::Bound(Measure::Toughness, true, "5".into()),
            Action::Apply,
        ] {
            let _ = app.update(Message::CardProperties(action));
        }
        assert!(app.collection_cards().is_empty());
        for action in [
            Action::Open,
            Action::Bound(Measure::Toughness, true, "4".into()),
            Action::Bound(Measure::Toughness, false, "3".into()),
            Action::Apply,
        ] {
            let _ = app.update(Message::CardProperties(action));
        }
        assert!(app.card_properties.is_some());
        assert!(app.collection_cards().is_empty());
        let _ = app.update(Message::CardProperties(Action::Bound(
            Measure::Toughness,
            false,
            "4".into(),
        )));
        let _ = app.update(Message::CardProperties(Action::Apply));
        let rows = app.collection_cards();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].finish, "foil");
        let _ = app.update(Message::ClearFilters);
        assert_eq!(app.collection_cards().len(), 2);
        Ok(())
    }
}
