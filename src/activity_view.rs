use crate::{App, Message, OptionalChild, View, brand};
use iced::{
    Alignment, Element, Length, Task,
    widget::{button, column, container, row, scrollable, space},
};
use sleeveleaf::store::{
    activity::AdditionSummary,
    activity::{AdditionBatch, AdditionPosition, AdditionSource},
};
use std::collections::HashMap;

const BATCH_PAGE: usize = 20;
const POSITION_PAGE: usize = 40;
const POSITIONS_SCROLL: &str = "activity-positions";

#[derive(Clone, Debug)]
pub(super) enum Action {
    Older,
    Open(i64),
    Positions(usize),
    Close,
    Review(i64),
    Cancel,
    Confirm(i64),
}

#[derive(Default)]
pub(super) struct Activity {
    page: usize,
    batches: Vec<AdditionBatch>,
    summaries: HashMap<i64, AdditionSummary>,
    selected: Option<Selection>,
}

struct Selection {
    batch: AdditionBatch,
    offset: usize,
    positions: Vec<AdditionPosition>,
    reviewing: bool,
}

impl App {
    pub(super) fn refresh_activity(&mut self) {
        let limit = (self.activity.page + 1) * BATCH_PAGE + 1;
        let history = self.db.as_ref().map(|db| {
            let batches = db.inventory_activity(limit)?;
            let printings: HashMap<_, _> = self
                .sets
                .iter()
                .flat_map(|set| &set.catalog.printings)
                .map(|p| (p.id.as_str(), p))
                .collect();
            let selected = self.activity.selected.as_ref().map(|s| &s.batch);
            let receipts = batches
                .iter()
                .chain(selected.filter(|b| !batches.iter().any(|batch| batch.id == b.id)))
                .map(|b| (b.id, b.positions));
            let summaries =
                db.addition_summaries(receipts, &self.prices, |id| printings.get(id).copied())?;
            Ok::<_, anyhow::Error>((batches, summaries))
        });
        if let Some(Ok((batches, summaries))) = history {
            if let Some(selection) = &mut self.activity.selected {
                if let Some(batch) = batches.iter().find(|batch| batch.id == selection.batch.id) {
                    selection.batch = batch.clone();
                } else {
                    selection.batch.latest = false;
                }
            }
            self.activity.batches = batches;
            self.activity.summaries = summaries;
        } else {
            self.notice = Some("activity-read-error");
        }
    }

    pub(super) fn update_activity(&mut self, action: Action) -> Task<Message> {
        if self.view != View::Activity {
            return Task::none();
        }
        self.notice = None;
        match action {
            Action::Older => {
                self.activity.page += 1;
                self.refresh_activity();
            }
            Action::Open(id) => {
                self.activity.selected = None;
                if let Some(batch) = self.activity.batches.iter().find(|batch| batch.id == id) {
                    self.load_activity_positions(batch.clone(), 0, false);
                }
                return Self::scroll_activity_positions_to_top();
            }
            Action::Positions(offset) => {
                if let Some(selection) = &self.activity.selected {
                    self.load_activity_positions(
                        selection.batch.clone(),
                        offset,
                        selection.reviewing,
                    );
                    return Self::scroll_activity_positions_to_top();
                }
            }
            Action::Close => self.activity.selected = None,
            Action::Cancel => {
                if let Some(selection) = &mut self.activity.selected {
                    selection.reviewing = false;
                }
            }
            Action::Review(id) => match self.db.as_ref().map(|db| db.can_undo_addition(id)) {
                Some(Ok(true)) => {
                    if let Some(selection) = &self.activity.selected
                        && selection.batch.id == id
                    {
                        self.load_activity_positions(selection.batch.clone(), 0, true);
                    }
                    return Self::scroll_activity_positions_to_top();
                }
                Some(Ok(false)) => {
                    self.refresh_activity();
                    self.notice = Some("activity-undo-blocked");
                }
                _ => self.notice = Some("activity-read-error"),
            },
            Action::Confirm(id) => {
                if !self
                    .activity
                    .selected
                    .as_ref()
                    .is_some_and(|selection| selection.batch.id == id && selection.reviewing)
                {
                    return Task::none();
                }
                let undone = self.db.as_mut().map(|db| db.undo_latest_addition(id));
                if matches!(undone, Some(Ok(true))) {
                    self.activity.selected = None;
                    self.reload_copies();
                } else if let Some(selection) = &mut self.activity.selected {
                    selection.reviewing = false;
                    self.refresh_activity();
                }
                self.notice = Some(match undone {
                    Some(Ok(true)) => "activity-undo-success",
                    Some(Ok(false)) => "activity-undo-blocked",
                    _ => "storage-error",
                });
            }
        }
        Task::none()
    }

    fn scroll_activity_positions_to_top() -> Task<Message> {
        iced::widget::operation::snap_to(POSITIONS_SCROLL, scrollable::RelativeOffset::START)
    }

    fn load_activity_positions(&mut self, batch: AdditionBatch, offset: usize, reviewing: bool) {
        if let Some(Ok(positions)) = self
            .db
            .as_ref()
            .map(|db| db.addition_positions(batch.id, offset, POSITION_PAGE))
        {
            self.activity.selected = Some(Selection {
                batch,
                offset,
                positions,
                reviewing,
            });
        } else {
            self.notice = Some("activity-read-error");
        }
    }

    fn activity_badges(&self, batch: &AdditionBatch) -> Element<'_, Message> {
        use crate::{Badge, SummaryBucket, SummaryTarget::Activity};
        let mut badges = iced::widget::Row::new().width(Length::Fill).spacing(5);
        if let Some(summary) = self.activity.summaries.get(&batch.id) {
            let cards = &summary.cards;
            for bucket in Self::summary_buckets(cards, true)
                .into_iter()
                .flatten()
                .filter(|b| b.copies > 0)
            {
                badges = badges.push(self.summary_badge(bucket, Activity));
            }
            if cards.foils > 0 {
                badges = badges.push(self.summary_badge(
                    SummaryBucket {
                        badge: Badge::Foil,
                        label: "summary-foil-finishes",
                        copies: cards.foils,
                        filter: None,
                    },
                    Activity,
                ));
            }
            let mut languages: Vec<_> = cards.by_language.iter().collect();
            languages.sort_by_key(|(key, _)| *key);
            for (key, &count) in languages {
                let code = if key.len() <= 3 {
                    key.to_ascii_uppercase()
                } else {
                    key.clone()
                };
                badges = badges.push(self.summary_count_chip(
                    self.font.at(13.0, code),
                    self.l.language(key),
                    count,
                    None,
                    Activity,
                ));
            }
        }
        badges.wrap().vertical_spacing(4).into()
    }

    pub(super) fn activity_view(&self) -> Element<'_, Message> {
        if let Some(selection) = &self.activity.selected {
            return self.activity_batch_view(selection);
        }
        let visible = (self.activity.page + 1) * BATCH_PAGE;
        let batches = &self.activity.batches;
        let rows = column(batches.iter().take(visible).map(|batch| {
            let source = row![
                self.font
                    .at(16.0, self.activity_source(batch.source))
                    .font(brand::TITLE_FONT)
            ]
            .extend(
                batch
                    .undone
                    .then(|| self.font.at(14.0, self.l.t("activity-undone")).into()),
            )
            .align_y(Alignment::Center)
            .spacing(12);
            button(
                row![
                    column![source, self.font.at(14.0, &batch.local_time)]
                        .width(self.font.scale(155.0)),
                    self.activity_badges(batch),
                    column![
                        self.font
                            .at(14.0, self.format_count("copy-count", batch.copies)),
                        self.font.at(14.0, self.activity_value(batch)),
                    ]
                    .align_x(Alignment::End),
                ]
                .spacing(17)
                .align_y(Alignment::Center),
            )
            .on_press(Message::Activity(Action::Open(batch.id)))
            .padding([12, 14])
            .width(Length::Fill)
            .style(super::card_surface)
            .into()
        }))
        .spacing(6)
        .push_maybe(
            (batches.len() > visible)
                .then(|| self.action("activity-older", Message::Activity(Action::Older))),
        );
        column![self.section_title("activity")]
            .push_maybe(self.notice_banner())
            .push(if batches.is_empty() {
                Element::from(self.font.text(self.l.t("activity-empty")))
            } else {
                scrollable(rows).height(Length::Fill).into()
            })
            .spacing(15)
            .height(Length::Fill)
            .into()
    }

    fn activity_batch_view<'a>(&'a self, selection: &'a Selection) -> Element<'a, Message> {
        let batch = &selection.batch;
        let heading = row![
            self.quiet(
                "back",
                Message::Activity(if selection.reviewing {
                    Action::Cancel
                } else {
                    Action::Close
                })
            ),
            self.section_title(if selection.reviewing {
                "activity-review-title"
            } else {
                "activity-batch"
            }),
            space().width(Length::Fill),
        ]
        .push(if selection.reviewing {
            Element::from(
                self.action(
                    "activity-undo",
                    Message::Activity(Action::Confirm(batch.id)),
                )
                .style(button::danger),
            )
        } else if batch.latest {
            self.action(
                "activity-review",
                Message::Activity(Action::Review(batch.id)),
            )
            .into()
        } else {
            space().into()
        })
        .align_y(Alignment::Center)
        .spacing(10);
        let source = row![
            self.font
                .text(self.activity_source(batch.source))
                .font(brand::TITLE_FONT),
            self.font.text(&batch.local_time),
            self.font
                .text(self.format_count("copy-count", batch.copies)),
            self.font.text(self.activity_value(batch)),
        ]
        .extend(
            batch
                .undone
                .then(|| self.font.text(self.l.t("activity-undone")).into()),
        )
        .spacing(15);
        let rows = self.activity_position_rows(selection);
        let end = selection.offset + selection.positions.len();
        let pages = row![
            button(self.font.at(14.0, self.l.t("activity-previous")))
                .padding([9, 14])
                .style(button::text)
                .on_press_maybe((selection.offset > 0).then_some(Message::Activity(
                    Action::Positions(selection.offset.saturating_sub(POSITION_PAGE))
                ))),
            self.font.at(
                14.0,
                self.fmt(
                    "activity-range",
                    &[
                        ("start", (selection.offset + 1).to_string()),
                        ("end", end.to_string()),
                        ("total", batch.positions.to_string()),
                    ]
                )
            ),
            button(self.font.at(14.0, self.l.t("activity-next")))
                .padding([9, 14])
                .style(button::text)
                .on_press_maybe(
                    (end < batch.positions).then_some(Message::Activity(Action::Positions(end)))
                ),
        ]
        .align_y(Alignment::Center);
        column![heading]
            .push_maybe(self.notice_banner())
            .push(source.wrap().vertical_spacing(4))
            .push_maybe(
                selection
                    .reviewing
                    .then(|| self.font.text(self.l.t("activity-review-body"))),
            )
            .push(scrollable(rows).id(POSITIONS_SCROLL).height(Length::Fill))
            .push_maybe((batch.positions > POSITION_PAGE).then_some(pages))
            .height(Length::Fill)
            .spacing(12)
            .into()
    }

    fn activity_position_rows<'a>(&'a self, selection: &'a Selection) -> Element<'a, Message> {
        let mut printings: HashMap<_, _> = selection
            .positions
            .iter()
            .map(|position| (position.entry.printing_id.as_str(), None))
            .collect();
        for printing in self.sets.iter().flat_map(|set| &set.catalog.printings) {
            if let Some(slot) = printings.get_mut(printing.id.as_str()) {
                *slot = Some(printing);
            }
        }

        column(selection.positions.iter().map(|position| {
            let entry = &position.entry;
            let printing = printings.get(entry.printing_id.as_str()).copied().flatten();
            let title = printing.map_or(entry.printing_id.as_str(), |printing| {
                if printing.lang == entry.language {
                    printing.display_name()
                } else {
                    &printing.name
                }
            });
            let finish = self.l.t(match entry.finish.as_str() {
                "nonfoil" => "nonfoil",
                "foil" => "foil",
                "etched" => "etched",
                _ => "finish",
            });
            let language = self.l.language(&entry.language);
            let mut labels = Vec::new();
            if let Some(printing) = printing {
                if !printing.set.is_empty() {
                    labels.push(printing.set.to_ascii_uppercase());
                }
                if let Some(number) = printing.collector_number() {
                    labels.push(format!("#{number}"));
                }
            }
            labels.extend([language, finish]);
            let quantity = if selection.reviewing {
                format!(
                    "{} → {}",
                    position.before_quantity + entry.quantity,
                    position.before_quantity
                )
            } else {
                format!("+{}", entry.quantity)
            };
            let unit = printing.and_then(|p| self.prices.finish_cents(p, &entry.finish));
            let value = match unit {
                Some(cents) => self.fmt(
                    "activity-position-value",
                    &[(
                        "price",
                        self.price_label(i128::from(cents) * i128::from(entry.quantity)),
                    )],
                ),
                None => self.l.t("activity-price-unavailable"),
            };
            let unit_label = unit.filter(|_| entry.quantity > 1).map(|cents| {
                self.fmt("activity-unit-price", &[("price", self.price_label(cents))])
            });
            container(
                row![
                    column![
                        self.font.text(title).font(brand::TITLE_FONT),
                        self.font.at(14.0, labels.join(" · ")),
                    ]
                    .width(Length::Fill),
                    column![self.font.text(value)]
                        .push_maybe(unit_label.map(|label| self.font.at(14.0, label)))
                        .align_x(Alignment::End),
                    self.font.text(quantity),
                ]
                .align_y(Alignment::Center)
                .spacing(12),
            )
            .padding([9, 14])
            .width(Length::Fill)
            .style(container::rounded_box)
            .into()
        }))
        .spacing(5)
        .into()
    }

    fn activity_value(&self, batch: &AdditionBatch) -> String {
        let estimate = self
            .activity
            .summaries
            .get(&batch.id)
            .and_then(|total| self.prices.estimate(total.value));
        self.saved_value_label(estimate.as_ref(), batch.copies)
            .unwrap_or_default()
    }

    fn activity_source(&self, source: AdditionSource) -> String {
        self.l.t(match source {
            AdditionSource::Desktop => "activity-desktop",
            AdditionSource::Csv => "activity-csv",
            AdditionSource::Android => "activity-android",
            AdditionSource::Mcp => "activity-mcp",
            AdditionSource::McpCsv => "activity-mcp-csv",
        })
    }
}
