use fluent_bundle::FluentArgs;
use iced::{
    Alignment, Color, Element, Length, Subscription, Task, Theme,
    widget::{
        Column, Row, button, column, container, grid, image, pick_list, progress_bar, row,
        scrollable, space, text, text_input, toggler,
    },
};
use sleeveleaf::{
    catalog::{Batch, Catalog, Entry, Printing, language_key, normalize},
    i18n::I18n,
    receive,
    sources::{self, PriceSnapshot},
    store::{self, Store},
};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const PAGE: usize = 18;
const QUERY_ID: &str = "batch-query";

trait OptionalChild<'a> {
    fn push_maybe(self, child: Option<impl Into<Element<'a, Message>>>) -> Self;
}

impl<'a> OptionalChild<'a> for Column<'a, Message> {
    fn push_maybe(self, child: Option<impl Into<Element<'a, Message>>>) -> Self {
        match child {
            Some(widget) => self.push(widget),
            None => self,
        }
    }
}

fn main() -> iced::Result {
    iced::application(App::open, App::update, App::view)
        .title("Sleeveleaf")
        .theme(App::theme)
        .window_size(iced::Size::new(1080.0, 770.0))
        .subscription(App::subscriptions)
        .run()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    Album,
    Draft,
    Settings,
    About,
    Pair,
    Details,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Filter {
    Owned,
    All,
    Missing,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Choice {
    key: String,
    label: String,
}
impl std::fmt::Display for Choice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label)
    }
}

#[derive(Clone, Debug)]
enum Message {
    Code(String),
    OpenSet,
    Loaded(Result<Catalog, String>),
    Filter(Filter),
    Search(String),
    View(View),
    Inspect(String),
    More,
    Art(String, Result<Vec<u8>, String>),
    Query(String),
    SubmitQuery,
    Choose(String),
    Language(Choice),
    CustomLanguage(String),
    Finish(Choice),
    DraftQty(usize, bool),
    DraftLanguage(usize, String),
    DraftFinish(usize, Choice),
    Remove(usize),
    Save,
    Discard,
    KeepEditing,
    ConfirmDiscard,
    CopyQty(Entry, bool),
    TogglePrices(bool),
    Prices(Result<PriceSnapshot, String>),
    Tick,
    Address(String),
    StartPair,
    PairReady(Result<Arc<receive::Session>, String>),
    StopPair,
}

impl std::fmt::Debug for View {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Album => "Album",
            Self::Draft => "Draft",
            Self::Settings => "Settings",
            Self::About => "About",
            Self::Pair => "Pair",
            Self::Details => "Details",
        })
    }
}

type Prices = HashMap<(u64, String), (i64, String)>;
struct App {
    l: I18n,
    db: Option<Store>,
    db_path: PathBuf,
    cache: PathBuf,
    catalog: Option<Catalog>,
    copies: Vec<Entry>,
    owned_by_number: HashMap<String, u32>,
    art: HashMap<String, image::Handle>,
    art_in_flight: HashSet<String>,
    art_unavailable: HashSet<String>,
    view: View,
    filter: Filter,
    search: String,
    code: String,
    loading: bool,
    notice: Option<&'static str>,
    page: usize,
    detail: String,
    draft_query: String,
    candidates: Vec<Printing>,
    draft_lang: String,
    custom_lang: String,
    draft_finish: String,
    draft: Vec<Entry>,
    draft_discard: bool,
    prices_on: bool,
    prices_loading: bool,
    prices: Prices,
    addresses: Vec<String>,
    address: Option<String>,
    pairing_busy: bool,
    pairing: Option<Arc<receive::Session>>,
    qr: Option<image::Handle>,
    dark: bool,
}

impl App {
    fn open() -> (Self, Task<Message>) {
        let paths = directories::ProjectDirs::from("io", "Sleeveleaf", "Sleeveleaf");
        let (db_path, cache) = paths
            .map(|p| {
                (
                    p.data_local_dir().join("collection.sqlite3"),
                    p.cache_dir().join("images"),
                )
            })
            .unwrap_or_default();
        let dark = !matches!(dark_light::detect(), Ok(dark_light::Mode::Light));
        Self::open_at(db_path, cache, dark)
    }

    fn open_at(db_path: PathBuf, cache: PathBuf, dark: bool) -> (Self, Task<Message>) {
        let db = db_path.parent().and_then(|p| {
            std::fs::create_dir_all(p).ok()?;
            Store::open(&db_path).ok()
        });
        let mut notice = db.is_none().then_some("storage-error");
        let catalog = db.as_ref().and_then(|d| {
            d.catalog()
                .map_err(|_| {
                    notice = Some("storage-error");
                })
                .ok()
                .flatten()
        });
        let s = |k| db.as_ref().and_then(|d| d.setting(k).ok().flatten());
        let draft_lang = s("batch-language").unwrap_or_else(|| "en".into());
        let prices_on = s("price-sync").as_deref() == Some("on");
        let prices = db
            .as_ref()
            .and_then(|d| d.prices().ok())
            .unwrap_or_default();
        let mut app = Self {
            l: I18n::default(),
            db,
            db_path,
            cache,
            catalog,
            copies: vec![],
            owned_by_number: HashMap::new(),
            art: HashMap::new(),
            art_in_flight: HashSet::new(),
            art_unavailable: HashSet::new(),
            view: View::Album,
            filter: Filter::Owned,
            search: String::new(),
            code: String::new(),
            loading: false,
            notice,
            page: PAGE,
            detail: String::new(),
            draft_query: String::new(),
            candidates: vec![],
            draft_lang,
            custom_lang: String::new(),
            draft_finish: "nonfoil".into(),
            draft: vec![],
            draft_discard: false,
            prices_on,
            prices_loading: false,
            prices,
            addresses: vec![],
            address: None,
            pairing_busy: false,
            pairing: None,
            qr: None,
            dark,
        };
        app.reload_inventory();
        let initial = Task::batch([app.load_art(), app.schedule_prices()]);
        (app, initial)
    }

    fn theme(&self) -> Theme {
        let (background, text, primary) = if self.dark {
            (rgb(22, 27, 24), rgb(233, 239, 230), rgb(150, 203, 160))
        } else {
            (rgb(246, 248, 243), rgb(32, 46, 37), rgb(41, 106, 65))
        };
        Theme::custom(
            "Sleeveleaf",
            iced::theme::Palette {
                background,
                text,
                primary,
                success: rgb(70, 143, 88),
                danger: rgb(180, 77, 80),
                warning: rgb(174, 121, 61),
            },
        )
    }

    fn subscriptions(&self) -> Subscription<Message> {
        if self.view == View::Pair || self.prices_on {
            iced::time::every(Duration::from_secs(if self.view == View::Pair {
                1
            } else {
                60
            }))
            .map(|_| Message::Tick)
        } else {
            Subscription::none()
        }
    }

    fn reload_inventory(&mut self) {
        if let Some(db) = &self.db {
            match db.copies() {
                Ok(copies) => self.copies = copies,
                Err(_) => self.notice = Some("storage-error"),
            }
        }
        self.owned_by_number.clear();
        if let Some(c) = &self.catalog {
            for e in &self.copies {
                if let Some(p) = c.printing(&e.printing_id) {
                    let count = self.owned_by_number.entry(p.number.clone()).or_default();
                    *count = count.saturating_add(e.quantity);
                }
            }
        }
    }

    fn fmt(&self, key: &str, values: &[(&str, String)]) -> String {
        let mut args = FluentArgs::new();
        for (k, v) in values {
            args.set(*k, v.clone());
        }
        self.l.format(key, Some(&args))
    }

    fn count(&self, n: u32) -> String {
        let mut args = FluentArgs::new();
        args.set("count", n);
        self.l.format("copy-count", Some(&args))
    }

    fn album_cards(&self) -> Vec<&Printing> {
        let Some(c) = &self.catalog else {
            return vec![];
        };
        let matching = if self.search.trim().is_empty() {
            None
        } else {
            let query = normalize(&self.search);
            Some(
                c.printings
                    .iter()
                    .filter(|p| p.matches(&query).is_some())
                    .map(|p| p.number.as_str())
                    .collect::<HashSet<_>>(),
            )
        };
        c.numbers("en")
            .into_iter()
            .filter(|p| {
                let has = self.owned_by_number.contains_key(&p.number);
                let mode = match self.filter {
                    Filter::Owned => has,
                    Filter::All => true,
                    Filter::Missing => !has,
                };
                mode && matching
                    .as_ref()
                    .is_none_or(|m| m.contains(p.number.as_str()))
            })
            .collect()
    }

    fn load_art(&mut self) -> Task<Message> {
        let targets = match self.view {
            View::Album => self
                .album_cards()
                .into_iter()
                .take(self.page)
                .filter_map(|p| p.image.as_ref().map(|u| (p.id.clone(), u.clone())))
                .collect::<Vec<_>>(),
            View::Details => self
                .catalog
                .as_ref()
                .and_then(|c| c.printing(&self.detail))
                .and_then(|p| p.image.as_ref().map(|u| (p.id.clone(), u.clone())))
                .into_iter()
                .collect(),
            _ => vec![],
        };
        let mut tasks = vec![];
        for (id, url) in targets {
            if self.art_in_flight.len() >= 5 {
                break;
            }
            if self.art.contains_key(&id) || self.art_unavailable.contains(&id) {
                continue;
            }
            if uuid::Uuid::parse_str(&id).is_err() || !self.art_in_flight.insert(id.clone()) {
                continue;
            }
            let file = self.cache.join(format!("{id}.jpg"));
            tasks.push(Task::perform(
                async move {
                    sources::fetch_image(url, file)
                        .await
                        .map_err(|e| e.to_string())
                },
                move |result| Message::Art(id, result),
            ));
        }
        Task::batch(tasks)
    }

    fn schedule_prices(&mut self) -> Task<Message> {
        if !self.prices_on || self.prices_loading {
            return Task::none();
        }
        let ids = self
            .catalog
            .as_ref()
            .map(|c| {
                c.printings
                    .iter()
                    .filter_map(|p| p.marketplace_id)
                    .collect::<HashSet<_>>()
            })
            .unwrap_or_default();
        if ids.is_empty() {
            return Task::none();
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        match self.db.as_mut().map(|db| db.reserve_price_sync(now)) {
            Some(Ok(true)) => {
                self.prices_loading = true;
                Task::perform(
                    async move { sources::fetch_prices(ids).await.map_err(|e| e.to_string()) },
                    Message::Prices,
                )
            }
            Some(Err(_)) => {
                self.notice = Some("storage-error");
                Task::none()
            }
            _ => Task::none(),
        }
    }

    fn remember_language(&self, language: &str) {
        if let Some(db) = &self.db {
            let _ = db.set_setting("batch-language", language);
        }
    }

    fn active_language(&self) -> Option<String> {
        if self.draft_lang == "@other" {
            language_key(&self.custom_lang)
        } else {
            language_key(&self.draft_lang)
        }
    }

    fn find_candidates(&mut self) {
        let lang = self.active_language().unwrap_or_else(|| "en".into());
        self.candidates = self
            .catalog
            .as_ref()
            .map(|c| {
                c.candidates(&self.draft_query, &lang)
                    .into_iter()
                    .take(40)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Code(value) => self.code = value,
            Message::OpenSet => {
                if self.loading || self.catalog.is_some() || self.db.is_none() {
                    return Task::none();
                }
                self.loading = true;
                self.notice = None;
                return Task::perform(
                    {
                        let code = self.code.clone();
                        async move {
                            sources::fetch_catalog(code)
                                .await
                                .map_err(|e| e.to_string())
                        }
                    },
                    Message::Loaded,
                );
            }
            Message::Loaded(result) => {
                self.loading = false;
                match result {
                    Ok(catalog) => {
                        if self
                            .db
                            .as_ref()
                            .is_some_and(|db| db.save_catalog(&catalog).is_ok())
                        {
                            self.catalog = Some(catalog);
                            self.filter = Filter::All;
                            return Task::batch([self.load_art(), self.schedule_prices()]);
                        }
                        self.notice = Some("storage-error");
                    }
                    Err(e) => {
                        eprintln!("Catalog import: {e}");
                        self.notice = Some("load-set-error");
                    }
                }
            }
            Message::View(view) => {
                if self.view == View::Draft && view != View::Draft && !self.draft.is_empty() {
                    self.draft_discard = true;
                    return Task::none();
                }
                if self.view == View::Pair && view != View::Pair {
                    self.pairing = None;
                    self.qr = None;
                    self.pairing_busy = false;
                }
                self.view = view;
                self.notice = None;
                if view == View::Draft {
                    return iced::widget::operation::focus(QUERY_ID);
                }
                if view == View::Pair {
                    self.addresses = receive::private_addresses()
                        .into_iter()
                        .map(|a| a.to_string())
                        .collect();
                    self.address = self.addresses.first().cloned();
                }
                return self.load_art();
            }
            Message::Filter(f) => {
                self.filter = f;
                self.page = PAGE;
                return self.load_art();
            }
            Message::Search(s) => {
                self.search = s;
                self.page = PAGE;
                return self.load_art();
            }
            Message::Inspect(id) => {
                self.detail = id;
                self.view = View::Details;
                self.notice = None;
                return self.load_art();
            }
            Message::More => {
                self.page += PAGE;
                return self.load_art();
            }
            Message::Art(id, bytes) => {
                self.art_in_flight.remove(&id);
                match bytes {
                    Ok(bytes) => {
                        self.art.insert(id, image::Handle::from_bytes(bytes));
                    }
                    Err(_) => {
                        self.art_unavailable.insert(id);
                    }
                }
                return self.load_art();
            }
            Message::Query(q) => {
                self.draft_query = q;
                self.find_candidates();
                self.notice = None;
            }
            Message::SubmitQuery => {
                if let [only] = self.candidates.as_slice() {
                    return self.update(Message::Choose(only.id.clone()));
                }
                self.notice = Some(if self.candidates.is_empty() {
                    "draft-no-matches"
                } else {
                    "draft-choose"
                });
            }
            Message::Language(choice) => {
                self.draft_lang = choice.key;
                if let Some(language) = self.active_language() {
                    self.remember_language(&language);
                }
                self.find_candidates();
            }
            Message::CustomLanguage(value) => {
                self.custom_lang = value;
                self.find_candidates();
            }
            Message::Finish(choice) => self.draft_finish = choice.key,
            Message::Choose(id) => {
                let Some(lang) = self.active_language() else {
                    self.notice = Some("batch-error");
                    return Task::none();
                };
                let Some(p) = self.catalog.as_ref().and_then(|c| c.printing(&id)) else {
                    return Task::none();
                };
                if !p.finishes.contains(&self.draft_finish) {
                    self.notice = Some("finish-not-available");
                    return Task::none();
                }
                if let Some(line) = self.draft.iter_mut().find(|e| {
                    e.printing_id == id && e.language == lang && e.finish == self.draft_finish
                }) {
                    line.quantity = line.quantity.saturating_add(1).min(store::MAX_QUANTITY);
                } else if self.draft.len() < store::MAX_BATCH {
                    self.draft.push(Entry {
                        printing_id: id,
                        language: lang.clone(),
                        finish: self.draft_finish.clone(),
                        quantity: 1,
                    });
                } else {
                    self.notice = Some("batch-error");
                    return Task::none();
                }
                self.remember_language(&lang);
                self.draft_query.clear();
                self.candidates.clear();
                self.notice = Some("draft-added");
                return iced::widget::operation::focus(QUERY_ID);
            }
            Message::DraftQty(i, plus) => {
                if let Some(e) = self.draft.get_mut(i) {
                    e.quantity = if plus {
                        e.quantity.saturating_add(1).min(store::MAX_QUANTITY)
                    } else {
                        e.quantity.saturating_sub(1).max(1)
                    };
                }
            }
            Message::DraftLanguage(i, l) => {
                if let Some(e) = self.draft.get_mut(i) {
                    e.language = l;
                }
            }
            Message::DraftFinish(i, f) => {
                if let Some(e) = self.draft.get_mut(i) {
                    e.finish = f.key;
                }
            }
            Message::Remove(i) => {
                if i < self.draft.len() {
                    self.draft.remove(i);
                }
            }
            Message::Discard => {
                self.draft_discard = !self.draft.is_empty();
                if !self.draft_discard {
                    self.view = View::Album;
                }
            }
            Message::KeepEditing => self.draft_discard = false,
            Message::ConfirmDiscard => {
                self.reset_draft();
            }
            Message::Save => {
                let mut entries = self.draft.clone();
                if let Some(c) = &self.catalog {
                    for e in &mut entries {
                        // A manual language correction should use the exact catalog localization if it exists.
                        if let Some(p) = c.printing(&e.printing_id)
                            && let Some(lang) = language_key(&e.language)
                            && let Some(local) = c.printings.iter().find(|q| {
                                q.number == p.number
                                    && q.name == p.name
                                    && q.lang == lang
                                    && q.finishes.contains(&e.finish)
                            })
                        {
                            e.printing_id = local.id.clone();
                        }
                    }
                    let b = Batch {
                        id: uuid::Uuid::new_v4(),
                        set: c.code.clone(),
                        entries,
                    };
                    if self.db.as_mut().is_some_and(|db| db.apply(c, &b).is_ok()) {
                        self.reset_draft();
                        self.reload_inventory();
                        self.filter = Filter::Owned;
                        self.search.clear();
                        self.notice = Some("batch-saved");
                        return self.load_art();
                    }
                }
                self.notice = Some("batch-error");
            }
            Message::CopyQty(e, plus) => {
                let n = if plus {
                    e.quantity.saturating_add(1).min(store::MAX_QUANTITY)
                } else {
                    e.quantity.saturating_sub(1)
                };
                if self
                    .db
                    .as_ref()
                    .is_none_or(|db| db.set_quantity(&e, n).is_err())
                {
                    self.notice = Some("storage-error");
                }
                self.reload_inventory();
            }
            Message::TogglePrices(enabled) => {
                if self.db.as_ref().is_some_and(|db| {
                    db.set_setting("price-sync", if enabled { "on" } else { "off" })
                        .is_ok()
                }) {
                    self.prices_on = enabled;
                    self.notice = None;
                    return self.schedule_prices();
                }
                self.notice = Some("storage-error");
            }
            Message::Prices(result) => {
                self.prices_loading = false;
                if !self.prices_on {
                    return Task::none();
                }
                match result {
                    Ok(prices) => {
                        if let Some(db) = &mut self.db {
                            if db.save_prices(&prices).is_ok() {
                                self.prices = db.prices().unwrap_or_default();
                                self.notice = Some("price-success");
                            } else {
                                self.notice = Some("storage-error");
                            }
                        }
                    }
                    Err(e) => {
                        eprintln!("Price update: {e}");
                        self.notice = Some("price-error");
                    }
                }
            }
            Message::Tick => {
                if let Some(s) = &self.pairing
                    && s.take_changed()
                {
                    self.reload_inventory();
                    self.notice = Some("android-received");
                }
                if self.pairing.as_ref().is_some_and(|s| s.expired()) {
                    self.pairing = None;
                    self.qr = None;
                    self.notice = Some("pair-ended");
                }
                return self.schedule_prices();
            }
            Message::Address(a) => self.address = Some(a),
            Message::StartPair => {
                if self.pairing_busy || self.pairing.is_some() {
                    return Task::none();
                }
                let Some(ip) = self.address.as_deref().and_then(|s| s.parse().ok()) else {
                    self.notice = Some("pair-unavailable");
                    return Task::none();
                };
                if let Some(catalog) = self.catalog.clone() {
                    self.pairing_busy = true;
                    self.notice = None;
                    let path = self.db_path.clone();
                    return Task::perform(
                        async move {
                            receive::start(ip, catalog, path)
                                .await
                                .map(Arc::new)
                                .map_err(|e| e.to_string())
                        },
                        Message::PairReady,
                    );
                }
            }
            Message::PairReady(result) => {
                self.pairing_busy = false;
                if self.view != View::Pair {
                    return Task::none();
                }
                match result {
                    Ok(session) => {
                        self.qr = make_qr(&session.pairing);
                        if self.qr.is_some() {
                            self.pairing = Some(session);
                        } else {
                            self.notice = Some("pair-unavailable");
                        }
                    }
                    Err(e) => {
                        eprintln!("LAN receive: {e}");
                        self.notice = Some("pair-unavailable");
                    }
                }
            }
            Message::StopPair => {
                self.pairing = None;
                self.qr = None;
                self.reload_inventory();
            }
        }
        Task::none()
    }

    fn reset_draft(&mut self) {
        self.draft.clear();
        self.draft_query.clear();
        self.candidates.clear();
        self.draft_discard = false;
        self.view = View::Album;
        self.notice = None;
    }

    fn action(&self, key: &str, msg: Message) -> iced::widget::Button<'_, Message> {
        button(text(self.l.t(key)).size(14))
            .on_press(msg)
            .padding([9, 14])
    }

    fn quiet(&self, key: &str, msg: Message) -> iced::widget::Button<'_, Message> {
        self.action(key, msg).style(button::text)
    }

    fn view(&self) -> Element<'_, Message> {
        let header = row![
            text(self.l.t("app-name")).size(24),
            space().width(Length::Fill),
            self.quiet("about", Message::View(View::About)),
            self.quiet("settings", Message::View(View::Settings)),
        ]
        .align_y(Alignment::Center)
        .spacing(8);
        let body = match self.view {
            View::Album if self.catalog.is_none() => self.welcome(),
            View::Album => self.album(),
            View::Draft => self.draft(),
            View::Settings => self.settings(),
            View::About => self.panel(
                "about",
                column![text(self.l.t("about-body")), text(self.l.t("about-data"))]
                    .spacing(14)
                    .into(),
            ),
            View::Pair => self.pair_view(),
            View::Details => self.details(),
        };
        let notice = self.notice.map(|k| {
            container(text(self.l.t(k)).size(14))
                .style(container::rounded_box)
                .padding([9, 12])
                .width(Length::Fill)
        });
        let content = column![header, body]
            .push_maybe(notice)
            .spacing(17)
            .padding(iced::Padding {
                top: 20.0,
                right: 24.0,
                bottom: 20.0,
                left: 24.0,
            });
        container(content)
            .max_width(1350)
            .center_x(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    fn welcome(&self) -> Element<'_, Message> {
        let a = column![
            text(self.l.t("local-album")).size(12),
            text(self.l.t("welcome-title")).size(43),
            text(self.l.t("welcome-body")).size(17),
            row![
                text_input(&self.l.t("set-code"), &self.code)
                    .id("set-code-entry")
                    .on_input(Message::Code)
                    .on_submit(Message::OpenSet)
                    .padding(12),
                button(text(self.l.t("open-set")))
                    .padding([12, 18])
                    .on_press_maybe(
                        (!self.loading && !self.code.trim().is_empty() && self.db.is_some())
                            .then_some(Message::OpenSet)
                    ),
            ]
            .spacing(10),
        ]
        .push_maybe(self.loading.then(|| text(self.l.t("loading-set")).size(14)))
        .spacing(15)
        .max_width(530);
        container(a).center(Length::Fill).into()
    }

    fn album(&self) -> Element<'_, Message> {
        let c = self.catalog.as_ref().expect("loaded album");
        let (n, total) = (self.owned_by_number.len(), c.numbers("en").len());
        let hero = row![
            column![
                text(self.l.t("local-album")).size(12),
                text(c.name.clone()).size(37),
                text(self.fmt(
                    "progress",
                    &[("owned", n.to_string()), ("total", total.to_string())]
                ))
                .size(14)
            ]
            .spacing(4),
            space().width(Length::Fill),
            column![
                self.action("add-cards", Message::View(View::Draft)),
                self.quiet("receive-android", Message::View(View::Pair))
            ]
            .spacing(5)
            .align_x(Alignment::End)
        ]
        .spacing(12)
        .align_y(Alignment::Center);
        let tabs = [
            ("owned", Filter::Owned),
            ("all", Filter::All),
            ("missing", Filter::Missing),
        ]
        .into_iter()
        .fold(Row::new().spacing(4), |r, (key, f)| {
            let b = self.action(key, Message::Filter(f));
            r.push(if self.filter == f {
                b.style(button::secondary)
            } else {
                b.style(button::text)
            })
        });
        let toolbar = row![
            tabs,
            space().width(Length::Fill),
            text_input(&self.l.t("search-album"), &self.search)
                .on_input(Message::Search)
                .padding(9)
                .width(265)
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        let cards = self.album_cards();
        let more = cards.len() > self.page;
        let gallery: Element<'_, Message> = if cards.is_empty() {
            container(
                column![
                    text(self.l.t("empty-library")).size(24),
                    text(self.l.t("empty-library-body"))
                ]
                .spacing(8),
            )
            .center(Length::Fill)
            .into()
        } else {
            let cells = cards.into_iter().take(self.page).map(|p| self.tile(p));
            let gallery = grid(cells)
                .fluid(218)
                .spacing(15)
                .height(iced::widget::grid::Sizing::AspectRatio(0.65));
            scrollable(
                column![gallery]
                    .push_maybe(more.then(|| self.action("more", Message::More)))
                    .spacing(15),
            )
            .height(Length::Fill)
            .into()
        };
        column![
            hero,
            progress_bar(0.0..=(total.max(1) as f32), n as f32).girth(3),
            toolbar,
            gallery
        ]
        .spacing(15)
        .height(Length::Fill)
        .into()
    }

    fn art_view(&self, p: &Printing, height: f32) -> Element<'_, Message> {
        if let Some(image) = self.art.get(&p.id) {
            iced::widget::image(image.clone())
                .height(height)
                .width(Length::Fill)
                .content_fit(iced::ContentFit::Contain)
                .into()
        } else {
            container(text(self.fmt("card-number", &[("number", p.number.clone())])).size(27))
                .style(container::rounded_box)
                .height(height)
                .width(Length::Fill)
                .center_x(Length::Fill)
                .align_y(Alignment::Center)
                .into()
        }
    }

    fn tile(&self, p: &Printing) -> Element<'_, Message> {
        let n = self.owned_by_number.get(&p.number).copied().unwrap_or(0);
        let view = column![
            self.art_view(p, 210.0),
            text(p.display_name().to_owned()).size(15),
            text(if n == 0 {
                self.fmt("card-number", &[("number", p.number.clone())])
            } else {
                self.count(n)
            })
            .size(12)
        ]
        .spacing(7);
        button(view)
            .width(Length::Fill)
            .padding(10)
            .style(card_surface)
            .on_press(Message::Inspect(p.id.clone()))
            .into()
    }

    fn panel<'a>(&'a self, key: &str, body: Element<'a, Message>) -> Element<'a, Message> {
        column![
            row![
                self.quiet("back", Message::View(View::Album)),
                text(self.l.t(key)).size(28)
            ]
            .spacing(10)
            .align_y(Alignment::Center),
            body,
        ]
        .spacing(17)
        .height(Length::Fill)
        .into()
    }

    fn languages(&self) -> Vec<Choice> {
        let mut keys: Vec<String> = self
            .catalog
            .as_ref()
            .into_iter()
            .flat_map(|c| &c.printings)
            .map(|p| p.lang.clone())
            .chain(std::iter::once(self.draft_lang.clone()))
            .filter(|s| s != "@other")
            .collect();
        keys.sort();
        keys.dedup();
        let mut choices: Vec<_> = keys
            .into_iter()
            .map(|k| Choice {
                label: self.l.language(&k),
                key: k,
            })
            .collect();
        choices.sort_by(|a, b| a.label.cmp(&b.label));
        choices.push(Choice {
            key: "@other".into(),
            label: self.l.t("other-language"),
        });
        choices
    }

    fn finish_choices(&self, allowed: Option<&[String]>) -> Vec<Choice> {
        ["nonfoil", "foil", "etched"]
            .into_iter()
            .filter(|s| allowed.is_none_or(|v| v.iter().any(|f| f == s)))
            .map(|key| Choice {
                key: key.into(),
                label: self.l.t(key),
            })
            .collect()
    }

    fn draft(&self) -> Element<'_, Message> {
        if self.draft_discard {
            return self.panel(
                "draft-title",
                column![
                    text(self.l.t("discard-title")).size(24),
                    row![
                        self.action("keep-editing", Message::KeepEditing),
                        self.quiet("discard-batch", Message::ConfirmDiscard)
                    ]
                    .spacing(12)
                ]
                .spacing(16)
                .into(),
            );
        }
        let langs = self.languages();
        let lang = langs.iter().find(|c| c.key == self.draft_lang).cloned();
        let finishes = self.finish_choices(None);
        let finish = finishes
            .iter()
            .find(|c| c.key == self.draft_finish)
            .cloned();
        let controls = row![
            pick_list(langs, lang, Message::Language).width(183),
            pick_list(finishes, finish, Message::Finish).width(113),
            text_input(&self.l.t("search-draft"), &self.draft_query)
                .id(QUERY_ID)
                .on_input(Message::Query)
                .on_submit(Message::SubmitQuery)
                .padding(9),
        ]
        .spacing(9)
        .align_y(Alignment::Center);
        let choices = self
            .candidates
            .iter()
            .take(6)
            .fold(Column::new().spacing(4), |c, p| {
                c.push(
                    button(text(format!("{}  ·  {}", p.number, p.display_name())).size(14))
                        .on_press(Message::Choose(p.id.clone()))
                        .style(button::secondary)
                        .padding([6, 9]),
                )
            });
        let draft = self
            .draft
            .iter()
            .enumerate()
            .fold(Column::new().spacing(6), |c, (i, e)| {
                let Some(card) = self
                    .catalog
                    .as_ref()
                    .and_then(|c| c.printing(&e.printing_id))
                else {
                    return c;
                };
                let allowed = self.finish_choices(Some(&card.finishes));
                let finish = allowed.iter().find(|v| v.key == e.finish).cloned();
                c.push(
                    container(
                        row![
                            text(format!("{} · {}", card.number, card.display_name()))
                                .size(14)
                                .width(Length::Fill),
                            text_input(&self.l.t("language"), &e.language)
                                .on_input(move |value| Message::DraftLanguage(i, value))
                                .width(95),
                            pick_list(allowed, finish, move |p| Message::DraftFinish(i, p))
                                .width(95),
                            text(e.quantity.to_string()).size(14),
                            self.quiet("copy-remove", Message::DraftQty(i, false)),
                            self.quiet("copy-add", Message::DraftQty(i, true)),
                            self.quiet("row-remove", Message::Remove(i))
                        ]
                        .spacing(7)
                        .align_y(Alignment::Center),
                    )
                    .style(container::rounded_box)
                    .padding(8),
                )
            });
        self.panel(
            "draft-title",
            column![text(self.l.t("draft-body")).size(14), controls]
                .push_maybe((self.draft_lang == "@other").then(|| {
                    text_input(&self.l.t("enter-language"), &self.custom_lang)
                        .on_input(Message::CustomLanguage)
                        .padding(8)
                }))
                .push(choices)
                .push(if self.draft.is_empty() {
                    Element::from(text(self.l.t("draft-empty")))
                } else {
                    Element::from(scrollable(draft).height(Length::Fill))
                })
                .push(
                    row![
                        button(text(self.l.t("save-batch")))
                            .padding([9, 14])
                            .on_press_maybe((!self.draft.is_empty()).then_some(Message::Save)),
                        self.quiet("discard-batch", Message::Discard)
                    ]
                    .spacing(10),
                )
                .spacing(12)
                .into(),
        )
    }

    fn settings(&self) -> Element<'_, Message> {
        self.panel(
            "settings",
            column![
                text(self.l.t("pricing")).size(22),
                toggler(self.prices_on)
                    .label(self.l.t("price-toggle"))
                    .on_toggle(Message::TogglePrices),
                text(self.l.t("price-explainer")).size(14),
                text(self.l.t(if self.prices_loading {
                    "price-loading"
                } else if self.prices_on {
                    "price-view"
                } else {
                    "price-off"
                })),
            ]
            .spacing(12)
            .max_width(620)
            .into(),
        )
    }

    fn pair_view(&self) -> Element<'_, Message> {
        let control: Element<'_, Message> = if let Some(qr) = &self.qr {
            column![
                iced::widget::image(qr.clone()).width(268).height(268),
                text(self.l.t("pair-expires")).size(14),
                self.action("stop-receive", Message::StopPair)
            ]
            .spacing(14)
            .into()
        } else {
            row![
                pick_list(
                    self.addresses.clone(),
                    self.address.clone(),
                    Message::Address
                )
                .width(180),
                button(text(self.l.t("start-receive")))
                    .padding(10)
                    .on_press_maybe(
                        (self.address.is_some() && !self.pairing_busy)
                            .then_some(Message::StartPair)
                    )
            ]
            .spacing(10)
            .into()
        };
        self.panel(
            "pair-title",
            column![text(self.l.t("pair-help")), control]
                .spacing(18)
                .into(),
        )
    }

    fn details(&self) -> Element<'_, Message> {
        let Some(c) = &self.catalog else {
            return self.welcome();
        };
        let Some(p) = c.printing(&self.detail) else {
            return self.welcome();
        };
        let copies: Vec<_> = self
            .copies
            .iter()
            .filter(|e| {
                c.printing(&e.printing_id)
                    .is_some_and(|q| q.number == p.number)
            })
            .collect();
        let uncertain_image = copies.iter().any(|e| e.language != p.lang);
        let details = column![
            text(p.display_name().to_owned()).size(30),
            text(self.fmt("card-number", &[("number", p.number.clone())])),
            text(self.l.language(&p.lang)),
        ]
        .push_maybe(uncertain_image.then(|| text(self.l.t("representative-image")).size(13)));
        let copies_view = copies.into_iter().fold(details, |c, e| {
            c.push(
                row![
                    text(self.l.language(&e.language)),
                    text(self.l.t(&e.finish)),
                    text(self.count(e.quantity)),
                    self.quiet("copy-remove", Message::CopyQty(e.clone(), false)),
                    self.quiet("copy-add", Message::CopyQty(e.clone(), true))
                ]
                .spacing(10)
                .align_y(Alignment::Center),
            )
        });
        let mut right = copies_view.spacing(8).width(Length::Fill);
        if self.prices_on || !self.prices.is_empty() {
            right = right.push(text(self.l.t("price-view")).size(19));
            for finish in ["nonfoil", "foil"] {
                let price = p
                    .marketplace_id
                    .and_then(|id| self.prices.get(&(id, finish.into())));
                let mut value = column![text(self.l.t(finish)).size(13)];
                if let Some((cents, date)) = price {
                    let amount = format!("{}.{:02}", cents / 100, cents % 100);
                    value = value
                        .push(text(self.fmt("price-eur", &[("amount", amount)])))
                        .push(text(self.fmt("price-date", &[("date", date.clone())])).size(11));
                } else {
                    value = value.push(text(self.l.t("price-unavailable")));
                }
                right = right.push(value.spacing(3));
            }
        }
        self.panel(
            "collection",
            scrollable(row![container(self.art_view(p, 370.0)).width(270), right].spacing(24))
                .height(Length::Fill)
                .into(),
        )
    }
}

fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color::from_rgb8(r, g, b)
}

fn card_surface(theme: &Theme, status: button::Status) -> button::Style {
    let palette = theme.palette();
    let dark = palette.background.r < 0.45;
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    let background = match (dark, hovered) {
        (true, false) => rgb(29, 36, 31),
        (true, true) => rgb(38, 50, 42),
        (false, false) => rgb(239, 244, 237),
        (false, true) => rgb(229, 239, 229),
    };
    button::Style {
        background: Some(background.into()),
        text_color: palette.text,
        border: iced::Border {
            color: if dark {
                rgb(49, 62, 53)
            } else {
                rgb(220, 230, 219)
            },
            width: 1.0,
            radius: 7.0.into(),
        },
        ..Default::default()
    }
}

fn make_qr(pairing: &receive::Pairing) -> Option<image::Handle> {
    let code = qrcode::QrCode::new(serde_json::to_string(pairing).ok()?.as_bytes()).ok()?;
    let width = code.width() + 8;
    let scale = 5;
    let pixels = width * scale;
    let mut buffer = vec![255; pixels * pixels * 4];
    for y in 0..code.width() {
        for x in 0..code.width() {
            if code[(x, y)] == qrcode::Color::Dark {
                for dy in 0..scale {
                    for dx in 0..scale {
                        let i = (((y + 4) * scale + dy) * pixels + (x + 4) * scale + dx) * 4;
                        buffer[i..i + 3].fill(0);
                    }
                }
            }
        }
    }
    Some(image::Handle::from_rgba(
        pixels as u32,
        pixels as u32,
        buffer,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn album_batch_preview_commits_without_merging_languages() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("collection.sqlite3");
        let make = |id: &str, lang: &str, number: &str| Printing {
            id: id.into(),
            set: "demo".into(),
            number: number.into(),
            name: "Paper Lantern".into(),
            printed_name: None,
            lang: lang.into(),
            finishes: vec!["nonfoil".into()],
            image: None,
            marketplace_id: None,
        };
        Store::open(&path)?.save_catalog(&Catalog {
            code: "demo".into(),
            name: "Paper Garden".into(),
            printings: vec![
                make("en-47a", "en", "47a"),
                make("ja-47a", "ja", "47a"),
                make("en-51", "en", "51"),
            ],
        })?;
        let (mut app, _) = App::open_at(path.clone(), tmp.path().join("images"), true);
        let _ = app.update(Message::View(View::Draft));
        let _ = app.update(Message::Language(Choice {
            key: "ja".into(),
            label: "Japanese".into(),
        }));
        let _ = app.update(Message::Query("#0047a".into()));
        let _ = app.update(Message::SubmitQuery);
        let _ = app.update(Message::Language(Choice {
            key: "@other".into(),
            label: "Other language".into(),
        }));
        let _ = app.update(Message::CustomLanguage("Ancient Greek".into()));
        let _ = app.update(Message::Query("47a".into()));
        let _ = app.update(Message::SubmitQuery);
        assert!(Store::open(&path)?.copies()?.is_empty());
        assert_eq!(app.draft.len(), 2);
        let _ = app.update(Message::Save);
        let stored = Store::open(&path)?.copies()?;
        assert_eq!(stored.len(), 2);
        assert_eq!(
            store::progress(app.catalog.as_ref().unwrap(), &stored),
            (1, 2)
        );
        assert!(stored.iter().any(|e| e.language == "ja"));
        assert!(stored.iter().any(|e| e.language == "ancient greek"));
        Ok(())
    }
}
