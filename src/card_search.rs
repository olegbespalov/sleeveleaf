use super::{
    App, Choice, Message, OptionalChild, View, brand, card_art, card_surface, printing_badges,
};
use iced::{
    Alignment, ContentFit, Element, Length, Task,
    widget::{
        Column, Row, button, column, container, image, pick_list, row, scrollable, sensor, text,
        text_input, toggler, tooltip,
    },
};
use sleeveleaf::{
    catalog::{Entry, ManualCard, ManualFinish, Printing, language_key},
    pricing::PriceSource,
    sources::{self, CardMatch, PrintingPage},
    store,
};
use std::collections::HashSet;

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
    StorageLocation(String),
    Save,
}

pub(super) struct ManualDraft {
    card: ManualCard,
    quantity: String,
    storage_location: String,
}

impl Default for ManualDraft {
    fn default() -> Self {
        Self {
            card: ManualCard::default(),
            quantity: "1".into(),
            storage_location: String::new(),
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
    PreviewVisible(String, bool),
    Select(String),
    ChangePrinting,
    MarketplaceProduct(String, String, Option<u64>),
    Finish(String),
    Quantity(bool),
    StorageLocation(String),
    Save,
}

#[derive(Default)]
pub(super) struct CardSearch {
    query: String,
    busy: bool,
    page: u32,
    results: Option<PrintingPage>,
    visible_previews: HashSet<String>,
    selected: Option<Selection>,
}

struct Selection {
    card: CardMatch,
    finish: String,
    quantity: u32,
    storage_location: String,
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
            ManualAction::StorageLocation(s) => draft.storage_location = s,
            ManualAction::Save => {
                if let Some(row) = draft.entry()
                    && self.db.as_mut().is_some_and(|db| {
                        db.add_manual_cards_at(
                            uuid::Uuid::new_v4(),
                            &[row],
                            deck,
                            &draft.storage_location,
                        )
                        .is_ok()
                    })
                {
                    self.manual_card = ManualDraft::default();
                    self.card_search = CardSearch::default();
                    self.view = self.finish_deck_add();
                    if self.reload_inventory() {
                        self.notice = Some("printing-saved");
                        return Task::batch([self.load_art(), self.backfill_set_catalogs()]);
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
        .push(field(
            "storage-location",
            &manual.storage_location,
            ManualAction::StorageLocation,
            None,
        ))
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
        lookup.visible_previews.clear();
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
                lookup.visible_previews.clear();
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
            Action::PreviewVisible(id, visible) => {
                if visible {
                    if lookup.visible_previews.insert(id) {
                        return self.load_art();
                    }
                } else {
                    lookup.visible_previews.remove(&id);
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
                            .and_then(|p| p.marketplace_id)
                            .or_else(|| {
                                let set =
                                    self.db.as_ref()?.set_catalog(&card.printing.set).ok()??;
                                set.catalog.printing(&card.printing.id)?.marketplace_id
                            });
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
                        storage_location: String::new(),
                        marketplace_pending,
                    });
                    lookup.visible_previews.clear();
                    self.notice = None;
                    return Task::batch([marketplace, self.schedule_prices(), self.load_art()]);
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
                        self.reload_set(&set);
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
            Action::StorageLocation(value) => {
                if let Some(selection) = &mut lookup.selected {
                    selection.storage_location = value;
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
                    db.add_printing_at(
                        &selection.card,
                        uuid::Uuid::new_v4(),
                        entry,
                        deck,
                        None,
                        &selection.storage_location,
                    )
                    .is_ok()
                }) {
                    self.card_search = CardSearch::default();
                    self.view = self.finish_deck_add();
                    if self.reload_set(&set) {
                        self.notice = Some("printing-saved");
                    }
                    let year = if Self::find_set(&self.sets, &set).is_some_and(|set| set.complete) {
                        self.fetch_missing_set_year(&set)
                    } else {
                        Task::none()
                    };
                    return Task::batch([
                        self.load_art(),
                        self.schedule_prices(),
                        year,
                        self.backfill_set_catalogs(),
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
            content.push(self.printing_review(selection))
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
                        Element::from(scrollable(rows).spacing(6).height(Length::FillPortion(1)))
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
        let body: Element<'_, Message> = if lookup.selected.is_some() {
            container(scrollable(content).spacing(6))
                .max_width(575)
                .into()
        } else {
            content.into()
        };
        container(body).center(Length::Fill).into()
    }

    fn printing_review<'a>(&'a self, selection: &'a Selection) -> Element<'a, Message> {
        let p = &selection.card.printing;
        let controls = column![
            column![
                self.font
                    .at(24.0, p.display_name())
                    .font(brand::TITLE_FONT)
                    .shaping(text::Shaping::Advanced),
                self.font.text(self.lookup_caption(&selection.card)),
            ]
            .spacing(4),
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
                    .align_y(Alignment::Center),
                ]
                .spacing(4),
            ]
            .spacing(14)
            .wrap(),
        ]
        .push(
            column![
                self.font.at(14.0, self.l.t("storage-location")),
                text_input(
                    &self.l.t("storage-location-placeholder"),
                    &selection.storage_location
                )
                .on_input(|value| Message::Card(Action::StorageLocation(value)))
                .size(self.font.base())
                .padding(9),
            ]
            .spacing(4),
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
            .spacing(10)
            .wrap(),
        )
        .spacing(12)
        .width(Length::Fill)
        .max_width(305);
        row![
            self.printing_preview(p, card_art::Size::Original, 224.0, 312.0),
            controls
        ]
        .spacing(18)
        .wrap()
        .into()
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
        let result = button(
            row![
                self.printing_preview(p, card_art::Size::Thumb, 66.0, 92.0),
                column![
                    row![self.font.text(p.display_name()).width(Length::Fill), badges]
                        .spacing(8)
                        .align_y(Alignment::Center),
                    self.font.at(13.0, self.lookup_caption(card)),
                ]
                .spacing(4),
            ]
            .spacing(12)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([6, 9])
        .style(card_surface)
        .on_press(Message::Card(Action::Select(p.id.clone())));
        if p.image.is_none() {
            return result.into();
        }
        sensor(result)
            .key_ref(p.id.as_str())
            .on_show(|_| Message::Card(Action::PreviewVisible(p.id.clone(), true)))
            .on_hide(Message::Card(Action::PreviewVisible(p.id.clone(), false)))
            .into()
    }

    fn printing_preview(
        &self,
        p: &Printing,
        size: card_art::Size,
        width: f32,
        height: f32,
    ) -> Element<'_, Message> {
        if p.image.is_some()
            && let Some(handle) = self.art.get(&p.id, size)
        {
            return image(handle.clone())
                .width(width)
                .height(height)
                .content_fit(ContentFit::Contain)
                .into();
        }
        let placeholder = container(text(""))
            .width(width)
            .height(height)
            .style(container::rounded_box);
        if p.image.is_none() || self.art.unavailable(&p.id) {
            tooltip(
                placeholder,
                self.font.at(13.0, self.l.t("no-card-art")),
                tooltip::Position::Right,
            )
            .style(container::bordered_box)
            .padding(6)
            .into()
        } else {
            placeholder.into()
        }
    }

    fn lookup_caption(&self, card: &CardMatch) -> String {
        let p = &card.printing;
        let mut caption = self.printing_caption(&card.set_name, p, Some(&p.lang));
        if let Some(year) = p.release_year {
            caption.push_str(" · ");
            caption.push_str(&year.to_string());
        }
        caption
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
        self.printing_caption_parts(set, p, language)
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ")
    }

    pub(super) fn printing_caption_parts(
        &self,
        set: &str,
        p: &Printing,
        language: Option<&str>,
    ) -> [Option<String>; 3] {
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
    }
}

impl CardSearch {
    pub(super) fn preview_printings(&self) -> impl Iterator<Item = (&Printing, card_art::Size)> {
        self.selected
            .iter()
            .map(|s| (&s.card.printing, card_art::Size::Original))
            .chain(
                self.results
                    .iter()
                    .filter(|_| self.selected.is_none() && !self.busy)
                    .flat_map(|page| &page.cards)
                    .map(|card| &card.printing)
                    .filter(|p| self.visible_previews.contains(&p.id))
                    .map(|p| (p, card_art::Size::Thumb)),
            )
    }

    fn can_search(&self) -> bool {
        self.query.trim().chars().take(2).count() >= 2
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn example_printing() -> anyhow::Result<Printing> {
        Ok(serde_json::from_value(serde_json::json!({
            "id": "test", "set": "demo", "number": "1", "name": "Paper Lantern",
            "lang": "en", "finishes": ["nonfoil"],
        }))?)
    }

    #[test]
    fn lookup_caption_uses_each_printings_own_year_when_known() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let (app, _) = App::open_at(
            tmp.path().join("collection.sqlite3"),
            tmp.path().join("images"),
            true,
        );
        let mut card = CardMatch {
            set_name: "Paper Garden".into(),
            printing: example_printing()?,
        };
        card.printing.release_year = None;
        let without_year = app.lookup_caption(&card);
        card.printing.release_year = Some(1996);
        assert_eq!(app.lookup_caption(&card), format!("{without_year} · 1996"));
        card.printing.release_year = Some(2024);
        assert_eq!(app.lookup_caption(&card), format!("{without_year} · 2024"));
        Ok(())
    }

    #[test]
    fn selected_printing_is_rendered_larger_than_its_search_thumbnail() -> anyhow::Result<()> {
        use anyhow::Context;
        use iced::{
            Rectangle, Size,
            advanced::{
                Renderer,
                layout::{Layout, Limits},
                renderer::{Headless, Style},
                widget::Tree,
            },
            mouse,
        };

        let tmp = tempfile::tempdir()?;
        let (mut app, _) = App::open_at(
            tmp.path().join("collection.sqlite3"),
            tmp.path().join("images"),
            true,
        );
        let mut printing = example_printing()?;
        printing.image = Some("https://cards.scryfall.io/example.jpg".into());
        let ink = [227, 41, 211, 255];
        app.art.insert(
            card_art::Key(printing.id.clone(), card_art::Size::Thumb),
            image::Handle::from_rgba(63, 88, ink.repeat(63 * 88)),
        );
        app.art.insert(
            card_art::Key(printing.id.clone(), card_art::Size::Original),
            image::Handle::from_rgba(252, 352, ink.repeat(252 * 352)),
        );
        let id = printing.id.clone();
        let _ = app.update_card_search(Action::Query("Paper Lantern".into()));
        let _ = app.update_card_search(Action::Results(
            "Paper Lantern".into(),
            1,
            Ok(PrintingPage {
                cards: vec![CardMatch {
                    set_name: "Paper Garden".into(),
                    printing,
                }],
                has_more: false,
            }),
        ));

        let mut renderer = iced::futures::executor::block_on(iced::Renderer::new(
            brand::BODY_FONT,
            iced::Pixels(16.0),
            Some("tiny-skia"),
        ))
        .context("headless renderer")?;
        let mut image_position = |app: &App| {
            let mut view = app.view();
            let mut tree = Tree::new(view.as_widget());
            let widget = view.as_widget_mut();
            let bounds = Rectangle::with_size(Size::new(1080.0, 770.0));
            let node = widget.layout(
                &mut tree,
                &renderer,
                &Limits::new(Size::ZERO, bounds.size()),
            );
            let theme = app.theme();
            let palette = theme.palette();
            renderer.reset(bounds);
            widget.draw(
                &tree,
                &mut renderer,
                &theme,
                &Style {
                    text_color: palette.text,
                },
                Layout::new(&node),
                mouse::Cursor::Unavailable,
                &bounds,
            );
            let pixels = renderer.screenshot(Size::new(1080, 770), 1.0, palette.background);
            let (rows, _) = pixels.as_chunks::<{ 1080 * 4 }>();
            let rows = rows.iter().filter_map(|row| {
                row.as_chunks::<4>()
                    .0
                    .iter()
                    .position(|pixel| *pixel == ink)
            });
            rows.fold((1080, 0), |(left, height), x| (left.min(x), height + 1))
        };
        let (thumbnail_left, thumbnail_height) = image_position(&app);
        assert!(thumbnail_height > 0 && thumbnail_height < 120);
        let _ = app.update_card_search(Action::Select(id));
        let (review_left, review_height) = image_position(&app);
        assert!(review_height >= thumbnail_height * 3);
        assert!(review_left.abs_diff(thumbnail_left) < 30);
        Ok(())
    }

    #[test]
    fn lookup_only_queues_visible_printings_and_stops_queuing_hidden_ones() -> anyhow::Result<()> {
        use anyhow::Context;
        use iced::{
            Event, Point, Size,
            advanced::{
                Shell, clipboard,
                layout::{Layout, Limits},
                renderer::Headless,
                widget::Tree,
            },
            mouse, time, window,
        };

        let tmp = tempfile::tempdir()?;
        let (mut app, _) = App::open_at(
            tmp.path().join("collection.sqlite3"),
            tmp.path().join("images"),
            true,
        );
        let template = example_printing()?;
        let cards: Vec<_> = (1..=8)
            .map(|n| {
                let mut printing = template.clone();
                printing.id = uuid::Uuid::from_u128(n).to_string();
                printing.image =
                    (n != 8).then(|| format!("https://cards.scryfall.io/{}.jpg", printing.id));
                CardMatch {
                    set_name: "Paper Garden".into(),
                    printing,
                }
            })
            .collect();
        let ids: Vec<_> = cards.iter().map(|card| card.printing.id.clone()).collect();
        let _ = app.update_card_search(Action::Query("Paper Garden".into()));
        let _ = app.update_card_search(Action::Results(
            "Paper Garden".into(),
            1,
            Ok(PrintingPage {
                cards,
                has_more: false,
            }),
        ));
        {
            let renderer = iced::futures::executor::block_on(iced::Renderer::new(
                brand::BODY_FONT,
                iced::Pixels(16.0),
                Some("tiny-skia"),
            ))
            .context("headless renderer")?;
            let mut view = app.view();
            let mut tree = Tree::new(view.as_widget());
            let widget = view.as_widget_mut();
            let size = Size::new(1080.0, 770.0);
            let node = widget.layout(&mut tree, &renderer, &Limits::new(size, size));
            let mut send = |event| {
                let mut messages = Vec::new();
                widget.update(
                    &mut tree,
                    &event,
                    Layout::new(&node),
                    mouse::Cursor::Available(Point::new(500.0, 490.0)),
                    &renderer,
                    &mut clipboard::Null,
                    &mut Shell::new(&mut messages),
                    &node.bounds(),
                );
                messages
            };
            let redraw = || Event::Window(window::Event::RedrawRequested(time::Instant::now()));
            let saw = |messages: &[Message], id: &str, visible: bool| {
                messages.iter().any(|message| {
                    matches!(message,
                    Message::Card(Action::PreviewVisible(i, v)) if i == id && *v == visible)
                })
            };
            let initial = send(redraw());
            assert!(saw(&initial, &ids[0], true));
            assert!(!saw(&initial, &ids[6], true));
            send(Event::Mouse(mouse::Event::WheelScrolled {
                delta: mouse::ScrollDelta::Pixels { x: 0.0, y: -650.0 },
            }));
            let scrolled = send(redraw());
            assert!(saw(&scrolled, &ids[0], false));
            assert!(saw(&scrolled, &ids[6], true));
        }
        for id in &ids[..6] {
            let _ = app.update_card_search(Action::PreviewVisible(id.clone(), true));
        }
        let _ = app.update_card_search(Action::PreviewVisible(ids[5].clone(), false));
        for id in &ids[6..] {
            let _ = app.update_card_search(Action::PreviewVisible(id.clone(), true));
        }
        let thumb = |i: usize| card_art::Key(ids[i].clone(), card_art::Size::Thumb);
        for i in 0..7 {
            let _ = app.update(Message::Art(card_art::Event::Local(thumb(i), None)));
        }
        assert_eq!(app.art.downloading, ids[..5].iter().cloned().collect());
        let _ = app.update(Message::Art(card_art::Event::Download(thumb(0), None)));
        assert!(!app.art.downloading.contains(&ids[5]));
        assert!(app.art.downloading.contains(&ids[6]));
        let _ = app.update(Message::Art(card_art::Event::Download(thumb(1), None)));
        assert!(!app.art.downloading.contains(&ids[7]));
        let _ = app.update_card_search(Action::Select(ids[7].clone()));
        assert_eq!(
            app.card_search
                .selected
                .as_ref()
                .map(|s| &s.card.printing.id),
            Some(&ids[7])
        );
        Ok(())
    }
}
