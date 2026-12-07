use super::{App, Choice, Message, OptionalChild, View, brand, card_surface, printing_badges};
use iced::{
    Alignment, Element, Length, Task,
    widget::{
        Column, Row, button, column, container, pick_list, row, scrollable, text, text_input,
        toggler,
    },
};
use sleeveleaf::{
    catalog::{Entry, ManualCard, ManualFinish, Printing, language_key},
    pricing::PriceSource,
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
    MarketplaceProduct(String, String, Option<u64>),
    Finish(String),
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
    finish: String,
    quantity: u32,
    marketplace_pending: bool,
}

impl App {
    pub(super) fn focus_card_search() -> Task<Message> {
        iced::widget::operation::focus(SEARCH_ID)
    }

    pub(super) fn focus_manual_card() -> Task<Message> {
        iced::widget::operation::focus(MANUAL_NAME_ID)
    }

    pub(super) fn update_manual_card(&mut self, action: ManualAction) -> Task<Message> {
        let deck = self.deck_add_target();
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
                    && self.db.as_mut().is_some_and(|db| {
                        db.add_manual_cards_to(uuid::Uuid::new_v4(), &[row], deck)
                            .is_ok()
                    })
                {
                    self.manual_card = ManualDraft::default();
                    self.card_search = CardSearch::default();
                    self.view = self.finish_deck_add();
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
                .size(self.font.base())
                .on_input(move |s| Message::Manual(action(s)))
                .padding(9);
            let input = if let Some(id) = id {
                input.id(id)
            } else {
                input
            };
            column![self.font.at(14.0, label), input].spacing(4)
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
            self.font.at(15.0, self.l.t("manual-help")),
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
                    self.font.at(14.0, self.l.t("finish")),
                    pick_list(finish_choices, finish, |choice| Message::Manual(
                        ManualAction::Finish(choice.key)
                    ))
                    .text_size(self.font.base())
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
        .push_maybe(self.deck_target_picker())
        .push(
            button(self.font.text(self.l.t("printing-save")))
                .padding([9, 14])
                .on_press_maybe(
                    (self.db.is_some()
                        && manual.entry().is_some()
                        && self.deck_target_is_available())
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
        let deck = matches!(action, Action::Save)
            .then(|| self.deck_add_target())
            .flatten();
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
                if let Some(mut card) = lookup
                    .results
                    .as_ref()
                    .and_then(|r| r.cards.iter().find(|c| c.printing.id == id))
                    .cloned()
                {
                    if card.printing.marketplace_id.is_none() {
                        card.printing.marketplace_id = self
                            .sets
                            .iter()
                            .find(|set| set.catalog.code == card.printing.set)
                            .and_then(|set| set.catalog.printing(&card.printing.id))
                            .and_then(|p| p.marketplace_id);
                    }
                    let p = &card.printing;
                    let finish = p
                        .finishes
                        .iter()
                        .find(|f| f.as_str() == "nonfoil")
                        .or_else(|| p.finishes.first())
                        .cloned()
                        .unwrap_or_default();
                    let marketplace_pending = self.prices_on
                        && self.prices.source() == PriceSource::Cardmarket
                        && p.marketplace_id.is_none()
                        && p.lang != "en";
                    let marketplace = if marketplace_pending {
                        let printing = p.clone();
                        Task::perform(
                            async move {
                                let product = sources::resolve_marketplace_product(&printing)
                                    .await
                                    .ok()
                                    .flatten();
                                (printing.set, printing.id, product)
                            },
                            |(set, id, product)| {
                                Message::Card(Action::MarketplaceProduct(set, id, product))
                            },
                        )
                    } else {
                        Task::none()
                    };
                    lookup.selected = Some(Selection {
                        finish,
                        card,
                        quantity: 1,
                        marketplace_pending,
                    });
                    self.notice = None;
                    return Task::batch([marketplace, self.schedule_prices()]);
                }
            }
            Action::ChangePrinting => {
                lookup.selected = None;
                self.notice = None;
                return Self::focus_card_search();
            }
            Action::MarketplaceProduct(set, id, product) => {
                if let Some(selection) = &mut lookup.selected
                    && selection.card.printing.id == id
                {
                    selection.marketplace_pending = false;
                    if self.prices_on
                        && let Some(product) = product
                    {
                        selection
                            .card
                            .printing
                            .marketplace_id
                            .get_or_insert(product);
                    }
                }
                if self.prices_on
                    && let Some(product) = product
                {
                    if let Some(card) = lookup
                        .results
                        .as_mut()
                        .and_then(|results| results.cards.iter_mut().find(|c| c.printing.id == id))
                    {
                        card.printing.marketplace_id.get_or_insert(product);
                    }
                    // This lookup may complete after Add to collection.
                    if self.db.as_mut().is_some_and(|db| {
                        db.fill_marketplace_id(&set, &id, product)
                            .unwrap_or_default()
                    }) {
                        self.reload_inventory();
                    }
                }
            }
            Action::Finish(finish) => {
                if let Some(selection) = &mut lookup.selected {
                    if selection.card.printing.finishes.contains(&finish) {
                        selection.finish = finish;
                        self.notice = None;
                    } else {
                        self.notice = Some("finish-not-available");
                    }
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
                let Some(language) = language_key(&selection.card.printing.lang) else {
                    self.notice = Some("printing-save-error");
                    return Task::none();
                };
                let entry = Entry {
                    printing_id: selection.card.printing.id.clone(),
                    language,
                    finish: selection.finish.clone(),
                    quantity: selection.quantity,
                };
                let set = selection.card.printing.set.clone();
                if self.db.as_mut().is_some_and(|db| {
                    db.add_printing_to(&selection.card, uuid::Uuid::new_v4(), entry, deck, None)
                        .is_ok()
                }) {
                    self.card_search = CardSearch::default();
                    self.view = self.finish_deck_add();
                    if self.reload_inventory() {
                        self.notice = Some("printing-saved");
                    }
                    return Task::batch([
                        self.load_art(),
                        self.schedule_prices(),
                        self.fetch_missing_set_year(&set),
                    ]);
                }
                self.notice = Some("printing-save-error");
            }
        }
        Task::none()
    }

    pub(super) fn card_search_view(&self, welcome: bool) -> Element<'_, Message> {
        let lookup = &self.card_search;
        let content = column![
            self.font.at(12.0, self.l.t("local-album")),
            self.font
                .at(
                    38.0,
                    self.l.t(if welcome {
                        "welcome-title"
                    } else {
                        "add-cards"
                    })
                )
                .font(brand::TITLE_FONT),
            self.font.at(17.0, self.l.t("welcome-body")),
        ]
        .spacing(12);
        let content = if let Some(selection) = &lookup.selected {
            let p = &selection.card.printing;
            content
                .push(
                    self.font
                        .text(p.display_name())
                        .font(brand::TITLE_FONT)
                        .shaping(text::Shaping::Advanced)
                        .size(self.font.scale(24.0)),
                )
                .push(self.font.text(self.printing_caption(
                    &selection.card.set_name,
                    p,
                    Some(&p.lang),
                )))
                .push(
                    row![
                        self.review_finish(selection),
                        column![
                            self.font.text(self.l.t("printing-quantity")),
                            row![
                                self.quiet("copy-remove", Message::Card(Action::Quantity(false))),
                                self.font.text(selection.quantity.to_string()),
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
                .push_maybe(self.review_price(selection))
                .push_maybe(self.deck_target_picker())
                .push(
                    row![
                        button(self.font.text(self.l.t("printing-save")))
                            .padding([9, 14])
                            .on_press_maybe(
                                (language_key(&p.lang).is_some()
                                    && self.db.is_some()
                                    && self.deck_target_is_available())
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
                        .size(self.font.base())
                        .id(SEARCH_ID)
                        .on_input(|value| Message::Card(Action::Query(value)))
                        .on_submit(Message::Card(Action::Search))
                        .padding(12),
                    button(self.font.text(self.l.t("printing-search-action")))
                        .padding([12, 18])
                        .on_press_maybe(
                            (!lookup.busy && lookup.can_search() && self.db.is_some())
                                .then_some(Message::Card(Action::Search))
                        ),
                ]
                .spacing(10),
            );
            if lookup.busy {
                content.push(self.font.at(14.0, self.l.t("printing-search-loading")))
            } else if let Some(results) = &lookup.results {
                let rows = results
                    .cards
                    .iter()
                    .fold(Column::new().spacing(5), |rows, card| {
                        rows.push(self.printing_result(card))
                    });
                let pagination = row![
                    button(self.font.text(self.l.t("printing-prev"))).on_press_maybe(
                        (lookup.page > 1)
                            .then(|| Message::Card(Action::Page(lookup.page.saturating_sub(1))))
                    ),
                    button(self.font.text(self.l.t("printing-next"))).on_press_maybe(
                        results
                            .has_more
                            .then(|| Message::Card(Action::Page(lookup.page.saturating_add(1))))
                    ),
                ]
                .spacing(8);
                content
                    .push(if results.cards.is_empty() {
                        Element::from(self.font.text(self.l.t("printing-search-empty")))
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

    fn review_price(&self, selection: &Selection) -> Option<Element<'_, Message>> {
        if !self.prices_on {
            return None;
        }
        let quote = self
            .prices
            .printing_quote(&selection.card.printing, &selection.finish);
        Some(match quote {
            Some((cents, date)) => self.dated_quote_view(cents, date),
            None => self
                .font
                .text(self.l.t(
                    if self.prices_loading
                        || (self.prices.source() == PriceSource::Cardmarket
                            && selection.marketplace_pending)
                    {
                        "price-loading"
                    } else {
                        "printing-price-unavailable"
                    },
                ))
                .size(self.font.scale(13.0))
                .into(),
        })
    }

    fn printing_result<'a>(&'a self, card: &'a CardMatch) -> Element<'a, Message> {
        let p = &card.printing;
        let badges =
            Row::with_children(printing_badges(p).map(|(badge, label)| self.badge(badge, label)))
                .spacing(4);
        button(
            column![
                row![self.font.text(p.display_name()).width(Length::Fill), badges,]
                    .spacing(8)
                    .align_y(Alignment::Center),
                self.font.at(
                    13.0,
                    self.printing_caption(&card.set_name, p, Some(&p.lang))
                ),
            ]
            .spacing(3),
        )
        .width(Length::Fill)
        .padding([6, 9])
        .style(card_surface)
        .on_press(Message::Card(Action::Select(p.id.clone())))
        .into()
    }

    fn review_finish(&self, selection: &Selection) -> Element<'_, Message> {
        let finishes = self.finish_choices(Some(&selection.card.printing.finishes));
        let control: Element<'_, Message> = match finishes.as_slice() {
            [ordinary, foil] if ordinary.key == "nonfoil" && foil.key == "foil" => {
                toggler(selection.finish == "foil")
                    .text_size(self.font.base())
                    .label(self.l.t("foil"))
                    .on_toggle(|is_foil| {
                        Message::Card(Action::Finish(
                            if is_foil { "foil" } else { "nonfoil" }.into(),
                        ))
                    })
                    .into()
            }
            [only] => self.font.text(only.label.clone()).into(),
            _ => {
                let selected = finishes.iter().find(|f| f.key == selection.finish).cloned();
                pick_list(finishes, selected, |choice| {
                    Message::Card(Action::Finish(choice.key))
                })
                .text_size(self.font.base())
                .into()
            }
        };
        column![self.font.text(self.l.t("finish")), control]
            .spacing(4)
            .into()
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
