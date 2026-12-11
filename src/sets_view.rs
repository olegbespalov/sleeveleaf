use crate::{App, Choice, Message, OptionalChild, PAGE, View, brand, card_surface};
use iced::{
    Alignment, Element, Length, Task, Theme,
    widget::{
        Column, button, column, container, pick_list, progress_bar, row, scrollable, space, text,
        text_input,
    },
};
use sleeveleaf::{
    album::{ReleaseYearSort, SetCoverage},
    catalog::Catalog,
    i18n::I18n,
    pricing::SetValueSort,
    store::PriceTotals,
    universe::UniverseFilter,
};
use std::cmp::Ordering;

pub(super) const SET_LIST_ID: &str = "set-list";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum SetSort {
    #[default]
    Name,
    Newest,
    Oldest,
    MostComplete,
    LeastComplete,
    Value(SetValueSort),
}

pub(super) struct SetRow<'a> {
    pub(super) catalog: &'a Catalog,
    coverage: SetCoverage,
    price: PriceTotals,
}

impl SetSort {
    const OPTIONS: [Self; 7] = [
        Self::Name,
        Self::Newest,
        Self::Oldest,
        Self::MostComplete,
        Self::LeastComplete,
        Self::Value(SetValueSort::PriceAsc),
        Self::Value(SetValueSort::PriceDesc),
    ];

    fn choice(self, l: &I18n) -> Choice<Self> {
        Choice {
            key: self,
            label: l.t(match self {
                Self::Name => "sets-sort-name",
                Self::Newest => "sort-year-desc",
                Self::Oldest => "sort-year-asc",
                Self::MostComplete => "sets-sort-most-complete",
                Self::LeastComplete => "sets-sort-least-complete",
                Self::Value(SetValueSort::PriceAsc) => "sets-sort-value-asc",
                Self::Value(SetValueSort::PriceDesc) => "sets-sort-value-desc",
            }),
        }
    }

    fn compare(self, a: &SetRow<'_>, b: &SetRow<'_>) -> Ordering {
        let order = match self {
            Self::Name => Ordering::Equal,
            Self::Newest | Self::Oldest => {
                let order = if self == Self::Newest {
                    ReleaseYearSort::YearDesc
                } else {
                    ReleaseYearSort::YearAsc
                };
                order
                    .key(a.catalog.release_year)
                    .cmp(&order.key(b.catalog.release_year))
            }
            Self::MostComplete | Self::LeastComplete => {
                known_first(
                    a.coverage.fraction(),
                    b.coverage.fraction(),
                    |(a, at), (b, bt)| {
                        // Rank the exact fractions, even when the displayed percentages tie.
                        let order = ((a as u128) * (bt as u128)).cmp(&((b as u128) * (at as u128)));
                        if self == Self::MostComplete {
                            order.reverse()
                        } else {
                            order
                        }
                    },
                )
            }
            Self::Value(sort) => sort.compare(&a.price, &b.price),
        };
        order
            .then_with(|| a.catalog.name.cmp(&b.catalog.name))
            .then_with(|| a.catalog.code.cmp(&b.catalog.code))
    }
}

fn known_first<T>(a: Option<T>, b: Option<T>, compare: impl FnOnce(T, T) -> Ordering) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) => compare(a, b),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

impl App {
    pub(super) fn coverage(&self, catalog: &Catalog) -> SetCoverage {
        self.set_coverage
            .get(&catalog.code)
            .copied()
            .unwrap_or(SetCoverage::Unknown { owned: 0 })
    }

    fn matching_set_catalogs(&self) -> impl Iterator<Item = &Catalog> {
        self.sets.iter().map(|set| &set.catalog).filter(|c| {
            self.owned_set_codes.contains(&c.code)
                && c.matches_set_query(&self.set_query)
                && (self.set_universe == UniverseFilter::Any
                    || self
                        .owned_set_universes
                        .get(&c.code)
                        .is_some_and(|universes| {
                            universes
                                .iter()
                                .any(|&u| self.set_universe.accepts_universe(u))
                        }))
        })
    }

    pub(super) fn set_rows(&self) -> Vec<SetRow<'_>> {
        let catalogs: Vec<_> = self.matching_set_catalogs().collect();
        let mut prices = self
            .prices
            .totals_by_set(catalogs.iter().copied(), &self.copies);
        let mut rows: Vec<_> = catalogs
            .into_iter()
            .map(|catalog| SetRow {
                catalog,
                coverage: self.coverage(catalog),
                price: prices.remove(catalog.code.as_str()).unwrap_or_default(),
            })
            .collect();
        rows.sort_by(|a, b| self.set_sort.compare(a, b));
        rows
    }

    pub(super) fn restart_set_list(&mut self) -> Task<Message> {
        self.set_page = PAGE;
        iced::widget::operation::snap_to(
            SET_LIST_ID,
            iced::widget::operation::RelativeOffset::START,
        )
    }

    pub(super) fn extend_set_list(&mut self, page: usize) {
        if self.view == View::Sets
            && self.set_page == page
            && self.matching_set_catalogs().count() > page
        {
            self.set_page += PAGE;
        }
    }

    pub(super) fn sets_view(&self) -> Element<'_, Message> {
        let rows = self.set_rows();
        let controls = row![
            text_input(&self.l.t("sets-search"), &self.set_query)
                .size(self.font.base())
                .on_input(Message::SetQuery)
                .padding([10, 12])
                .width(Length::Fill),
        ];
        let controls = if self.owned_set_codes.is_empty() {
            controls
        } else {
            controls.push(
                self.universe_picker(
                    self.owned_set_universes.values().flatten().copied(),
                    self.set_universe,
                    Message::SetUniverse,
                )
                .text_size(self.font.scale(15.0))
                .padding([10, 12]),
            )
        };
        let controls = if self.owned_set_codes.len() > 1 {
            controls.push(
                row![
                    self.font.at(14.0, self.l.t("sets-sort-label")),
                    pick_list(
                        SetSort::OPTIONS.map(|sort| sort.choice(&self.l)).to_vec(),
                        Some(self.set_sort.choice(&self.l)),
                        Message::SetSort,
                    )
                    .text_size(self.font.scale(15.0))
                    .text_shaping(text::Shaping::Advanced)
                    .padding([10, 12])
                    .width(176),
                ]
                .spacing(7)
                .align_y(Alignment::Center),
            )
        } else {
            controls
        };
        let list = if rows.is_empty() {
            column![self.font.at(
                15.0,
                self.l.t(if self.owned_set_codes.is_empty() {
                    "sets-empty"
                } else {
                    "sets-no-matches"
                }),
            )]
        } else {
            let total = rows.len();
            rows.into_iter()
                .take(self.set_page)
                .fold(Column::new().spacing(7), |list, row| {
                    let value = self.price_total_label(row.price);
                    list.push(self.set_row(row.catalog, row.coverage, value))
                })
                .push_maybe(self.pagination_footer(View::Sets, self.set_page, total))
        };
        self.panel(
            "sets",
            column![controls.spacing(18).align_y(Alignment::Center)]
                .push(
                    scrollable(list)
                        .id(SET_LIST_ID)
                        .width(Length::Fill)
                        .height(Length::Fill),
                )
                .spacing(12)
                .width(Length::Fill)
                .into(),
        )
    }

    fn set_row(
        &self,
        catalog: &Catalog,
        coverage: SetCoverage,
        value: Option<String>,
    ) -> Element<'_, Message> {
        let code = container(self.font.at(13.0, catalog.code.to_ascii_uppercase()))
            .center_x(50)
            .padding([4, 3])
            .style(crate::mana_chip);
        let title = column![
            self.font
                .at(19.0, self.set_label(catalog))
                .font(brand::TITLE_FONT)
                .shaping(text::Shaping::Advanced),
        ]
        .push_maybe(
            catalog
                .release_year
                .map(|year| muted(self.font, year.to_string())),
        )
        .push_maybe(value.map(|value| muted(self.font, value)))
        .width(Length::Fill);
        let progress = match coverage {
            SetCoverage::Known { owned, total } => self.known_set_progress(owned, total, 166),
            SetCoverage::Unknown { owned } => column![
                self.font.at(
                    14.0,
                    self.fmt("sets-owned-cards", &[("owned", owned.to_string())])
                ),
                muted(self.font, self.l.t("sets-size-unknown")),
            ]
            .width(166)
            .into(),
        };
        button(
            row![code, title, progress, self.font.at(21.0, "›")]
                .spacing(13)
                .align_y(Alignment::Center),
        )
        .style(card_surface)
        .width(Length::Fill)
        .padding([7, 12])
        .on_press_maybe((!self.loading).then(|| Message::OpenSavedSet(catalog.code.clone())))
        .into()
    }

    pub(super) fn album_coverage(&self, catalog: &Catalog) -> Element<'_, Message> {
        if let SetCoverage::Known { owned, total } = self.coverage(catalog) {
            return self.known_set_progress(owned, total, 236);
        }
        muted(self.font, self.l.t("sets-size-unknown")).into()
    }

    fn known_set_progress(&self, owned: usize, total: usize, width: u32) -> Element<'_, Message> {
        let cards = self.fmt(
            "sets-progress-cards",
            &[("owned", owned.to_string()), ("total", total.to_string())],
        );
        column![
            row![
                self.font.at(14.0, cards),
                space().width(Length::Fill),
                self.font
                    .at(15.0, self.progress_percent(owned, total))
                    .font(brand::TITLE_FONT)
                    .style(text::primary),
            ]
            .spacing(4)
            .align_y(Alignment::Center),
            progress_bar(0.0..=total as f32, owned as f32).girth(4),
        ]
        .spacing(4)
        .width(width)
        .into()
    }

    fn progress_percent(&self, owned: usize, total: usize) -> String {
        let tenths = ((owned as u128) * 1000 + (total as u128 / 2)) / total as u128;
        if owned > 0 && tenths == 0 {
            return self.l.t("sets-progress-tiny");
        }
        if owned < total && tenths == 1000 {
            return self.l.t("sets-progress-nearly-full");
        }
        let amount = if tenths.is_multiple_of(10) {
            (tenths / 10).to_string()
        } else {
            format!(
                "{}{}{}",
                tenths / 10,
                self.l.decimal_separator(),
                tenths % 10
            )
        };
        self.fmt("sets-progress-percent", &[("amount", amount)])
    }
}

fn muted(font: brand::FontSize, value: String) -> text::Text<'static> {
    font.text(value)
        .size(font.scale(13.0))
        .style(|theme: &Theme| text::Style {
            color: Some(theme.palette().text.scale_alpha(0.76)),
        })
}
