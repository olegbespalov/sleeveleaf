use super::{App, Choice, Message, OptionalChild, View};
use iced::{
    Alignment, Element, Length, Task,
    widget::{Column, button, column, container, pick_list, row, scrollable, text, text_input},
};
use sleeveleaf::{
    catalog::{Entry, ManualCard, ManualFinish, Printing, language_key},
    sources::{self, CardMatch, PrintingPage},
    store,
};

const SEARCH_ID: &str = "collection-card-search";
const MANUAL_NAME_ID: &str = "manual-card-name";

#[derive(Clone, Debug)]
pub(super) enum ManualAction {
    Name(String),
    Set(String),
    SetName(String),
    Number(String),
    Language(String),
    Finish(ManualFinish),
    Quantity(String),
    Save,
}

pub(super) struct ManualDraft {
    card: ManualCard,
    quantity: String,
}

impl Default for ManualDraft {
    fn default() -> Self {
        Self {
            card: ManualCard::default(),
            quantity: "1".into(),
        }
    }
}

impl ManualDraft {
    fn entry(&self) -> Option<ManualCard> {
        let qty = self.quantity.trim().parse::<u32>().ok()?;
        if self.card.name.trim().is_empty()
            || language_key(&self.card.language).is_none()
            || !(1..=store::MAX_QUANTITY).contains(&qty)
        {
            return None;
        }
        let mut row = self.card.clone();
        if row.set.as_deref().is_none_or(|s| s.trim().is_empty()) {
            row.set_name = None;
        }
        row.quantity = qty;
        Some(row)
    }
}

#[derive(Clone, Debug)]
pub(super) enum Action {
    Query(String),
    Search,
    Page(u32),
    Results(String, u32, Result<PrintingPage, String>),
    Select(String),
    ChangePrinting,
    Language(String),
    Finish(Choice),
    Quantity(bool),
    Save,
}

#[derive(Default)]
pub(super) struct CardSearch {
    query: String,
    busy: bool,
    page: u32,
    results: Option<PrintingPage>,
    selected: Option<Selection>,
}

struct Selection {
    card: CardMatch,
    language: String,
    finish: String,
    quantity: u32,
}

impl App {
    pub(super) fn focus_card_search() -> Task<Message> {
        iced::widget::operation::focus(SEARCH_ID)
    }

    pub(super) fn focus_manual_card() -> Task<Message> {
        iced::widget::operation::focus(MANUAL_NAME_ID)
    }

    pub(super) fn update_manual_card(&mut self, action: ManualAction) -> Task<Message> {
        let draft = &mut self.manual_card;
        self.notice = None;
        match action {
            ManualAction::Name(s) => draft.card.name = s,
            ManualAction::Set(s) => draft.card.set = Some(s),
            ManualAction::SetName(s) => draft.card.set_name = Some(s),
            ManualAction::Number(s) => draft.card.collector_number = Some(s),
            ManualAction::Language(s) => draft.card.language = s,
            ManualAction::Finish(f) => draft.card.finish = f,
            ManualAction::Quantity(s) => draft.quantity = s,
            ManualAction::Save => {
                if let Some(row) = draft.entry()
                    && self
                        .db
                        .as_mut()
                        .is_some_and(|db| db.add_manual_cards(uuid::Uuid::new_v4(), &[row]).is_ok())
                {
                    self.manual_card = ManualDraft::default();
                    self.card_search = CardSearch::default();
                    self.view = View::Collection;
                    if self.reload_inventory() {
                        self.notice = Some("printing-saved");
                        return self.load_art();
                    }
                } else {
                    self.notice = Some("manual-save-error");
                }
            }
        }
        Task::none()
    }

    pub(super) fn manual_card_view(&self) -> Element<'_, Message> {
        let manual = &self.manual_card;
        let field = |label: &str,
                     value: &str,
                     action: fn(String) -> ManualAction,
                     id: Option<&'static str>| {
            let label = self.l.t(label);
            let input = text_input(&label, value)
                .on_input(move |s| Message::Manual(action(s)))
                .padding(9);
            let input = if let Some(id) = id {
                input.id(id)
            } else {
                input
            };
            column![text(label).size(14), input].spacing(4)
        };
        let finish_choices: Vec<_> = ManualFinish::ALL
            .into_iter()
            .map(|key| Choice {
                key,
                label: self.l.t(key.key()),
            })
            .collect();
        let finish = finish_choices
            .iter()
            .find(|f| f.key == manual.card.finish)
            .cloned();
        let set = manual.card.set.as_deref().unwrap_or_default();
        let set_name = manual.card.set_name.as_deref().unwrap_or_default();
        let number = manual.card.collector_number.as_deref().unwrap_or_default();
        let body = column![
            text(self.l.t("manual-help")).size(15),
            field(
                "printing-search",
                &manual.card.name,
                ManualAction::Name,
                Some(MANUAL_NAME_ID)
            ),
            row![
                field("manual-set-code", set, ManualAction::Set, None),
                field("manual-number", number, ManualAction::Number, None),
            ]
            .spacing(10),
        ]
        .push_maybe(
            (!set.trim().is_empty())
                .then(|| field("manual-set-name", set_name, ManualAction::SetName, None)),
        )
        .push(
            row![
                field(
                    "language",
                    &manual.card.language,
                    ManualAction::Language,
                    None
                ),
                column![
                    text(self.l.t("finish")).size(14),
                    pick_list(finish_choices, finish, |choice| Message::Manual(
                        ManualAction::Finish(choice.key)
                    ))
                    .padding(9)
                ]
                .spacing(4),
                field(
                    "printing-quantity",
                    &manual.quantity,
                    ManualAction::Quantity,
                    None
                )
                .width(92),
            ]
            .spacing(10),
        )
        .push(
            button(text(self.l.t("printing-save")))
                .padding([9, 14])
                .on_press_maybe(
                    (self.db.is_some() && manual.entry().is_some())
                        .then_some(Message::Manual(ManualAction::Save)),
                ),
        )
        .spacing(13)
        .max_width(570);
        self.panel("manual-add", scrollable(body).height(Length::Fill).into())
    }

    fn start_card_search(&mut self, page: u32) -> Task<Message> {
        let lookup = &mut self.card_search;
        if lookup.busy || lookup.selected.is_some() || !lookup.can_search() || self.db.is_none() {
            return Task::none();
        }
        let query = lookup.query.trim().to_owned();
        lookup.busy = true;
        self.notice = None;
        let name = query.clone();
        Task::perform(
            async move {
                sources::find_printings(&name, page)
                    .await
                    .map_err(|e| e.to_string())
            },
            move |result| Message::Card(Action::Results(query, page, result)),
        )
    }

    pub(super) fn update_card_search(&mut self, action: Action) -> Task<Message> {
        let lookup = &mut self.card_search;
        match action {
            Action::Query(value) => {
                lookup.query = value.chars().take(160).collect();
                lookup.results = None;
                lookup.page = 0;
                self.notice = None;
            }
            Action::Search => return self.start_card_search(1),
            Action::Page(page) => return self.start_card_search(page),
            Action::Results(query, page, result) => {
                lookup.busy = false;
                if lookup.query.trim() != query {
                    return Task::none();
                }
                match result {
                    Ok(result) => {
                        lookup.page = page;
                        lookup.results = Some(result);
                        self.notice = None;
                    }
                    Err(error) => {
                        eprintln!("Card search: {error}");
                        if matches!(self.view, View::FindCard | View::Collection) {
                            self.notice = Some("printing-search-error");
                        }
                    }
                }
            }
            Action::Select(id) => {
                if let Some(card) = lookup
                    .results
                    .as_ref()
                    .and_then(|r| r.cards.iter().find(|c| c.printing.id == id))
                    .cloned()
                {
                    let p = &card.printing;
                    let finish = p
                        .finishes
                        .iter()
                        .find(|f| f.as_str() == "nonfoil")
                        .or_else(|| p.finishes.first())
                        .cloned()
                        .unwrap_or_default();
                    lookup.selected = Some(Selection {
                        language: p.lang.clone(),
                        finish,
                        card,
                        quantity: 1,
                    });
                    self.notice = None;
                }
            }
            Action::ChangePrinting => {
                lookup.selected = None;
                self.notice = None;
                return Self::focus_card_search();
            }
            Action::Language(language) => {
                if let Some(selection) = &mut lookup.selected {
                    selection.language = language;
                    self.notice = None;
                }
            }
            Action::Finish(choice) => {
                if let Some(selection) = &mut lookup.selected {
                    selection.finish = choice.key;
                    self.notice = None;
                }
            }
            Action::Quantity(increase) => {
                if let Some(selection) = &mut lookup.selected {
                    selection.quantity = if increase {
                        (selection.quantity + 1).min(store::MAX_QUANTITY)
                    } else {
                        selection.quantity.saturating_sub(1).max(1)
                    };
                }
            }
            Action::Save => {
                let Some(selection) = &lookup.selected else {
                    return Task::none();
                };
                let Some(language) = language_key(&selection.language) else {
                    self.notice = Some("printing-save-error");
                    return Task::none();
                };
                let entry = Entry {
                    printing_id: selection.card.printing.id.clone(),
                    language,
                    finish: selection.finish.clone(),
                    quantity: selection.quantity,
                };
                if self.db.as_mut().is_some_and(|db| {
                    db.add_printing(&selection.card, uuid::Uuid::new_v4(), entry)
                        .is_ok()
                }) {
                    self.card_search = CardSearch::default();
                    self.view = View::Collection;
                    if self.reload_inventory() {
                        self.notice = Some("printing-saved");
                    }
                    return Task::batch([self.load_art(), self.schedule_prices()]);
                }
                self.notice = Some("printing-save-error");
            }
        }
        Task::none()
    }

    pub(super) fn card_search_view(&self, welcome: bool) -> Element<'_, Message> {
        let lookup = &self.card_search;
        let content = column![
            text(self.l.t("local-album")).size(12),
            text(self.l.t(if welcome {
                "welcome-title"
            } else {
                "add-cards"
            }))
            .size(38),
            text(self.l.t("welcome-body")).size(17),
        ]
        .spacing(12);
        let content = if let Some(selection) = &lookup.selected {
            let p = &selection.card.printing;
            let finishes = self.finish_choices(Some(&p.finishes));
            let finish = finishes.iter().find(|f| f.key == selection.finish).cloned();
            content
                .push(text(p.display_name()).size(24))
                .push(text(self.printing_caption(
                    &selection.card.set_name,
                    p,
                    Some(&p.lang),
                )))
                .push(
                    row![
                        column![
                            text(self.l.t("language")),
                            text_input(&self.l.t("language"), &selection.language)
                                .on_input(|s| Message::Card(Action::Language(s)))
                                .padding(8)
                        ]
                        .spacing(4)
                        .width(138),
                        column![
                            text(self.l.t("finish")),
                            pick_list(finishes, finish, |choice| Message::Card(Action::Finish(
                                choice
                            )))
                        ]
                        .spacing(4),
                        column![
                            text(self.l.t("printing-quantity")),
                            row![
                                self.quiet("copy-remove", Message::Card(Action::Quantity(false))),
                                text(selection.quantity.to_string()),
                                self.quiet("copy-add", Message::Card(Action::Quantity(true)))
                            ]
                            .spacing(5)
                            .align_y(Alignment::Center)
                        ]
                        .spacing(4),
                    ]
                    .spacing(14)
                    .wrap(),
                )
                .push(
                    row![
                        button(text(self.l.t("printing-save")))
                            .padding([9, 14])
                            .on_press_maybe(
                                (language_key(&selection.language).is_some() && self.db.is_some())
                                    .then_some(Message::Card(Action::Save))
                            ),
                        self.quiet("printing-change", Message::Card(Action::ChangePrinting)),
                    ]
                    .spacing(10),
                )
        } else {
            let content = content.push(
                row![
                    text_input(&self.l.t("printing-search"), &lookup.query)
                        .id(SEARCH_ID)
                        .on_input(|value| Message::Card(Action::Query(value)))
                        .on_submit(Message::Card(Action::Search))
                        .padding(12),
                    button(text(self.l.t("printing-search-action")))
                        .padding([12, 18])
                        .on_press_maybe(
                            (!lookup.busy && lookup.can_search() && self.db.is_some())
                                .then_some(Message::Card(Action::Search))
                        ),
                ]
                .spacing(10),
            );
            if lookup.busy {
                content.push(text(self.l.t("printing-search-loading")).size(14))
            } else if let Some(results) = &lookup.results {
                let rows = results
                    .cards
                    .iter()
                    .fold(Column::new().spacing(4), |rows, card| {
                        let p = &card.printing;
                        rows.push(
                            button(
                                column![
                                    text(p.display_name()).size(16),
                                    text(self.printing_caption(&card.set_name, p, Some(&p.lang)))
                                        .size(13),
                                ]
                                .spacing(3),
                            )
                            .width(Length::Fill)
                            .style(button::secondary)
                            .on_press(Message::Card(Action::Select(p.id.clone())))
                            .padding([6, 9]),
                        )
                    });
                let pagination = row![
                    button(text(self.l.t("printing-prev"))).on_press_maybe(
                        (lookup.page > 1)
                            .then(|| Message::Card(Action::Page(lookup.page.saturating_sub(1))))
                    ),
                    button(text(self.l.t("printing-next"))).on_press_maybe(
                        results
                            .has_more
                            .then(|| Message::Card(Action::Page(lookup.page.saturating_add(1))))
                    ),
                ]
                .spacing(8);
                content
                    .push(if results.cards.is_empty() {
                        Element::from(text(self.l.t("printing-search-empty")))
                    } else {
                        Element::from(scrollable(rows).height(Length::FillPortion(1)))
                    })
                    .push_maybe((lookup.page > 1 || results.has_more).then_some(pagination))
            } else {
                content
            }
        };
        let actions = row![self.quiet("manual-add", Message::View(View::Manual))].spacing(8);
        let actions = if welcome {
            actions
        } else {
            actions.push(self.quiet("back", Message::View(View::Collection)))
        };
        let content = content.push(actions).max_width(575);
        container(content).center(Length::Fill).into()
    }

    pub(super) fn printing_caption(
        &self,
        set: &str,
        p: &Printing,
        language: Option<&str>,
    ) -> String {
        let code = p.set.to_ascii_uppercase();
        let set = if p.set.is_empty() || set.is_empty() {
            code
        } else {
            self.fmt("set-caption", &[("set", set.to_owned()), ("code", code)])
        };
        [
            (!set.is_empty()).then_some(set),
            p.collector_number()
                .map(|n| self.fmt("card-number", &[("number", n.to_owned())])),
            language.map(|language| self.l.language(language)),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ")
    }
}

impl CardSearch {
    fn can_search(&self) -> bool {
        self.query.trim().chars().take(2).count() >= 2
    }
}
