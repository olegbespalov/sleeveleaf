use crate::{brand::FontSize, make_qr};
use fluent_bundle::FluentArgs;
use iced::{
    Alignment, Element, Length, Subscription, Task,
    widget::{button, column, image, pick_list, row, toggler},
};
use sleeveleaf::{
    collection_pairing::{self, Device, Server, Status},
    i18n::I18n,
    receive::private_addresses,
    store::Store,
};
use std::{net::Ipv4Addr, path::Path, time::Duration};
use uuid::Uuid;

#[derive(Clone, Debug)]
pub enum Action {
    RefreshNetworks,
    Select(Ipv4Addr),
    Enable(bool),
    ServerEnded(Uuid, Option<String>),
    NewCode,
    Cancel,
    Decide(Uuid, bool),
    Revoke(Uuid),
    Tick,
}

#[derive(Default)]
pub struct Sharing {
    addresses: Vec<Ipv4Addr>,
    selected: Option<Ipv4Addr>,
    server: Option<Server>,
    qr: Option<image::Handle>,
    devices: Vec<Device>,
    feedback: Option<&'static str>,
}

impl Sharing {
    pub fn open(db: Option<&Store>) -> Self {
        let mut sharing = Self::default();
        sharing.refresh_networks();
        if let Some(db) = db {
            sharing.load_devices(db);
        }
        sharing
    }

    fn refresh_networks(&mut self) {
        self.addresses = private_addresses();
        self.selected = self
            .selected
            .filter(|address| self.addresses.contains(address));
        if let [only] = self.addresses.as_slice() {
            self.selected = Some(*only);
        }
    }

    fn load_devices(&mut self, db: &Store) {
        match collection_pairing::devices(db) {
            Ok(devices) => self.devices = devices,
            Err(error) => {
                eprintln!("Collection pairings: {error:#}");
                self.feedback = Some("sharing-devices-error");
            }
        }
    }

    pub fn server(&self) -> Option<&Server> {
        self.server.as_ref()
    }

    pub fn has_devices(&self) -> bool {
        !self.devices.is_empty()
    }

    pub fn subscription(&self) -> Subscription<Action> {
        if self.qr.is_some() {
            iced::time::every(Duration::from_secs(1)).map(|_| Action::Tick)
        } else {
            Subscription::none()
        }
    }

    pub fn update(&mut self, action: Action, db: Option<&Store>, path: &Path) -> Task<Action> {
        let Some(db) = db else {
            return Task::none();
        };
        match action {
            Action::RefreshNetworks if self.server.is_none() => self.refresh_networks(),
            Action::Select(ip) if self.server.is_none() && self.addresses.contains(&ip) => {
                self.selected = Some(ip);
                self.feedback = None;
            }
            Action::Enable(true) if self.server.is_none() => {
                self.refresh_networks();
                let Some(ip) = self.selected else {
                    return Task::none();
                };
                let Some(dirs) = crate::project_dirs() else {
                    self.feedback = Some("sharing-start-error");
                    return Task::none();
                };
                match Server::bind(ip, path.to_path_buf(), dirs.cache_dir().join("images")) {
                    Ok((server, run)) => {
                        let id = server.id;
                        self.server = Some(server);
                        self.feedback = None;
                        return Task::perform(run, move |result| {
                            Action::ServerEnded(id, result.err().map(|error| error.to_string()))
                        });
                    }
                    Err(error) => {
                        eprintln!("Collection sharing: {error:#}");
                        self.feedback = Some("sharing-start-error");
                    }
                }
            }
            Action::Enable(false) => {
                self.server = None;
                self.qr = None;
                self.feedback = None;
            }
            Action::ServerEnded(id, error) if self.server.as_ref().is_some_and(|s| s.id == id) => {
                if let Some(error) = error {
                    eprintln!("Collection sharing: {error}");
                }
                self.server = None;
                self.qr = None;
                self.feedback = Some("sharing-stopped");
            }
            Action::NewCode => {
                let Some(server) = &self.server else {
                    return Task::none();
                };
                match server.new_code().map(|code| make_qr(&code)) {
                    Ok(Some(qr)) => {
                        self.qr = Some(qr);
                        self.feedback = None;
                    }
                    Ok(None) => {
                        server.cancel();
                        self.feedback = Some("sharing-code-error");
                    }
                    Err(error) => {
                        eprintln!("Collection pairing code: {error:#}");
                        self.feedback = Some("sharing-code-error");
                    }
                }
            }
            Action::Cancel => {
                if let Some(server) = &self.server {
                    server.cancel();
                }
                self.qr = None;
                self.feedback = None;
            }
            Action::Decide(id, approve) => {
                let Some(server) = &self.server else {
                    return Task::none();
                };
                self.feedback = match server.decide(id, approve) {
                    Ok(true) => Some(if approve {
                        "sharing-approved"
                    } else {
                        "sharing-rejected"
                    }),
                    Ok(false) => Some("sharing-code-ended"),
                    Err(error) => {
                        eprintln!("Collection pairing approval: {error:#}");
                        Some("sharing-devices-error")
                    }
                };
                self.qr = None;
                self.load_devices(db);
            }
            Action::Revoke(id) => {
                self.feedback = match collection_pairing::revoke(db, id) {
                    Ok(()) => Some("sharing-revoked"),
                    Err(error) => {
                        eprintln!("Revoke collection device: {error:#}");
                        Some("sharing-devices-error")
                    }
                };
                self.load_devices(db);
            }
            Action::Tick
                if self.qr.is_some()
                    && self
                        .server
                        .as_ref()
                        .is_some_and(|s| matches!(s.status(), Status::Idle)) =>
            {
                self.qr = None;
                self.feedback = Some("sharing-code-ended");
            }
            _ => {}
        }
        Task::none()
    }

    pub fn view(&self, l: &I18n, font: FontSize, available: bool) -> Element<'_, Action> {
        let enabled = self.server.is_some();
        let toggle = toggler(enabled)
            .text_size(font.base())
            .label(l.t("sharing-toggle"));
        let mut section = column![
            font.at(15.0, l.t("sharing-help")),
            if available && (enabled || self.selected.is_some()) {
                toggle.on_toggle(Action::Enable)
            } else {
                toggle
            },
        ]
        .spacing(8);

        if let Some(server) = &self.server {
            section = section.push(font.text(server.endpoint.clone()));
            match (server.status(), &self.qr) {
                (Status::Code, Some(qr)) => {
                    section = section
                        .push(font.at(15.0, l.t("sharing-scan")))
                        .push(image(qr.clone()).width(268).height(268))
                        .push(button(font.text(l.t("detail-cancel"))).on_press(Action::Cancel));
                }
                (Status::Approval(device), _) => {
                    let mut args = FluentArgs::new();
                    args.set("device", device.name);
                    section = section
                        .push(font.text(l.format("sharing-approve-question", Some(&args))))
                        .push(
                            row![
                                button(font.text(l.t("sharing-approve")))
                                    .on_press(Action::Decide(device.id, true)),
                                button(font.text(l.t("sharing-reject")))
                                    .on_press(Action::Decide(device.id, false))
                                    .style(button::secondary)
                            ]
                            .spacing(8),
                        );
                }
                _ => {
                    section = section
                        .push(button(font.text(l.t("sharing-new-code"))).on_press(Action::NewCode));
                }
            }
        } else {
            let networks = pick_list(self.addresses.clone(), self.selected, Action::Select)
                .text_size(font.base())
                .placeholder(l.t("sharing-select-network"));
            section = section.push(
                row![
                    font.text(l.t("sharing-network")),
                    networks,
                    button(font.text(l.t("sharing-refresh-networks")))
                        .on_press_maybe(available.then_some(Action::RefreshNetworks))
                        .style(button::secondary),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
            if self.addresses.is_empty() {
                section = section.push(font.at(15.0, l.t("sharing-no-network")));
            }
        }

        if !self.devices.is_empty() {
            section = section.push(font.text(l.t("sharing-devices")));
        }
        for device in &self.devices {
            let mut args = FluentArgs::new();
            args.set("device", device.name.clone());
            args.set("id", format!("{:08x}", device.id.as_fields().0));
            section = section.push(
                row![
                    font.text(l.format("sharing-device", Some(&args)))
                        .width(Length::Fill),
                    button(font.text(l.t("sharing-revoke")))
                        .on_press(Action::Revoke(device.id))
                        .style(button::secondary),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }
        if let Some(feedback) = self.feedback {
            section = section.push(font.at(15.0, l.t(feedback)));
        }
        section.into()
    }
}
