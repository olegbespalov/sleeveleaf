use crate::{App, Choice, Message, OptionalChild, brand, card_surface};
use iced::{
    Alignment, Element, Length, Task, Theme,
    widget::{
        Column, button, column, container, pick_list, progress_bar, row, scrollable, space, text,
        text_input,
    },
};
use sleeveleaf::{album::SetCoverage, catalog::Catalog, i18n::I18n};
use std::cmp::Ordering;

const SET_LIST_ID: &str = "set-list";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum SetSort {
    #[default]
    Name,
    Newest,
    Oldest,
    MostComplete,
    LeastComplete,
}

impl SetSort {
    const OPTIONS: [Self; 5] = [
        Self::Name,
        Self::Newest,
        Self::Oldest,
        Self::MostComplete,
        Self::LeastComplete,
    ];

    fn choice(self, l: &I18n) -> Choice<Self> {
        Choice {
            key: self,
            label: l.t(match self {
                Self::Name => "sets-sort-name",
                Self::Newest => "sets-sort-newest",
                Self::Oldest => "sets-sort-oldest",
                Self::MostComplete => "sets-sort-most-complete",
                Self::LeastComplete => "sets-sort-least-complete",
            }),
        }
    }

    fn compare(self, a: (&Catalog, SetCoverage), b: (&Catalog, SetCoverage)) -> Ordering {
        let order = match self {
            Self::Name => Ordering::Equal,
            Self::Newest | Self::Oldest => {
                known_first(a.0.release_year, b.0.release_year, |a, b| {
                    if self == Self::Newest {
                        b.cmp(&a)
                    } else {
                        a.cmp(&b)
                    }
                })
            }
            Self::MostComplete | Self::LeastComplete => {
                known_first(a.1.fraction(), b.1.fraction(), |(a, at), (b, bt)| {
                    // Rank the exact fractions, even when the displayed percentages tie.
                    let order = ((a as u128) * (bt as u128)).cmp(&((b as u128) * (at as u128)));
                    if self == Self::MostComplete {
                        order.reverse()
                    } else {
                        order
                    }
                })
            }
        };
        order
            .then_with(|| a.0.name.cmp(&b.0.name))
            .then_with(|| a.0.code.cmp(&b.0.code))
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

    pub(super) fn set_rows(&self) -> Vec<(&Catalog, SetCoverage)> {
        let mut rows: Vec<_> = self
            .sets
            .iter()
            .map(|set| &set.catalog)
            .filter(|c| !c.code.is_empty())
            .map(|c| (c, self.coverage(c)))
            .collect();
        rows.sort_by(|&a, &b| self.set_sort.compare(a, b));
        rows
    }

    pub(super) fn scroll_sets_to_top() -> Task<Message> {
        iced::widget::operation::snap_to(
            SET_LIST_ID,
            iced::widget::operation::RelativeOffset::START,
        )
    }

    pub(super) fn sets_view(&self) -> Element<'_, Message> {
        let rows = self.set_rows();
        let controls = row![
            row![
                text_input(&self.l.t("set-code"), &self.code)
                    .size(self.font.base())
                    .id("set-code-entry")
                    .on_input(Message::Code)
                    .on_submit(Message::OpenSet)
                    .padding([10, 12]),
                button(self.font.text(self.l.t("open-set")))
                    .padding([10, 15])
                    .on_press_maybe(
                        (!self.loading && !self.code.trim().is_empty() && self.db.is_some())
                            .then_some(Message::OpenSet)
                    ),
            ]
            .spacing(8)
            .align_y(Alignment::Center)
            .width(Length::Fill),
        ];
        let controls = if rows.len() > 1 {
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
            column![self.font.at(15.0, self.l.t("sets-empty"))]
        } else {
            let mut prices = self
                .prices
                .totals_by_set(rows.iter().map(|&(catalog, _)| catalog), &self.copies);
            rows.into_iter()
                .fold(Column::new().spacing(7), |list, (c, coverage)| {
                    let value = prices
                        .remove(c.code.as_str())
                        .and_then(|total| self.price_total_label(total));
                    list.push(self.set_row(c, coverage, value))
                })
        };
        self.panel(
            "sets",
            column![controls.spacing(18).align_y(Alignment::Center)]
                .push_maybe(
                    self.loading
                        .then(|| self.font.at(14.0, self.l.t("loading-set"))),
                )
                .push(scrollable(list).id(SET_LIST_ID).height(Length::Fill))
                .spacing(12)
                .max_width(880)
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
