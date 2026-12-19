use crate::brand::FontSize;
use crate::collection_sharing_view;
use fluent_bundle::FluentArgs;
use iced::{
    Alignment, Element, Length, Task, clipboard,
    widget::{button, column, row, text_input, toggler},
};
use sleeveleaf::{
    collection_csv::{self, CollectionCsv, CsvCounts, CsvError},
    i18n::I18n,
    mcp::http,
    store::{
        Store,
        backup::{self, BackupError, BackupSummary, ReviewedBackup},
    },
};
use std::{io::ErrorKind, num::NonZeroU16, path::PathBuf, sync::Arc};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Import,
    Export,
}

#[derive(Clone, Debug)]
pub enum Action {
    ChooseBackup(Direction),
    BackupReady(Result<Option<(String, Arc<ReviewedBackup>)>, &'static str>),
    ConfirmRestore,
    CancelRestore,
    BackupDone(Direction, Result<Option<()>, &'static str>),
    ChooseCsv(Direction),
    ImportReady(Result<Option<Arc<CollectionCsv>>, CsvFeedback>),
    ConfirmImport,
    CancelImport,
    TransferDone(Direction, Result<Option<CsvCounts>, CsvFeedback>),
    ToggleMcp(bool),
    EditPort(String),
    ApplyPort,
    ServerEnded(Uuid, Option<String>),
    CopyEndpoint,
    CopyToken,
    CollectionSharing(collection_sharing_view::Action),
}

#[derive(Clone, Copy, Debug)]
pub enum CsvFeedback {
    Error(Direction),
    Invalid(CsvError),
    Empty,
    Complete(Direction, CsvCounts),
}

#[derive(Default)]
enum Transfer {
    #[default]
    Idle,
    BusyCsv,
    BusyBackup,
    Review(Arc<CollectionCsv>),
    RestoreReview(String, Arc<ReviewedBackup>),
}

pub struct Settings {
    transfer: Transfer,
    csv_feedback: Option<CsvFeedback>,
    backup_feedback: Option<&'static str>,
    mcp: http::Preference,
    port: String,
    server: Option<http::Server>,
    mcp_feedback: Option<&'static str>,
    pub sharing: collection_sharing_view::Sharing,
}

impl Settings {
    pub fn open(db: Option<&Store>, path: &std::path::Path) -> (Self, Task<Action>) {
        let saved = db.and_then(|db| db.setting(http::SETTING).ok().flatten());
        let mcp = http::Preference::from_setting(saved.as_deref());
        let mut settings = Self {
            transfer: Transfer::Idle,
            csv_feedback: None,
            backup_feedback: None,
            mcp,
            port: mcp.port.to_string(),
            server: None,
            mcp_feedback: None,
            sharing: collection_sharing_view::Sharing::open(db),
        };
        let task = if mcp.enabled {
            settings.apply_mcp(true, mcp.port, db, path)
        } else {
            Task::none()
        };
        (settings, task)
    }

    pub fn update(
        &mut self,
        action: Action,
        l: &I18n,
        db: Option<&Store>,
        path: &std::path::Path,
    ) -> Task<Action> {
        match action {
            Action::CollectionSharing(action) => {
                return self
                    .sharing
                    .update(action, db, path)
                    .map(Action::CollectionSharing);
            }
            Action::ChooseBackup(direction)
                if db.is_some() && matches!(self.transfer, Transfer::Idle) =>
            {
                self.transfer = Transfer::BusyBackup;
                self.backup_feedback = None;
                return choose_backup(direction, l, path.to_path_buf());
            }
            Action::BackupReady(result) => {
                self.transfer = Transfer::Idle;
                match result {
                    Ok(Some((name, backup))) => {
                        self.transfer = Transfer::RestoreReview(name, backup);
                    }
                    Ok(None) => {}
                    Err(key) => self.backup_feedback = Some(key),
                }
            }
            Action::ConfirmRestore => {
                if let Transfer::RestoreReview(_, backup) = &self.transfer {
                    let backup = Arc::clone(backup);
                    let path = path.to_path_buf();
                    self.transfer = Transfer::BusyBackup;
                    return Task::perform(
                        async move {
                            backup_operation("backup-restore-error", move || backup.restore(&path))
                                .await
                                .map(Some)
                        },
                        |result| Action::BackupDone(Direction::Import, result),
                    );
                }
            }
            Action::CancelRestore if matches!(self.transfer, Transfer::RestoreReview(..)) => {
                self.transfer = Transfer::Idle;
            }
            Action::BackupDone(direction, result) => {
                self.transfer = Transfer::Idle;
                self.backup_feedback = match result {
                    Ok(Some(())) => Some(match direction {
                        Direction::Import => "backup-restored",
                        Direction::Export => "backup-saved",
                    }),
                    Ok(None) => None,
                    Err(key) => Some(key),
                };
            }
            Action::ChooseCsv(direction)
                if db.is_some() && matches!(self.transfer, Transfer::Idle) =>
            {
                self.transfer = Transfer::BusyCsv;
                self.csv_feedback = None;
                return choose_csv(direction, l, path.to_path_buf());
            }
            Action::ImportReady(result) => {
                self.transfer = Transfer::Idle;
                match result {
                    Ok(Some(csv)) if csv.counts().positions == 0 => {
                        self.csv_feedback = Some(CsvFeedback::Empty);
                    }
                    Ok(Some(csv)) => self.transfer = Transfer::Review(csv),
                    Ok(None) => {}
                    Err(error) => self.csv_feedback = Some(error),
                }
            }
            Action::ConfirmImport => {
                if let Transfer::Review(csv) = &self.transfer {
                    let csv = Arc::clone(csv);
                    let path = path.to_path_buf();
                    self.transfer = Transfer::BusyCsv;
                    return Task::perform(
                        async move {
                            csv_operation(Direction::Import, move || {
                                let mut db = Store::open_existing(&path, true)?;
                                db.import_collection_csv(Uuid::new_v4(), &csv)?;
                                Ok(csv.counts())
                            })
                            .await
                            .map(Some)
                        },
                        |result| Action::TransferDone(Direction::Import, result),
                    );
                }
            }
            Action::CancelImport if matches!(self.transfer, Transfer::Review(_)) => {
                self.transfer = Transfer::Idle;
            }
            Action::TransferDone(direction, result) => {
                self.transfer = Transfer::Idle;
                self.csv_feedback = match result {
                    Ok(Some(counts)) => Some(CsvFeedback::Complete(direction, counts)),
                    Ok(None) => None,
                    Err(error) => Some(error),
                };
            }
            Action::ToggleMcp(false) => return self.apply_mcp(false, self.mcp.port, db, path),
            Action::ToggleMcp(true) | Action::ApplyPort => {
                if let Ok(port) = self.port.trim().parse::<NonZeroU16>() {
                    return self.apply_mcp(
                        matches!(action, Action::ToggleMcp(true)) || self.mcp.enabled,
                        port,
                        db,
                        path,
                    );
                }
                self.mcp_feedback = Some("mcp-invalid-port");
            }
            Action::EditPort(value) => self.port = value,
            Action::ServerEnded(id, error) => {
                if self.server.as_ref().is_some_and(|server| server.id == id) {
                    self.server = None;
                    if let Some(error) = error {
                        eprintln!("MCP: {error}");
                    }
                    self.mcp_feedback = Some("mcp-stopped");
                }
            }
            Action::CopyEndpoint => {
                if let Some(server) = &self.server {
                    return clipboard::write(server.url());
                }
            }
            Action::CopyToken => {
                if let Some(token) = self.mcp.token().filter(|_| self.server.is_some()) {
                    return clipboard::write(token);
                }
            }
            _ => {}
        }
        Task::none()
    }

    pub fn backup_view(&self, l: &I18n, font: FontSize, available: bool) -> Element<'_, Action> {
        let idle = available && matches!(self.transfer, Transfer::Idle);
        let mut section = column![
            font.at(15.0, l.t("backup-explainer")),
            row![
                button(font.text(l.t("backup-save")))
                    .on_press_maybe(idle.then_some(Action::ChooseBackup(Direction::Export))),
                button(font.text(l.t("backup-open")))
                    .on_press_maybe(idle.then_some(Action::ChooseBackup(Direction::Import))),
            ]
            .spacing(8),
        ]
        .spacing(8);
        match &self.transfer {
            Transfer::RestoreReview(name, backup) => {
                section = section
                    .push(font.at(15.0, backup_summary(l, name, backup.summary())))
                    .push(font.at(15.0, l.t("backup-replace-warning")))
                    .push(
                        row![
                            button(font.text(l.t("backup-confirm")))
                                .on_press(Action::ConfirmRestore)
                                .style(button::danger),
                            button(font.text(l.t("detail-cancel")))
                                .on_press(Action::CancelRestore)
                                .style(button::secondary),
                        ]
                        .spacing(8),
                    );
            }
            Transfer::BusyBackup => section = section.push(font.at(14.0, l.t("backup-working"))),
            _ => {}
        }
        if let Some(key) = self.backup_feedback {
            section = section.push(font.at(15.0, l.t(key)));
        }
        section.into()
    }

    fn apply_mcp(
        &mut self,
        enabled: bool,
        port: NonZeroU16,
        db: Option<&Store>,
        path: &std::path::Path,
    ) -> Task<Action> {
        let next = self.mcp.configure(enabled, port);
        let mut replacement = None;
        let mut task = Task::none();
        if let Some(token) = next.token().filter(|_| {
            enabled
                && self
                    .server
                    .as_ref()
                    .is_none_or(|server| server.port != port)
        }) {
            match http::Server::bind(path.to_path_buf(), port, &token) {
                Ok((server, run)) => {
                    let id = server.id;
                    replacement = Some(server);
                    task = Task::perform(run, move |result| {
                        Action::ServerEnded(id, result.err().map(|error| error.to_string()))
                    });
                }
                Err(error) => {
                    eprintln!("MCP listen on port {port}: {error}");
                    self.mcp_feedback = Some(if error.kind() == ErrorKind::AddrInUse {
                        "mcp-port-in-use"
                    } else {
                        "mcp-start-error"
                    });
                    return Task::none();
                }
            }
        }
        if next != self.mcp {
            let saved = serde_json::to_string(&next).ok().is_some_and(|value| {
                db.is_some_and(|db| db.set_setting(http::SETTING, &value).is_ok())
            });
            if !saved {
                self.mcp_feedback = Some("mcp-save-error");
                return Task::none();
            }
        }
        self.mcp = next;
        self.port = port.to_string();
        self.mcp_feedback = None;
        if !enabled || replacement.is_some() {
            self.server = replacement;
        }
        task
    }

    pub fn csv_view(&self, l: &I18n, font: FontSize, available: bool) -> Element<'_, Action> {
        let idle = available && matches!(self.transfer, Transfer::Idle);
        let mut section = column![
            font.at(15.0, l.t("csv-explainer")),
            row![
                button(font.text(l.t("csv-import")))
                    .on_press_maybe(idle.then_some(Action::ChooseCsv(Direction::Import))),
                button(font.text(l.t("csv-export")))
                    .on_press_maybe(idle.then_some(Action::ChooseCsv(Direction::Export))),
            ]
            .spacing(8),
        ]
        .spacing(8);
        match &self.transfer {
            Transfer::Review(csv) => {
                section = section
                    .push(font.at(15.0, counts_message(l, "csv-review", csv.counts())))
                    .push(
                        row![
                            button(font.text(l.t("csv-confirm"))).on_press(Action::ConfirmImport),
                            button(font.text(l.t("detail-cancel")))
                                .style(button::secondary)
                                .on_press(Action::CancelImport),
                        ]
                        .spacing(8),
                    );
            }
            Transfer::BusyCsv => section = section.push(font.at(14.0, l.t("csv-working"))),
            _ => {}
        }
        if let Some(feedback) = self.csv_feedback {
            section = section.push(font.at(15.0, csv_feedback(l, feedback)));
        }
        section.into()
    }

    pub fn mcp_view(&self, l: &I18n, font: FontSize, available: bool) -> Element<'_, Action> {
        let toggle = toggler(self.mcp.enabled)
            .text_size(font.base())
            .label(l.t("mcp-toggle"));
        let toggle = if available {
            toggle.on_toggle(Action::ToggleMcp)
        } else {
            toggle
        };
        let port = text_input(&l.t("mcp-port"), &self.port)
            .size(font.base())
            .on_input_maybe(available.then_some(Action::EditPort))
            .on_submit_maybe(available.then_some(Action::ApplyPort))
            .width(92);
        let can_apply = available
            && (self.port != self.mcp.port.to_string()
                || self.mcp.enabled && self.server.is_none());
        let mut section = column![
            font.at(15.0, l.t("mcp-help")),
            toggle,
            row![
                font.text(l.t("mcp-port")),
                port,
                button(font.text(l.t("mcp-apply-port")))
                    .on_press_maybe(can_apply.then_some(Action::ApplyPort)),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        ]
        .spacing(8);
        if let Some(server) = &self.server {
            section = section
                .push(font.text(server.url()))
                .push(
                    row![
                        button(font.text(l.t("mcp-copy-endpoint"))).on_press(Action::CopyEndpoint),
                        button(font.text(l.t("mcp-copy-token"))).on_press(Action::CopyToken),
                    ]
                    .spacing(8),
                )
                .push(font.at(14.0, l.t("mcp-bearer-help")));
        } else if !self.mcp.enabled {
            section = section.push(font.at(14.0, l.t("mcp-off")));
        }
        if let Some(feedback) = self.mcp_feedback {
            section = section.push(font.at(15.0, l.t(feedback)));
        }
        section.width(Length::Fill).into()
    }
}

fn choose_backup(direction: Direction, l: &I18n, db: PathBuf) -> Task<Action> {
    let title = l.t(match direction {
        Direction::Import => "backup-open",
        Direction::Export => "backup-save",
    });
    let filter = l.t("backup-file-type");
    Task::perform(
        async move {
            let dialog = rfd::AsyncFileDialog::new()
                .set_title(title)
                .add_filter(filter, &["sleeveleaf-backup"]);
            match direction {
                Direction::Import => Action::BackupReady(match dialog.pick_file().await {
                    Some(file) => {
                        let path = file.path().to_path_buf();
                        let name = path
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned();
                        backup_operation("backup-invalid", move || ReviewedBackup::from_file(&path))
                            .await
                            .map(|backup| Some((name, Arc::new(backup))))
                    }
                    None => Ok(None),
                }),
                Direction::Export => Action::BackupDone(
                    direction,
                    match dialog
                        .set_file_name("sleeveleaf-collection.sleeveleaf-backup")
                        .save_file()
                        .await
                    {
                        Some(file) => {
                            let path = file.path().to_path_buf();
                            backup_operation("backup-save-error", move || {
                                backup::export_file(&db, &path)
                            })
                            .await
                            .map(Some)
                        }
                        None => Ok(None),
                    },
                ),
            }
        },
        std::convert::identity,
    )
}

async fn backup_operation<T: Send + 'static>(
    fallback: &'static str,
    operation: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
) -> Result<T, &'static str> {
    match tokio::task::spawn_blocking(operation).await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(error)) => {
            eprintln!("Collection backup: {error:#}");
            Err(match error.downcast_ref::<BackupError>() {
                Some(BackupError::UnsupportedVersion) => "backup-version-error",
                Some(BackupError::Invalid) => "backup-invalid",
                None => fallback,
            })
        }
        Err(error) => {
            eprintln!("Collection backup task: {error}");
            Err(fallback)
        }
    }
}

fn backup_summary(l: &I18n, name: &str, summary: BackupSummary) -> String {
    let mut args = FluentArgs::new();
    args.set("file", name);
    args.set("copies", summary.copies);
    args.set("positions", summary.positions);
    args.set("decks", summary.decks);
    args.set("notes", summary.notes);
    args.set("factions", summary.faction_overrides);
    args.set("dated", summary.dated_positions);
    args.set("batches", summary.addition_batches);
    l.format("backup-review", Some(&args))
}

fn choose_csv(direction: Direction, l: &I18n, db: PathBuf) -> Task<Action> {
    let title = l.t(match direction {
        Direction::Import => "csv-import",
        Direction::Export => "csv-export",
    });
    let filter = l.t("csv-file-type");
    Task::perform(
        async move {
            let dialog = rfd::AsyncFileDialog::new()
                .set_title(title)
                .add_filter(filter, &["csv"]);
            match direction {
                Direction::Import => Action::ImportReady(match dialog.pick_file().await {
                    Some(file) => {
                        let path = file.path().to_path_buf();
                        csv_operation(direction, move || CollectionCsv::from_file(&path))
                            .await
                            .map(|csv| Some(Arc::new(csv)))
                    }
                    None => Ok(None),
                }),
                Direction::Export => Action::TransferDone(
                    direction,
                    match dialog
                        .set_file_name("sleeveleaf-collection.csv")
                        .save_file()
                        .await
                    {
                        Some(file) => {
                            let path = file.path().to_path_buf();
                            csv_operation(direction, move || {
                                let mut db = Store::open_existing(&db, false)?;
                                collection_csv::export_file(&mut db, &path)
                            })
                            .await
                            .map(Some)
                        }
                        None => Ok(None),
                    },
                ),
            }
        },
        std::convert::identity,
    )
}

async fn csv_operation<T: Send + 'static>(
    direction: Direction,
    operation: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
) -> Result<T, CsvFeedback> {
    match tokio::task::spawn_blocking(operation).await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(error)) => match error.downcast_ref::<CsvError>() {
            Some(error) => Err(CsvFeedback::Invalid(*error)),
            None => {
                eprintln!("Collection CSV: {error:#}");
                Err(CsvFeedback::Error(direction))
            }
        },
        Err(error) => {
            eprintln!("Collection CSV task: {error}");
            Err(CsvFeedback::Error(direction))
        }
    }
}

fn counts_message(l: &I18n, key: &str, counts: CsvCounts) -> String {
    let mut args = FluentArgs::new();
    args.set("rows", counts.positions.to_string());
    args.set("copies", counts.copies.to_string());
    l.format(key, Some(&args))
}

fn csv_feedback(l: &I18n, feedback: CsvFeedback) -> String {
    match feedback {
        CsvFeedback::Invalid(CsvError::Row(line)) => {
            let mut args = FluentArgs::new();
            args.set("line", line.to_string());
            l.format("csv-row-error", Some(&args))
        }
        CsvFeedback::Invalid(error) => l.t(match error {
            CsvError::Header => "csv-header-error",
            CsvError::TooLarge => "csv-size-error",
            CsvError::Read => "csv-read-error",
            CsvError::Row(_) => "csv-import-error",
        }),
        CsvFeedback::Error(Direction::Import) => l.t("csv-import-error"),
        CsvFeedback::Error(Direction::Export) => l.t("csv-export-error"),
        CsvFeedback::Empty => l.t("csv-empty"),
        CsvFeedback::Complete(direction, counts) => counts_message(
            l,
            match direction {
                Direction::Import => "csv-imported",
                Direction::Export => "csv-exported",
            },
            counts,
        ),
    }
}
