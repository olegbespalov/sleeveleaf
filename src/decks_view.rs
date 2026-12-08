use super::{
    App, Choice, Filter, Filters, GallerySort, Message, OptionalChild, PAGE, SummaryFilter,
    SummaryTarget, View, brand,
};
use iced::{
    Alignment, Element, Length, Task,
    widget::{Column, button, column, pick_list, row, scrollable, text, text_input},
};
use sleeveleaf::{
    catalog::Entry,
    decks::{self, DeckContents, DeckEdit, DeckTarget},
};
use uuid::Uuid;

#[derive(Clone, Debug)]
pub(super) enum Action {
    Name(String),
    Create,
    Open(Uuid),
    OpenFiltered(Uuid, SummaryFilter),
    Rename,
    SaveName,
    ConfirmDelete,
    Delete,
    CancelEdit,
    StartAdd,
    Target(Option<Uuid>),
    Attach(Uuid, Entry),
    Detach(Entry),
}

#[derive(Default, PartialEq, Eq)]
enum Form {
    #[default]
    None,
    Rename,
    Delete,
}

pub(super) struct State {
    pub(super) active: Option<Uuid>,
    pub(super) filters: Filters,
    pub(super) set: Option<String>,
    pub(super) sort: GallerySort,
    pub(super) page: usize,
    target: Option<Uuid>,
    return_to_deck: bool,
    name: String,
    form: Form,
}

impl Default for State {
    fn default() -> Self {
        Self {
            active: None,
            filters: Filters {
                scope: Filter::Owned,
                ..Filters::default()
            },
            set: None,
            sort: GallerySort::Default,
            page: PAGE,
            target: None,
            return_to_deck: false,
            name: String::new(),
            form: Form::None,
        }
    }
}

impl App {
    pub(super) fn deck_edit_open(&self) -> bool {
        !matches!(self.deck_view.form, Form::None)
    }

    pub(super) fn active_deck(&self) -> Option<&DeckContents> {
        self.decks
            .iter()
            .find(|deck| self.deck_view.active == Some(deck.deck.id))
    }

    pub(super) fn deck_add_target(&self) -> Option<DeckTarget<'static>> {
        self.deck_view.target.map(DeckTarget::Existing)
    }

    pub(super) fn deck_target_is_available(&self) -> bool {
        self.deck_view
            .target
            .is_none_or(|id| self.decks.iter().any(|d| d.deck.id == id))
    }

    pub(super) fn reset_deck_add_target(&mut self) {
        self.deck_view.target = None;
        self.deck_view.return_to_deck = false;
    }

    pub(super) fn adding_from_deck(&self) -> bool {
        self.deck_view.return_to_deck && self.active_deck().is_some()
    }

    pub(super) fn finish_deck_add(&mut self) -> View {
        let back = if self.adding_from_deck() {
            View::Deck
        } else {
            View::Collection
        };
        self.reset_deck_add_target();
        back
    }

    pub(super) fn deck_after_reload(&mut self) {
        if self.active_deck().is_none() {
            self.deck_view.active = None;
            if self.view == View::Deck
                || (self.view == View::Details && self.detail_back == View::Deck)
            {
                self.view = View::Decks;
                self.deck_view.form = Form::None;
                self.deck_view.name.clear();
            }
        } else if self.view == View::Details
            && self.detail_back == View::Deck
            && !self.detail_printing().is_some_and(|(catalog, printing)| {
                !self.detail_copies(catalog, printing).is_empty()
            })
        {
            self.view = View::Deck;
        }
    }

    pub(super) fn update_deck(&mut self, action: Action) -> Task<Message> {
        self.notice = None;
        match action {
            Action::Name(name) => self.deck_view.name = name,
            Action::Create => {
                match self
                    .db
                    .as_mut()
                    .map(|db| db.create_deck(&self.deck_view.name))
                {
                    Some(Ok(deck)) if self.reload_inventory() => {
                        self.deck_view.name.clear();
                        return self.update_deck(Action::Open(deck.id));
                    }
                    _ => self.notice = Some("deck-create-error"),
                }
            }
            Action::Open(id) | Action::OpenFiltered(id, _) => {
                if self.decks.iter().any(|deck| deck.deck.id == id) {
                    self.deck_view = State {
                        active: Some(id),
                        ..State::default()
                    };
                    self.view = View::Deck;
                    if let Action::OpenFiltered(_, filter) = action {
                        filter.toggle(&mut self.deck_view.filters);
                    }
                    return self.restart_gallery();
                }
            }
            Action::Rename => {
                if let Some(deck) = self.active_deck() {
                    self.deck_view.name = deck.deck.name.clone();
                    self.deck_view.form = Form::Rename;
                }
            }
            Action::SaveName => {
                if let Some(id) = self.deck_view.active {
                    let edit = DeckEdit::Rename {
                        name: self.deck_view.name.clone(),
                    };
                    self.save_deck_edit(id, &edit, "deck-rename-error");
                }
            }
            Action::ConfirmDelete => self.deck_view.form = Form::Delete,
            Action::Delete => {
                if let Some(id) = self.deck_view.active {
                    self.save_deck_edit(id, &DeckEdit::Delete, "deck-edit-error");
                }
            }
            Action::CancelEdit => {
                self.deck_view.form = Form::None;
                self.deck_view.name.clear();
            }
            Action::StartAdd => {
                self.deck_view.target = self.deck_view.active;
                self.deck_view.return_to_deck = true;
                self.view = View::FindCard;
                return Self::focus_card_search();
            }
            Action::Target(id) => self.deck_view.target = id,
            Action::Attach(id, entry) => {
                if matches!(self.detail_panel, super::DetailPanel::DeckPicker) {
                    self.detail_panel = super::DetailPanel::Closed;
                }
                self.save_deck_edit(
                    id,
                    &DeckEdit::Attach {
                        positions: vec![(&entry).into()],
                    },
                    "deck-edit-error",
                );
            }
            Action::Detach(entry) => {
                if let Some(id) = self.deck_view.active {
                    self.save_deck_edit(
                        id,
                        &DeckEdit::Detach {
                            positions: vec![(&entry).into()],
                        },
                        "deck-edit-error",
                    );
                }
            }
        }
        Task::none()
    }

    fn save_deck_edit(&mut self, id: Uuid, edit: &DeckEdit, error: &'static str) {
        if self
            .db
            .as_mut()
            .is_some_and(|db| db.edit_deck(id, edit).is_ok())
        {
            self.deck_view.form = Form::None;
            self.deck_view.name.clear();
            if self.reload_inventory() {
                self.notice = Some("deck-updated");
            }
        } else {
            self.notice = Some(error);
        }
    }

    pub(super) fn decks_view(&self) -> Element<'_, Message> {
        let create = row![
            text_input(&self.l.t("deck-name"), &self.deck_view.name)
                .size(self.font.base())
                .on_input(|name| Message::Deck(Action::Name(name)))
                .on_submit(Message::Deck(Action::Create))
                .padding([9, 12]),
            button(self.font.text(self.l.t("deck-create")))
                .padding([9, 14])
                .on_press_maybe(
                    (self.db.is_some() && !self.deck_view.name.trim().is_empty())
                        .then_some(Message::Deck(Action::Create))
                ),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        let rows = decks::summaries(
            &self.decks,
            self.sets.iter().map(|set| &set.catalog),
            &self.prices,
        )
        .fold(Column::new().spacing(10), |rows, summary| {
            let set_labels = summary
                .sets
                .iter()
                .map(|set| match (set.name, set.code) {
                    (Some(name), _) => name.to_owned(),
                    (_, Some(code)) => code.to_ascii_uppercase(),
                    _ => self.l.t("filter-no-set"),
                })
                .collect::<Vec<_>>();
            let sets = if set_labels.is_empty() {
                self.l.t("deck-no-sets")
            } else {
                self.fmt("deck-sets", &[("sets", set_labels.join(" · "))])
            };
            let counts = &summary.counts;
            let copy_label = self.summary_total(counts);
            let content = column![
                row![
                    self.font
                        .at(22.0, summary.deck.name.as_str())
                        .font(brand::TITLE_FONT)
                        .shaping(text::Shaping::Advanced)
                        .width(Length::Fill),
                    self.font.at(15.0, copy_label),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
                self.font.at(14.0, sets),
            ]
            .push_maybe(
                self.saved_value_label(summary.estimate.as_ref(), counts.copies)
                    .map(|label| self.font.at(14.0, label)),
            )
            .push_maybe((counts.copies > 0).then(|| {
                self.summary_breakdown(counts, SummaryTarget::DeckPreview(summary.deck.id), true)
            }))
            .spacing(8);
            rows.push(
                button(content)
                    .padding([12, 14])
                    .width(Length::Fill)
                    .style(super::card_surface)
                    .on_press(Message::Deck(Action::Open(summary.deck.id))),
            )
        });
        self.panel(
            "decks",
            column![create]
                .push_maybe(
                    self.decks
                        .is_empty()
                        .then(|| self.font.at(15.0, self.l.t("decks-empty"))),
                )
                .push(scrollable(rows).height(Length::Fill))
                .spacing(14)
                .into(),
        )
    }

    pub(super) fn deck_header(&self, deck: &DeckContents) -> Element<'_, Message> {
        match self.deck_view.form {
            Form::Rename => row![
                text_input(&self.l.t("deck-name"), &self.deck_view.name)
                    .size(self.font.base())
                    .on_input(|name| Message::Deck(Action::Name(name)))
                    .on_submit(Message::Deck(Action::SaveName))
                    .padding([9, 12]),
                self.action("deck-save-name", Message::Deck(Action::SaveName)),
                self.quiet("close", Message::Deck(Action::CancelEdit)),
            ],
            Form::Delete => row![
                self.font
                    .text(self.l.t("deck-delete-help"))
                    .width(Length::Fill),
                self.action("deck-delete", Message::Deck(Action::Delete)),
                self.quiet("close", Message::Deck(Action::CancelEdit)),
            ],
            Form::None => row![
                self.quiet("back", Message::View(View::Decks)),
                self.font
                    .text(deck.deck.name.clone())
                    .font(brand::TITLE_FONT)
                    .shaping(text::Shaping::Advanced)
                    .size(self.font.scale(28.0))
                    .width(Length::Fill),
                self.quiet("deck-rename", Message::Deck(Action::Rename)),
                self.quiet("deck-delete", Message::Deck(Action::ConfirmDelete)),
                self.action("add-cards", Message::Deck(Action::StartAdd)),
            ],
        }
        .spacing(8)
        .align_y(Alignment::Center)
        .into()
    }

    pub(super) fn deck_target_picker(&self) -> Option<Element<'_, Message>> {
        if self.decks.is_empty() && self.deck_view.target.is_none() {
            return None;
        }
        let available = self
            .deck_view
            .target
            .filter(|id| self.decks.iter().any(|d| d.deck.id == *id));
        let removed = self.deck_view.target.filter(|_| available.is_none());
        let choices = std::iter::once(Choice {
            key: None,
            label: self.l.t("deck-no-target"),
        })
        .chain(self.decks.iter().map(|d| Choice {
            key: Some(d.deck.id),
            label: d.deck.name.clone(),
        }))
        .chain(removed.map(|id| Choice {
            key: Some(id),
            label: self.l.t("deck-target-removed"),
        }))
        .collect::<Vec<_>>();
        let target = self.deck_view.target;
        let selected = choices.iter().find(|choice| choice.key == target).cloned();
        Some(
            row![
                self.font.at(14.0, self.l.t("deck-add-target")),
                pick_list(choices, selected, |choice| Message::Deck(Action::Target(
                    choice.key
                )))
                .text_size(self.font.base())
                .padding([6, 9]),
            ]
            .spacing(8)
            .align_y(Alignment::Center)
            .into(),
        )
    }

    pub(super) fn attach_to_deck_picker(&self, entry: &Entry) -> Option<Element<'_, Message>> {
        let choices = self
            .decks
            .iter()
            .filter(|deck| {
                !deck.entries.iter().any(|other| {
                    other.printing_id == entry.printing_id
                        && other.language == entry.language
                        && other.finish == entry.finish
                })
            })
            .map(|deck| Choice {
                key: deck.deck.id,
                label: deck.deck.name.clone(),
            })
            .collect::<Vec<_>>();
        if choices.is_empty() {
            return None;
        }
        let entry = entry.clone();
        Some(
            pick_list(choices, None::<Choice<Uuid>>, move |choice| {
                Message::Deck(Action::Attach(choice.key, entry.clone()))
            })
            .text_size(self.font.base())
            .width(Length::Fill)
            .placeholder(self.l.t("deck-attach-choose"))
            .padding([5, 8])
            .into(),
        )
    }
}
