use crate::{App, Message, View, brand, card_art, decks_view};
use iced::{
    Alignment, Color, Element, Length, Task, Theme,
    widget::{
        button, column, container, image, mouse_area, opaque, row, scrollable, space, stack,
        text_input,
    },
};
use sleeveleaf::{
    album::{Filters, Scope},
    quick_search::{CardKey, Query, Rank, TextKey},
};
use std::sync::Arc;
use uuid::Uuid;

const INPUT: &str = "quick-search-input";
const RESULTS: &str = "quick-search-results";
const LIMIT: usize = 8;
const SECTIONS: [(&str, View); 6] = [
    ("collection", View::Collection),
    ("sets", View::Sets),
    ("decks", View::Decks),
    ("activity", View::Activity),
    ("settings", View::Settings),
    ("about", View::About),
];

#[derive(Clone, Debug)]
pub(super) enum Action {
    Toggle,
    Close,
    Query(String),
    Move(bool),
    OpenSelected,
    Open(usize),
}

#[derive(Clone, Debug)]
enum Target {
    Section(View),
    Set(String),
    Deck(Uuid),
    Card {
        set: String,
        printing: String,
        finish: String,
        language: String,
    },
}

enum Key {
    Label(TextKey, Option<TextKey>),
    Card(Arc<CardKey>),
}

struct Item {
    title: String,
    subtitle: String,
    kind: &'static str,
    key: Key,
    target: Target,
}

impl Item {
    fn label(title: String, subtitle: String, kind: &'static str, target: Target) -> Self {
        Self {
            key: Key::Label(
                TextKey::new(&title),
                matches!(target, Target::Set(_)).then(|| TextKey::new(&subtitle)),
            ),
            title,
            subtitle,
            kind,
            target,
        }
    }

    fn rank(&self, query: &Query) -> Option<Rank> {
        match &self.key {
            Key::Label(key, alias) => key
                .rank(query)
                .into_iter()
                .chain(
                    alias
                        .as_ref()
                        .and_then(|code| code.rank(query))
                        .map(|rank| {
                            if rank == Rank::Exact {
                                Rank::Identifier
                            } else {
                                rank
                            }
                        }),
                )
                .min(),
            Key::Card(key) => key.rank(query),
        }
    }
}

#[derive(Default)]
pub(super) struct Palette {
    open: bool,
    query: String,
    items: Vec<Item>,
    results: Vec<usize>,
    selected: usize,
    blocked: bool,
}

impl Palette {
    pub(super) fn is_open(&self) -> bool {
        self.open
    }

    fn update_results(&mut self) {
        let query = Query::new(&self.query);
        self.results = if self.query.trim().is_empty() {
            (0..SECTIONS.len().min(self.items.len())).collect()
        } else if query.is_empty() {
            vec![]
        } else {
            let mut ranked: Vec<_> = self
                .items
                .iter()
                .enumerate()
                .filter_map(|(i, row)| row.rank(&query).map(|rank| (rank, i)))
                .collect();
            if ranked.len() > LIMIT {
                ranked.select_nth_unstable(LIMIT);
                ranked.truncate(LIMIT);
            }
            ranked.sort_unstable();
            ranked.into_iter().map(|(_, i)| i).collect()
        };
        self.selected = self.selected.min(self.results.len().saturating_sub(1));
    }

    fn highlight(&self) -> Task<Message> {
        let index = u16::try_from(self.selected).unwrap_or_default();
        let last = u16::try_from(self.results.len().saturating_sub(1)).unwrap_or_default();
        // Rows have a uniform height, so this fraction keeps the selected row
        // visible at any window height without measuring the viewport.
        iced::widget::operation::snap_to(
            RESULTS,
            scrollable::RelativeOffset {
                x: 0.0,
                y: f32::from(index) / f32::from(last.max(1)),
            },
        )
    }

    fn target(&self, index: usize) -> Option<Target> {
        self.items
            .get(*self.results.get(index)?)
            .map(|item| item.target.clone())
    }

    fn result_items(&self) -> impl Iterator<Item = &Item> {
        self.results.iter().filter_map(|i| self.items.get(*i))
    }
}

impl App {
    pub(super) fn rebuild_quick_search(&mut self) {
        let mut items = Vec::new();
        self.fill_quick_search_sections(&mut items);
        items.extend(
            self.sets
                .iter()
                .map(|s| &s.catalog)
                .filter(|c| self.owned_set_codes.contains(&c.code))
                .map(|c| {
                    Item::label(
                        c.name.clone(),
                        c.code.to_ascii_uppercase(),
                        "quick-search-kind-set",
                        Target::Set(c.code.clone()),
                    )
                }),
        );
        items.extend(self.decks.iter().map(|d| {
            Item::label(
                d.deck.name.clone(),
                String::new(),
                "quick-search-kind-deck",
                Target::Deck(d.deck.id),
            )
        }));
        let rows = self.owned_printings.collection_cards(
            self.sets.iter().map(|s| &s.catalog),
            None,
            &Filters {
                scope: Scope::Owned,
                ..Filters::default()
            },
            &self.copies,
            &self.latest_additions,
            &self.faction_labels,
        );
        let keys = CardKey::for_rows(&rows, &self.owned_printings);
        items.extend(rows.into_iter().zip(keys).filter_map(|(row, key)| {
            let code = row.catalog.code.to_ascii_uppercase();
            let set_and_number = match (code.is_empty(), row.printing.collector_number()) {
                (true, None) => String::new(),
                (true, Some(number)) => format!("#{number}"),
                (false, None) => code,
                (false, Some(number)) => format!("{code} #{number}"),
            };
            let finish_label = self.l.t(match row.finish {
                "nonfoil" => "nonfoil",
                "foil" => "foil",
                "etched" => "etched",
                _ => "finish",
            });
            let mut subtitle = if set_and_number.is_empty() {
                finish_label
            } else {
                format!("{set_and_number} · {finish_label}")
            };
            subtitle.push_str(" · ");
            subtitle.push_str(&self.l.language(row.language));
            if row.reference_art && row.printing.image.is_some() {
                subtitle.push_str(" · ");
                subtitle.push_str(&self.image_language_caption(row.printing));
            }
            Some(Item {
                title: row.display_name().into(),
                subtitle,
                kind: "quick-search-kind-card",
                key: Key::Card(key?),
                target: Target::Card {
                    set: row.catalog.code.clone(),
                    printing: row.printing.id.clone(),
                    finish: row.finish.into(),
                    language: row.language.into(),
                },
            })
        }));
        self.quick_search.items = items;
        if self.quick_search.open {
            self.quick_search.update_results();
        }
    }

    fn fill_quick_search_sections(&self, items: &mut Vec<Item>) {
        items.extend(SECTIONS.iter().map(|(key, view)| {
            Item::label(
                self.l.t(key),
                String::new(),
                "quick-search-kind-section",
                Target::Section(*view),
            )
        }));
    }

    pub(super) fn quick_search_art(&self) -> Vec<card_art::Request> {
        if !self.quick_search.open {
            return vec![];
        }
        self.quick_search
            .result_items()
            .filter_map(|item| {
                let Target::Card { set, printing, .. } = &item.target else {
                    return None;
                };
                let p = Self::find_set(&self.sets, set)?
                    .catalog
                    .printing(printing)?;
                card_art::Request::new(p, card_art::Size::Thumb, false)
            })
            .collect()
    }

    pub(super) fn update_quick_search(&mut self, action: Action) -> Task<Message> {
        let search = &mut self.quick_search;
        match action {
            Action::Toggle if !search.open => {
                self.card_zoom_open = false;
                search.open = true;
                search.query.clear();
                search.selected = 0;
                search.blocked = false;
                search.update_results();
                Task::batch([iced::widget::operation::focus(INPUT), self.load_art()])
            }
            Action::Toggle | Action::Close => {
                search.open = false;
                Task::none()
            }
            _ if !search.open => Task::none(),
            Action::Query(value) => {
                search.query = value;
                search.selected = 0;
                search.blocked = false;
                search.update_results();
                let highlight = search.highlight();
                Task::batch([highlight, self.load_art()])
            }
            Action::Move(down) => {
                search.selected = if down {
                    (search.selected + 1).min(search.results.len().saturating_sub(1))
                } else {
                    search.selected.saturating_sub(1)
                };
                search.highlight()
            }
            Action::OpenSelected => {
                let selected = search.selected;
                self.open_quick_search_target(selected)
            }
            Action::Open(index) => self.open_quick_search_target(index),
        }
    }

    fn open_quick_search_target(&mut self, index: usize) -> Task<Message> {
        let Some(target) = self.quick_search.target(index) else {
            return Task::none();
        };
        if self.navigation_busy() {
            self.quick_search.blocked = true;
            return Task::none();
        }
        self.quick_search.open = false;
        match target {
            Target::Section(view) => self.update(Message::View(view)),
            Target::Set(code) => self.update(Message::OpenSavedSet(code)),
            Target::Deck(id) => self.update(Message::Deck(decks_view::Action::Open(id))),
            Target::Card {
                set,
                printing,
                finish,
                language,
            } => {
                if self.select_set(&set) {
                    self.inspect(printing, finish, language, View::Collection, true)
                } else {
                    Task::none()
                }
            }
        }
    }

    pub(super) fn quick_search_overlay(&self) -> Option<Element<'_, Message>> {
        let search = &self.quick_search;
        if !search.open {
            return None;
        }
        let mut results = column![];
        let row_height = self.font.scale(47.0).max(46.0);
        for (index, item) in search.result_items().enumerate() {
            let mut details = column![
                self.font
                    .text(item.title.as_str())
                    .wrapping(iced::widget::text::Wrapping::None)
            ]
            .width(Length::Fill);
            if !item.subtitle.is_empty() {
                details = details.push(
                    self.font
                        .at(12.0, item.subtitle.as_str())
                        .wrapping(iced::widget::text::Wrapping::None),
                );
            }
            let mut line = row![];
            if let Target::Card { printing, .. } = &item.target {
                let thumb: Element<'_, Message> =
                    match self.art.get(printing, card_art::Size::Thumb) {
                        Some(handle) => image(handle.clone()).width(30).height(40).into(),
                        None => container(space())
                            .width(30)
                            .height(40)
                            .style(container::rounded_box)
                            .into(),
                    };
                line = line.push(thumb);
            }
            let line = line
                .push(details)
                .push(self.font.at(12.0, self.l.t(item.kind)))
                .align_y(Alignment::Center)
                .spacing(12);
            results = results.push(
                button(line)
                    .padding([3, 10])
                    .width(Length::Fill)
                    .height(row_height)
                    .style(move |theme, status| {
                        if index == search.selected {
                            button::secondary(theme, status)
                        } else {
                            button::text(theme, status)
                        }
                    })
                    .on_press(Message::QuickSearch(Action::Open(index))),
            );
        }
        let results: Element<'_, Message> = if search.results.is_empty() {
            container(self.font.text(self.l.t("quick-search-no-results")))
                .padding([10, 4])
                .into()
        } else {
            container(scrollable(results).id(RESULTS).width(Length::Fill))
                .max_height(row_height * 7.0)
                .width(Length::Fill)
                .into()
        };
        let content = column![
            row![
                self.font
                    .at(21.0, self.l.t("quick-search"))
                    .font(brand::TITLE_FONT),
                space().width(Length::Fill),
                self.quiet("close", Message::QuickSearch(Action::Close)),
            ]
            .align_y(Alignment::Center)
            .spacing(12),
            text_input(&self.l.t("quick-search-placeholder"), &search.query)
                .id(INPUT)
                .size(self.font.base())
                .padding(9)
                .on_input(|query| Message::QuickSearch(Action::Query(query))),
            results,
            self.font.at(
                12.0,
                self.l.t(if search.blocked {
                    "quick-search-busy"
                } else {
                    "quick-search-keys"
                })
            ),
        ]
        .spacing(10);
        let panel = container(content)
            .width(Length::Fill)
            .max_width(600)
            .padding(18)
            .style(|theme: &Theme| {
                let palette = theme.extended_palette();
                container::Style {
                    background: Some(palette.background.base.color.into()),
                    border: iced::border::rounded(12)
                        .width(1)
                        .color(palette.background.strong.color),
                    shadow: iced::Shadow {
                        color: Color::BLACK.scale_alpha(0.35),
                        offset: iced::Vector::new(0.0, 10.0),
                        blur_radius: 24.0,
                    },
                    ..container::Style::default()
                }
            });
        let backdrop = mouse_area(
            container(space().width(Length::Fill).height(Length::Fill))
                .style(|_| container::background(Color::BLACK.scale_alpha(0.55))),
        )
        .on_press(Message::QuickSearch(Action::Close));
        Some(
            stack![
                backdrop,
                container(opaque(panel))
                    .padding(iced::Padding {
                        top: 72.0,
                        left: 16.0,
                        right: 16.0,
                        bottom: 16.0,
                    })
                    .center_x(Length::Fill)
            ]
            .into(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sleeveleaf::{
        catalog::{ManualCard, ManualFinish},
        i18n::UiLanguage,
        store::Store,
    };

    fn query(app: &mut App, value: &str) {
        let _ = app.update(Message::QuickSearch(Action::Toggle));
        let _ = app.update(Message::QuickSearch(Action::Query(value.into())));
    }

    #[test]
    fn opens_specific_finishes_sets_decks_and_localized_sections() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("collection.sqlite3");
        let mut store = Store::open(&path)?;
        let deck = store.create_deck("Beatdown")?;
        store.add_manual_cards(
            Uuid::new_v4(),
            &[ManualFinish::Nonfoil, ManualFinish::Foil].map(|finish| ManualCard {
                name: "Lightning Lantern".into(),
                set: Some("demo".into()),
                set_name: Some("Paper Garden".into()),
                collector_number: Some("149".into()),
                finish,
                language: "en".into(),
                quantity: 1,
            }),
        )?;
        let (mut app, _) = App::open_at(path, tmp.path().join("art"), true);
        let _ = app.update(Message::Search("a gallery query with no matches".into()));

        query(&mut app, "ligthning lantern");
        let Some(Target::Card { finish: first, .. }) = app.quick_search.target(0) else {
            anyhow::bail!("missing first owned finish");
        };
        let Some(Target::Card { finish: second, .. }) = app.quick_search.target(1) else {
            anyhow::bail!("missing second owned finish");
        };
        assert_eq!(
            std::collections::BTreeSet::from([first.as_str(), second.as_str()]),
            std::collections::BTreeSet::from(["nonfoil", "foil"])
        );
        let _ = app.update(Message::QuickSearch(Action::Move(true)));
        let _ = app.update(Message::QuickSearch(Action::OpenSelected));
        assert_eq!(app.view, View::Details);
        assert_eq!(app.detail_finish, second);
        assert_eq!(app.detail_back, View::Collection);

        query(&mut app, "demo");
        let _ = app.update(Message::QuickSearch(Action::OpenSelected));
        assert_eq!(app.view, View::Album);
        assert_eq!(app.selected_set.as_deref(), Some("demo"));

        query(&mut app, "beatdwn");
        let _ = app.update(Message::QuickSearch(Action::OpenSelected));
        assert_eq!(app.view, View::Deck);
        assert_eq!(
            app.active_deck().map(|contents| contents.deck.id),
            Some(deck.id)
        );

        let _ = app.update(Message::SetUiLanguage(UiLanguage::Russian));
        query(&mut app, "насторйки");
        let _ = app.update(Message::QuickSearch(Action::OpenSelected));
        assert_eq!(app.view, View::Settings);
        assert_eq!(store.copies()?.len(), 2);
        Ok(())
    }

    #[test]
    fn refreshes_after_external_writes_and_does_not_leave_an_edit() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("collection.sqlite3");
        let (mut app, _) = App::open_at(path.clone(), tmp.path().join("art"), false);
        query(&mut app, "Lantrn");
        assert!(app.quick_search.results.is_empty());
        let mut store = Store::open(&path)?;
        store.add_manual_cards(
            Uuid::new_v4(),
            &[ManualCard {
                name: "Lantern".into(),
                language: "en".into(),
                quantity: 1,
                ..ManualCard::default()
            }],
        )?;
        let _ = app.update(Message::CheckInventory);
        let _ = app.update(Message::QuickSearch(Action::OpenSelected));
        assert_eq!(app.view, View::Details);

        let _ = app.update(Message::View(View::Manual));
        query(&mut app, "settings");
        let _ = app.update(Message::QuickSearch(Action::OpenSelected));
        assert_eq!(app.view, View::Manual);
        assert!(app.quick_search.blocked);
        let _ = app.update(Message::QuickSearch(Action::Close));
        assert!(app.quick_search_overlay().is_none());
        assert_eq!(app.view, View::Manual);
        Ok(())
    }
}
