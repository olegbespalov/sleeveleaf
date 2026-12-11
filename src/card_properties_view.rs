use crate::{App, Choice, FILTER_PADDING, FILTER_SIZE, Message, OptionalChild, View, brand};
use iced::{
    Alignment, Color, Element, Length, Task,
    widget::{
        button, checkbox, column, combo_box, container, mouse_area, opaque, row, rule, scrollable,
        space, stack, text_input,
    },
};
use sleeveleaf::{
    album::{CardProperties, NumberRange, StatFilter, TypeFilter},
    catalog::{CardType, normalize},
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

#[derive(Default)]
struct PropertyOptions<'a> {
    subtypes: BTreeMap<String, &'a str>,
    keywords: BTreeMap<String, &'a str>,
    combat_stats: bool,
}

impl PropertyOptions<'_> {
    fn retain_available(&self, properties: &mut CardProperties) {
        if properties
            .subtype
            .as_ref()
            .is_some_and(|label| !self.subtypes.contains_key(&normalize(label)))
        {
            properties.subtype = None;
        }
        if properties
            .keyword
            .as_ref()
            .is_some_and(|label| !self.keywords.contains_key(&normalize(label)))
        {
            properties.keyword = None;
        }
        if !self.combat_stats {
            properties.power = None;
            properties.toughness = None;
        }
    }
}

pub(super) struct Draft {
    view: View,
    subtypes: LabelChoices,
    keywords: LabelChoices,
    subtype: Option<Choice<Option<String>>>,
    keyword: Option<Choice<Option<String>>>,
    mana_value: RangeDraft,
    combat_stats: bool,
    power: RangeDraft,
    toughness: RangeDraft,
}

impl Draft {
    fn properties(&self) -> Option<CardProperties> {
        let selected = |choice: &Option<Choice<Option<String>>>| choice.as_ref()?.key.clone();
        let (power, toughness) = if self.combat_stats {
            (self.power.stat().ok()?, self.toughness.stat().ok()?)
        } else {
            (None, None)
        };
        let properties = CardProperties {
            subtype: selected(&self.subtype),
            keyword: selected(&self.keyword),
            mana_value: self.mana_value.bounds().ok()?,
            power,
            toughness,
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
    fn card_property_options(&self, view: View) -> PropertyOptions<'_> {
        let state = self.gallery_state(view);
        let card_type = state.filters.card_type;
        let owned_ids: HashSet<_> = self
            .gallery_entries(view)
            .iter()
            .filter(|entry| entry.quantity > 0)
            .map(|entry| entry.printing_id.as_str())
            .collect();
        let mut options = PropertyOptions::default();
        let set = if view == View::Album {
            self.selected_set.as_deref()
        } else {
            state.set.as_deref()
        };
        let can_show_stats = card_type != TypeFilter::Exact(CardType::Land);
        for catalog in self
            .sets
            .iter()
            .map(|saved| &saved.catalog)
            .filter(|catalog| set.is_none_or(|code| code == catalog.code))
        {
            let owned = self.owned_printings.printings(catalog);
            let numbers: HashSet<_> = owned
                .clone()
                .filter(|p| owned_ids.contains(p.id.as_str()))
                .map(|p| p.number.as_str())
                .collect();
            for p in owned.filter(|p| {
                numbers.contains(p.number.as_str())
                    && state.filters.universe.accepts(p)
                    && card_type.accepts(&p.card_types)
            }) {
                for face in p
                    .classification
                    .faces
                    .iter()
                    .flatten()
                    .filter(|face| card_type.accepts_face(face))
                {
                    options.combat_stats |=
                        can_show_stats && (face.power.is_some() || face.toughness.is_some());
                    for subtype in face.types.iter().flat_map(|types| &types.subtypes) {
                        options
                            .subtypes
                            .entry(normalize(subtype))
                            .or_insert(subtype.as_str());
                    }
                }
                for keyword in p.classification.keywords.iter().flatten() {
                    options
                        .keywords
                        .entry(normalize(keyword))
                        .or_insert(keyword.as_str());
                }
            }
        }
        options
    }

    pub(super) fn remove_unavailable_card_properties(&mut self, view: View) {
        let mut properties = self.gallery_state(view).filters.properties.clone();
        if properties.active() {
            self.card_property_options(view)
                .retain_available(&mut properties);
            self.gallery_state_mut(view).filters.properties = properties;
        }
    }

    fn open_card_properties(&self) -> Draft {
        let options = self.card_property_options(self.view);
        let filters = &self.gallery_state(self.view).filters;
        let properties = &filters.properties;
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
            subtypes: choices(options.subtypes),
            keywords: choices(options.keywords),
            subtype: properties.subtype.as_deref().map(make_choice),
            keyword: properties.keyword.as_deref().map(make_choice),
            mana_value: RangeDraft::new(properties.mana_value.map(StatFilter::Range)),
            combat_stats: options.combat_stats
                || (filters.card_type != TypeFilter::Exact(CardType::Land)
                    && (properties.power.is_some() || properties.toughness.is_some())),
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
        let show_subtype = draft.subtype.is_some() || draft.subtypes.options().len() > 1;
        let show_keyword = draft.keyword.is_some() || draft.keywords.options().len() > 1;
        let label_pickers = row![].spacing(12).extend(
            [
                show_subtype.then(|| {
                    label_picker(
                        Label::Subtype,
                        "properties-subtype",
                        "properties-search-subtypes",
                        &draft.subtypes,
                        draft.subtype.as_ref(),
                    )
                    .into()
                }),
                show_keyword.then(|| {
                    label_picker(
                        Label::Keyword,
                        "properties-keyword",
                        "properties-search-keywords",
                        &draft.keywords,
                        draft.keyword.as_ref(),
                    )
                    .into()
                }),
            ]
            .into_iter()
            .flatten(),
        );
        let show_label_pickers = show_subtype || show_keyword;
        let form = column![
            row![
                self.font
                    .at(21.0, self.l.t("card-properties"))
                    .font(brand::TITLE_FONT),
                space().width(Length::Fill),
                self.quiet("close", msg(Action::Close)),
            ]
            .align_y(Alignment::Center),
        ]
        .push_maybe(show_label_pickers.then_some(label_pickers))
        .push_maybe(show_label_pickers.then(|| rule::horizontal(1)))
        .push(measure_row(
            Measure::ManaValue,
            "detail-mana-value",
            &draft.mana_value,
        ))
        .push_maybe(
            draft
                .combat_stats
                .then(|| measure_row(Measure::Power, "properties-power", &draft.power)),
        )
        .push_maybe(
            draft
                .combat_stats
                .then(|| measure_row(Measure::Toughness, "properties-toughness", &draft.toughness)),
        )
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
    fn card_properties_follow_the_selected_type_and_matching_faces() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("collection.sqlite3");
        let catalog: Catalog = serde_json::from_value(json!({
            "code": "demo", "name": "Paper Deck", "printings": [
                {"id": "crypt", "number": "1", "set": "demo", "name": "Crypt // Island",
                 "lang": "en", "finishes": ["foil"], "card_types": ["creature", "land"],
                 "classification": {
                    "mana_value": 3, "keywords": ["Cycling"],
                    "faces": [
                        {"power": "3", "toughness": "2", "types": {
                            "type_line": "Creature — Zombie", "supertypes": [], "subtypes": ["Zombie"]
                        }},
                        {"types": {"type_line": "Land — Island", "supertypes": [], "subtypes": ["Island"]}}
                    ]
                 }},
                {"id": "bird", "number": "2", "set": "demo", "name": "Paper Bird",
                 "lang": "en", "finishes": ["foil"], "card_types": ["creature"],
                 "classification": {"mana_value": 2, "keywords": ["Flying"], "faces": [
                    {"power": "2", "toughness": "1", "types": {
                        "type_line": "Creature — Bird", "supertypes": [], "subtypes": ["Bird"]
                    }}
                 ]}},
                {"id": "ship", "number": "3", "set": "demo", "name": "Paper Ship",
                 "lang": "en", "finishes": ["foil"], "card_types": ["artifact"],
                 "classification": {"faces": [
                    {"power": "4", "toughness": "3", "types": {
                        "type_line": "Artifact — Vehicle", "supertypes": [], "subtypes": ["Vehicle"]
                    }}
                 ]}}
            ]
        }))?;
        let mut store = Store::open(&path)?;
        store.cache_full_set(catalog.clone())?;
        store.apply_album_batch(
            &catalog,
            Batch {
                id: Uuid::new_v4(),
                set: catalog.code.clone(),
                entries: catalog
                    .printings
                    .iter()
                    .map(|p| Entry {
                        printing_id: p.id.clone(),
                        language: "en".into(),
                        finish: "foil".into(),
                        quantity: 1,
                    })
                    .collect(),
            },
        )?;
        let (mut app, _) = App::open_at(path, tmp.path().join("images"), true);
        let type_choice = |kind, label: &str| {
            Message::CardType(Choice {
                key: TypeFilter::Exact(kind),
                label: label.to_owned(),
            })
        };
        let labels = |choices: &LabelChoices| {
            choices
                .options()
                .iter()
                .filter_map(|choice| choice.key.clone())
                .collect::<Vec<_>>()
        };

        let _ = app.update(type_choice(CardType::Creature, "Creature"));
        let _ = app.update(Message::CardProperties(Action::Open));
        let draft = app.card_properties.as_ref().unwrap();
        assert_eq!(labels(&draft.subtypes), ["Bird", "Zombie"]);
        assert!(draft.combat_stats);
        let zombie = draft
            .subtypes
            .options()
            .iter()
            .find(|c| c.key.as_deref() == Some("Zombie"))
            .unwrap()
            .clone();
        let flying = draft
            .keywords
            .options()
            .iter()
            .find(|c| c.key.as_deref() == Some("Flying"))
            .unwrap()
            .clone();
        for action in [
            Action::Select(Label::Subtype, zombie),
            Action::Select(Label::Keyword, flying),
            Action::Bound(Measure::ManaValue, false, "3".into()),
            Action::Bound(Measure::Power, true, "2".into()),
            Action::Variable(Measure::Toughness, true),
            Action::Apply,
        ] {
            let _ = app.update(Message::CardProperties(action));
        }

        let _ = app.update(type_choice(CardType::Land, "Land"));
        let properties = &app.collection_gallery.filters.properties;
        assert_eq!(
            properties,
            &CardProperties {
                mana_value: Some(NumberRange {
                    min: None,
                    max: Some(3.0)
                }),
                ..CardProperties::default()
            }
        );
        let rows = app.collection_cards();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].printing.id, "crypt");
        let _ = app.update(Message::CardProperties(Action::Open));
        let draft = app.card_properties.as_ref().unwrap();
        assert_eq!(labels(&draft.subtypes), ["Island"]);
        assert_eq!(labels(&draft.keywords), ["Cycling"]);
        assert!(!draft.combat_stats);
        let _ = app.update(Message::CardProperties(Action::Close));

        let _ = app.update(type_choice(CardType::Artifact, "Artifact"));
        let _ = app.update(Message::CardProperties(Action::Open));
        let draft = app.card_properties.as_ref().unwrap();
        assert_eq!(labels(&draft.subtypes), ["Vehicle"]);
        assert!(draft.combat_stats);
        Ok(())
    }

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
