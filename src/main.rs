#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod about_view;
mod activity_view;
mod badge_picker;
mod brand;
mod card_art;
mod card_properties_view;
mod card_rim;
mod card_search;
mod collection_sharing_view;
mod decks_view;
mod desktop_gallery;
mod desktop_settings;
mod desktop_shortcuts;
mod gallery_title;
#[cfg(target_os = "linux")]
mod link_activation;
mod oracle_input;
mod oracle_text;
mod quick_search_view;
mod sets_view;
mod summary_icons;

use fluent_bundle::FluentArgs;
use iced::{
    Alignment, Color, Element, Length, Subscription, Task, Theme,
    widget::{
        Column, Row, button, column, container, grid, image, mouse_area, opaque, pick_list,
        responsive, rich_text, row, rule, scrollable, sensor, space, span, stack, text,
        text_editor, text_input, toggler, tooltip,
    },
};
use sleeveleaf::{
    album::{
        self, ColorFilter, FactionFilter, FactionOverrides, Filters, FinishCard, FinishDates,
        GallerySort, OwnedPrintings, Scope as Filter, SetCoverage, TypeFilter,
    },
    catalog::{
        ArtistCredit, Batch, CardColor, CardType, Catalog, ClassifiedFace, CollectionSummary,
        Entry, GalleryMetadata, ManualFinish, OracleSection, PrintTreatment, Printing, Rarity,
        language_key, normalize,
    },
    decks::{self, DeckContents},
    deep_link::DeepLink,
    i18n::{I18n, UiLanguage},
    pricing::{PriceCheck, PriceSource, unix_seconds},
    receive,
    relations::{OwnedRelations, Relation, other_variants, owned_variants},
    sources,
    store::{
        self, DesktopCatalogs, DetailConflict, DetailField, DetailRefresh, PriceTotals,
        SavedPrices, SavedSet, Store, ValueEstimate, storage::StorageLocations,
    },
    universe::{self, Franchise, Universe, UniverseFilter},
};
#[cfg(test)]
use std::time::{SystemTime, UNIX_EPOCH};
use std::{
    cell::OnceCell,
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use brand::FontSize;
use desktop_gallery::{GalleryPosition, GalleryState};
use sets_view::SetSort;
use summary_icons::{Badge, Icons, SymbolIcon};

const PAGE: usize = 18;
const LOAD_MORE_DISTANCE: f32 = 210.0;
const RELATED_PRINTINGS_PREVIEW: usize = 4;
const QUERY_ID: &str = "batch-query";
const STORAGE_LOCATION_ID: &str = "storage-location";
const NOTE_ID: &str = "card-note";
const FACTION_ID: &str = "card-faction";
const GALLERY_ID: &str = "card-gallery";
const DETAIL_SCROLL_ID: &str = "card-detail-scroll";
const TILE_ART_HEIGHT: f32 = 210.0;
const COPY_BADGE_WIDTH: f32 = 26.0;
const COPY_BADGE_HEIGHT: f32 = 23.0;
const FILTER_SIZE: f32 = 13.0;
const FILTER_PADDING: [u16; 2] = [5, 8];
const APPEARANCE_SETTING: &str = "appearance";
const UI_LANGUAGE_SETTING: &str = "ui-language";
const FONT_SIZE_SETTING: &str = "font-size";
const INFINITE_SCROLL_SETTING: &str = "infinite-scroll";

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

fn project_dirs() -> Option<directories::ProjectDirs> {
    directories::ProjectDirs::from("io", "Sleeveleaf", "Sleeveleaf")
}

fn main() -> anyhow::Result<()> {
    let arg = std::env::args_os().nth(1);
    if arg.as_deref().is_some_and(|arg| arg == "--mcp") {
        let paths = project_dirs().ok_or_else(|| anyhow::anyhow!("No system data directory"))?;
        return sleeveleaf::mcp::run(paths.data_local_dir().join("collection.sqlite3"));
    }
    let uri = arg.map(|value| value.to_string_lossy().into_owned());
    #[cfg(target_os = "linux")]
    let (_session, incoming) = match link_activation::start(uri.as_deref()) {
        Ok(Some(activation)) => Some(activation).unzip(),
        Ok(None) => return Ok(()),
        Err(error) => {
            eprintln!("Desktop activation: {error}");
            (None, None)
        }
    };
    #[cfg(target_os = "linux")]
    let incoming = std::sync::Mutex::new(incoming);
    let boot = move || {
        let (app, initial) = App::open(uri.as_deref());
        #[cfg(target_os = "linux")]
        let initial = match incoming.lock().ok().and_then(|mut slot| slot.take()) {
            Some(stream) => Task::batch([initial, Task::run(stream, Message::ActivateLink)]),
            None => initial,
        };
        (app, initial)
    };
    iced::application(boot, App::update, App::desktop_view)
        .title("Sleeveleaf")
        .theme(App::theme)
        .default_font(brand::BODY_FONT)
        .font(brand::BODY_FONT_BYTES)
        .font(brand::TITLE_FONT_BYTES)
        .window(brand::window_settings()?)
        .subscription(App::subscriptions)
        .run()?;
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    Collection,
    Activity,
    FindCard,
    Manual,
    Sets,
    Decks,
    Deck,
    Album,
    Draft,
    Settings,
    About,
    AboutLicenses,
    Pair,
    Details,
}

#[derive(Clone, Copy, Debug)]
enum CardStep {
    Previous,
    Next,
}

fn color_label(color: CardColor) -> &'static str {
    match color {
        CardColor::White => "color-white",
        CardColor::Blue => "color-blue",
        CardColor::Black => "color-black",
        CardColor::Red => "color-red",
        CardColor::Green => "color-green",
    }
}

fn printing_badges(p: &Printing) -> impl Iterator<Item = (Badge, &'static str)> + '_ {
    let colors = p.colors.as_deref().into_iter().flat_map(|colors| {
        colors
            .is_empty()
            .then_some((Badge::Color(None), "color-colorless"))
            .into_iter()
            .chain(
                colors
                    .iter()
                    .copied()
                    .map(|c| (Badge::Color(Some(c)), color_label(c))),
            )
    });
    printing_rarity_badge(p)
        .into_iter()
        .chain(
            p.card_types
                .iter()
                .copied()
                .map(|t| (Badge::Type(t), type_label(t))),
        )
        .chain(colors)
}

fn printing_rarity_badge(p: &Printing) -> Option<(Badge, &'static str)> {
    if p.token_status() == Some(true) {
        Some((Badge::Token, "badge-token"))
    } else {
        p.rarity.map(|r| (Badge::Rarity(r), rarity_label(r)))
    }
}

fn finish_badges(p: &Printing, finish: &str) -> impl Iterator<Item = (Badge, &'static str)> {
    printing_badges(p).chain((finish == "etched").then_some((Badge::Etched, "etched")))
}

fn gallery_badges(p: &Printing, finish: &str) -> impl Iterator<Item = (Badge, &'static str)> {
    finish_badges(p, finish).filter(|(badge, _)| !matches!(badge, Badge::Color(_)))
}

fn rarity_filter_badge(rarity: Option<Rarity>) -> (Badge, &'static str) {
    rarity.map_or((Badge::AnyFilter, "filter-any-rarity"), |r| {
        (Badge::Rarity(r), rarity_label(r))
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RarityChoice {
    Rarity(Option<Rarity>),
    Tokens,
}

impl RarityChoice {
    fn selected(filters: &Filters) -> Self {
        if filters.tokens_only {
            Self::Tokens
        } else {
            Self::Rarity(filters.rarity)
        }
    }

    fn apply(self, filters: &mut Filters) {
        match self {
            Self::Rarity(value) => {
                filters.rarity = value;
                filters.tokens_only = false;
            }
            Self::Tokens => {
                filters.rarity = None;
                filters.tokens_only = true;
            }
        }
    }
}

#[derive(Clone, Debug)]
enum SummaryFilter {
    Foils,
    Rarity(RarityChoice),
    Type(TypeFilter),
    Color(ColorFilter),
    Language(String),
}

#[derive(Clone, Copy)]
enum SummaryTarget<'a> {
    Activity,
    Gallery(&'a Filters),
    DeckPreview(uuid::Uuid),
}

impl SummaryFilter {
    fn is_selected(&self, filters: &Filters) -> bool {
        match self {
            Self::Foils => filters.foils_only,
            Self::Rarity(value) => RarityChoice::selected(filters) == *value,
            Self::Type(value) => filters.card_type == *value,
            Self::Color(value) => filters.color == *value,
            Self::Language(value) => filters.language.as_ref() == Some(value),
        }
    }

    fn toggle(self, filters: &mut Filters) {
        let enable = !self.is_selected(filters);
        match self {
            Self::Foils => filters.foils_only = enable,
            Self::Rarity(value) => {
                let choice = if enable {
                    value
                } else {
                    RarityChoice::Rarity(None)
                };
                choice.apply(filters);
            }
            Self::Type(value) => filters.card_type = if enable { value } else { TypeFilter::Any },
            Self::Color(value) => filters.color = if enable { value } else { ColorFilter::Any },
            Self::Language(value) => filters.language = enable.then_some(value),
        }
    }
}

struct SummaryBucket {
    badge: Badge,
    label: &'static str,
    copies: u64,
    filter: Option<SummaryFilter>,
}

impl SummaryBucket {
    fn filtered((badge, label): (Badge, &'static str), copies: u64, filter: SummaryFilter) -> Self {
        Self {
            badge,
            label,
            copies,
            filter: Some(filter),
        }
    }

    fn unknown(label: &'static str, copies: u64) -> Option<Self> {
        (copies > 0).then_some(Self {
            badge: Badge::Unknown,
            label,
            copies,
            filter: None,
        })
    }
}

fn type_filter_badge(filter: TypeFilter) -> (Badge, &'static str) {
    match filter {
        TypeFilter::Any => (Badge::AnyFilter, "filter-any-type"),
        TypeFilter::InstantOrSorcery => (Badge::Spell, "filter-instant-or-sorcery"),
        TypeFilter::Exact(t) => (Badge::Type(t), type_label(t)),
    }
}

fn color_filter_badge(filter: ColorFilter) -> (Badge, &'static str) {
    match filter {
        ColorFilter::Any => (Badge::AnyFilter, "filter-any-color"),
        ColorFilter::Includes(color) => (Badge::Color(Some(color)), color_label(color)),
        ColorFilter::Multicolor => (Badge::Multicolor, "color-multicolor"),
        ColorFilter::Colorless => (Badge::Color(None), "color-colorless"),
    }
}

const RARITIES: [Rarity; 6] = [
    Rarity::Common,
    Rarity::Uncommon,
    Rarity::Rare,
    Rarity::Mythic,
    Rarity::Special,
    Rarity::Bonus,
];
const CARD_TYPES: [CardType; 15] = [
    CardType::Artifact,
    CardType::Battle,
    CardType::Conspiracy,
    CardType::Creature,
    CardType::Dungeon,
    CardType::Enchantment,
    CardType::Instant,
    CardType::Kindred,
    CardType::Land,
    CardType::Phenomenon,
    CardType::Plane,
    CardType::Planeswalker,
    CardType::Scheme,
    CardType::Sorcery,
    CardType::Vanguard,
];

fn rarity_label(r: Rarity) -> &'static str {
    match r {
        Rarity::Common => "rarity-common",
        Rarity::Uncommon => "rarity-uncommon",
        Rarity::Rare => "rarity-rare",
        Rarity::Mythic => "rarity-mythic",
        Rarity::Special => "rarity-special",
        Rarity::Bonus => "rarity-bonus",
    }
}

fn type_label(t: CardType) -> &'static str {
    match t {
        CardType::Artifact => "type-artifact",
        CardType::Battle => "type-battle",
        CardType::Conspiracy => "type-conspiracy",
        CardType::Creature => "type-creature",
        CardType::Dungeon => "type-dungeon",
        CardType::Enchantment => "type-enchantment",
        CardType::Instant => "type-instant",
        CardType::Kindred => "type-kindred",
        CardType::Land => "type-land",
        CardType::Phenomenon => "type-phenomenon",
        CardType::Plane => "type-plane",
        CardType::Planeswalker => "type-planeswalker",
        CardType::Scheme => "type-scheme",
        CardType::Sorcery => "type-sorcery",
        CardType::Vanguard => "type-vanguard",
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Choice<K = String> {
    key: K,
    label: String,
}
impl<K> std::fmt::Display for Choice<K> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label)
    }
}

impl<K> Choice<K> {
    fn with_icon(key: K, label: String, icon: &str) -> Self {
        Self {
            key,
            label: format!("{icon}  {label}"),
        }
    }
}

type FilterPicker<'a, K> =
    iced::widget::PickList<'a, Choice<K>, Vec<Choice<K>>, Choice<K>, Message>;

fn filter_picker<'a, K: Clone + Eq + 'a>(
    font: FontSize,
    choices: Vec<Choice<K>>,
    selected: Option<Choice<K>>,
    select: impl Fn(Choice<K>) -> Message + 'a,
) -> FilterPicker<'a, K> {
    pick_list(choices, selected, select)
        .text_size(font.scale(FILTER_SIZE))
        .text_shaping(text::Shaping::Advanced)
        .padding(FILTER_PADDING)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

impl Appearance {
    const OPTIONS: [Self; 3] = [Self::System, Self::Light, Self::Dark];

    fn key(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    fn from_setting(value: &str) -> Self {
        Self::OPTIONS
            .into_iter()
            .find(|option| option.key() == value)
            .unwrap_or_default()
    }

    fn choice(self, l: &I18n) -> Choice<Self> {
        Choice {
            key: self,
            label: l.t(match self {
                Self::System => "theme-system",
                Self::Light => "theme-light",
                Self::Dark => "theme-dark",
            }),
        }
    }

    fn dark(self, system_dark: bool) -> bool {
        match self {
            Self::System => system_dark,
            Self::Light => false,
            Self::Dark => true,
        }
    }
}

#[derive(Clone, Debug)]
enum Message {
    #[cfg(target_os = "linux")]
    ActivateLink(String),
    InspectRelated(String),
    ToggleRelatedPrintings,
    Card(card_search::Action),
    Manual(card_search::ManualAction),
    QuickSearch(quick_search_view::Action),
    Activity(activity_view::Action),
    Deck(decks_view::Action),
    SetQuery(String),
    SetUniverse(Choice<UniverseFilter>),
    OpenSavedSet(String),
    SetSort(Choice<SetSort>),
    SetCatalogFetched(String, Result<Option<Catalog>, String>),
    RefreshCardDetails(Option<uuid::Uuid>),
    CardDetailsRefreshed(Result<Catalog, String>),
    GalleryMetadataFetched(HashMap<String, GalleryMetadata>),
    KeepSavedDetails,
    ReplaceSavedDetails,
    Search(String),
    OracleText(String),
    Rarity(Choice<Option<Rarity>>),
    Tokens,
    CardType(Choice<TypeFilter>),
    CardProperties(card_properties_view::Action),
    CardColor(Choice<ColorFilter>),
    Faction(Choice<FactionFilter>),
    GalleryLanguage(Choice<Option<String>>),
    GalleryYear(Choice<Option<u16>>),
    GalleryUniverse(Choice<UniverseFilter>),
    SummaryFilter(SummaryFilter),
    BrowseArtist(String),
    ClearArtist,
    CollectionSet(Choice<Option<String>>),
    GallerySort(Choice<GallerySort>),
    ClearFilters,
    ToggleCardActions,
    ToggleDetailDeckPicker,
    OpenCardNote,
    OpenStorageLocation,
    EditStorageLocation(String),
    SaveStorageLocation,
    OpenCustomFaction,
    RefreshCardPrice,
    CardPriceProduct(String, String, Result<Option<u64>, String>),
    EditCardNote(text_editor::Action),
    SaveCardNote,
    CloseDetailPanel,
    FactionLabel(String),
    SaveFaction,
    View(View),
    OpenProject,
    ProjectLinkFinished(bool),
    CollectionHome,
    Inspect(String, String, String),
    InspectCollection(String, String, String, String),
    StepCard(CardStep),
    More(View, usize),
    Art(card_art::Event),
    OpenCardZoom,
    CloseCardZoom,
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
    SetAppearance(Appearance),
    SetUiLanguage(UiLanguage),
    SetFontSize(FontSize),
    SetInfiniteScroll(bool),
    StepFontSize(bool),
    Settings(desktop_settings::Action),
    TogglePrices(bool),
    SetPriceSource(PriceSource),
    Prices(PriceSource, Result<Option<PriceCheck>, String>),
    Tick,
    CheckInventory,
    Address(String),
    StartPair,
    PairReady(Result<Arc<receive::Session>, String>),
    ScannerListenerEnded(uuid::Uuid),
    StopPair,
}

impl std::fmt::Debug for View {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Collection => "Collection",
            Self::Activity => "Activity",
            Self::FindCard => "FindCard",
            Self::Manual => "Manual",
            Self::Sets => "Sets",
            Self::Decks => "Decks",
            Self::Deck => "Deck",
            Self::Album => "Album",
            Self::Draft => "Draft",
            Self::Settings => "Settings",
            Self::About => "About",
            Self::AboutLicenses => "AboutLicenses",
            Self::Pair => "Pair",
            Self::Details => "Details",
        })
    }
}

struct RefreshReview {
    fetched: Catalog,
    conflicts: Vec<DetailConflict>,
}

enum DraftExit {
    Album,
    CollectionHome,
}

#[derive(Default)]
enum DetailPanel {
    #[default]
    Closed,
    Actions,
    DeckPicker,
    Note(text_editor::Content),
    StorageLocation(String),
    Faction(String),
}

impl DetailPanel {
    fn is_menu(&self) -> bool {
        matches!(self, Self::Actions | Self::DeckPicker)
    }
}

struct App {
    l: I18n,
    font: FontSize,
    db: Option<Store>,
    db_path: PathBuf,
    cache: PathBuf,
    selected_set: Option<String>,
    sets: Vec<SavedSet>,
    set_numbers: HashMap<String, HashSet<String>>,
    decks: Vec<DeckContents>,
    deck_view: decks_view::State,
    set_coverage: HashMap<String, SetCoverage>,
    owned_set_codes: HashSet<String>,
    owned_set_universes: HashMap<String, HashSet<Universe>>,
    owned_release_years: BTreeSet<u16>,
    owned_relations: OnceCell<OwnedRelations>,
    catalog_facets: OnceCell<HashMap<String, desktop_gallery::CatalogFacets>>,
    set_sort: SetSort,
    set_page: usize,
    set_query: String,
    set_universe: UniverseFilter,
    unavailable_set_catalogs: HashSet<String>,
    set_catalog_pending: Option<String>,
    set_catalog_retry_at: Option<Instant>,
    card_search: card_search::CardSearch,
    quick_search: quick_search_view::Palette,
    activity: activity_view::Activity,
    manual_card: card_search::ManualDraft,
    manual_back: View,
    copies: Vec<Entry>,
    owned_printings: OwnedPrintings,
    latest_additions: FinishDates,
    data_version: Option<i64>,
    deferred_sets: HashSet<String>,
    summary: CollectionSummary,
    collection_summary: CollectionSummary,
    summary_icons: Icons,
    art: card_art::Cache,
    card_zoom_open: bool,
    card_properties: Option<card_properties_view::Draft>,
    view: View,
    collection_gallery: GalleryState,
    album_gallery: GalleryState,
    faction_labels: FactionOverrides,
    storage_locations: StorageLocations,
    loading: bool,
    refresh_review: Option<RefreshReview>,
    notice: Option<&'static str>,
    detail: String,
    detail_finish: String,
    detail_language: String,
    detail_from_collection: bool,
    detail_back: View,
    detail_note: Option<String>,
    detail_panel: DetailPanel,
    show_all_related_printings: bool,
    draft_query: String,
    candidates: Vec<Printing>,
    draft_lang: String,
    custom_lang: String,
    draft_finish: String,
    draft: Vec<Entry>,
    draft_discard: Option<DraftExit>,
    prices_on: bool,
    prices_loading: bool,
    price_lookup: Option<String>,
    prices: SavedPrices,
    addresses: Vec<String>,
    address: Option<String>,
    pairing_busy: bool,
    pairing: Option<Arc<receive::Session>>,
    scanner_listener: Option<sleeveleaf::collection_pairing::Server>,
    appearance: Appearance,
    infinite_scroll: bool,
    settings: desktop_settings::Settings,
    system_dark: bool,
}

impl App {
    fn open(uri: Option<&str>) -> (Self, Task<Message>) {
        let paths = project_dirs();
        let (db_path, cache) = paths
            .map(|p| {
                (
                    p.data_local_dir().join("collection.sqlite3"),
                    p.cache_dir().join("images"),
                )
            })
            .unwrap_or_default();
        let system_dark = !matches!(dark_light::detect(), Ok(dark_light::Mode::Light));
        let (mut app, initial) = Self::open_at(db_path, cache, system_dark);
        let link = uri.map_or_else(Task::none, |uri| app.open_link(uri));
        (app, Task::batch([initial, link]))
    }

    fn open_at(db_path: PathBuf, cache: PathBuf, system_dark: bool) -> (Self, Task<Message>) {
        let db = db_path.parent().and_then(|p| {
            std::fs::create_dir_all(p).ok()?;
            Store::open(&db_path).ok()
        });
        let mut notice = db.is_none().then_some("storage-error");
        let selected_set = db.as_ref().and_then(|d| {
            d.default_set_code()
                .map_err(|_| {
                    notice = Some("storage-error");
                })
                .ok()
                .flatten()
        });
        let s = |k| db.as_ref().and_then(|d| d.setting(k).ok().flatten());
        let draft_lang = s("batch-language").unwrap_or_else(|| "en".into());
        let prices_on = s("price-sync").as_deref() == Some("on");
        let infinite_scroll = s(INFINITE_SCROLL_SETTING).as_deref() != Some("off");
        let appearance = s(APPEARANCE_SETTING)
            .as_deref()
            .map(Appearance::from_setting)
            .unwrap_or_default();
        let source = db
            .as_ref()
            .and_then(|db| db.price_source().ok())
            .unwrap_or_default();
        let prices = db
            .as_ref()
            .and_then(|d| d.provider_prices(source).ok())
            .unwrap_or_else(|| SavedPrices::empty(source));
        let (settings, start_mcp) = desktop_settings::Settings::open(db.as_ref(), &db_path);
        let mut app = Self {
            l: I18n::new(
                s(UI_LANGUAGE_SETTING)
                    .as_deref()
                    .map(UiLanguage::from_setting)
                    .unwrap_or_default(),
            ),
            font: s(FONT_SIZE_SETTING)
                .as_deref()
                .map(FontSize::from_setting)
                .unwrap_or_default(),
            db,
            db_path,
            cache,
            selected_set,
            sets: vec![],
            set_numbers: HashMap::new(),
            decks: vec![],
            deck_view: decks_view::State::default(),
            set_coverage: HashMap::new(),
            owned_set_codes: HashSet::new(),
            owned_set_universes: HashMap::new(),
            owned_release_years: BTreeSet::new(),
            owned_relations: OnceCell::new(),
            catalog_facets: OnceCell::new(),
            set_sort: SetSort::default(),
            set_page: PAGE,
            set_query: String::new(),
            set_universe: UniverseFilter::Any,
            unavailable_set_catalogs: HashSet::new(),
            set_catalog_pending: None,
            set_catalog_retry_at: None,
            card_search: card_search::CardSearch::default(),
            quick_search: quick_search_view::Palette::default(),
            activity: activity_view::Activity::default(),
            manual_card: card_search::ManualDraft::default(),
            manual_back: View::Collection,
            copies: vec![],
            owned_printings: OwnedPrintings::default(),
            latest_additions: HashMap::new(),
            data_version: None,
            deferred_sets: HashSet::new(),
            summary: CollectionSummary::default(),
            collection_summary: CollectionSummary::default(),
            summary_icons: Icons::new(appearance.dark(system_dark), &CARD_TYPES, &RARITIES),
            art: card_art::Cache::default(),
            card_zoom_open: false,
            card_properties: None,
            view: View::Collection,
            collection_gallery: GalleryState::default(),
            album_gallery: GalleryState::default(),
            faction_labels: HashMap::new(),
            storage_locations: StorageLocations::default(),
            loading: false,
            refresh_review: None,
            notice,
            detail: String::new(),
            detail_finish: String::new(),
            detail_language: String::new(),
            detail_from_collection: false,
            detail_back: View::Album,
            detail_note: None,
            detail_panel: DetailPanel::Closed,
            show_all_related_printings: false,
            draft_query: String::new(),
            candidates: vec![],
            draft_lang,
            custom_lang: String::new(),
            draft_finish: "nonfoil".into(),
            draft: vec![],
            draft_discard: None,
            prices_on,
            prices_loading: false,
            price_lookup: None,
            prices,
            addresses: vec![],
            address: None,
            pairing_busy: false,
            pairing: None,
            scanner_listener: None,
            appearance,
            infinite_scroll,
            settings,
            system_dark,
        };
        app.reload_inventory();
        let initial = Task::batch([
            start_mcp.map(Message::Settings),
            app.load_art(),
            app.schedule_prices(),
            app.backfill_gallery_metadata(),
            app.backfill_set_catalogs(),
            if app.copies.is_empty() {
                Self::focus_card_search()
            } else {
                Task::none()
            },
        ]);
        (app, initial)
    }

    fn theme(&self) -> Theme {
        let (background, text, primary) = if self.appearance.dark(self.system_dark) {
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
        let tick = if self.view == View::Pair || self.prices_on {
            iced::time::every(Duration::from_secs(if self.view == View::Pair {
                1
            } else {
                60
            }))
            .map(|_| Message::Tick)
        } else {
            Subscription::none()
        };
        let inventory = if self.db.is_some() {
            iced::time::every(Duration::from_secs(2)).map(|_| Message::CheckInventory)
        } else {
            Subscription::none()
        };
        let sharing = if self.view == View::Settings {
            self.settings.sharing.subscription().map(|action| {
                Message::Settings(desktop_settings::Action::CollectionSharing(action))
            })
        } else {
            Subscription::none()
        };
        Subscription::batch([tick, inventory, sharing])
    }

    fn reload_inventory(&mut self) -> bool {
        self.refresh_inventory(None, None)
    }

    fn reload_copies(&mut self) -> bool {
        self.refresh_inventory(self.data_version, None)
    }

    fn ensure_full_set(&mut self, code: &str) -> bool {
        !self.deferred_sets.contains(code) || self.reload_set(code)
    }

    fn reload_set(&mut self, code: &str) -> bool {
        self.refresh_inventory(self.data_version, Some(code))
    }

    fn refresh_inventory(
        &mut self,
        cached_version: Option<i64>,
        changed_set: Option<&str>,
    ) -> bool {
        let Some(db) = &self.db else {
            return true;
        };
        let update = if self.data_version.is_none() && self.view == View::Collection {
            db.desktop_startup()
        } else {
            db.desktop_update(cached_version, changed_set)
        };
        let Ok(update) = update else {
            self.data_version = None;
            self.notice = Some("storage-error");
            return false;
        };
        self.data_version = Some(update.data_version);
        let catalogs_changed = !matches!(&update.catalogs, DesktopCatalogs::Unchanged);
        match update.catalogs {
            DesktopCatalogs::All {
                sets,
                set_numbers,
                deferred,
            } => {
                self.deferred_sets = deferred;
                self.sets = sets;
                self.set_numbers = set_numbers;
            }
            DesktopCatalogs::Updated { set, numbers } => {
                self.deferred_sets.remove(&set.catalog.code);
                if let Some(numbers) = numbers {
                    self.set_numbers.insert(set.catalog.code.clone(), numbers);
                } else {
                    self.set_numbers.remove(&set.catalog.code);
                }
                self.sets.retain(|s| s.catalog.code != set.catalog.code);
                self.sets.push(set);
                self.sets.sort_by(|a, b| {
                    a.catalog
                        .name
                        .cmp(&b.catalog.name)
                        .then(a.catalog.code.cmp(&b.catalog.code))
                });
            }
            DesktopCatalogs::Unchanged => {}
        }
        let inventory = update.inventory;
        fn owned_ids(copies: &[Entry]) -> HashSet<&str> {
            copies
                .iter()
                .filter(|e| e.quantity > 0)
                .map(|e| e.printing_id.as_str())
                .collect()
        }
        let new_ids = owned_ids(&inventory.copies);
        if catalogs_changed || new_ids != owned_ids(&self.copies) {
            self.owned_printings =
                OwnedPrintings::new(self.sets.iter().map(|s| &s.catalog), &inventory.copies);
            self.owned_set_codes = self
                .sets
                .iter()
                .filter(|s| {
                    !s.catalog.code.is_empty() && self.owned_printings.has_set(&s.catalog.code)
                })
                .map(|s| s.catalog.code.clone())
                .collect();
            self.owned_set_universes.clear();
            self.owned_release_years.clear();
            self.set_coverage = self
                .sets
                .iter()
                .map(|set| {
                    let c = &set.catalog;
                    let owned = self
                        .owned_printings
                        .printings(c)
                        .filter(|p| new_ids.contains(p.id.as_str()));
                    self.owned_release_years
                        .extend(owned.clone().filter_map(|p| p.release_year));
                    if self.owned_printings.has_set(&c.code) {
                        self.owned_set_universes.insert(
                            c.code.clone(),
                            owned.clone().map(universe::classify).collect(),
                        );
                    }
                    let coverage = SetCoverage::from_owned_printings(
                        c,
                        set.complete,
                        self.set_numbers.get(&c.code),
                        owned,
                    );
                    (c.code.clone(), coverage)
                })
                .collect();
        }
        self.copies = inventory.copies;
        self.decks = inventory.decks;
        self.keep_gallery_set_compatible(View::Collection);
        self.keep_gallery_set_compatible(View::Deck);
        self.latest_additions = inventory.dates;
        if catalogs_changed || self.faction_labels != inventory.factions {
            self.catalog_facets.take();
        }
        self.faction_labels = inventory.factions;
        self.storage_locations = inventory.locations;
        self.owned_relations.take();
        self.collection_summary = CollectionSummary::from_printings(
            self.sets
                .iter()
                .flat_map(|s| self.owned_printings.printings(&s.catalog)),
            &self.copies,
        );
        self.invalidate_galleries();
        self.update_album_summary();
        self.deck_after_reload();
        self.rebuild_quick_search();
        if self.view == View::Activity {
            self.refresh_activity();
        }
        true
    }

    fn update_album_summary(&mut self) {
        self.summary = self
            .selected_catalog()
            .map_or_else(CollectionSummary::default, |c| {
                let printings = self.owned_printings.printings(c);
                let ids: HashSet<_> = printings.clone().map(|p| p.id.as_str()).collect();
                let copies: Vec<_> = self
                    .copies
                    .iter()
                    .filter(|entry| ids.contains(entry.printing_id.as_str()))
                    .cloned()
                    .collect();
                CollectionSummary::from_printings(printings, &copies)
            });
    }

    fn fmt(&self, key: &str, values: &[(&str, String)]) -> String {
        let mut args = FluentArgs::new();
        for (k, v) in values {
            args.set(*k, v.clone());
        }
        self.l.format(key, Some(&args))
    }

    fn count(&self, n: u32) -> String {
        self.format_count("copy-count", n)
    }

    fn format_count(&self, key: &str, n: impl Into<u64>) -> String {
        let mut args = FluentArgs::new();
        args.set("count", n.into());
        self.l.format(key, Some(&args))
    }

    fn load_art(&mut self) -> Task<Message> {
        use card_art::{Request, Size};

        // Schedule the quick-search thumbnails first, without allowing the
        // offline palette to download any new artwork.
        let mut targets = self.quick_search_art();
        let lookup_visible = self.refresh_review.is_none()
            && match self.view {
                View::FindCard => true,
                View::Collection => self.copies.is_empty(),
                View::Album => self.selected_catalog().is_none(),
                _ => false,
            };
        targets.extend(match self.view {
            _ if lookup_visible => self
                .card_search
                .preview_printings()
                .filter_map(|(p, size)| Request::new(p, size, true))
                .collect(),
            View::Collection | View::Deck | View::Album => {
                let page = self.gallery_state(self.view).page;
                self.visible_gallery_rows(self.view, page)
                    .1
                    .into_iter()
                    .filter_map(|row| Request::new(row.printing, Size::Gallery, true))
                    .collect::<Vec<_>>()
            }
            View::Details => self
                .selected_catalog()
                .and_then(|c| c.printing(&self.detail))
                .and_then(|p| Request::new(p, Size::Original, true))
                .into_iter()
                .collect(),
            _ => vec![],
        });
        self.art.load(&self.cache, targets)
    }

    fn schedule_prices(&mut self) -> Task<Message> {
        self.schedule_price_check(store::PriceSync::Automatic)
    }

    fn schedule_price_check(&mut self, mode: store::PriceSync) -> Task<Message> {
        if !self.prices_on || self.prices_loading {
            return Task::none();
        }
        let source = self.prices.source();
        match self
            .db
            .as_mut()
            .map(|db| source.reserve(db, unix_seconds(), mode))
        {
            Some(Ok(true)) => {
                self.prices_loading = true;
                let path = self.db_path.clone();
                Task::perform(
                    async move {
                        source
                            .refresh(path)
                            .await
                            .map_err(|error| error.to_string())
                    },
                    move |result| Message::Prices(source, result),
                )
            }
            Some(Err(_)) => {
                self.notice = Some("storage-error");
                Task::none()
            }
            _ => Task::none(),
        }
    }

    fn refresh_detail_price(&mut self) -> Task<Message> {
        let Some((_, printing)) = self.detail_printing() else {
            return Task::none();
        };
        if self.view != View::Details
            || !self.can_refresh_card_price(printing)
            || self.price_lookup.is_some()
        {
            return Task::none();
        }
        let printing = printing.clone();
        self.detail_panel = DetailPanel::Closed;
        if self.prices.source() == PriceSource::Scryfall || printing.marketplace_id.is_some() {
            return self.refresh_guide_for_detail();
        }
        self.price_lookup = Some(printing.id.clone());
        self.notice = Some("price-loading");
        Task::perform(
            async move {
                let result = sources::resolve_marketplace_product(&printing)
                    .await
                    .map_err(|error| error.to_string());
                (printing.set, printing.id, result)
            },
            |(set, id, result)| Message::CardPriceProduct(set, id, result),
        )
    }

    fn refresh_guide_for_detail(&mut self) -> Task<Message> {
        self.notice = None;
        let task = self.schedule_price_check(store::PriceSync::Manual);
        if self.notice.is_none() {
            if self.prices_loading {
                self.notice = Some("price-loading");
            } else if let Some(Ok(prices)) = self
                .db
                .as_ref()
                .map(|db| db.provider_prices(self.prices.source()))
            {
                self.replace_prices(prices);
                self.notice = Some("price-refresh-throttled");
            } else {
                self.notice = Some("storage-error");
            }
        }
        task
    }

    fn replace_prices(&mut self, prices: SavedPrices) {
        self.prices = prices;
        if self.view == View::Activity {
            self.refresh_activity();
        }
        for view in [View::Collection, View::Album, View::Deck] {
            let gallery = self.gallery_state_mut(view);
            if gallery.sort.by_price() {
                gallery.invalidate();
            }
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
            .selected_catalog()
            .map(|c| {
                c.candidates(&self.draft_query, &lang)
                    .into_iter()
                    .take(40)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
    }

    fn find_set<'a>(sets: &'a [SavedSet], code: &str) -> Option<&'a SavedSet> {
        sets.iter().find(|set| set.catalog.code == code)
    }

    fn selected_catalog(&self) -> Option<&Catalog> {
        Self::find_set(&self.sets, self.selected_set.as_deref()?).map(|set| &set.catalog)
    }

    fn select_set(&mut self, code: &str) -> bool {
        if Self::find_set(&self.sets, code).is_none() {
            return false;
        }
        self.selected_set = Some(code.into());
        self.album_gallery.reset_filters();
        self.update_album_summary();
        true
    }

    fn album_complete(&self) -> bool {
        self.selected_set
            .as_deref()
            .and_then(|code| Self::find_set(&self.sets, code))
            .is_some_and(|set| set.complete)
    }

    fn fetch_set(code: String, completed: fn(Result<Catalog, String>) -> Message) -> Task<Message> {
        Task::perform(
            async move {
                sources::fetch_catalog(code)
                    .await
                    .map_err(|e| e.to_string())
            },
            completed,
        )
    }

    fn backfill_set_catalogs(&mut self) -> Task<Message> {
        if self.db.is_none()
            || self.set_catalog_pending.is_some()
            || self
                .set_catalog_retry_at
                .is_some_and(|retry| retry > Instant::now())
        {
            return Task::none();
        }
        let Some(set) = self
            .sets
            .iter()
            .filter(|set| {
                !set.complete
                    && !set.catalog.code.is_empty()
                    && self.owned_set_codes.contains(&set.catalog.code)
                    && !self.unavailable_set_catalogs.contains(&set.catalog.code)
            })
            .min_by_key(|set| {
                self.view != View::Album || self.selected_set.as_ref() != Some(&set.catalog.code)
            })
        else {
            return Task::none();
        };
        let code = set.catalog.code.clone();
        self.set_catalog_pending = Some(code.clone());
        Task::perform(
            async move {
                let result = sources::fetch_catalog_if_available(code.clone())
                    .await
                    .map_err(|error| error.to_string());
                (code, result)
            },
            |(code, result)| Message::SetCatalogFetched(code, result),
        )
    }

    fn fetch_missing_set_year(&self, code: &str) -> Task<Message> {
        if self
            .sets
            .iter()
            .any(|set| set.catalog.code == code && set.catalog.release_year.is_none())
        {
            let code = code.to_owned();
            Task::perform(
                sources::fetch_gallery_metadata(vec![], vec![code]),
                Message::GalleryMetadataFetched,
            )
        } else {
            Task::none()
        }
    }

    fn missing_gallery_metadata(&self) -> (Vec<uuid::Uuid>, Vec<String>) {
        let owned: HashSet<_> = self
            .copies
            .iter()
            .filter(|copy| copy.quantity > 0)
            .map(|copy| copy.printing_id.as_str())
            .collect();
        let mut ids = Vec::new();
        let mut years = Vec::new();
        for catalog in self.sets.iter().map(|set| &set.catalog) {
            let mut owned_paper = catalog
                .printings
                .iter()
                .filter_map(|p| {
                    if p.is_manual() || !owned.contains(p.id.as_str()) {
                        return None;
                    }
                    Some((p, uuid::Uuid::parse_str(&p.id).ok()?))
                })
                .peekable();
            if catalog.release_year.is_none() && owned_paper.peek().is_some() {
                years.push(catalog.code.clone());
            }
            ids.extend(owned_paper.filter_map(|(p, id)| {
                let missing_stats = p.classification.faces.as_deref().map_or_else(
                    || p.card_types.contains(&CardType::Creature),
                    |faces| faces.iter().any(ClassifiedFace::missing_combat_stats),
                );
                (p.mana_costs.is_none()
                    || p.token_status().is_none()
                    || p.related_parts.is_none()
                    || missing_stats)
                    .then_some(id)
            }));
        }
        (ids, years)
    }

    fn backfill_gallery_metadata(&self) -> Task<Message> {
        let (ids, sets) = self.missing_gallery_metadata();
        if ids.is_empty() && sets.is_empty() {
            return Task::none();
        }
        Task::perform(
            sources::fetch_gallery_metadata(ids, sets),
            Message::GalleryMetadataFetched,
        )
    }

    fn finish_refresh(
        &mut self,
        fetched: Catalog,
        reviewed: Option<&[DetailConflict]>,
    ) -> Task<Message> {
        let result = self.db.as_mut().map(|db| match reviewed {
            Some(conflicts) => db.replace_card_details(&fetched, conflicts),
            None => db.refresh_card_details(&fetched),
        });
        match result {
            Some(Ok(DetailRefresh {
                changed, conflicts, ..
            })) => {
                self.notice = None;
                if changed && !self.reload_set(&fetched.code) {
                    self.notice = Some("filter-refresh-error");
                } else if conflicts.is_empty() {
                    self.notice = Some(if changed {
                        "filter-refresh-done"
                    } else {
                        "filter-refresh-current"
                    });
                }
                if !conflicts.is_empty() {
                    self.refresh_review = Some(RefreshReview { fetched, conflicts });
                }
                if changed {
                    return self.load_art();
                }
            }
            Some(Err(error)) => {
                eprintln!("Card details refresh: {error}");
                self.notice = Some("filter-refresh-error");
            }
            None => self.notice = Some("filter-refresh-error"),
        }
        Task::none()
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            #[cfg(target_os = "linux")]
            Message::ActivateLink(uri) => {
                let focus = iced::window::latest().and_then(|id| {
                    Task::batch([
                        iced::window::gain_focus(id),
                        iced::window::request_user_attention(
                            id,
                            Some(iced::window::UserAttention::Informational),
                        ),
                    ])
                });
                let link = if uri.is_empty() {
                    Task::none()
                } else {
                    self.open_link(&uri)
                };
                return Task::batch([focus, link]);
            }
            Message::Card(action) => return self.update_card_search(action),
            Message::Activity(action) => return self.update_activity(action),
            Message::QuickSearch(action) => {
                if matches!(action, quick_search_view::Action::Toggle) {
                    self.card_properties = None;
                }
                return self.update_quick_search(action);
            }
            Message::CardProperties(action) => return self.update_card_properties(action),
            Message::Manual(action) => return self.update_manual_card(action),
            Message::Deck(action) => return self.update_deck(action),
            Message::SetQuery(value) => {
                self.set_query = value;
                return self.restart_set_list();
            }
            Message::SetUniverse(choice) => {
                self.set_universe = choice.key;
                return self.restart_set_list();
            }
            Message::SetSort(choice) => {
                self.set_sort = choice.key;
                return self.restart_set_list();
            }
            Message::SetCatalogFetched(code, result) => {
                if self.set_catalog_pending.as_ref() != Some(&code) {
                    return Task::none();
                }
                self.set_catalog_pending = None;
                let cached = match result {
                    Ok(Some(catalog)) => {
                        let cached = self
                            .db
                            .as_mut()
                            .map_or(Ok(false), |db| db.complete_owned_set(catalog))
                            .map_err(|error| error.to_string());
                        match &cached {
                            Ok(true) => {
                                self.reload_set(&code);
                            }
                            Ok(false) => {
                                self.reload_copies();
                            }
                            Err(_) => {}
                        }
                        cached
                    }
                    Ok(None) => {
                        self.unavailable_set_catalogs.insert(code);
                        Ok(false)
                    }
                    Err(error) => Err(error),
                };
                match cached {
                    Ok(true) => {
                        return Task::batch([self.load_art(), self.backfill_set_catalogs()]);
                    }
                    Ok(false) => return self.backfill_set_catalogs(),
                    Err(error) => {
                        eprintln!("Set reference lookup: {error}");
                        self.set_catalog_retry_at = Some(Instant::now() + Duration::from_secs(300));
                    }
                }
            }
            Message::InspectRelated(uri) if self.view == View::Details => {
                // These links were rendered from the current collection snapshot.
                let Some(link) = self.checked_link(&uri) else {
                    return Task::none();
                };
                return self.follow_link(link);
            }
            Message::InspectRelated(_) => {}
            Message::ToggleRelatedPrintings => {
                if self.view == View::Details {
                    self.show_all_related_printings = !self.show_all_related_printings;
                }
            }
            Message::OpenSavedSet(code) => {
                if !self.loading && self.ensure_full_set(&code) && self.select_set(&code) {
                    self.view = View::Album;
                    self.notice = None;
                    let year = if self.album_complete() {
                        self.fetch_missing_set_year(&code)
                    } else {
                        Task::none()
                    };
                    return Task::batch([year, self.load_art(), self.backfill_set_catalogs()]);
                }
            }
            Message::GalleryMetadataFetched(fields) => {
                if self
                    .db
                    .as_mut()
                    .is_some_and(|db| db.fill_gallery_metadata(fields).unwrap_or_default())
                    && self.reload_inventory()
                {
                    return self.load_art();
                }
            }
            Message::RefreshCardDetails(printing_id) => {
                let Some(catalog) = self.selected_catalog() else {
                    return Task::none();
                };
                if self.loading || self.db.is_none() || self.refresh_review.is_some() {
                    return Task::none();
                }
                let refresh = if printing_id.is_none() && self.album_complete() {
                    Self::fetch_set(catalog.code.clone(), Message::CardDetailsRefreshed)
                } else {
                    let cached = if let Some(id) = printing_id {
                        Catalog {
                            code: catalog.code.clone(),
                            name: catalog.name.clone(),
                            release_year: catalog.release_year,
                            printings: catalog
                                .printing(&id.to_string())
                                .cloned()
                                .into_iter()
                                .collect(),
                        }
                    } else {
                        catalog.clone()
                    };
                    Task::perform(
                        async move {
                            sources::fetch_cached_details(cached, printing_id)
                                .await
                                .map_err(|e| e.to_string())
                        },
                        Message::CardDetailsRefreshed,
                    )
                };
                self.loading = true;
                self.notice = Some("filter-refreshing");
                return refresh;
            }
            Message::CardDetailsRefreshed(result) => {
                self.loading = false;
                match result {
                    Ok(fetched) => return self.finish_refresh(fetched, None),
                    Err(e) => {
                        eprintln!("Card details refresh: {e}");
                        self.notice = Some("filter-refresh-error");
                    }
                }
            }
            Message::KeepSavedDetails => {
                if self.refresh_review.take().is_some() {
                    self.notice = Some("filter-refresh-kept");
                }
            }
            Message::ReplaceSavedDetails => {
                if let Some(RefreshReview { fetched, conflicts }) = self.refresh_review.take() {
                    return self.finish_refresh(fetched, Some(&conflicts));
                }
            }
            Message::OpenProject => {
                if self.notice == Some("about-github-open-failed") {
                    self.notice = None;
                }
                return Task::perform(
                    async {
                        tokio::task::spawn_blocking(about_view::open_project)
                            .await
                            .unwrap_or(false)
                    },
                    Message::ProjectLinkFinished,
                );
            }
            Message::ProjectLinkFinished(opened) => {
                if !opened && self.view == View::About {
                    self.notice = Some("about-github-open-failed");
                }
            }
            Message::CollectionHome => {
                if self.view == View::Draft && !self.draft.is_empty() {
                    self.draft_discard = Some(DraftExit::CollectionHome);
                    return Task::none();
                }
                self.collection_gallery.reset_filters();
                return Task::batch([
                    self.update(Message::View(View::Collection)),
                    Self::scroll_gallery_to_top(),
                ]);
            }
            Message::View(view) => {
                if self.view == View::Draft && view != View::Draft && !self.draft.is_empty() {
                    self.draft_discard = Some(DraftExit::Album);
                    return Task::none();
                }
                // Gallery snapshots only include numbers needed for display.
                if matches!(view, View::Draft | View::Pair)
                    && let Some(code) = self.selected_set.clone()
                    && !self.ensure_full_set(&code)
                {
                    return Task::none();
                }
                if self.view == View::Pair && view != View::Pair {
                    self.pairing = None;
                    self.scanner_listener = None;
                    self.pairing_busy = false;
                }
                let previous = self.view;
                if !matches!(view, View::FindCard | View::Manual | View::Draft) {
                    self.reset_deck_add_target();
                }
                if view == View::Decks {
                    let _ = self.update_deck(decks_view::Action::CancelEdit);
                }
                self.view = view;
                self.card_zoom_open = false;
                self.card_properties = None;
                self.notice = None;
                if view != View::Details {
                    self.detail_panel = DetailPanel::Closed;
                }
                if view == View::Activity {
                    if previous != View::Activity {
                        self.activity = activity_view::Activity::default();
                    }
                    self.refresh_activity();
                }
                if view == View::Manual {
                    self.manual_back = if previous == View::FindCard {
                        previous
                    } else {
                        View::Collection
                    };
                    return Self::focus_manual_card();
                }
                if view == View::FindCard || (view == View::Collection && self.copies.is_empty()) {
                    return Self::focus_card_search();
                }
                if view == View::Draft {
                    return iced::widget::operation::focus(QUERY_ID);
                }
                if view == View::Pair {
                    self.addresses = self
                        .settings
                        .sharing
                        .server()
                        .map_or_else(receive::private_addresses, |server| vec![server.address()])
                        .into_iter()
                        .map(|a| a.to_string())
                        .collect();
                    self.address = self.addresses.first().cloned();
                }
                return self.load_art();
            }
            Message::Search(s) => {
                return self.apply_gallery_filter(|f| f.query = s);
            }
            Message::OracleText(phrase) => {
                return self.apply_gallery_filter(|f| f.oracle_text = phrase);
            }
            Message::Rarity(choice) => {
                return self.apply_gallery_filter(|f| RarityChoice::Rarity(choice.key).apply(f));
            }
            Message::Tokens => {
                return self.apply_gallery_filter(|f| RarityChoice::Tokens.apply(f));
            }
            Message::CardType(choice) => {
                return self.apply_gallery_filter(|f| f.card_type = choice.key);
            }
            Message::CardColor(choice) => {
                return self.apply_gallery_filter(|f| f.color = choice.key);
            }
            Message::Faction(choice) => {
                return self.apply_gallery_filter(|f| f.faction = choice.key);
            }
            Message::GalleryLanguage(choice) => {
                return self.apply_gallery_filter(|f| f.language = choice.key);
            }
            Message::GalleryYear(choice) => {
                return self.apply_gallery_filter(|f| f.release_year = choice.key);
            }
            Message::GalleryUniverse(choice) => {
                self.gallery_state_mut(self.view).filters.universe = choice.key;
                self.keep_gallery_set_compatible(self.view);
                return self.restart_gallery();
            }
            Message::SummaryFilter(filter) => {
                return self.apply_gallery_filter(|f| filter.toggle(f));
            }
            Message::BrowseArtist(name) if self.view == View::Details => {
                self.view = self.detail_back;
                self.detail_panel = DetailPanel::Closed;
                self.notice = None;
                self.gallery_state_mut(self.view).set = None;
                return self.apply_gallery_filter(|f| {
                    *f = Filters {
                        scope: f.scope,
                        artist: Some(normalize(&name)),
                        ..Filters::default()
                    };
                });
            }
            Message::BrowseArtist(_) => {}
            Message::ClearArtist => return self.apply_gallery_filter(|f| f.artist = None),
            Message::CollectionSet(choice) => {
                self.gallery_state_mut(self.view).set = choice.key;
                self.keep_gallery_set_compatible(self.view);
                return self.restart_gallery();
            }
            Message::GallerySort(choice) => {
                self.gallery_state_mut(self.view).sort = choice.key;
                return self.restart_gallery();
            }
            Message::ToggleCardActions => match self.detail_panel {
                DetailPanel::Closed => self.detail_panel = DetailPanel::Actions,
                DetailPanel::Actions | DetailPanel::DeckPicker => {
                    self.detail_panel = DetailPanel::Closed;
                }
                _ => {}
            },
            Message::ToggleDetailDeckPicker => match self.detail_panel {
                DetailPanel::Actions => self.detail_panel = DetailPanel::DeckPicker,
                DetailPanel::DeckPicker => self.detail_panel = DetailPanel::Actions,
                _ => {}
            },
            Message::RefreshCardPrice => return self.refresh_detail_price(),
            Message::CardPriceProduct(set, id, result) => {
                if self.price_lookup.as_deref() != Some(&id) {
                    return Task::none();
                }
                self.price_lookup = None;
                if !self.prices_on || self.prices.source() != PriceSource::Cardmarket {
                    return Task::none();
                }
                let current = self.view == View::Details && self.detail == id;
                match result {
                    Ok(Some(product)) => {
                        match self
                            .db
                            .as_mut()
                            .map(|db| db.fill_marketplace_id(&set, &id, product))
                        {
                            Some(Ok(changed))
                                if if changed {
                                    self.reload_set(&set)
                                } else {
                                    self.reload_copies()
                                } =>
                            {
                                return if current {
                                    self.refresh_guide_for_detail()
                                } else {
                                    self.schedule_price_check(store::PriceSync::Manual)
                                };
                            }
                            _ if current => self.notice = Some("storage-error"),
                            _ => {}
                        }
                    }
                    Ok(None) if current => self.notice = Some("price-product-unmatched"),
                    Ok(None) => {}
                    Err(error) => {
                        eprintln!("Cardmarket product lookup: {error}");
                        if current {
                            self.notice = Some("price-error");
                        }
                    }
                }
            }
            Message::CloseDetailPanel => self.detail_panel = DetailPanel::Closed,
            Message::OpenStorageLocation => {
                if let Some((catalog, printing)) = self.detail_printing()
                    && !self.detail_copies(catalog, printing).is_empty()
                {
                    self.detail_panel = DetailPanel::StorageLocation(
                        self.storage_locations
                            .get(printing, &self.detail_language, &self.detail_finish)
                            .unwrap_or_default()
                            .to_owned(),
                    );
                    self.notice = None;
                    return iced::widget::operation::focus(STORAGE_LOCATION_ID);
                }
            }
            Message::EditStorageLocation(value) => {
                if let DetailPanel::StorageLocation(draft) = &mut self.detail_panel {
                    *draft = value;
                }
            }
            Message::SaveStorageLocation => {
                let DetailPanel::StorageLocation(draft) = &self.detail_panel else {
                    return Task::none();
                };
                let Some((catalog, printing)) = self.detail_printing() else {
                    return Task::none();
                };
                let (set, printing) = (catalog.code.clone(), printing.id.clone());
                if self.db.as_mut().is_some_and(|db| {
                    db.set_storage_location(
                        &set,
                        &printing,
                        &self.detail_language,
                        &self.detail_finish,
                        Some(draft),
                    )
                    .is_ok()
                }) {
                    self.detail_panel = DetailPanel::Closed;
                    self.notice = None;
                    self.reload_inventory();
                } else {
                    self.notice = Some("storage-location-save-error");
                }
            }
            Message::OpenCardNote => match self.read_detail_note() {
                Ok(note) => {
                    self.detail_panel = DetailPanel::Note(text_editor::Content::with_text(
                        note.as_deref().unwrap_or_default(),
                    ));
                    self.detail_note = note;
                    self.notice = None;
                    return iced::widget::operation::focus(NOTE_ID);
                }
                Err(_) => {
                    self.detail_panel = DetailPanel::Closed;
                    self.notice = Some("note-load-error");
                }
            },
            Message::EditCardNote(action) => {
                if let DetailPanel::Note(content) = &mut self.detail_panel {
                    content.perform(action);
                }
            }
            Message::SaveCardNote => {
                let DetailPanel::Note(content) = &self.detail_panel else {
                    return Task::none();
                };
                let Some((db, (c, card))) = self.db.as_ref().zip(self.detail_printing()) else {
                    self.notice = Some("note-save-error");
                    return Task::none();
                };
                match db.set_card_note(&c.code, &card.number, &self.detail_finish, &content.text())
                {
                    Ok(note) => {
                        self.detail_note = note;
                        self.detail_panel = DetailPanel::Closed;
                        self.notice = None;
                    }
                    Err(_) => self.notice = Some("note-save-error"),
                }
            }
            Message::OpenCustomFaction => {
                if let Some((c, card)) = self.detail_printing()
                    && Self::can_edit_faction(c, card)
                {
                    let label = self.custom_faction(c, card).to_owned();
                    self.detail_panel = DetailPanel::Faction(label);
                    self.notice = None;
                    return iced::widget::operation::focus(FACTION_ID);
                }
            }
            Message::FactionLabel(label) => {
                if let DetailPanel::Faction(draft) = &mut self.detail_panel {
                    *draft = label.chars().take(64).collect();
                }
            }
            Message::SaveFaction => {
                let DetailPanel::Faction(draft) = &self.detail_panel else {
                    return Task::none();
                };
                let Some((c, card)) = self.detail_printing() else {
                    return Task::none();
                };
                let (code, number) = (c.code.clone(), card.number.clone());
                let label = draft.trim();
                if self
                    .db
                    .as_ref()
                    .is_some_and(|db| db.set_faction_label(&code, &number, label).is_ok())
                {
                    let labels = self.faction_labels.entry(code).or_default();
                    if label.is_empty() {
                        labels.remove(&number);
                    } else {
                        labels.insert(number, label.into());
                    }
                    self.catalog_facets.take();
                    self.invalidate_galleries();
                    self.detail_panel = DetailPanel::Closed;
                    self.notice = Some("faction-saved");
                } else {
                    self.notice = Some("faction-save-error");
                }
            }
            Message::ClearFilters => {
                self.gallery_state_mut(self.view).set = None;
                return self.apply_gallery_filter(|f| {
                    *f = Filters {
                        scope: f.scope,
                        ..Filters::default()
                    }
                });
            }
            Message::InspectCollection(code, id, finish, language) => {
                if Self::find_set(&self.sets, &code)
                    .is_some_and(|s| s.catalog.printing(&id).is_none())
                    && !self.ensure_full_set(&code)
                {
                    return Task::none();
                }
                if self.select_set(&code) {
                    return self.update(Message::Inspect(id, finish, language));
                }
            }
            Message::Inspect(id, finish, language) => {
                return self.inspect(id, finish, language, self.view, false);
            }
            Message::StepCard(step) => return self.step_card(step),
            Message::More(View::Sets, page) => self.extend_set_list(page),
            Message::More(view, page) => return self.extend_gallery(view, page),
            Message::Art(event) => {
                self.art.complete(event);
                return self.load_art();
            }
            Message::OpenCardZoom => {
                self.card_zoom_open = self.detail_zoom_art().is_some();
            }
            Message::CloseCardZoom => self.card_zoom_open = false,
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
                let Some(p) = self.selected_catalog().and_then(|c| c.printing(&id)) else {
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
                if self.draft.is_empty() {
                    self.reset_draft();
                } else {
                    self.draft_discard = Some(DraftExit::Album);
                }
            }
            Message::KeepEditing => self.draft_discard = None,
            Message::ConfirmDiscard => {
                let go_home = matches!(self.draft_discard, Some(DraftExit::CollectionHome));
                self.reset_draft();
                if go_home {
                    return self.update(Message::CollectionHome);
                }
            }
            Message::Save => {
                if let Some(c) = self
                    .selected_set
                    .as_deref()
                    .and_then(|code| Self::find_set(&self.sets, code))
                    .map(|set| &set.catalog)
                {
                    let b = Batch {
                        id: uuid::Uuid::new_v4(),
                        set: c.code.clone(),
                        entries: self.draft.clone(),
                    };
                    let deck = self.deck_add_target();
                    if self
                        .db
                        .as_mut()
                        .is_some_and(|db| db.apply_album_batch_to(c, b, deck).is_ok())
                    {
                        self.reset_draft();
                        self.reload_copies();
                        self.album_gallery.filters.query.clear();
                        self.album_gallery.invalidate();
                        self.notice = Some("batch-saved");
                        return self.load_art();
                    }
                }
                self.notice = Some("batch-error");
            }
            Message::CopyQty(e, plus) => {
                if self
                    .db
                    .as_mut()
                    .is_none_or(|db| db.adjust_quantity(&e, plus).is_err())
                {
                    self.notice = Some("storage-error");
                }
                if self.reload_copies()
                    && !plus
                    && self.view == View::Details
                    && self
                        .detail_printing()
                        .is_some_and(|(c, p)| self.detail_copies(c, p).is_empty())
                {
                    return self.update(Message::View(self.detail_back));
                }
            }
            Message::SetAppearance(appearance) => {
                if self.appearance != appearance {
                    let was_dark = self.appearance.dark(self.system_dark);
                    self.appearance = appearance;
                    let dark = appearance.dark(self.system_dark);
                    if was_dark != dark {
                        self.summary_icons = Icons::new(dark, &CARD_TYPES, &RARITIES);
                    }
                    if self.db.as_ref().is_none_or(|db| {
                        db.set_setting(APPEARANCE_SETTING, appearance.key())
                            .is_err()
                    }) {
                        self.notice = Some("theme-save-error");
                    } else if self.notice == Some("theme-save-error") {
                        self.notice = None;
                    }
                }
            }
            Message::SetUiLanguage(language) => {
                if self.l.ui_language() != language {
                    if self.db.as_ref().is_some_and(|db| {
                        db.set_setting(UI_LANGUAGE_SETTING, language.code()).is_ok()
                    }) {
                        self.l = I18n::new(language);
                        self.rebuild_quick_search();
                        if self.notice == Some("ui-language-save-error") {
                            self.notice = None;
                        }
                    } else {
                        self.notice = Some("ui-language-save-error");
                    }
                }
            }
            Message::StepFontSize(increase) => {
                if let Some(size) = self.font.step(increase) {
                    return self.update(Message::SetFontSize(size));
                }
            }
            Message::SetFontSize(size) => {
                if self.font != size {
                    if self.db.as_ref().is_some_and(|db| {
                        db.set_setting(FONT_SIZE_SETTING, &size.base().to_string())
                            .is_ok()
                    }) {
                        self.font = size;
                        if self.notice == Some("font-size-save-error") {
                            self.notice = None;
                        }
                    } else {
                        self.notice = Some("font-size-save-error");
                    }
                }
            }
            Message::SetInfiniteScroll(enabled) => {
                if self.db.as_ref().is_some_and(|db| {
                    db.set_setting(INFINITE_SCROLL_SETTING, if enabled { "on" } else { "off" })
                        .is_ok()
                }) {
                    self.infinite_scroll = enabled;
                    if self.notice == Some("infinite-scroll-save-error") {
                        self.notice = None;
                    }
                } else {
                    self.notice = Some("infinite-scroll-save-error");
                }
            }
            Message::Settings(action) => {
                let collection_changed = matches!(
                    action,
                    desktop_settings::Action::TransferDone(
                        desktop_settings::Direction::Import,
                        Ok(Some(_))
                    ) | desktop_settings::Action::BackupDone(
                        desktop_settings::Direction::Import,
                        Ok(Some(()))
                    )
                );
                let task = self
                    .settings
                    .update(action, &self.l, self.db.as_ref(), &self.db_path)
                    .map(Message::Settings);
                if collection_changed && self.reload_inventory() {
                    return Task::batch([task, self.load_art(), self.backfill_set_catalogs()]);
                }
                return task;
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
            Message::SetPriceSource(source) => {
                if source == self.prices.source() {
                    return Task::none();
                }
                if let Some(Ok(prices)) = self.db.as_ref().map(|db| {
                    let prices = db.provider_prices(source)?;
                    db.set_price_source(source)?;
                    Ok::<_, anyhow::Error>(prices)
                }) {
                    self.replace_prices(prices);
                    self.price_lookup = None;
                    self.notice = None;
                    return Task::batch([self.schedule_prices(), self.load_art()]);
                }
                self.notice = Some("storage-error");
            }
            Message::Prices(source, result) => {
                self.prices_loading = false;
                if !self.prices_on {
                    return Task::none();
                }
                if source != self.prices.source() {
                    return self.schedule_prices();
                }
                match result {
                    Ok(Some(PriceCheck::Saved { prices, changed })) => {
                        self.replace_prices(prices);
                        if self.price_lookup.is_none() || self.notice != Some("price-loading") {
                            self.notice = Some(
                                if self.view == View::Details
                                    && self.notice == Some("price-loading")
                                    && self
                                        .detail_printing()
                                        .is_some_and(|(_, p)| self.detail_price(p).is_none())
                                {
                                    "printing-price-unavailable"
                                } else if changed {
                                    "price-success"
                                } else {
                                    "price-refresh-current"
                                },
                            );
                        }
                        if changed
                            && matches!(self.view, View::Collection | View::Album | View::Deck)
                            && self.gallery_state(self.view).sort.by_price()
                        {
                            return self.load_art();
                        }
                    }
                    Ok(Some(PriceCheck::RetryLater)) => {
                        self.notice = Some("price-refresh-throttled")
                    }
                    Ok(None) => {}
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
                    self.reload_copies();
                    self.notice = Some("android-received");
                }
                if self.pairing.as_ref().is_some_and(|s| s.expired()) {
                    self.pairing = None;
                    self.scanner_listener = None;
                    self.notice = Some("pair-ended");
                }
                return self.schedule_prices();
            }
            Message::CheckInventory => {
                if let Some(version) = self.db.as_ref().and_then(|db| db.data_version().ok())
                    && self.data_version != Some(version)
                    && self.reload_copies()
                {
                    return Task::batch([self.load_art(), self.backfill_set_catalogs()]);
                }
                return self.backfill_set_catalogs();
            }
            Message::Address(a) => self.address = Some(a),
            Message::StartPair => {
                if self.view != View::Pair
                    || self.pairing_busy
                    || self.pairing.is_some()
                    || !self.settings.sharing.has_devices()
                {
                    return Task::none();
                }
                let Some(ip) = self.address.as_deref().and_then(|s| s.parse().ok()) else {
                    self.notice = Some("pair-unavailable");
                    return Task::none();
                };
                if let Some(catalog) = self.selected_catalog().cloned()
                    && self.album_complete()
                {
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
                    Ok(session) if self.selected_set.as_ref() == Some(&session.set) => {
                        match self.offer_scanner(session) {
                            Ok(task) => return task,
                            Err(error) => eprintln!("Scanner listener: {error:#}"),
                        }
                    }
                    Ok(_) => return Task::none(),
                    Err(error) => eprintln!("LAN receive: {error}"),
                }
                self.notice = Some("pair-unavailable");
            }
            Message::ScannerListenerEnded(id) => {
                if self
                    .scanner_listener
                    .as_ref()
                    .is_some_and(|server| server.id == id)
                {
                    self.scanner_listener = None;
                    self.pairing = None;
                    self.notice = Some("pair-ended");
                }
            }
            Message::StopPair => {
                self.pairing = None;
                self.scanner_listener = None;
                self.reload_copies();
            }
        }
        Task::none()
    }

    fn navigation_busy(&self) -> bool {
        self.loading
            || matches!(
                self.view,
                View::Draft | View::Manual | View::FindCard | View::Pair
            )
            || matches!(
                self.detail_panel,
                DetailPanel::Note(_) | DetailPanel::Faction(_) | DetailPanel::StorageLocation(_)
            )
            || self.refresh_review.is_some()
            || self.deck_edit_open()
    }

    fn inspect(
        &mut self,
        id: String,
        finish: String,
        language: String,
        back: View,
        from_collection: bool,
    ) -> Task<Message> {
        self.detail = id;
        self.detail_finish = finish;
        self.detail_language = language;
        self.detail_from_collection = from_collection;
        self.detail_back = back;
        self.view = View::Details;
        self.card_zoom_open = false;
        self.detail_panel = DetailPanel::Closed;
        self.show_all_related_printings = false;
        match self.read_detail_note() {
            Ok(note) => {
                self.detail_note = note;
                self.notice = None;
            }
            Err(_) => {
                self.detail_note = None;
                self.notice = Some("note-load-error");
            }
        }
        self.load_art()
    }

    fn can_step_details(&self) -> bool {
        self.view == View::Details
            && !self.card_zoom_open
            && !self.quick_search.is_open()
            && matches!(self.detail_panel, DetailPanel::Closed)
            && !self.navigation_busy()
    }

    fn detail_neighbors(&self) -> Option<(Option<&GalleryPosition>, Option<&GalleryPosition>)> {
        let (catalog, printing) = self.detail_printing()?;
        let rows = self.projected_gallery(self.detail_back)?;
        let set = self
            .sets
            .iter()
            .position(|set| set.catalog.code == catalog.code)?;
        // A linked variant can use a different representative from the gallery.
        let index = rows.iter().position(|row| {
            row.set == set
                && row.finish == self.detail_finish
                && row.language == self.detail_language
                && catalog
                    .printings
                    .get(row.printing)
                    .is_some_and(|p| p.number == printing.number)
        })?;
        Some((
            index.checked_sub(1).and_then(|i| rows.get(i)),
            rows.get(index + 1),
        ))
    }

    fn step_card(&mut self, step: CardStep) -> Task<Message> {
        if !self.can_step_details() {
            return Task::none();
        }
        let Some(row) = self
            .detail_neighbors()
            .and_then(|(previous, next)| match step {
                CardStep::Previous => previous,
                CardStep::Next => next,
            })
        else {
            return Task::none();
        };
        let Some(catalog) = self.sets.get(row.set).map(|set| &set.catalog) else {
            return Task::none();
        };
        let Some(printing) = catalog.printings.get(row.printing) else {
            return Task::none();
        };
        let (id, finish, language) = (
            printing.id.clone(),
            row.finish.clone(),
            row.language.clone(),
        );
        if self.selected_set.as_deref() != Some(&catalog.code) {
            self.selected_set = Some(catalog.code.clone());
            self.album_gallery.invalidate();
            self.update_album_summary();
        }
        Task::batch([
            self.inspect(id, finish, language, self.detail_back, false),
            iced::widget::operation::snap_to(
                DETAIL_SCROLL_ID,
                iced::widget::operation::RelativeOffset::START,
            ),
        ])
    }

    fn checked_link(&mut self, uri: &str) -> Option<DeepLink> {
        let Some(link) = DeepLink::parse(uri) else {
            self.notice = Some("link-invalid");
            return None;
        };
        if self.navigation_busy() {
            self.notice = Some("link-busy");
            return None;
        }
        Some(link)
    }

    fn open_link(&mut self, uri: &str) -> Task<Message> {
        let Some(link) = self.checked_link(uri) else {
            return Task::none();
        };
        if self.db.is_none() {
            self.notice = Some("storage-error");
            return Task::none();
        }
        if !self.reload_copies() {
            return Task::none();
        }
        self.follow_link(link)
    }

    fn follow_link(&mut self, link: DeepLink) -> Task<Message> {
        match link {
            DeepLink::Set(code) => {
                if self.sets.iter().any(|set| set.catalog.code == code) {
                    return self.update(Message::OpenSavedSet(code));
                }
            }
            DeepLink::Card {
                set,
                number,
                finish,
            } => {
                // Older finish-only links remain valid. Prefer the English
                // copy when present and open one owned variant, never a mix.
                let owned = Self::find_set(&self.sets, &set)
                    .and_then(|saved| {
                        owned_variants(&saved.catalog, &number, &self.copies)
                            .into_iter()
                            .filter(|row| row.finish.key() == finish)
                            .min_by_key(|row| row.language != "en")
                    })
                    .map(|row| (row.printing.id.clone(), row.language.to_owned()));
                if let Some((id, language)) = owned
                    && self.select_set(&set)
                {
                    return self.inspect(id, finish, language, View::Album, true);
                }
            }
            DeepLink::Variant {
                set,
                number,
                finish,
                language,
            } => {
                let id = Self::find_set(&self.sets, &set)
                    .and_then(|saved| {
                        owned_variants(&saved.catalog, &number, &self.copies)
                            .into_iter()
                            .find(|row| row.finish == finish && row.language == language)
                    })
                    .map(|row| row.printing.id.clone());
                if let Some(id) = id {
                    if self.view == View::Details && self.selected_set.as_deref() == Some(&set) {
                        return self.inspect(
                            id,
                            finish.key().into(),
                            language,
                            self.detail_back,
                            true,
                        );
                    }
                    if self.select_set(&set) {
                        return self.inspect(id, finish.key().into(), language, View::Album, true);
                    }
                }
            }
        }
        self.notice = Some("link-not-found");
        Task::none()
    }

    fn reset_draft(&mut self) {
        self.reset_deck_add_target();
        self.draft.clear();
        self.draft_query.clear();
        self.candidates.clear();
        self.draft_discard = None;
        self.view = View::Album;
        self.notice = None;
    }

    fn action(&self, key: &str, msg: Message) -> iced::widget::Button<'_, Message> {
        button(self.font.at(14.0, self.l.t(key)))
            .on_press(msg)
            .padding([9, 14])
    }

    fn quiet(&self, key: &str, msg: Message) -> iced::widget::Button<'_, Message> {
        self.action(key, msg).style(button::text)
    }

    fn active_section(&self) -> View {
        match if self.view == View::Details {
            self.detail_back
        } else {
            self.view
        } {
            View::Sets | View::Album | View::Draft | View::Pair => View::Sets,
            View::Decks | View::Deck => View::Decks,
            View::FindCard | View::Manual if self.adding_from_deck() => View::Decks,
            View::About | View::AboutLicenses => View::About,
            View::Settings => View::Settings,
            View::Activity => View::Activity,
            _ => View::Collection,
        }
    }

    fn nav_tab(&self, key: &str, section: View, active: View) -> Element<'_, Message> {
        // Reserve the same space in every tab so switching sections doesn't move the labels.
        let label = container(self.font.at(14.0, self.l.t(key))).padding(iced::padding::bottom(5));
        let mut content = stack![label];
        if section == active {
            let underline = rule::horizontal(2).style(|theme: &Theme| rule::Style {
                color: theme.palette().primary,
                radius: 1.0.into(),
                fill_mode: rule::FillMode::Full,
                snap: true,
            });
            content = content.push(
                container(underline)
                    .width(Length::Fill)
                    .align_bottom(Length::Fill),
            );
        }
        button(content)
            .padding(iced::Padding {
                top: 9.0,
                bottom: 4.0,
                left: 14.0,
                right: 14.0,
            })
            .style(button::text)
            .on_press(Message::View(section))
            .into()
    }

    fn theme_button(&self) -> Element<'_, Message> {
        let (icon, label, next) = if self.appearance.dark(self.system_dark) {
            (Badge::Sun, "theme-switch-light", Appearance::Light)
        } else {
            (Badge::Moon, "theme-switch-dark", Appearance::Dark)
        };
        tooltip(
            button(image(self.summary_icons.get(icon)).width(18).height(18))
                .style(button::text)
                .padding(8)
                .on_press(Message::SetAppearance(next)),
            self.font.at(13.0, self.l.t(label)),
            tooltip::Position::Bottom,
        )
        .gap(5)
        .padding(7)
        .delay(Duration::from_millis(220))
        .style(container::bordered_box)
        .into()
    }

    fn header(&self) -> Element<'_, Message> {
        let active = self.active_section();
        let home = tooltip(
            button(
                row![
                    brand::header_logo(),
                    self.font
                        .at(24.0, self.l.t("app-name"))
                        .font(brand::TITLE_FONT)
                ]
                .spacing(9)
                .align_y(Alignment::Center),
            )
            .padding(0)
            .style(button::text)
            .on_press(Message::CollectionHome),
            self.font.at(13.0, self.l.t("collection-home")),
            tooltip::Position::Bottom,
        )
        .gap(5)
        .padding(7)
        .delay(Duration::from_millis(300))
        .style(container::bordered_box);
        row![
            home,
            space().width(Length::Fill),
            self.nav_tab("collection", View::Collection, active),
            self.nav_tab("sets", View::Sets, active),
            self.nav_tab("decks", View::Decks, active),
            self.nav_tab("activity", View::Activity, active),
            self.nav_tab("settings", View::Settings, active),
            self.nav_tab("about", View::About, active),
            self.theme_button(),
        ]
        .align_y(Alignment::Center)
        .spacing(8)
        .into()
    }

    fn desktop_view(&self) -> Element<'_, Message> {
        use desktop_shortcuts::Modal;

        let overlay = self
            .quick_search_overlay()
            .map(|view| (Modal::QuickSearch, view))
            .or_else(|| self.card_zoom_overlay().map(|view| (Modal::CardZoom, view)))
            .or_else(|| {
                self.card_properties_overlay()
                    .map(|view| (Modal::CardProperties, view))
            });
        desktop_shortcuts::wrap(self.view(), overlay, self.can_step_details())
    }

    fn view(&self) -> Element<'_, Message> {
        if let Some(review) = &self.refresh_review {
            return self.refresh_review_view(review);
        }
        let body = match self.view {
            View::Collection => self.collection(),
            View::Activity => self.activity_view(),
            View::FindCard => self.card_search_view(false),
            View::Manual => self.manual_card_view(),
            View::Sets => self.sets_view(),
            View::Decks => self.decks_view(),
            View::Deck => self
                .active_deck()
                .map_or_else(|| self.decks_view(), |deck| self.owned_gallery(Some(deck))),
            View::Album => match self.selected_catalog() {
                Some(catalog) => self.album(catalog),
                None => self.welcome(),
            },
            View::Draft => self.draft(),
            View::Settings => self.settings(),
            View::About => {
                about_view::overview(&self.l, self.font, self.appearance.dark(self.system_dark))
            }
            View::AboutLicenses => about_view::licenses(&self.l, self.font),
            View::Pair => self.pair_view(),
            View::Details => self.details(),
        };
        let notice = if self.view == View::Activity {
            None
        } else {
            self.notice_banner()
        };
        let content = column![self.header(), body]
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

    fn notice_banner(&self) -> Option<Element<'_, Message>> {
        self.notice.map(|key| {
            container(self.font.at(14.0, self.l.t(key)))
                .style(container::rounded_box)
                .padding([9, 12])
                .width(Length::Fill)
                .into()
        })
    }

    fn welcome(&self) -> Element<'_, Message> {
        self.card_search_view(true)
    }

    fn collection(&self) -> Element<'_, Message> {
        if self.copies.is_empty() {
            column![self.section_title("collection"), self.welcome()]
                .spacing(15)
                .height(Length::Fill)
                .into()
        } else {
            self.owned_gallery(None)
        }
    }

    fn owned_gallery(&self, deck: Option<&DeckContents>) -> Element<'_, Message> {
        let view = if deck.is_some() {
            View::Deck
        } else {
            View::Collection
        };
        let GalleryState {
            filters, set, page, ..
        } = self.gallery_state(view);
        let page = *page;
        let deck_ids = self.deck_gallery_ids(view);
        let catalogs = self.gallery_catalogs(deck_ids.as_ref(), UniverseFilter::Any);
        let matching_catalogs = self.gallery_catalogs(deck_ids.as_ref(), filters.universe);
        let choice = |catalog: Option<&Catalog>| {
            Choice::with_icon(
                catalog.map(|c| c.code.clone()),
                catalog.map_or_else(|| self.l.t("filter-any-set"), |c| self.set_label(c)),
                "▤",
            )
        };
        let choices: Vec<_> = std::iter::once(None)
            .chain(matching_catalogs.clone().map(Some))
            .map(choice)
            .collect();
        let selected = choices.iter().find(|c| &c.key == set).cloned();
        let set_picker = filter_picker(self.font, choices, selected, Message::CollectionSet)
            .placeholder(self.l.t("filter-any-set"))
            .width(self.font.scale(151.0));
        let (count, cards) = self.visible_gallery_rows(view, page);
        let active = filters.active() || set.is_some();
        let scoped = matching_catalogs.filter(|c| set.as_deref().is_none_or(|set| set == c.code));
        let universe_picker = self.universe_picker(
            catalogs
                .clone()
                .flat_map(|catalog| {
                    self.owned_printings.printings(catalog).filter(|p| {
                        deck_ids
                            .as_ref()
                            .is_none_or(|ids| ids.contains(p.id.as_str()))
                    })
                })
                .map(universe::classify),
            filters.universe,
            Message::GalleryUniverse,
        );
        let controls = self.gallery_filters(
            scoped,
            filters,
            [universe_picker.into(), set_picker.into()],
            false,
            active,
            count,
        );
        let cells = cards.into_iter().map(|row| self.tile(row, true));
        let content = if let Some(deck) = deck {
            let (counts, estimate) =
                decks::summaries(std::slice::from_ref(deck), catalogs, &self.prices)
                    .next()
                    .map(|summary| (summary.counts, summary.estimate))
                    .unwrap_or_default();
            let value = self.saved_value_label(estimate.as_ref(), counts.copies);
            column![
                self.deck_header(deck),
                self.summary_facts(&counts, value, filters)
            ]
            .push_maybe(
                (counts.copies > 0).then(|| {
                    self.summary_breakdown(&counts, SummaryTarget::Gallery(filters), true)
                }),
            )
            .spacing(11)
        } else {
            let summary = &self.collection_summary;
            let value = self.collection_value_label();
            let heading = row![
                self.section_title("collection"),
                space().width(Length::Fill),
                self.action("add-cards", Message::View(View::FindCard)),
            ]
            .align_y(Alignment::Center);
            let overview = column![heading, self.summary_facts(summary, value, filters)].spacing(5);
            column![
                overview,
                self.summary_breakdown(summary, SummaryTarget::Gallery(filters), false)
            ]
            .spacing(15)
        };
        content
            .push(controls)
            .push(self.gallery(
                view,
                cells,
                count,
                active,
                if deck.is_some() {
                    "deck-empty"
                } else {
                    "empty-collection-body"
                },
            ))
            .height(Length::Fill)
            .into()
    }

    fn set_label(&self, c: &Catalog) -> String {
        if c.code.is_empty() {
            self.l.t("filter-no-set")
        } else if c.name.is_empty() {
            c.code.to_ascii_uppercase()
        } else {
            c.name.clone()
        }
    }

    fn set_label_with_year(&self, c: &Catalog, year: Option<u16>) -> String {
        let name = self.set_label(c);
        match year {
            Some(year) => self.fmt(
                "set-name-year",
                &[("name", name), ("year", year.to_string())],
            ),
            None => name,
        }
    }

    fn gallery_filters<'a>(
        &'a self,
        catalogs: impl Iterator<Item = &'a Catalog> + Clone,
        filters: &Filters,
        collection_pickers: impl IntoIterator<Item = Element<'a, Message>>,
        refresh: bool,
        active: bool,
        result_count: usize,
    ) -> Element<'a, Message> {
        let printings = || catalogs.clone().flat_map(|c| &c.printings);
        let cached_facets = self.cached_catalog_facets();
        let facets = || catalogs.clone().filter_map(|c| cached_facets.get(&c.code));
        let options: Vec<_> = RARITIES
            .into_iter()
            .filter(|&r| filters.rarity == Some(r) || facets().any(|f| f.rarities.contains(&r)))
            .map(|r| RarityChoice::Rarity(Some(r)))
            .chain(
                (filters.tokens_only || facets().any(|f| f.tokens)).then_some(RarityChoice::Tokens),
            )
            .collect();
        let types: Vec<_> = CARD_TYPES
            .into_iter()
            .filter(|&t| {
                filters.card_type == TypeFilter::Exact(t) || facets().any(|f| f.types.contains(&t))
            })
            .collect();
        let spells = filters.card_type == TypeFilter::InstantOrSorcery
            || types.contains(&CardType::Instant)
            || types.contains(&CardType::Sorcery);
        let show_refresh = refresh && options.is_empty() && types.is_empty() && !spells;
        let search_label = if matches!(self.view, View::Collection | View::Deck) {
            "search-owned"
        } else {
            "search-album"
        };
        let mut controls = row![
            text_input(&self.l.t(search_label), &filters.query)
                .on_input(Message::Search)
                .size(self.font.scale(FILTER_SIZE))
                .padding(FILTER_PADDING)
                .width(self.font.scale(205.0)),
            oracle_input::view(
                &self.l.t("search-oracle-text"),
                &filters.oracle_text,
                self.font
            )
        ]
        .spacing(7)
        .align_y(Alignment::Center);
        let mut context = Row::new().spacing(7).align_y(Alignment::Center);
        for picker in collection_pickers {
            controls = controls.push(picker);
        }
        if show_refresh {
            context = context
                .push(self.font.at(FILTER_SIZE, self.l.t("filter-refresh-help")))
                .push(self.refresh_details_button(None));
        }
        if !options.is_empty() {
            controls = controls.push(self.badge_filter(
                std::iter::once(RarityChoice::Rarity(None)).chain(options),
                RarityChoice::selected(filters),
                |choice| match choice {
                    RarityChoice::Rarity(r) => rarity_filter_badge(r),
                    RarityChoice::Tokens => (Badge::Token, "filter-tokens"),
                },
                |choice| match choice.key {
                    RarityChoice::Rarity(key) => Message::Rarity(Choice {
                        key,
                        label: choice.label,
                    }),
                    RarityChoice::Tokens => Message::Tokens,
                },
            ));
        }
        if spells || !types.is_empty() {
            controls = controls.push(
                self.badge_filter(
                    std::iter::once(TypeFilter::Any)
                        .chain(spells.then_some(TypeFilter::InstantOrSorcery))
                        .chain(types.into_iter().map(TypeFilter::Exact)),
                    filters.card_type,
                    type_filter_badge,
                    Message::CardType,
                ),
            );
        }
        controls = controls.push(self.card_properties_button(filters.properties.active()));
        if filters.color != ColorFilter::Any || facets().any(|f| f.colors) {
            controls = controls.push(
                self.badge_filter(
                    std::iter::once(ColorFilter::Any)
                        .chain(CardColor::ALL.map(ColorFilter::Includes))
                        .chain([ColorFilter::Multicolor, ColorFilter::Colorless]),
                    filters.color,
                    color_filter_badge,
                    Message::CardColor,
                ),
            );
        }
        let mut labels = BTreeMap::<&str, &str>::new();
        for (key, name) in facets().flat_map(|f| f.factions.iter()) {
            labels
                .entry(key.as_str())
                .and_modify(|saved| *saved = (*saved).min(name))
                .or_insert(name);
        }
        let choice = |key| {
            let (label, icon) = match &key {
                FactionFilter::Any => (self.l.t("filter-any-faction"), "⚑"),
                FactionFilter::Unassigned => (self.l.t("filter-no-faction"), "⚐"),
                FactionFilter::Named(key) => labels
                    .get(key.as_str())
                    .map_or_else(|| (key.clone(), "⚑"), |name| ((*name).to_owned(), "⚑")),
            };
            Choice::with_icon(key, label, icon)
        };
        let options: Vec<_> = [FactionFilter::Any, FactionFilter::Unassigned]
            .into_iter()
            .chain(labels.keys().map(|k| FactionFilter::Named((*k).to_owned())))
            .map(choice)
            .collect();
        controls = controls.push(
            filter_picker(
                self.font,
                options,
                Some(choice(filters.faction.clone())),
                Message::Faction,
            )
            .width(self.font.scale(125.0)),
        );
        controls = controls.push(self.gallery_language_picker(filters));
        if self.view == View::Collection
            && (!self.owned_release_years.is_empty() || filters.release_year.is_some())
        {
            controls = controls.push(self.gallery_year_picker(filters.release_year));
        }
        controls = controls.push(self.gallery_sort_picker());
        if let Some(key) = &filters.artist {
            let artist = printings()
                .flat_map(|p| &p.artists)
                .find(|a| normalize(&a.name) == *key)
                .map_or(key, |a| &a.name);
            context = context.push(
                button(self.font.at(
                    FILTER_SIZE,
                    self.fmt("filter-artist-chip", &[("artist", artist.clone())]),
                ))
                .padding(FILTER_PADDING)
                .style(button::secondary)
                .on_press(Message::ClearArtist),
            );
        }
        if active {
            let mut args = FluentArgs::new();
            args.set("count", i64::try_from(result_count).unwrap_or(i64::MAX));
            context = context
                .push(
                    button(self.font.at(FILTER_SIZE, self.l.t("filter-clear")))
                        .padding(FILTER_PADDING)
                        .style(button::text)
                        .on_press(Message::ClearFilters),
                )
                .push(
                    self.font
                        .at(FILTER_SIZE, self.l.format("filter-results", Some(&args))),
                );
        }
        column![controls.wrap()]
            .push_maybe((active || show_refresh).then(|| context.wrap()))
            .spacing(5)
            .into()
    }

    fn universe_picker(
        &self,
        universes: impl Iterator<Item = Universe>,
        selected: UniverseFilter,
        on_select: fn(Choice<UniverseFilter>) -> Message,
    ) -> FilterPicker<'static, UniverseFilter> {
        let mut franchises = std::collections::BTreeSet::new();
        for universe in universes {
            if let Universe::Crossover(franchise) = universe {
                franchises.insert(franchise);
            }
        }
        if let UniverseFilter::Franchise(franchise) = selected {
            franchises.insert(franchise);
        }
        let choice = |key| Choice {
            key,
            label: self.l.t(match key {
                UniverseFilter::Any => "filter-any-universe",
                UniverseFilter::Magic => "filter-magic-universe",
                UniverseFilter::Crossovers => "filter-crossover-universes",
                UniverseFilter::Unknown => "filter-unknown-universe",
                UniverseFilter::Franchise(franchise) => match franchise {
                    Franchise::AssassinsCreed => "universe-assassins-creed",
                    Franchise::Avatar => "universe-avatar",
                    Franchise::DoctorWho => "universe-doctor-who",
                    Franchise::DungeonsAndDragons => "universe-dungeons-and-dragons",
                    Franchise::Fallout => "universe-fallout",
                    Franchise::FinalFantasy => "universe-final-fantasy",
                    Franchise::Godzilla => "universe-godzilla",
                    Franchise::JurassicWorld => "universe-jurassic-world",
                    Franchise::Marvel => "universe-marvel",
                    Franchise::MiddleEarth => "universe-middle-earth",
                    Franchise::StarTrek => "universe-star-trek",
                    Franchise::StrangerThings => "universe-stranger-things",
                    Franchise::TeenageMutantNinjaTurtles => "universe-turtles",
                    Franchise::Transformers => "universe-transformers",
                    Franchise::Warhammer40000 => "universe-warhammer-40000",
                },
            }),
        };
        let choices = [
            UniverseFilter::Any,
            UniverseFilter::Magic,
            UniverseFilter::Crossovers,
        ]
        .into_iter()
        .map(choice)
        .chain(
            franchises
                .into_iter()
                .map(UniverseFilter::Franchise)
                .map(choice),
        )
        .chain([choice(UniverseFilter::Unknown)])
        .collect();
        filter_picker(self.font, choices, Some(choice(selected)), on_select)
    }

    fn badge_filter<K: Copy + Eq>(
        &self,
        choices: impl IntoIterator<Item = K>,
        selected: K,
        describe: impl Fn(K) -> (Badge, &'static str),
        select: impl Fn(Choice<K>) -> Message,
    ) -> Element<'static, Message> {
        badge_picker::picker(
            choices,
            selected,
            |key| {
                let (badge, label) = describe(key);
                (self.l.t(label), badge)
            },
            select,
            &self.summary_icons,
            self.font.scale(FILTER_SIZE),
        )
    }

    fn gallery_sort_picker(&self) -> FilterPicker<'_, GallerySort> {
        let cross_set = matches!(self.view, View::Collection | View::Deck);
        let choice = |key| {
            let (label, icon) = match key {
                GallerySort::Default if cross_set => ("sort-recent", "⇅"),
                GallerySort::Default => ("sort-number", "⇅"),
                GallerySort::Name => ("sort-name", "⇅"),
                GallerySort::YearAsc => ("sort-year-asc", "↑"),
                GallerySort::YearDesc => ("sort-year-desc", "↓"),
                GallerySort::PriceAsc => ("sort-price-asc", "↑"),
                GallerySort::PriceDesc => ("sort-price-desc", "↓"),
                GallerySort::QuantityAsc => ("sort-quantity-asc", "↑"),
                GallerySort::QuantityDesc => ("sort-quantity-desc", "↓"),
            };
            Choice::with_icon(key, self.l.t(label), icon)
        };
        let selected = self.gallery_state(self.view).sort;
        let options = [
            GallerySort::Default,
            GallerySort::Name,
            GallerySort::PriceAsc,
            GallerySort::PriceDesc,
            GallerySort::QuantityAsc,
            GallerySort::QuantityDesc,
        ]
        .into_iter()
        .chain(
            [GallerySort::YearDesc, GallerySort::YearAsc]
                .into_iter()
                .filter(|_| self.view != View::Deck),
        )
        .map(choice)
        .collect();
        filter_picker(
            self.font,
            options,
            Some(choice(selected)),
            Message::GallerySort,
        )
    }

    fn gallery_year_picker(&self, selected: Option<u16>) -> FilterPicker<'_, Option<u16>> {
        let choice = |key: Option<u16>| Choice {
            label: key.map_or_else(|| self.l.t("filter-any-year"), |year| year.to_string()),
            key,
        };
        let mut years = self.owned_release_years.clone();
        years.extend(selected);
        let options = std::iter::once(None)
            .chain(years.into_iter().rev().map(Some))
            .map(choice)
            .collect();
        filter_picker(
            self.font,
            options,
            Some(choice(selected)),
            Message::GalleryYear,
        )
    }

    fn gallery_language_picker(&self, filters: &Filters) -> FilterPicker<'_, Option<String>> {
        let languages: HashSet<_> = match self.view {
            View::Collection => self.collection_summary.by_language.keys().collect(),
            View::Deck => self
                .active_deck()
                .into_iter()
                .flat_map(|deck| deck.entries.iter().map(|e| &e.language))
                .collect(),
            _ => self.summary.by_language.keys().collect(),
        };
        let choice = |key: Option<String>| Choice {
            label: key.as_deref().map_or_else(
                || self.l.t("filter-any-language"),
                |language| self.l.language(language),
            ),
            key,
        };
        let selected = choice(filters.language.clone());
        let mut options = languages
            .iter()
            .copied()
            .chain(
                filters
                    .language
                    .iter()
                    .filter(|key| !languages.contains(*key)),
            )
            .map(|key| choice(Some(key.clone())))
            .collect::<Vec<_>>();
        options.sort_by(|a, b| (&a.label, &a.key).cmp(&(&b.label, &b.key)));
        options.insert(0, choice(None));
        filter_picker(self.font, options, Some(selected), Message::GalleryLanguage)
            .width(self.font.scale(138.0))
    }

    fn summary_buckets(summary: &CollectionSummary, deck: bool) -> [Vec<SummaryBucket>; 3] {
        let common_types = [
            CardType::Creature,
            CardType::Enchantment,
            CardType::Artifact,
            CardType::Land,
        ];
        let type_bucket = |t| {
            let filter = TypeFilter::Exact(t);
            SummaryBucket::filtered(
                type_filter_badge(filter),
                summary.of_type(t),
                SummaryFilter::Type(filter),
            )
        };
        let collection_types = [
            type_bucket(CardType::Creature),
            SummaryBucket::filtered(
                (Badge::Spell, "summary-spells"),
                summary.instants_or_sorceries,
                SummaryFilter::Type(TypeFilter::InstantOrSorcery),
            ),
        ]
        .into_iter()
        .chain(common_types.into_iter().skip(1).map(type_bucket))
        .chain(
            CARD_TYPES
                .into_iter()
                .filter(|t| {
                    !common_types.contains(t) && !matches!(t, CardType::Instant | CardType::Sorcery)
                })
                .filter(|t| summary.of_type(*t) > 0)
                .map(type_bucket),
        );
        let types = if deck {
            CARD_TYPES
                .into_iter()
                .map(type_bucket)
                .filter(|bucket| bucket.copies > 0)
                .collect::<Vec<_>>()
        } else {
            collection_types.collect()
        };
        let types = types.into_iter().chain(SummaryBucket::unknown(
            "summary-unknown-type",
            summary.unknown_type,
        ));
        let rarities = RARITIES
            .into_iter()
            .filter(|r| !matches!(r, Rarity::Special | Rarity::Bonus) || summary.of_rarity(*r) > 0)
            .map(|r| {
                SummaryBucket::filtered(
                    rarity_filter_badge(Some(r)),
                    summary.of_rarity(r),
                    SummaryFilter::Rarity(RarityChoice::Rarity(Some(r))),
                )
            })
            .chain(SummaryBucket::unknown(
                "summary-unknown-rarity",
                summary.unknown_rarity,
            ))
            .chain((summary.tokens > 0).then(|| {
                SummaryBucket::filtered(
                    (Badge::Token, "filter-tokens"),
                    summary.tokens,
                    SummaryFilter::Rarity(RarityChoice::Tokens),
                )
            }));
        let color_bucket = |filter, copies| {
            SummaryBucket::filtered(
                color_filter_badge(filter),
                copies,
                SummaryFilter::Color(filter),
            )
        };
        let colors = CardColor::ALL
            .into_iter()
            .map(|color| color_bucket(ColorFilter::Includes(color), summary.of_color(color)))
            .chain([
                color_bucket(ColorFilter::Multicolor, summary.multicolor),
                color_bucket(ColorFilter::Colorless, summary.colorless),
            ])
            .chain(SummaryBucket::unknown(
                "summary-unknown-color",
                summary.unknown_color,
            ));
        [types.collect(), rarities.collect(), colors.collect()]
    }

    fn summary_breakdown(
        &self,
        summary: &CollectionSummary,
        target: SummaryTarget<'_>,
        deck: bool,
    ) -> Element<'_, Message> {
        let [types, rarities, colors] = Self::summary_buckets(summary, deck);
        let groups = row![
            self.summary_group("summary-by-type", types, target),
            self.summary_group(
                if summary.tokens > 0 {
                    "summary-by-rarity-and-tokens"
                } else {
                    "summary-by-rarity"
                },
                rarities
                    .into_iter()
                    .filter(|bucket| !deck || bucket.copies > 0),
                target,
            ),
            self.summary_group(
                "summary-by-color",
                colors
                    .into_iter()
                    .filter(|bucket| !deck || bucket.copies > 0),
                target,
            ),
        ];
        let groups = if deck {
            groups
        } else {
            groups.push(self.summary_languages(summary, target))
        };
        groups.spacing(22).wrap().vertical_spacing(9).into()
    }

    fn summary_badge(
        &self,
        bucket: SummaryBucket,
        target: SummaryTarget<'_>,
    ) -> Element<'_, Message> {
        let glyph = iced::widget::image(self.summary_icons.get(bucket.badge))
            .width(15)
            .height(15)
            .opacity(if bucket.copies == 0 { 0.72_f32 } else { 1.0 });
        self.summary_count_chip(
            glyph,
            self.l.t(bucket.label),
            bucket.copies,
            bucket.filter,
            target,
        )
    }

    fn summary_count_chip<'a>(
        &self,
        mark: impl Into<Element<'a, Message>>,
        category: String,
        copies: u64,
        filter: Option<SummaryFilter>,
        target: SummaryTarget<'_>,
    ) -> Element<'a, Message> {
        let mut args = FluentArgs::new();
        args.set("category", category);
        args.set("count", copies);
        let label = self
            .font
            .at(13.0, self.l.format("summary-count", Some(&args)));
        self.summary_chip(
            row![mark.into(), label]
                .spacing(5)
                .align_y(Alignment::Center),
            &args,
            filter,
            target,
        )
    }

    fn summary_group(
        &self,
        title: &str,
        buckets: impl IntoIterator<Item = SummaryBucket>,
        target: SummaryTarget<'_>,
    ) -> Element<'_, Message> {
        let counts = buckets
            .into_iter()
            .fold(Row::new().spacing(5), |row, bucket| {
                row.push(self.summary_badge(bucket, target))
            });
        column![
            self.font.at(12.0, self.l.t(title)),
            counts.wrap().vertical_spacing(5),
        ]
        .spacing(4)
        .into()
    }

    fn summary_languages(
        &self,
        summary: &CollectionSummary,
        target: SummaryTarget<'_>,
    ) -> Element<'_, Message> {
        let mut languages = summary
            .by_language
            .iter()
            .map(|(key, &copies)| (self.l.language(key), key, copies))
            .collect::<Vec<_>>();
        languages.sort_by(|a, b| (&a.0, a.1).cmp(&(&b.0, b.1)));
        let chips =
            languages
                .into_iter()
                .fold(Row::new().spacing(5), |row, (label, key, copies)| {
                    let mut args = FluentArgs::new();
                    args.set("category", label);
                    args.set("count", copies);
                    row.push(
                        self.summary_chip(
                            self.font
                                .at(13.0, self.l.format("summary-bucket", Some(&args))),
                            &args,
                            Some(SummaryFilter::Language(key.clone())),
                            target,
                        ),
                    )
                });
        column![
            self.font.at(12.0, self.l.t("summary-by-language")),
            chips.wrap().vertical_spacing(5),
        ]
        .spacing(4)
        .into()
    }

    fn summary_chip<'a>(
        &self,
        content: impl Into<Element<'a, Message>>,
        args: &FluentArgs<'_>,
        filter: Option<SummaryFilter>,
        target: SummaryTarget<'_>,
    ) -> Element<'a, Message> {
        let padding = [3, 7];
        let action = match (target, filter) {
            (SummaryTarget::Activity, _) | (_, None) => None,
            (SummaryTarget::Gallery(filters), Some(filter)) => {
                Some((filter.is_selected(filters), Message::SummaryFilter(filter)))
            }
            (SummaryTarget::DeckPreview(id), Some(filter)) => Some((
                false,
                Message::Deck(decks_view::Action::OpenFiltered(id, filter)),
            )),
        };
        let (chip, hint): (Element<'a, Message>, _) = if let Some((selected, message)) = action {
            let chip = button(content).padding(padding).on_press(message).style(
                move |theme: &Theme, status| {
                    let palette = theme.extended_palette();
                    let hovered =
                        matches!(status, button::Status::Hovered | button::Status::Pressed);
                    let pair = match (selected, hovered) {
                        (true, true) => palette.primary.strong,
                        (true, false) => palette.primary.base,
                        (false, true) => palette.background.strong,
                        (false, false) => palette.background.weak,
                    };
                    button::Style {
                        background: Some(pair.color.into()),
                        text_color: pair.text,
                        border: iced::border::rounded(2),
                        ..button::Style::default()
                    }
                },
            );
            (
                chip.into(),
                if selected {
                    "summary-clear-filter"
                } else {
                    "summary-apply-filter"
                },
            )
        } else {
            (
                container(content)
                    .padding(padding)
                    .style(container::rounded_box)
                    .into(),
                "summary-bucket",
            )
        };
        tooltip(
            chip,
            self.font.at(13.0, self.l.format(hint, Some(args))),
            tooltip::Position::Bottom,
        )
        .gap(5)
        .padding(7)
        .delay(Duration::from_millis(220))
        .style(container::bordered_box)
        .into()
    }

    fn summary_total(&self, summary: &CollectionSummary) -> String {
        self.format_count("summary-copy-total", summary.copies)
    }

    fn summary_counts(&self, summary: &CollectionSummary) -> [String; 3] {
        [
            self.format_count("summary-unique-total", summary.unique_cards),
            self.summary_total(summary),
            self.format_count("summary-foil-total", summary.foils),
        ]
    }

    fn summary_facts(
        &self,
        summary: &CollectionSummary,
        value: Option<String>,
        filters: &Filters,
    ) -> Element<'_, Message> {
        let [unique, total, foils] = self.summary_counts(summary);
        let mut args = FluentArgs::new();
        args.set("category", self.l.t("summary-foil-finishes"));
        args.set("count", summary.foils);
        let facts = row![
            self.font.at(14.0, unique),
            self.font.at(14.0, total),
            self.summary_chip(
                self.font.at(14.0, foils),
                &args,
                Some(SummaryFilter::Foils),
                SummaryTarget::Gallery(filters),
            ),
        ];
        let facts = match value {
            Some(fact) => facts.push(self.font.at(14.0, fact)),
            None => facts,
        };
        facts
            .align_y(Alignment::Center)
            .spacing(14)
            .wrap()
            .vertical_spacing(3)
            .into()
    }

    fn saved_value_label(
        &self,
        estimate: Option<&ValueEstimate<'_>>,
        copies: u64,
    ) -> Option<String> {
        if copies == 0 {
            return None;
        }
        let Some(estimate) = estimate else {
            return Some(self.l.t("summary-value-unavailable"));
        };
        let amount = self.fmt(
            self.price_amount_key(),
            &[(
                "amount",
                estimate
                    .amount
                    .replace('.', &self.l.decimal_separator().to_string()),
            )],
        );
        Some(if estimate.priced_copies == estimate.total_copies {
            self.fmt("summary-value", &[("price", amount)])
        } else {
            self.fmt(
                "summary-value-partial",
                &[
                    ("price", amount),
                    ("priced", estimate.priced_copies.to_string()),
                    ("total", estimate.total_copies.to_string()),
                ],
            )
        })
    }

    fn price_total_label(&self, total: PriceTotals) -> Option<String> {
        let copies = total.total;
        self.saved_value_label(self.prices.estimate(total).as_ref(), copies)
    }

    fn collection_value_label(&self) -> Option<String> {
        let printings: HashMap<_, _> = self
            .sets
            .iter()
            .flat_map(|s| self.owned_printings.printings(&s.catalog))
            .map(|p| (p.id.as_str(), p))
            .collect();
        self.price_total_label(
            self.prices
                .total(&self.copies, |id| printings.get(id).copied()),
        )
    }

    fn set_value_label(&self, catalog: &Catalog) -> Option<String> {
        self.prices
            .totals_by_set([catalog], &self.copies)
            .remove(catalog.code.as_str())
            .and_then(|total| self.price_total_label(total))
    }

    fn album<'a>(&'a self, c: &'a Catalog) -> Element<'a, Message> {
        let complete = self.album_complete();
        let value = self.set_value_label(c);
        let filters = &self.album_gallery.filters;
        let reference_status = (!complete
            && self.owned_set_codes.contains(&c.code)
            && !c.code.is_empty())
        .then(|| {
            if self.set_catalog_pending.as_ref() == Some(&c.code) {
                "set-reference-loading"
            } else if self.unavailable_set_catalogs.contains(&c.code) {
                "set-reference-unavailable"
            } else {
                "set-reference-waiting"
            }
        });
        let hero = row![
            column![
                self.font.at(12.0, self.l.t("local-album")),
                self.font
                    .text(self.set_label_with_year(c, c.release_year))
                    .font(brand::TITLE_FONT)
                    .shaping(text::Shaping::Advanced)
                    .size(self.font.scale(37.0)),
                self.summary_facts(&self.summary, value, filters),
            ]
            .spacing(4),
            space().width(Length::Fill),
            column![if complete {
                self.action("add-cards", Message::View(View::Draft))
            } else {
                self.action("add-cards", Message::View(View::FindCard))
            }]
            .push_maybe(complete.then(|| self.quiet("receive-android", Message::View(View::Pair))))
            .push_maybe(reference_status.map(|key| self.font.at(12.0, self.l.t(key))))
            .spacing(5)
            .align_x(Alignment::End)
        ]
        .spacing(12)
        .align_y(Alignment::Center);
        let page = self.album_gallery.page;
        let (count, cards) = self.visible_gallery_rows(View::Album, page);
        let cells = cards.into_iter().map(|row| self.tile(row, false));
        column![hero]
            .push_maybe((!c.code.is_empty()).then(|| self.album_coverage(c)))
            .push_maybe((self.summary.copies > 0).then(|| {
                self.summary_breakdown(&self.summary, SummaryTarget::Gallery(filters), false)
            }))
            .push(self.gallery_filters(
                std::iter::once(c),
                filters,
                [],
                complete,
                filters.active(),
                count,
            ))
            .push(self.gallery(
                View::Album,
                cells,
                count,
                filters.active(),
                "empty-collection-body",
            ))
            .spacing(15)
            .height(Length::Fill)
            .into()
    }

    fn gallery<'a>(
        &'a self,
        view: View,
        cells: impl Iterator<Item = Element<'a, Message>>,
        count: usize,
        active: bool,
        empty_body: &str,
    ) -> Element<'a, Message> {
        if count == 0 {
            container(
                column![
                    self.font.at(
                        24.0,
                        self.l.t(if active {
                            "filter-empty"
                        } else {
                            "empty-library"
                        })
                    ),
                    self.font.text(self.l.t(if active {
                        "filter-empty-body"
                    } else {
                        empty_body
                    }))
                ]
                .spacing(8),
            )
            .center(Length::Fill)
            .into()
        } else {
            let gallery = grid(cells).fluid(218).spacing(15).height(Length::Shrink);
            let page = self.gallery_state(view).page;
            scrollable(
                column![gallery]
                    .push_maybe(self.pagination_footer(view, page, count))
                    .spacing(15),
            )
            .id(GALLERY_ID)
            .height(Length::Fill)
            .into()
        }
    }

    fn pagination_footer(
        &self,
        view: View,
        page: usize,
        total: usize,
    ) -> Option<Element<'_, Message>> {
        (total > page).then(|| {
            if self.infinite_scroll {
                sensor(space().width(Length::Fill).height(1))
                    .key((view, page))
                    .anticipate(LOAD_MORE_DISTANCE)
                    .on_show(move |_| Message::More(view, page))
                    .into()
            } else {
                self.action("more", Message::More(view, page)).into()
            }
        })
    }

    fn art_view(
        &self,
        p: &Printing,
        height: f32,
        finish: &str,
        motion: card_rim::Motion,
    ) -> Element<'_, Message> {
        let size = match motion {
            card_rim::Motion::Hover => card_art::Size::Gallery,
            card_rim::Motion::Continuous => card_art::Size::Original,
        };
        let art = self.art.get(&p.id, size).or_else(|| {
            (size == card_art::Size::Original)
                .then(|| self.art.get(&p.id, card_art::Size::Gallery))
                .flatten()
        });
        let rarity = p.non_token_rarity();
        card_rim::frame(rarity, finish, motion, height, art, |height| {
            let artwork: Element<'_, Message> = if let Some(image) = art {
                // Shrink to the contained image, not its full viewport.
                iced::widget::image(image.clone())
                    .expand(true)
                    .content_fit(iced::ContentFit::Contain)
                    .into()
            } else {
                let label = p.collector_number().map_or_else(
                    || self.l.t("no-card-art"),
                    |n| self.fmt("card-number", &[("number", n.to_owned())]),
                );
                container(self.font.at(27.0, label))
                    .style(container::rounded_box)
                    .height(height)
                    .width(height * 0.72)
                    .center_x(Length::Fill)
                    .align_y(Alignment::Center)
                    .into()
            };
            container(artwork).center_y(height).into()
        })
    }

    fn copy_badge(&self, quantity: u32) -> Element<'_, Message> {
        let label = self.format_count("tile-copy-quantity", quantity);
        let digits = u16::try_from(label.chars().count()).unwrap_or(u16::MAX);
        // Reserve the same type size for one and two digits. Budget up to 0.6em
        // per glyph and two pixels on each side so longer counts fit the rail.
        let max_size = (COPY_BADGE_WIDTH - 4.0) / (f32::from(digits.max(2)) * 0.6);
        let label = text(label)
            .size(self.font.scale(17.0).min(max_size))
            .font(brand::TITLE_FONT)
            .line_height(1.0)
            .wrapping(text::Wrapping::None);
        tooltip(
            container(label)
                .center_x(COPY_BADGE_WIDTH)
                .center_y(COPY_BADGE_HEIGHT)
                .style(|theme: &Theme| {
                    let palette = theme.palette();
                    container::Style {
                        text_color: Some(palette.text),
                        background: Some(palette.background.into()),
                        border: iced::Border {
                            color: palette.primary,
                            width: 1.0,
                            radius: 5.0.into(),
                        },
                        ..Default::default()
                    }
                }),
            self.font.at(13.0, self.count(quantity)),
            tooltip::Position::Right,
        )
        .gap(5)
        .padding(7)
        .delay(Duration::from_millis(220))
        .style(container::bordered_box)
        .into()
    }

    fn tile<'a>(&'a self, card: FinishCard<'a>, collection: bool) -> Element<'a, Message> {
        let name = card.display_name();
        let FinishCard {
            catalog,
            printing: p,
            finish,
            language,
            quantity: n,
            reference_art,
            ..
        } = card;
        // Prefer a complete set of face names to guessing which face an unpaired
        // localized name refers to.
        let localized = name.split(" // ");
        let canonical = p.name.split(" // ");
        let names = if localized.clone().count() < canonical.clone().count() {
            canonical
        } else {
            localized
        };
        let raw_costs = p.mana_costs.as_deref().unwrap_or_default();
        // Preserve empty costs in order so a back-only cost stays on the back.
        let costs = if raw_costs.len() == names.clone().count() {
            raw_costs
        } else {
            &[]
        };
        let faces = names
            .enumerate()
            .map(|(index, name)| {
                let cost = costs.get(index).map_or("", |cost| cost.trim());
                (name, cost, tile_mana_width(cost))
            })
            .collect();
        let heading = gallery_title::view(faces, self.font, |cost, width| {
            self.tile_mana_cost(cost, width)
        });
        let art_with_tabs = responsive(move |bounds| {
            let rail_top = 4.0;
            let rail_gap = 2.0;
            let art_gap = 3.0;
            let tabs: Vec<_> = gallery_badges(p, finish).collect();
            let count = u16::try_from(tabs.len().max(1)).unwrap_or(u16::MAX);
            let height = ((TILE_ART_HEIGHT - rail_top - COPY_BADGE_HEIGHT) / f32::from(count)
                - rail_gap)
                .clamp(10.0, 19.0);
            let rail = column![self.copy_badge(n)]
                .extend(
                    tabs.into_iter()
                        .map(|(badge, label)| self.tile_tab(badge, label, height)),
                )
                .align_x(Alignment::Center)
                .spacing(rail_gap)
                .padding(iced::padding::top(rail_top));
            let art = self.art_view(p, TILE_ART_HEIGHT, finish, card_rim::Motion::Hover);
            let art_width = (bounds.width - COPY_BADGE_WIDTH - art_gap).clamp(0.0, 166.0);
            container(row![container(art).max_width(art_width), rail].spacing(art_gap))
                .center_x(Length::Fill)
                .into()
        })
        .height(Length::Shrink);
        let reference_art = reference_art && p.image.is_some();
        let quote = self.prices.printing_quote(p, finish);
        let gallery = self.gallery_state(self.view);
        let show_printing_year = gallery.sort.by_year() || gallery.filters.release_year.is_some();
        let set_caption_year = if show_printing_year {
            p.release_year
        } else {
            catalog.release_year
        };
        let captions = Column::new()
            .push_maybe(collection.then(|| {
                self.font
                    .at(12.0, self.set_label_with_year(catalog, set_caption_year))
            }))
            .push_maybe(
                (!collection && show_printing_year)
                    .then_some(p.release_year)
                    .flatten()
                    .map(|year| self.font.at(12.0, year.to_string())),
            )
            .push(self.font.at(12.0, self.l.language(language)))
            .push_maybe(quote.map(|(cents, date)| self.tile_price(cents, date)))
            .push_maybe(reference_art.then(|| self.font.at(12.0, self.l.t("tile-reference-art"))))
            .spacing(2);
        let view = column![heading, art_with_tabs].push(captions).spacing(5);
        button(view)
            .width(Length::Fill)
            .padding(10)
            .style(card_surface)
            .on_press(if collection {
                Message::InspectCollection(
                    p.set.clone(),
                    p.id.clone(),
                    finish.into(),
                    language.into(),
                )
            } else {
                Message::Inspect(p.id.clone(), finish.into(), language.into())
            })
            .into()
    }

    fn tile_price(&self, cents: i64, date: &str) -> Element<'_, Message> {
        tooltip(
            self.font.at(11.0, self.price_label(cents)),
            self.font.at(
                12.0,
                self.fmt(self.price_date_key(), &[("date", date.to_owned())]),
            ),
            tooltip::Position::Bottom,
        )
        .gap(5)
        .padding(7)
        .delay(Duration::from_millis(220))
        .style(container::bordered_box)
        .into()
    }

    fn tile_tab(&self, badge: Badge, label: &str, height: f32) -> Element<'_, Message> {
        let side = (height - 3.0).min(14.0);
        let glyph = image(self.summary_icons.get(badge))
            .width(side)
            .height(side);
        tooltip(
            container(glyph)
                .center_x(23)
                .center_y(height)
                .style(|theme: &Theme| {
                    let palette = theme.extended_palette();
                    container::Style {
                        background: Some(palette.background.weak.color.into()),
                        border: iced::Border {
                            color: palette.background.strong.color,
                            width: 1.0,
                            radius: iced::border::left(3).right(8),
                        },
                        ..Default::default()
                    }
                }),
            self.font.at(13.0, self.l.t(label)),
            tooltip::Position::Right,
        )
        .gap(5)
        .padding(7)
        .delay(Duration::from_millis(220))
        .style(container::bordered_box)
        .into()
    }

    fn mana_cost_view<'a>(&'a self, p: &'a Printing) -> Option<Element<'a, Message>> {
        let costs = saved_face_costs(p);
        if costs.is_empty() {
            return None;
        }
        let rows = costs
            .iter()
            .enumerate()
            .map(|(i, &cost)| self.mana_cost_symbols(cost, 14.0, i > 0));
        Some(
            self.mana_tooltip(
                Column::with_children(rows)
                    .align_x(Alignment::End)
                    .spacing(2)
                    .into(),
                costs.join(" // "),
            ),
        )
    }

    fn tile_mana_cost<'a>(&'a self, cost: &'a str, width: f32) -> Element<'a, Message> {
        let nominal = tile_mana_width(cost);
        let side = (14.0 * width / nominal.max(1.0)).clamp(9.0, 14.0);
        container(self.mana_tooltip(self.mana_cost_symbols(cost, side, false), cost.to_owned()))
            .align_right(width)
            .clip(true)
            .into()
    }

    fn mana_cost_symbols<'a>(
        &'a self,
        cost: &'a str,
        side: f32,
        separator_before: bool,
    ) -> Element<'a, Message> {
        let mut chips = Row::new().align_y(Alignment::Center).spacing(2);
        if separator_before {
            chips = chips.push(self.font.at(11.0, "//"));
        }
        for symbol in mana_symbols(cost) {
            chips = chips.push(self.mana_symbol(symbol, side));
        }
        chips
            .wrap()
            .align_x(iced::alignment::Horizontal::Right)
            .into()
    }

    fn mana_symbol<'a>(&'a self, symbol: &'a str, side: f32) -> Element<'a, Message> {
        if let Some(icon) = SymbolIcon::from_mana_code(symbol) {
            return image(self.summary_icons.symbol(icon))
                .width(side)
                .height(side)
                .into();
        }
        container(
            self.font
                .at(11.0 * side / 14.0, symbol)
                .font(brand::TITLE_FONT)
                .line_height(1.0),
        )
        .width(if symbol.len() == 1 {
            Length::Fixed(side)
        } else {
            Length::Shrink
        })
        .height(side)
        .padding([0, 3])
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .style(mana_chip)
        .into()
    }

    fn mana_tooltip<'a>(
        &'a self,
        chips: Element<'a, Message>,
        costs: String,
    ) -> Element<'a, Message> {
        tooltip(
            chips,
            column![
                self.font
                    .at(13.0, self.l.t("detail-mana-cost"))
                    .font(brand::TITLE_FONT),
                self.font.at(13.0, costs),
            ],
            tooltip::Position::Bottom,
        )
        .gap(5)
        .padding(7)
        .delay(Duration::from_millis(220))
        .style(container::bordered_box)
        .into()
    }

    fn badge(&self, badge: Badge, label: &str) -> Element<'_, Message> {
        let glyph = image(self.summary_icons.get(badge)).width(15).height(15);
        tooltip(
            container(glyph)
                .padding([4, 6])
                .style(container::rounded_box),
            self.font.at(13.0, self.l.t(label)),
            tooltip::Position::Bottom,
        )
        .gap(5)
        .padding(7)
        .delay(Duration::from_millis(220))
        .style(container::bordered_box)
        .into()
    }

    fn section_title(&self, key: &str) -> iced::widget::Text<'_> {
        self.font.at(28.0, self.l.t(key)).font(brand::TITLE_FONT)
    }

    fn panel<'a>(&'a self, key: &str, body: Element<'a, Message>) -> Element<'a, Message> {
        let back = match self.view {
            View::Details => self.detail_back,
            View::Manual => self.manual_back,
            View::Draft | View::Pair => View::Album,
            _ => View::Collection,
        };
        let mut heading = row![
            self.quiet("back", Message::View(back)),
            self.section_title(key)
        ]
        .spacing(10)
        .align_y(Alignment::Center);
        if self.view == View::Details
            && self.refresh_review.is_none()
            && let Some(navigation) = self.detail_navigation()
        {
            heading = heading.push(space().width(Length::Fill)).push(navigation);
        }
        column![heading, body]
            .spacing(17)
            .height(Length::Fill)
            .into()
    }

    fn languages(&self) -> Vec<Choice> {
        let mut keys: Vec<String> = self
            .selected_catalog()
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

    fn draft_caption(&self, p: &Printing) -> String {
        p.collector_number().map_or_else(
            || p.display_name().to_owned(),
            |number| format!("{number} · {}", p.display_name()),
        )
    }

    fn draft(&self) -> Element<'_, Message> {
        if self.draft_discard.is_some() {
            return self.panel(
                "draft-title",
                column![
                    self.font.at(24.0, self.l.t("discard-title")),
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
            pick_list(langs, lang, Message::Language)
                .text_size(self.font.base())
                .width(self.font.scale(183.0)),
            pick_list(finishes, finish, Message::Finish).text_size(self.font.base()),
            text_input(&self.l.t("search-draft"), &self.draft_query)
                .size(self.font.base())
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
                    button(self.font.at(14.0, self.draft_caption(p)))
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
                    .selected_catalog()
                    .and_then(|c| c.printing(&e.printing_id))
                else {
                    return c;
                };
                let allowed = self.finish_choices(Some(&card.finishes));
                let finish = allowed.iter().find(|v| v.key == e.finish).cloned();
                c.push(
                    container(
                        row![
                            self.font
                                .at(14.0, self.draft_caption(card))
                                .width(Length::Fill),
                            text_input(&self.l.t("language"), &e.language)
                                .size(self.font.base())
                                .on_input(move |value| Message::DraftLanguage(i, value))
                                .width(95),
                            pick_list(allowed, finish, move |p| Message::DraftFinish(i, p))
                                .text_size(self.font.base()),
                            self.font.at(14.0, e.quantity.to_string()),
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
            column![self.font.at(14.0, self.l.t("draft-body")), controls]
                .push_maybe(self.deck_target_picker())
                .push_maybe((self.draft_lang == "@other").then(|| {
                    text_input(&self.l.t("enter-language"), &self.custom_lang)
                        .size(self.font.base())
                        .on_input(Message::CustomLanguage)
                        .padding(8)
                }))
                .push(choices)
                .push(if self.draft.is_empty() {
                    Element::from(self.font.text(self.l.t("draft-empty")))
                } else {
                    Element::from(scrollable(draft).height(Length::Fill))
                })
                .push(
                    row![
                        button(self.font.text(self.l.t("save-batch")))
                            .padding([9, 14])
                            .on_press_maybe(
                                (!self.draft.is_empty() && self.deck_target_is_available())
                                    .then_some(Message::Save)
                            ),
                        self.quiet("discard-batch", Message::Discard)
                    ]
                    .spacing(10),
                )
                .spacing(12)
                .into(),
        )
    }

    fn refresh_details_button(&self, printing: Option<uuid::Uuid>) -> Element<'_, Message> {
        let label = if self.loading {
            "filter-refreshing"
        } else if printing.is_some() {
            "filter-refresh"
        } else {
            "filter-refresh-set"
        };
        tooltip(
            button(
                image(self.summary_icons.get(Badge::Refresh))
                    .width(18)
                    .height(18),
            )
            .style(button::secondary)
            .padding(8)
            .on_press_maybe(
                (!self.loading && self.db.is_some() && self.selected_catalog().is_some())
                    .then_some(Message::RefreshCardDetails(printing)),
            ),
            container(self.font.at(13.0, self.l.t(label)))
                .padding([5, 8])
                .style(container::rounded_box),
            tooltip::Position::Bottom,
        )
        .into()
    }

    fn artist_credit(&self, artist: &ArtistCredit) -> String {
        match &artist.face {
            Some(face) => self.fmt(
                "artist-credit-face",
                &[("artist", artist.name.clone()), ("face", face.clone())],
            ),
            None => artist.name.clone(),
        }
    }

    fn detail_field_label(field: DetailField) -> &'static str {
        match field {
            DetailField::Artists => "detail-artists",
            DetailField::ReleaseYear => "detail-release-year",
            DetailField::OracleText => "detail-oracle-text",
            DetailField::ManaCosts => "detail-mana-cost",
            DetailField::OracleIdentity => "detail-oracle-id",
            DetailField::RelatedParts => "detail-related-parts",
            DetailField::ManaValue => "detail-mana-value",
            DetailField::ColorIdentity => "detail-color-identity",
            DetailField::Keywords => "detail-keywords",
            DetailField::ClassifiedFaces => "detail-type-lines",
            DetailField::PrintTreatment => "detail-print-treatment",
            DetailField::Rarity => "detail-rarity",
            DetailField::Colors => "detail-colors",
            DetailField::Factions => "detail-factions",
            DetailField::CardTypes => "detail-types",
        }
    }

    fn metadata_pair(&self, label: &str, value: String) -> String {
        self.fmt(
            "detail-metadata-pair",
            &[("label", self.l.t(label)), ("value", value)],
        )
    }

    fn color_names(&self, colors: Option<&[CardColor]>) -> String {
        match colors {
            None => String::new(),
            Some([]) => self.l.t("color-colorless"),
            Some(colors) => colors
                .iter()
                .map(|&c| self.l.t(color_label(c)))
                .collect::<Vec<_>>()
                .join(", "),
        }
    }

    fn mana_value_label(value: &serde_json::Number) -> String {
        value
            .as_f64()
            .map_or_else(|| value.to_string(), |n| n.to_string())
    }

    fn face_metadata(&self, face: &ClassifiedFace) -> Option<String> {
        let parts: Vec<_> = [
            face.types.as_ref().map(|types| types.type_line.clone()),
            face.mana_value.as_ref().map(|value| {
                self.metadata_pair("detail-mana-value", Self::mana_value_label(value))
            }),
            face.power
                .as_ref()
                .map(|value| self.metadata_pair("properties-power", value.clone())),
            face.toughness
                .as_ref()
                .map(|value| self.metadata_pair("properties-toughness", value.clone())),
            face.oracle_id
                .map(|id| self.metadata_pair("detail-oracle-id", id.to_string())),
        ]
        .into_iter()
        .flatten()
        .collect();
        if parts.is_empty() {
            return None;
        }
        let facts = parts.join(" · ");
        Some(match &face.name {
            Some(name) => self.fmt(
                "detail-metadata-pair",
                &[("label", name.clone()), ("value", facts)],
            ),
            None => facts,
        })
    }

    fn treatment_details(&self, treatment: &PrintTreatment) -> String {
        let pair = |key, value: &Option<String>| {
            value
                .as_ref()
                .map(|value| self.metadata_pair(key, value.clone()))
        };
        let flag = |key, value: Option<bool>| {
            value.map(|value| {
                self.metadata_pair(
                    key,
                    self.l.t(if value {
                        "detail-metadata-yes"
                    } else {
                        "detail-metadata-no"
                    }),
                )
            })
        };
        let list = |key, items: Option<&[String]>| {
            items.map(|items| {
                let value = if items.is_empty() {
                    self.l.t("detail-metadata-none")
                } else {
                    items.join(", ")
                };
                self.metadata_pair(key, value)
            })
        };
        [
            pair("detail-print-layout", &treatment.layout),
            pair("detail-print-set-type", &treatment.set_type),
            pair("detail-print-frame", &treatment.frame),
            pair("detail-print-border", &treatment.border_color),
            list(
                "detail-print-frame-effects",
                treatment.frame_effects.as_deref(),
            ),
            flag("detail-print-full-art", treatment.full_art),
            flag("detail-print-promo", treatment.promo),
            list("detail-print-promo-types", treatment.promo_types.as_deref()),
            flag("detail-print-reprint", treatment.reprint),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("\n")
    }

    fn detail_value(&self, p: &Printing, field: DetailField) -> String {
        match field {
            DetailField::Artists => p
                .artists
                .iter()
                .map(|a| self.artist_credit(a))
                .collect::<Vec<_>>()
                .join("\n"),
            DetailField::ReleaseYear => p
                .release_year
                .map_or_else(String::new, |year| year.to_string()),
            DetailField::OracleText => match p.oracle_text.as_deref() {
                None => self.l.t("oracle-not-cached"),
                Some([]) => self.l.t("oracle-empty"),
                Some(sections) => sections
                    .iter()
                    .map(|section| {
                        section.heading.as_ref().map_or_else(
                            || section.text.clone(),
                            |heading| format!("{heading}\n{}", section.text),
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n\n"),
            },
            DetailField::ManaCosts => p.mana_costs.as_ref().map_or_else(String::new, |costs| {
                if costs.iter().all(String::is_empty) {
                    self.l.t("detail-no-mana-cost")
                } else {
                    costs.join(" // ")
                }
            }),
            DetailField::Rarity => p
                .rarity
                .map_or_else(String::new, |r| self.l.t(rarity_label(r))),
            DetailField::Colors => self.color_names(p.colors.as_deref()),
            DetailField::ColorIdentity => {
                self.color_names(p.classification.color_identity.as_deref())
            }
            DetailField::Keywords => match p.classification.keywords.as_deref() {
                None => String::new(),
                Some([]) => self.l.t("detail-metadata-none"),
                Some(words) => words.join(", "),
            },
            DetailField::ManaValue => p
                .classification
                .mana_value
                .as_ref()
                .map_or_else(String::new, Self::mana_value_label),
            DetailField::OracleIdentity => p
                .classification
                .oracle_id
                .map_or_else(String::new, |id| id.to_string()),
            DetailField::RelatedParts => match p.related_parts.as_deref() {
                None => String::new(),
                Some([]) => self.l.t("detail-metadata-none"),
                Some(parts) => parts
                    .iter()
                    .map(|part| part.id.to_string())
                    .collect::<Vec<_>>()
                    .join("\n"),
            },
            DetailField::ClassifiedFaces => p
                .classification
                .faces
                .iter()
                .flatten()
                .filter_map(|face| self.face_metadata(face))
                .collect::<Vec<_>>()
                .join("\n"),
            DetailField::PrintTreatment => self.treatment_details(&p.classification.treatment),
            DetailField::Factions => p.factions.join(", "),
            DetailField::CardTypes => p
                .card_types
                .iter()
                .map(|&t| self.l.t(type_label(t)))
                .collect::<Vec<_>>()
                .join(", "),
        }
    }

    fn refresh_review_view<'a>(&'a self, review: &'a RefreshReview) -> Element<'a, Message> {
        const PREVIEW: usize = 20;
        let mut args = FluentArgs::new();
        args.set(
            "count",
            u32::try_from(review.conflicts.len()).unwrap_or(u32::MAX),
        );
        let rows = review.conflicts.iter().take(PREVIEW).map(|conflict| {
            let old = &conflict.previous;
            let new = &conflict.proposed;
            let mut fields = column![
                self.font.at(19.0, old.display_name()),
                self.font.at(
                    13.0,
                    self.printing_caption(&review.fetched.name, old, Some(&old.lang))
                ),
            ]
            .spacing(6);
            for &field in &conflict.fields {
                let label = Self::detail_field_label(field);
                fields = fields.push(self.font.at(14.0, self.l.t(label))).push(
                    row![
                        self.font
                            .text(self.detail_value(old, field))
                            .width(Length::Fill),
                        self.font
                            .text(self.detail_value(new, field))
                            .width(Length::Fill),
                    ]
                    .spacing(18),
                );
            }
            container(fields)
                .padding(12)
                .width(Length::Fill)
                .style(container::rounded_box)
        });
        let list = rows.fold(Column::new().spacing(8), |list, row| list.push(row));
        let more = (review.conflicts.len() > PREVIEW).then(|| {
            let mut preview = FluentArgs::new();
            preview.set("count", u32::try_from(PREVIEW).unwrap_or(u32::MAX));
            self.font.at(
                13.0,
                self.l.format("filter-refresh-preview", Some(&preview)),
            )
        });
        let body = column![
            self.font.at(28.0, self.l.t("filter-refresh-review-title")),
            self.font
                .text(self.l.format("filter-refresh-review-body", Some(&args))),
        ]
        .push_maybe(more)
        .push(
            container(
                row![
                    self.font
                        .text(self.l.t("filter-refresh-saved-column"))
                        .width(Length::Fill),
                    self.font
                        .text(self.l.t("filter-refresh-source-column"))
                        .width(Length::Fill),
                ]
                .spacing(18),
            )
            .padding([0, 12]),
        )
        .push(scrollable(list).height(Length::Fill))
        .push(
            row![
                self.action("filter-refresh-keep", Message::KeepSavedDetails),
                self.action("filter-refresh-replace", Message::ReplaceSavedDetails)
                    .style(button::danger),
            ]
            .spacing(10),
        )
        .spacing(12)
        .padding(24)
        .max_width(850);
        container(body)
            .center_x(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    fn appearance_settings(&self) -> Element<'_, Message> {
        let language_choice = |key: UiLanguage| Choice {
            key,
            label: key.autonym().into(),
        };
        let ui_language = pick_list(
            UiLanguage::OPTIONS.map(language_choice),
            Some(language_choice(self.l.ui_language())),
            |choice| Message::SetUiLanguage(choice.key),
        )
        .text_size(self.font.base());
        let appearances = Appearance::OPTIONS.map(|option| option.choice(&self.l));
        let appearance = pick_list(
            appearances,
            Some(self.appearance.choice(&self.l)),
            |choice: Choice<Appearance>| Message::SetAppearance(choice.key),
        )
        .text_size(self.font.base());
        let step = |increase, symbol, label| {
            tooltip(
                button(self.font.text(symbol))
                    .style(button::secondary)
                    .on_press_maybe(self.font.step(increase).map(Message::SetFontSize)),
                self.font.text(self.l.t(label)),
                tooltip::Position::Top,
            )
        };
        let font_size = row![
            step(false, "−", "font-size-decrease"),
            self.font.text(self.font.base().to_string()),
            step(true, "+", "font-size-increase"),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        let field = |key, control: Element<'static, Message>| {
            column![self.font.text(self.l.t(key)), control].spacing(4)
        };
        self.settings_section(
            "appearance",
            column![
                row![
                    field("ui-language", ui_language.into()),
                    field("theme-label", appearance.into()),
                    field("font-size", font_size.into()),
                ]
                .spacing(22)
                .wrap()
                .vertical_spacing(12),
                toggler(self.infinite_scroll)
                    .text_size(self.font.base())
                    .label(self.l.t("infinite-scroll"))
                    .on_toggle(Message::SetInfiniteScroll),
            ]
            .spacing(12),
        )
    }

    fn settings(&self) -> Element<'_, Message> {
        let source_choice = |key| Choice {
            key,
            label: self.l.t(match key {
                PriceSource::Cardmarket => "price-source-cardmarket",
                PriceSource::Scryfall => "price-source-scryfall",
            }),
        };
        let prices = column![
            self.font.text(self.l.t("price-source")),
            pick_list(
                PriceSource::ALL.map(source_choice),
                Some(source_choice(self.prices.source())),
                |choice| Message::SetPriceSource(choice.key),
            )
            .text_size(self.font.base()),
            toggler(self.prices_on)
                .text_size(self.font.base())
                .label(self.l.t("price-toggle"))
                .on_toggle(Message::TogglePrices),
            self.font.at(15.0, self.l.t("price-explainer")),
            self.font.at(
                14.0,
                self.l.t(if self.prices_loading {
                    "price-loading"
                } else if self.prices_on {
                    "price-on"
                } else {
                    "price-off"
                })
            ),
        ]
        .spacing(8);
        let mut card_data = row![].spacing(8).align_y(Alignment::Center);
        if self
            .selected_catalog()
            .is_some_and(|c| c.printings.iter().any(|p| !p.is_manual()))
        {
            card_data = card_data
                .push(self.refresh_details_button(None))
                .push(self.font.at(15.0, self.l.t("card-data-settings")));
        } else {
            card_data = card_data.push(self.font.at(15.0, self.l.t("card-data-no-set")));
        }
        let available = self.db.is_some();
        let body = column![
            self.font.text(self.l.t("settings-subtitle")),
            self.appearance_settings(),
            self.settings_section(
                "sharing-heading",
                self.settings
                    .sharing
                    .view(&self.l, self.font, available)
                    .map(|action| {
                        Message::Settings(desktop_settings::Action::CollectionSharing(action))
                    })
            ),
            self.settings_section(
                "backup-heading",
                self.settings
                    .backup_view(&self.l, self.font, available)
                    .map(Message::Settings)
            ),
            self.settings_section(
                "csv-heading",
                self.settings
                    .csv_view(&self.l, self.font, available)
                    .map(Message::Settings)
            ),
            self.settings_section(
                "mcp-heading",
                self.settings
                    .mcp_view(&self.l, self.font, available)
                    .map(Message::Settings)
            ),
            self.settings_section("pricing", prices),
            self.settings_section("card-data", card_data),
        ]
        .spacing(22)
        .padding(iced::Padding {
            bottom: 20.0,
            ..iced::Padding::ZERO
        })
        .max_width(660);
        self.panel("settings", scrollable(body).height(Length::Fill).into())
    }

    fn settings_section<'a>(
        &'a self,
        label: &str,
        content: impl Into<Element<'a, Message>>,
    ) -> Element<'a, Message> {
        column![
            self.font.at(22.0, self.l.t(label)).font(brand::TITLE_FONT),
            content.into(),
        ]
        .spacing(8)
        .into()
    }

    fn offer_scanner(&mut self, session: Arc<receive::Session>) -> anyhow::Result<Task<Message>> {
        let task = if let Some(server) = self.settings.sharing.server() {
            server.offer_scanner(&session)?;
            Task::none()
        } else {
            let (server, run) = sleeveleaf::collection_pairing::Server::scanner_only(
                session.address(),
                self.db_path.clone(),
            )?;
            server.offer_scanner(&session)?;
            let id = server.id;
            self.scanner_listener = Some(server);
            Task::perform(run, move |_| Message::ScannerListenerEnded(id))
        };
        self.pairing = Some(session);
        Ok(task)
    }

    fn pair_view(&self) -> Element<'_, Message> {
        if !self.settings.sharing.has_devices() {
            return self.panel(
                "pair-title",
                column![
                    self.font.text(self.l.t("pair-first")),
                    self.action("settings", Message::View(View::Settings))
                ]
                .spacing(14)
                .into(),
            );
        }
        let control: Element<'_, Message> = if self.pairing.is_some() {
            column![
                self.font.text(self.l.t("pair-expires")),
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
                .text_size(self.font.base())
                .width(180),
                button(self.font.text(self.l.t("start-receive")))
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
            column![
                self.font.at(
                    22.0,
                    self.selected_catalog()
                        .map(|set| set.name.clone())
                        .unwrap_or_default()
                ),
                self.font.text(self.l.t("pair-help")),
                control
            ]
            .spacing(18)
            .into(),
        )
    }

    fn oracle_view<'a>(&'a self, p: &'a Printing) -> Element<'a, Message> {
        let header = column![self.font.at(13.0, self.l.t("oracle-heading"))].spacing(8);
        let body = match p.oracle_text.as_deref() {
            None => header.push(self.font.at(14.0, self.l.t("oracle-not-cached"))),
            Some([]) => header.push(self.font.at(14.0, self.l.t("oracle-empty"))),
            Some(sections) => {
                let contents = sections.iter().fold(header, |c, section| {
                    c.push(self.oracle_section_view(section))
                });
                contents.push(self.font.at(12.0, self.l.t("oracle-source")))
            }
        };
        container(body)
            .padding([11, 14])
            .width(Length::Fill)
            .style(container::rounded_box)
            .into()
    }

    fn oracle_section_view<'a>(&'a self, section: &'a OracleSection) -> Element<'a, Message> {
        Column::new()
            .push_maybe(
                section
                    .heading
                    .as_ref()
                    .map(|name| self.font.at(15.0, name)),
            )
            .push(oracle_text::view(
                &section.text,
                &self.summary_icons,
                self.font,
            ))
            .spacing(4)
            .into()
    }

    fn face_rules_view<'a>(
        &'a self,
        p: &'a Printing,
        name: &'a str,
    ) -> Option<Element<'a, Message>> {
        let canonical: Vec<_> = p.name.split(" // ").collect();
        if canonical.len() < 2 {
            return None;
        }
        let printed: Vec<_> = name.split(" // ").collect();
        let names = if printed.len() == canonical.len() {
            &printed
        } else {
            &canonical
        };
        let costs = p
            .mana_costs
            .as_deref()
            .filter(|costs| costs.len() == canonical.len());
        let types = p.classification.faces.as_deref().unwrap_or_default();
        let ordered_types =
            types.len() == canonical.len() && types.iter().all(|face| face.name.is_none());

        // The cache omits empty Oracle sections. Match by canonical name, not position.
        // Keep unnamed or ambiguous text visible once without assigning it to the wrong face.
        let mut rules = vec![Vec::new(); canonical.len()];
        let mut shared = Vec::new();
        for section in p.oracle_text.as_deref().unwrap_or_default() {
            if let Some(face_rules) = section
                .heading
                .as_deref()
                .and_then(|name| face_index(&canonical, name))
                .and_then(|index| rules.get_mut(index))
            {
                face_rules.push(section);
            } else {
                shared.push(section);
            }
        }

        let mut view = column![self.font.at(13.0, self.l.t("oracle-heading"))].spacing(8);
        for (index, ((&name, &canonical_name), sections)) in
            names.iter().zip(&canonical).zip(rules).enumerate()
        {
            let cost = costs
                .and_then(|costs| costs.get(index))
                .map(|cost| cost.trim())
                .filter(|cost| !cost.is_empty());
            let type_line = if ordered_types {
                types.get(index)
            } else if face_index(&canonical, canonical_name) == Some(index) {
                let mut matching = types
                    .iter()
                    .filter(|face| face.name.as_deref() == Some(canonical_name));
                matching.next().filter(|_| matching.next().is_none())
            } else {
                None
            }
            .and_then(|face| face.types.as_ref())
            .map(|types| types.type_line.as_str());
            let mut heading = row![
                self.font
                    .at(23.0, name)
                    .font(brand::TITLE_FONT)
                    .shaping(text::Shaping::Advanced)
                    .wrapping(text::Wrapping::WordOrGlyph)
                    .width(Length::Fill)
            ]
            .spacing(8)
            .align_y(Alignment::Center);
            if let Some(cost) = cost {
                let mana =
                    self.mana_tooltip(self.mana_cost_symbols(cost, 14.0, false), cost.to_owned());
                heading = heading.push(container(mana).max_width(150));
            }
            let mut face = column![heading]
                .push_maybe(type_line.map(|line| self.font.at(14.0, line)))
                .spacing(5);
            for section in sections {
                face = face.push(oracle_text::view(
                    &section.text,
                    &self.summary_icons,
                    self.font,
                ));
            }
            view = view.push(
                container(face)
                    .padding([10, 14])
                    .width(Length::Fill)
                    .style(container::rounded_box),
            );
        }
        for section in shared {
            view = view.push(self.oracle_section_view(section));
        }
        let footer = match p.oracle_text.as_deref() {
            None => self.font.at(14.0, self.l.t("oracle-not-cached")),
            Some([]) => self.font.at(14.0, self.l.t("oracle-empty")),
            Some(_) => self.font.at(12.0, self.l.t("oracle-source")),
        };
        Some(view.push(footer).into())
    }

    fn art_credit(&self, p: &Printing) -> Option<Element<'_, Message>> {
        let mut credits = Vec::new();
        if let Some(year) = p.release_year {
            credits.push(span(year.to_string()));
        }
        for (index, artist) in p.artists.iter().enumerate() {
            if !credits.is_empty() {
                credits.push(span(self.l.t(if index == 0 {
                    "art-credit-separator"
                } else {
                    "art-artist-separator"
                })));
            }
            credits.push(
                span(self.artist_credit(artist))
                    .underline(true)
                    .link(artist.name.clone()),
            );
        }
        (!credits.is_empty()).then(|| {
            rich_text(credits)
                .size(self.font.scale(13.0))
                .on_link_click(Message::BrowseArtist)
                .into()
        })
    }

    fn detail_copies(&self, c: &Catalog, p: &Printing) -> Vec<&Entry> {
        let filters = &self.gallery_state(self.detail_back).filters;
        let copies = if self.detail_from_collection {
            &self.copies
        } else {
            self.gallery_entries(self.detail_back)
        };
        let ids: HashSet<_> = c
            .printings
            .iter()
            .filter(|q| {
                q.number == p.number && (self.detail_from_collection || filters.matches_artist(q))
            })
            .map(|q| q.id.as_str())
            .collect();
        copies
            .iter()
            .filter(|e| {
                e.finish == self.detail_finish
                    && e.language == self.detail_language
                    && ids.contains(e.printing_id.as_str())
            })
            .collect()
    }

    fn detail_price(&self, p: &Printing) -> Option<(i64, &str)> {
        self.prices.printing_quote(p, &self.detail_finish)
    }

    fn can_refresh_card_price(&self, p: &Printing) -> bool {
        self.prices_on
            && self.db.is_some()
            && !p.is_manual()
            && self.prices.source().supports_finish(&self.detail_finish)
            && p.finishes.contains(&self.detail_finish)
    }

    fn price_label(&self, cents: impl Into<i128>) -> String {
        let cents = cents.into();
        let amount = format!(
            "{}{}{:02}",
            cents / 100,
            self.l.decimal_separator(),
            cents % 100
        );
        self.fmt(self.price_amount_key(), &[("amount", amount)])
    }

    fn price_amount_key(&self) -> &'static str {
        match self.prices.source() {
            PriceSource::Cardmarket => "price-eur",
            PriceSource::Scryfall => "price-usd",
        }
    }

    fn price_date_key(&self) -> &'static str {
        match self.prices.source() {
            PriceSource::Cardmarket => "price-trend-date",
            PriceSource::Scryfall => "price-scryfall-date",
        }
    }

    fn dated_quote_view(&self, cents: i64, date: &str) -> Element<'_, Message> {
        column![
            self.font.at(23.0, self.price_label(cents)),
            self.font.at(
                11.0,
                self.fmt(self.price_date_key(), &[("date", date.into())])
            ),
        ]
        .spacing(2)
        .into()
    }

    fn detail_printing(&self) -> Option<(&Catalog, &Printing)> {
        let c = self.selected_catalog()?;
        Some((c, c.printing(&self.detail)?))
    }

    fn detail_zoom_art(&self) -> Option<&image::Handle> {
        if self.view != View::Details || self.refresh_review.is_some() {
            return None;
        }
        let (_, printing) = self.detail_printing()?;
        printing.image.as_ref()?;
        self.art.get(&printing.id, card_art::Size::Original)
    }

    fn card_zoom_overlay(&self) -> Option<Element<'_, Message>> {
        let handle = self
            .card_zoom_open
            .then(|| self.detail_zoom_art())
            .flatten()?;
        let (catalog, printing) = self.detail_printing()?;
        let reference_caption = self
            .detail_copies(catalog, printing)
            .iter()
            .any(|entry| entry.language != printing.lang)
            .then(|| {
                self.font
                    .at(13.0, self.image_language_caption(printing))
                    .color(Color::WHITE)
            });
        let backdrop = mouse_area(
            container(space().width(Length::Fill).height(Length::Fill))
                .style(|_| container::background(Color::BLACK.scale_alpha(0.78))),
        )
        .on_press(Message::CloseCardZoom);
        let artwork = container(
            column![]
                .push_maybe(reference_caption)
                .push(opaque(image(handle.clone())))
                .spacing(6)
                .align_x(Alignment::Center),
        )
        .padding(24)
        .center(Length::Fill);
        let close = container(self.action("close", Message::CloseCardZoom))
            .padding(16)
            .align_x(Alignment::End)
            .width(Length::Fill);
        Some(stack![backdrop, artwork, close].into())
    }

    fn image_language_caption(&self, printing: &Printing) -> String {
        self.fmt(
            "representative-image",
            &[("language", self.l.language(&printing.lang))],
        )
    }

    fn read_detail_note(&self) -> anyhow::Result<Option<String>> {
        match self.db.as_ref().zip(self.detail_printing()) {
            Some((db, (c, card))) => db.card_note(&c.code, &card.number, &self.detail_finish),
            None => Ok(None),
        }
    }

    fn can_edit_faction(c: &Catalog, card: &Printing) -> bool {
        !c.code.is_empty() && card.collector_number().is_some()
    }

    fn custom_faction(&self, c: &Catalog, card: &Printing) -> &str {
        self.faction_labels
            .get(&c.code)
            .and_then(|labels| labels.get(&card.number))
            .map_or("", String::as_str)
    }

    fn card_actions_button(&self) -> Element<'_, Message> {
        let trigger = button(self.font.at(20.0, self.l.t("detail-actions-symbol")))
            .style(button::secondary)
            .padding([3, 10])
            .height(34)
            .on_press(Message::ToggleCardActions);
        if self.detail_panel.is_menu() {
            return trigger.into();
        }
        tooltip(
            trigger,
            self.font.at(13.0, self.l.t("detail-actions")),
            tooltip::Position::Bottom,
        )
        .gap(5)
        .padding(7)
        .delay(Duration::from_millis(300))
        .style(container::bordered_box)
        .into()
    }

    fn detail_actions(
        &self,
        can_edit_faction: bool,
        can_refresh_price: bool,
        copies: &[&Entry],
    ) -> Element<'_, Message> {
        let action = |key, message| {
            self.quiet(key, message)
                .width(Length::Fill)
                .padding([7, 12])
        };
        let note_label = if self.detail_note.is_some() {
            "note-edit"
        } else {
            "note-add"
        };
        let deck_pickers: Vec<_> = copies
            .iter()
            .copied()
            .filter(|_| self.detail_back != View::Deck)
            .filter_map(|entry| Some(column![self.attach_to_deck_picker(entry)?].spacing(4)))
            .collect();
        let list = if matches!(self.detail_panel, DetailPanel::DeckPicker) {
            column![action("back", Message::ToggleDetailDeckPicker)]
                .push(
                    scrollable(
                        Column::with_children(deck_pickers.into_iter().map(Into::into)).spacing(8),
                    )
                    .height(Length::Shrink),
                )
                .spacing(5)
        } else {
            column![action(note_label, Message::OpenCardNote)]
                .push_maybe(
                    (!deck_pickers.is_empty())
                        .then(|| action("deck-attach", Message::ToggleDetailDeckPicker)),
                )
                .push_maybe(
                    can_edit_faction.then(|| action("faction-input", Message::OpenCustomFaction)),
                )
                .push_maybe(can_refresh_price.then(|| {
                    button(self.font.at(14.0, self.l.t("price-refresh-action")))
                        .style(button::text)
                        .width(Length::Fill)
                        .padding([7, 12])
                        .on_press_maybe(
                            self.price_lookup
                                .is_none()
                                .then_some(Message::RefreshCardPrice),
                        )
                }))
        };
        container(
            container(list)
                .max_width(225)
                .max_height(280)
                .padding(4)
                .style(container::bordered_box),
        )
        .align_right(Length::Fill)
        .padding(iced::Padding {
            top: 42.0,
            ..iced::Padding::ZERO
        })
        .into()
    }

    fn detail_note_editor(&self) -> Option<Element<'_, Message>> {
        if let DetailPanel::Note(content) = &self.detail_panel {
            let original = self.detail_note.as_deref().unwrap_or_default();
            return Some(
                column![
                    self.font.at(13.0, self.l.t("note-label")),
                    text_editor(content)
                        .id(NOTE_ID)
                        .placeholder(self.l.t("note-placeholder"))
                        .on_action(Message::EditCardNote)
                        .height(100)
                        .size(self.font.scale(15.0))
                        .padding(8),
                    row![
                        button(self.font.at(14.0, self.l.t("note-save")))
                            .padding([8, 12])
                            .on_press_maybe(
                                (content.text().trim() != original)
                                    .then_some(Message::SaveCardNote)
                            ),
                        self.quiet("detail-cancel", Message::CloseDetailPanel)
                    ]
                    .spacing(8),
                ]
                .max_width(560)
                .spacing(5)
                .into(),
            );
        }
        None
    }

    fn detail_storage_location(&self, printing: &Printing) -> Element<'_, Message> {
        let label = self.l.t("storage-location");
        let body = if let DetailPanel::StorageLocation(draft) = &self.detail_panel {
            column![
                text_input(&self.l.t("storage-location-placeholder"), draft)
                    .size(self.font.base())
                    .id(STORAGE_LOCATION_ID)
                    .on_input(Message::EditStorageLocation)
                    .on_submit(Message::SaveStorageLocation)
                    .padding(8),
                row![
                    self.action("storage-location-save", Message::SaveStorageLocation),
                    self.quiet("detail-cancel", Message::CloseDetailPanel)
                ]
                .spacing(6),
            ]
            .spacing(5)
        } else {
            let location =
                self.storage_locations
                    .get(printing, &self.detail_language, &self.detail_finish);
            column![]
                .push_maybe(
                    location
                        .map(|location| self.font.text(location).shaping(text::Shaping::Advanced)),
                )
                .push(self.quiet(
                    if location.is_some() {
                        "storage-location-edit"
                    } else {
                        "storage-location-add"
                    },
                    Message::OpenStorageLocation,
                ))
                .spacing(4)
        };
        column![self.font.at(12.0, label), body].spacing(3).into()
    }

    fn detail_saved_note(&self) -> Option<Element<'_, Message>> {
        let note = self.detail_note.as_ref()?;
        (!matches!(self.detail_panel, DetailPanel::Note(_))).then(|| {
            column![
                self.font.at(12.0, self.l.t("note-label")),
                self.font
                    .at(15.0, note)
                    .width(Length::Fill)
                    .shaping(text::Shaping::Advanced),
            ]
            .spacing(3)
            .into()
        })
    }

    fn detail_faction_editor(&self, c: &Catalog, card: &Printing) -> Option<Element<'_, Message>> {
        let DetailPanel::Faction(draft) = &self.detail_panel else {
            return None;
        };
        Some(
            column![
                row![
                    text_input(&self.l.t("faction-input"), draft)
                        .size(self.font.base())
                        .id(FACTION_ID)
                        .on_input(Message::FactionLabel)
                        .padding(8)
                        .width(230),
                    button(self.font.at(14.0, self.l.t("faction-save")))
                        .padding([8, 12])
                        .on_press_maybe(
                            (draft.trim() != self.custom_faction(c, card))
                                .then_some(Message::SaveFaction)
                        ),
                    self.quiet("detail-cancel", Message::CloseDetailPanel),
                ]
                .spacing(8)
                .wrap(),
                self.font.at(13.0, self.l.t("faction-hint")),
            ]
            .spacing(4)
            .into(),
        )
    }

    fn printing_variants_view(
        &self,
        catalog: &Catalog,
        printing: &Printing,
        language: Option<&str>,
    ) -> Option<Element<'_, Message>> {
        let number = printing.collector_number()?;
        let finish = ManualFinish::ALL
            .into_iter()
            .find(|f| f.key() == self.detail_finish)?;
        let variants = other_variants(
            owned_variants(catalog, number, &self.copies),
            finish,
            language,
        );
        let rows: Vec<Element<'_, Message>> = variants
            .into_iter()
            .filter_map(|variant| {
                let url =
                    DeepLink::variant_url(&catalog.code, number, variant.finish, variant.language)?;
                let label = format!(
                    "{} · {} · {}",
                    self.l.language(variant.language),
                    self.l.t(variant.finish.key()),
                    self.format_count("copy-count", variant.quantity),
                );
                Some(
                    button(self.font.at(15.0, label).shaping(text::Shaping::Advanced))
                        .on_press(Message::InspectRelated(url))
                        .padding([5, 9])
                        .width(Length::Fill)
                        .style(card_surface)
                        .into(),
                )
            })
            .collect();
        if rows.is_empty() {
            return None;
        }
        Some(
            column![
                rule::horizontal(1),
                self.font
                    .at(19.0, self.l.t("other-printing-variants"))
                    .font(brand::TITLE_FONT),
                Column::with_children(rows).spacing(6),
            ]
            .spacing(6)
            .padding(iced::padding::top(5))
            .into(),
        )
    }

    fn related_cards_view(&self, printing: &Printing) -> Option<Element<'_, Message>> {
        let finish = ManualFinish::ALL
            .into_iter()
            .find(|f| f.key() == self.detail_finish)?;
        let index = self.owned_relations.get_or_init(|| {
            OwnedRelations::new(self.sets.iter().map(|set| &set.catalog), &self.copies)
        });
        let related = index.for_card(&printing.set, printing.collector_number()?, finish)?;
        if related.is_empty() {
            return None;
        }
        let mut section = column![
            rule::horizontal(1),
            self.font
                .at(19.0, self.l.t("related-in-collection"))
                .font(brand::TITLE_FONT)
        ]
        .spacing(6);
        for (is_printing, heading) in [
            (true, "related-other-printings"),
            (false, "related-game-links"),
        ] {
            let rows = related
                .iter()
                .filter(|row| (row.relation == Relation::OtherPrinting) == is_printing);
            let count = rows.clone().count();
            if count == 0 {
                continue;
            }
            let remaining = if is_printing {
                count.saturating_sub(RELATED_PRINTINGS_PREVIEW)
            } else {
                0
            };
            let visible = if self.show_all_related_printings {
                count
            } else {
                count - remaining
            };
            let mut heading = row![self.font.at(13.0, self.l.t(heading))]
                .spacing(8)
                .align_y(Alignment::Center);
            if remaining > 0 {
                let label = if self.show_all_related_printings {
                    self.l.t("related-show-fewer")
                } else {
                    self.format_count("related-show-more", remaining as u64)
                };
                heading = heading.push(
                    button(self.font.at(14.0, label))
                        .on_press(Message::ToggleRelatedPrintings)
                        .padding([3, 8])
                        .style(button::text),
                );
            }
            section = section.push(heading.wrap());
            for item in rows.take(visible) {
                let card = item.card;
                let Some(destination) = card
                    .finishes
                    .iter()
                    .copied()
                    .find(|&f| f == finish)
                    .or_else(|| card.finishes.first().copied())
                else {
                    continue;
                };
                let Some(url) = DeepLink::card_url(&card.set, &card.number, destination.key())
                else {
                    continue;
                };
                let caption = match item.relation {
                    Relation::OtherPrinting => None,
                    Relation::Token => Some("related-token"),
                    Relation::TokenSource => Some("related-token-source"),
                    Relation::Meld => Some("related-meld"),
                    Relation::Linked => Some("related-linked"),
                };
                let mut detail = card.set_name.clone();
                if let Some(year) = card.release_year {
                    detail.push_str(&format!(" · {year}"));
                }
                detail.push_str(&format!(" · #{}", card.number));
                for label in caption
                    .into_iter()
                    .chain((destination != ManualFinish::Nonfoil).then_some(destination.key()))
                {
                    detail.push_str(" · ");
                    detail.push_str(&self.l.t(label));
                }
                let show_name = !is_printing || card.name != printing.name;
                let content = column![]
                    .push_maybe(show_name.then(|| {
                        self.font
                            .at(15.0, card.name.as_str())
                            .shaping(text::Shaping::Advanced)
                    }))
                    .push(
                        self.font
                            .at(if show_name { 13.0 } else { 15.0 }, detail)
                            .shaping(text::Shaping::Advanced),
                    )
                    .spacing(1);
                section = section.push(
                    button(content)
                        .on_press(Message::InspectRelated(url))
                        .padding([5, 9])
                        .width(Length::Fill)
                        .style(card_surface),
                );
            }
        }
        Some(section.padding(iced::padding::top(5)).into())
    }

    fn detail_navigation(&self) -> Option<Element<'_, Message>> {
        let (previous, next) = self.detail_neighbors()?;
        let enabled = self.can_step_details();
        let arrow = |glyph, label, step, available| {
            let control = button(self.font.at(19.0, glyph).width(Length::Fill).center())
                .width(self.font.scale(42.0))
                .style(button::secondary)
                .padding([5, 8])
                .on_press_maybe((enabled && available).then_some(Message::StepCard(step)));
            tooltip(
                control,
                self.font.at(13.0, self.l.t(label)),
                tooltip::Position::Bottom,
            )
            .padding(6)
            .gap(4)
            .delay(Duration::from_millis(300))
            .style(container::bordered_box)
        };
        Some(
            row![
                arrow("←", "card-previous", CardStep::Previous, previous.is_some()),
                arrow("→", "card-next", CardStep::Next, next.is_some()),
            ]
            .spacing(6)
            .into(),
        )
    }

    fn detail_caption(
        &self,
        c: &Catalog,
        p: &Printing,
        language: Option<&str>,
    ) -> Element<'_, Message> {
        let [set, number, language] = self.printing_caption_parts(&c.name, p, language);
        let mut spans = Vec::new();
        if let Some(set) = set {
            let link = !c.code.is_empty()
                && self.owned_set_codes.contains(&c.code)
                && !self.navigation_busy();
            spans.push(
                span(set)
                    .underline(link)
                    .link_maybe(link.then(|| c.code.clone())),
            );
        }
        for value in [number, language].into_iter().flatten() {
            if !spans.is_empty() {
                spans.push(span(" · "));
            }
            spans.push(span(value));
        }
        rich_text(spans)
            .size(self.font.base())
            .on_link_click(Message::OpenSavedSet)
            .into()
    }

    fn details(&self) -> Element<'_, Message> {
        let Some((c, p)) = self.detail_printing() else {
            return self.welcome();
        };
        let copies = self.detail_copies(c, p);
        let reference_art = self.detail_language != p.lang;
        let show_image_language = reference_art && p.image.is_some();
        let empty = HashMap::new();
        let labels = self.faction_labels.get(&c.code).unwrap_or(&empty);
        let by_number = album::factions_by_number(c, labels);
        let factions = by_number
            .get(p.number.as_str())
            .into_iter()
            .flatten()
            .copied();
        let badges =
            finish_badges(p, &self.detail_finish).map(|(badge, label)| self.badge(badge, label));
        let mut tags = Row::with_children(badges)
            .spacing(6)
            .align_y(Alignment::Center);
        if self.detail_finish == "foil" {
            tags = tags.push(
                container(self.font.at(13.0, self.l.t("foil")))
                    .padding([4, 8])
                    .style(container::rounded_box),
            );
        }
        let tags = factions.fold(tags, |row, label| {
            row.push(
                container(self.font.at(13.0, label.to_owned()))
                    .padding([4, 8])
                    .style(container::rounded_box),
            )
        });
        let name = if reference_art {
            &p.name
        } else {
            p.display_name()
        };
        let language = Some(self.detail_language.as_str());
        let caption = || self.detail_caption(c, p, language);
        let faces = self.face_rules_view(p, name);
        let is_split = faces.is_some();
        let heading: Element<'_, Message> = if is_split {
            container(caption()).width(Length::Fill).into()
        } else {
            self.font
                .text(name)
                .font(brand::TITLE_FONT)
                .shaping(text::Shaping::Advanced)
                .size(self.font.scale(30.0))
                .width(Length::Fill)
                .into()
        };
        let mut title = row![heading].spacing(10).align_y(Alignment::Center);
        if !is_split && let Some(cost) = self.mana_cost_view(p) {
            title = title.push(container(cost).max_width(150));
        }
        if !p.is_manual()
            && let Ok(id) = uuid::Uuid::parse_str(&p.id)
        {
            title = title.push(self.refresh_details_button(Some(id)));
        }
        if matches!(self.detail_panel, DetailPanel::Closed) || self.detail_panel.is_menu() {
            title = title.push(self.card_actions_button());
        }
        let right = column![title]
            .push_maybe((!is_split).then(caption))
            .push_maybe(
                p.is_manual()
                    .then(|| self.font.at(13.0, self.l.t("manual-card-details"))),
            )
            .push_maybe(
                (printing_rarity_badge(p).is_some()
                    || !p.card_types.is_empty()
                    || p.colors.is_some()
                    || matches!(self.detail_finish.as_str(), "foil" | "etched")
                    || by_number.contains_key(p.number.as_str()))
                .then(|| tags.wrap()),
            )
            .push(faces.unwrap_or_else(|| self.oracle_view(p)))
            .push_maybe(self.detail_note_editor())
            .push_maybe(
                self.detail_price(p)
                    .map(|(cents, date)| self.dated_quote_view(cents, date)),
            )
            .push_maybe(self.detail_faction_editor(c, p))
            .push_maybe(self.printing_variants_view(c, p, language))
            .push_maybe(self.related_cards_view(p))
            .spacing(8)
            .width(Length::Fill);
        let copy_rows = copies.iter().copied().map(|e| {
            let quantity = row![self.font.text(self.count(e.quantity))]
                .spacing(10)
                .align_y(Alignment::Center);
            let quantity = if self.detail_back == View::Deck {
                if !self.detail_from_collection {
                    quantity.push(self.quiet(
                        "deck-detach",
                        Message::Deck(decks_view::Action::Detach(e.clone())),
                    ))
                } else {
                    quantity
                }
            } else {
                quantity
                    .push(self.quiet("copy-remove", Message::CopyQty(e.clone(), false)))
                    .push(self.quiet("copy-add", Message::CopyQty(e.clone(), true)))
            };
            quantity.wrap().into()
        });
        let preview = self.art_view(p, 370.0, &self.detail_finish, card_rim::Motion::Continuous);
        let preview = if self.detail_zoom_art().is_some() {
            tooltip(
                button(preview)
                    .style(button::text)
                    .padding(0)
                    .on_press(Message::OpenCardZoom),
                self.font.at(13.0, self.l.t("enlarge-card-art")),
                tooltip::Position::Bottom,
            )
            .style(container::bordered_box)
            .padding(6)
            .delay(Duration::from_millis(300))
            .into()
        } else {
            preview
        };
        let art = column![preview]
            .push_maybe(self.art_credit(p))
            .push_maybe(
                show_image_language.then(|| self.font.at(12.0, self.image_language_caption(p))),
            )
            .push_maybe((!copies.is_empty()).then(|| Column::with_children(copy_rows).spacing(4)))
            .push_maybe(self.detail_saved_note())
            .push_maybe((!copies.is_empty()).then(|| self.detail_storage_location(p)))
            .spacing(7)
            .width(270)
            .align_x(Alignment::Center);
        let mut details = stack![row![art, right].spacing(24)];
        if self.detail_panel.is_menu() {
            details = details
                .push(
                    mouse_area(space().width(Length::Fill).height(Length::Fill))
                        .on_press(Message::CloseDetailPanel),
                )
                .push(self.detail_actions(
                    Self::can_edit_faction(c, p),
                    self.can_refresh_card_price(p),
                    &copies,
                ));
        }
        self.panel(
            if self.detail_back == View::Deck {
                "decks"
            } else {
                "collection"
            },
            scrollable(details)
                .id(DETAIL_SCROLL_ID)
                .height(Length::Fill)
                .into(),
        )
    }
}

fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color::from_rgb8(r, g, b)
}

fn mana_chip(theme: &Theme) -> container::Style {
    let accent = theme.extended_palette().background.strong;
    container::Style {
        text_color: Some(accent.text),
        background: Some(accent.color.into()),
        border: iced::border::rounded(7),
        ..Default::default()
    }
}

fn saved_face_costs(p: &Printing) -> Vec<&str> {
    p.mana_costs
        .iter()
        .flatten()
        .map(|cost| cost.trim())
        .filter(|cost| !cost.is_empty())
        .collect()
}

fn face_index(names: &[&str], name: &str) -> Option<usize> {
    let mut matching = names
        .iter()
        .enumerate()
        .filter(|&(_, candidate)| *candidate == name);
    let (index, _) = matching.next()?;
    matching.next().is_none().then_some(index)
}

fn mana_symbols(cost: &str) -> impl Iterator<Item = &str> {
    cost.strip_prefix('{')
        .and_then(|cost| cost.strip_suffix('}'))
        .unwrap_or(cost)
        .split("}{")
}

fn tile_mana_width(cost: &str) -> f32 {
    if cost.is_empty() {
        return 0.0;
    }
    let widths = mana_symbols(cost).map(|symbol| {
        if symbol.len() > 1 && SymbolIcon::from_mana_code(symbol).is_none() {
            22.0
        } else {
            16.0
        }
    });
    widths.sum::<f32>() - 2.0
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

fn make_qr(pairing: &impl serde::Serialize) -> Option<image::Handle> {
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
                        buffer.get_mut(i..i + 3)?.fill(0);
                    }
                }
            }
        }
    }
    let pixels = u32::try_from(pixels).ok()?;
    Some(image::Handle::from_rgba(pixels, pixels, buffer))
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::{
        Rectangle,
        advanced::widget::{Id, Operation},
    };
    use sleeveleaf::sources::PriceSnapshot;

    #[derive(Default)]
    struct VisibleText(HashMap<String, Rectangle>);

    impl Operation for VisibleText {
        fn traverse(&mut self, traverse: &mut dyn FnMut(&mut dyn Operation)) {
            traverse(self);
        }

        fn text(&mut self, _: Option<&Id>, bounds: Rectangle, text: &str) {
            self.0.insert(text.to_owned(), bounds);
        }
    }

    #[test]
    fn collection_shows_a_heading_above_onboarding_and_owned_cards() -> anyhow::Result<()> {
        use anyhow::Context;
        use iced::{
            Size,
            advanced::{
                layout::{Layout, Limits},
                renderer::Headless,
                widget::Tree,
            },
        };

        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("copies.db");
        let (mut app, _) = App::open_at(path.clone(), tmp.path().join("art"), true);
        let renderer = iced::futures::executor::block_on(iced::Renderer::new(
            brand::BODY_FONT,
            iced::Pixels(16.0),
            Some("tiny-skia"),
        ))
        .context("headless renderer")?;
        let heading_precedes = |app: &App, next: &str| -> anyhow::Result<()> {
            let mut view = app.view();
            let mut tree = Tree::new(view.as_widget());
            let widget = view.as_widget_mut();
            let node = widget.layout(
                &mut tree,
                &renderer,
                &Limits::new(Size::ZERO, Size::new(1080.0, 770.0)),
            );
            let mut visible = VisibleText::default();
            widget.operate(&mut tree, Layout::new(&node), &renderer, &mut visible);
            let heading = visible.0.get("Collection").context("collection heading")?;
            let header_item = visible.0.get("Settings").context("navigation label")?;
            let content = visible
                .0
                .iter()
                .find(|(label, _)| label.replace(['\u{2068}', '\u{2069}'], "") == next)
                .map(|(_, bounds)| bounds)
                .context("collection content")?;
            assert!(header_item.y < heading.y && heading.y + heading.height <= content.y);
            Ok(())
        };

        heading_precedes(&app, "Add your first card")?;
        Store::open(&path)?.add_manual_cards(
            uuid::Uuid::new_v4(),
            &[sleeveleaf::catalog::ManualCard {
                name: "Paper Lantern".into(),
                language: "en".into(),
                quantity: 1,
                ..Default::default()
            }],
        )?;
        assert!(app.reload_inventory());
        heading_precedes(&app, "1 unique card")
    }

    fn about_clicker()
    -> anyhow::Result<impl Fn(&App, &str) -> anyhow::Result<(VisibleText, Message)>> {
        use anyhow::Context;
        use iced::{
            Event, Size,
            advanced::{
                Shell, clipboard,
                layout::{Layout, Limits},
                renderer::Headless,
                widget::Tree,
            },
            mouse,
        };

        let renderer = iced::futures::executor::block_on(iced::Renderer::new(
            brand::BODY_FONT,
            iced::Pixels(16.0),
            Some("tiny-skia"),
        ))
        .context("headless renderer")?;
        Ok(move |app: &App, label: &str| {
            let mut view = app.view();
            let mut tree = Tree::new(view.as_widget());
            let widget = view.as_widget_mut();
            let size = Size::new(900.0, 650.0);
            let node = widget.layout(&mut tree, &renderer, &Limits::new(size, size));
            let layout = Layout::new(&node);
            let mut visible = VisibleText::default();
            widget.operate(&mut tree, layout, &renderer, &mut visible);
            let target = visible.0.get(label).with_context(|| label.to_owned())?;
            let mut messages = Vec::new();
            for event in [
                mouse::Event::ButtonPressed(mouse::Button::Left),
                mouse::Event::ButtonReleased(mouse::Button::Left),
            ] {
                widget.update(
                    &mut tree,
                    &Event::Mouse(event),
                    layout,
                    mouse::Cursor::Available(target.center()),
                    &renderer,
                    &mut clipboard::Null,
                    &mut Shell::new(&mut messages),
                    &node.bounds(),
                );
            }
            assert_eq!(messages.len(), 1, "clicking {label}");
            Ok((visible, messages.pop().context("page navigation")?))
        })
    }

    #[test]
    fn rightmost_about_tab_explains_the_app_and_opens_offline_licenses() -> anyhow::Result<()> {
        use anyhow::Context;

        let tmp = tempfile::tempdir()?;
        let (mut app, _) = App::open_at(tmp.path().join("copies.db"), tmp.path().join("art"), true);
        let click = about_clicker()?;

        let (home, open_about) = click(&app, "About")?;
        let about = home.0.get("About").context("About tab")?;
        for label in ["Collection", "Sets", "Decks", "Settings"] {
            assert!(home.0.get(label).context(label)?.x < about.x);
        }
        let _ = app.update(open_about);
        let (overview, open_licenses) = click(&app, "Read bundled licenses")?;
        for text in [
            "A local collection for paper Magic: The Gathering cards",
            "Connect a trusted agent through the local MCP server to search your collection, add cards, and manage decks.",
            "Scryfall",
            "Cardmarket",
            "Alegreya",
            "Tesseract",
            "Fan content notice",
        ] {
            assert!(overview.0.contains_key(text), "missing {text}");
        }
        assert!(overview.0.keys().any(|text| {
            text.replace(['\u{2068}', '\u{2069}'], "")
                == concat!("Version ", env!("CARGO_PKG_VERSION"))
        }));
        let _ = app.update(open_licenses);
        let (licenses, back) = click(&app, "Back to About")?;
        assert!(
            licenses
                .0
                .contains_key(include_str!("../assets/fonts/alegreya/OFL.txt"))
        );
        assert!(licenses.0.contains_key(include_str!(
            "../android/app/src/main/assets/tessdata/LICENSE"
        )));
        let _ = app.update(back);
        assert!(click(&app, "Read bundled licenses").is_ok());
        Ok(())
    }

    #[test]
    fn about_offers_a_localized_github_button_in_both_themes() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let (mut app, _) = App::open_at(tmp.path().join("copies.db"), tmp.path().join("art"), true);
        let _ = app.update(Message::View(View::About));
        let click = about_clicker()?;
        for (language, label) in [
            (UiLanguage::English, "Project on GitHub"),
            (UiLanguage::German, "Projekt auf GitHub"),
            (UiLanguage::Russian, "Проект на GitHub"),
        ] {
            app.l = I18n::new(language);
            for appearance in [Appearance::Light, Appearance::Dark] {
                app.appearance = appearance;
                let (_, open_project) = click(&app, label)?;
                assert!(matches!(open_project, Message::OpenProject));
            }
        }
        Ok(())
    }

    #[test]
    fn card_details_open_a_linked_owned_card_outside_the_gallery_filter() -> anyhow::Result<()> {
        use anyhow::Context;
        use iced::{
            Event, Size,
            advanced::{
                Shell, clipboard,
                layout::{Layout, Limits},
                renderer::Headless,
                widget::Tree,
            },
            mouse,
        };
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("copies.db");
        let mut store = Store::open(&path)?;
        let caller = uuid::Uuid::from_u128(1);
        let token = uuid::Uuid::from_u128(2);
        let missing = uuid::Uuid::from_u128(3);
        let source: Catalog = serde_json::from_value(serde_json::json!({
            "code": "demo", "name": "Paper Garden", "printings": [
                {"id": caller, "set": "demo", "number": "1", "name": "Lantern Maker",
                 "lang": "en", "finishes": ["nonfoil"], "related_parts": [
                    {"id": token, "component": "token"},
                    {"id": missing, "component": "token"}
                 ]}
            ]
        }))?;
        let targets: Catalog = serde_json::from_value(serde_json::json!({
            "code": "moon", "name": "Paper Workshop", "printings": [
                {"id": token, "set": "moon", "number": "2", "name": "Paper Coin",
                 "lang": "de", "finishes": ["foil"]},
                {"id": missing, "set": "moon", "number": "3", "name": "Paper Crown",
                 "lang": "de", "finishes": ["foil"]}
            ]
        }))?;
        for (c, id, finish, language) in [
            (&source, caller, "nonfoil", "en"),
            (&targets, token, "foil", "de"),
        ] {
            store.cache_full_set(c.clone())?;
            store.apply(
                c,
                &Batch {
                    id: uuid::Uuid::new_v4(),
                    set: c.code.clone(),
                    entries: vec![Entry {
                        printing_id: id.to_string(),
                        language: language.into(),
                        finish: finish.into(),
                        quantity: 1,
                    }],
                },
            )?;
        }
        let (mut app, _) = App::open_at(path, tmp.path().join("art"), true);
        let _ = app.apply_gallery_filter(|filters| filters.language = Some("en".into()));
        let _ = app.update(Message::InspectCollection(
            "demo".into(),
            caller.to_string(),
            "nonfoil".into(),
            "en".into(),
        ));
        let renderer = iced::futures::executor::block_on(iced::Renderer::new(
            brand::BODY_FONT,
            iced::Pixels(16.0),
            Some("tiny-skia"),
        ))
        .context("headless renderer")?;
        let click = {
            let mut view = app.view();
            let mut tree = Tree::new(view.as_widget());
            let widget = view.as_widget_mut();
            let size = Size::new(900.0, 650.0);
            let node = widget.layout(&mut tree, &renderer, &Limits::new(size, size));
            let layout = Layout::new(&node);
            let mut visible = VisibleText::default();
            widget.operate(&mut tree, layout, &renderer, &mut visible);
            assert!(visible.0.contains_key("Related in your collection"));
            assert!(!visible.0.contains_key("Paper Crown"));
            let target = visible.0.get("Paper Coin").context("linked owned token")?;
            let mut messages = Vec::new();
            for event in [
                mouse::Event::ButtonPressed(mouse::Button::Left),
                mouse::Event::ButtonReleased(mouse::Button::Left),
            ] {
                widget.update(
                    &mut tree,
                    &Event::Mouse(event),
                    layout,
                    mouse::Cursor::Available(target.center()),
                    &renderer,
                    &mut clipboard::Null,
                    &mut Shell::new(&mut messages),
                    &node.bounds(),
                );
            }
            assert_eq!(messages.len(), 1);
            messages.pop().context("linked card action")?
        };
        let _ = app.update(click);
        let (set, printing) = app.detail_printing().context("linked card details")?;
        assert_eq!(
            (
                set.code.as_str(),
                printing.name.as_str(),
                app.detail_finish.as_str()
            ),
            ("moon", "Paper Coin", "foil")
        );
        assert_eq!(app.detail_copies(set, printing)[0].language, "de");
        assert_eq!(
            app.collection_gallery.filters.language.as_deref(),
            Some("en")
        );
        Ok(())
    }

    #[test]
    fn owned_languages_are_separate_gallery_tiles_and_detail_steps() -> anyhow::Result<()> {
        use anyhow::Context;

        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("copies.db");
        let catalog: Catalog = serde_json::from_value(serde_json::json!({
            "code": "demo", "name": "Paper Garden", "printings": [
                {"id": "en-47a", "set": "demo", "number": "47a", "name": "Paper Lantern",
                 "lang": "en", "finishes": ["nonfoil"]},
                {"id": "de-47a", "set": "demo", "number": "47a", "name": "Paper Lantern",
                 "printed_name": "Papierlaterne", "lang": "de", "finishes": ["nonfoil"]},
                {"id": "fr-47a", "set": "demo", "number": "47a", "name": "Paper Lantern",
                 "lang": "fr", "finishes": ["nonfoil"]}
            ]
        }))?;
        let mut store = Store::open(&path)?;
        store.cache_full_set(catalog.clone())?;
        store.apply_album_batch_to(
            &catalog,
            Batch {
                id: uuid::Uuid::new_v4(),
                set: catalog.code.clone(),
                entries: [("en-47a", "en", 3), ("de-47a", "de", 1)]
                    .map(|(id, language, quantity)| Entry {
                        printing_id: id.into(),
                        language: language.into(),
                        finish: "nonfoil".into(),
                        quantity,
                    })
                    .to_vec(),
            },
            Some(decks::DeckTarget::Name("Lanterns")),
        )?;
        let deck = store.deck_named("Lanterns")?.deck.id;
        let (mut app, _) = App::open_at(path, tmp.path().join("art"), true);
        let detail = |app: &App| -> anyhow::Result<_> {
            let (catalog, printing) = app.detail_printing().context("open details")?;
            let copies = app.detail_copies(catalog, printing);
            assert_eq!(copies.len(), 1);
            Ok((copies[0].language.clone(), copies[0].quantity))
        };
        for open in [
            Message::View(View::Collection),
            Message::OpenSavedSet(catalog.code.clone()),
            Message::Deck(decks_view::Action::Open(deck)),
        ] {
            let _ = app.update(open);
            let (_, rows) = app.visible_gallery_rows(app.view, PAGE);
            assert_eq!(
                rows.iter()
                    .map(|r| (r.language, r.display_name(), r.quantity))
                    .collect::<HashSet<_>>(),
                HashSet::from([("de", "Papierlaterne", 1), ("en", "Paper Lantern", 3)])
            );
            let [first, second] = rows.as_slice() else {
                anyhow::bail!("expected exactly two owned tiles");
            };
            let first_copy = (first.language.to_owned(), first.quantity);
            let second_copy = (second.language.to_owned(), second.quantity);
            let _ = app.update(Message::InspectCollection(
                catalog.code.clone(),
                first.printing.id.clone(),
                "nonfoil".into(),
                first_copy.0.clone(),
            ));
            assert_eq!(detail(&app)?, first_copy);
            let _ = app.update(Message::StepCard(CardStep::Next));
            assert_eq!(detail(&app)?, second_copy);
            let _ = app.update(Message::StepCard(CardStep::Previous));
            assert_eq!(detail(&app)?, first_copy);
        }
        let _ = app.open_link("sleeveleaf://variant/demo/47a/nonfoil/de");
        assert_eq!(detail(&app)?, ("de".into(), 1));
        let _ = app.open_link("sleeveleaf://card/demo/47a/nonfoil");
        assert_eq!(detail(&app)?, ("en".into(), 3));
        assert_eq!(app.collection_summary.unique_cards, 1);
        assert_eq!(app.collection_summary.copies, 4);
        assert_eq!(app.coverage(&catalog).fraction(), Some((1, 1)));
        Ok(())
    }

    #[test]
    fn card_details_open_owned_variants_hidden_by_the_gallery_language_filter() -> anyhow::Result<()>
    {
        use anyhow::Context;
        use iced::{
            Event, Size,
            advanced::{
                Shell, clipboard,
                layout::{Layout, Limits},
                renderer::Headless,
                widget::Tree,
            },
            mouse,
        };
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("copies.db");
        let catalog: Catalog = serde_json::from_value(serde_json::json!({
            "code": "demo", "name": "Paper Garden", "printings": [
                {"id": "en-47a", "set": "demo", "number": "47a", "name": "Paper Lantern",
                 "lang": "en", "finishes": ["foil"]},
                {"id": "de-47a", "set": "demo", "number": "47a", "name": "Paper Lantern",
                 "printed_name": "Papierlaterne", "lang": "de", "finishes": ["nonfoil"]}
            ]
        }))?;
        let mut store = Store::open(&path)?;
        store.cache_full_set(catalog.clone())?;
        store.apply(
            &catalog,
            &Batch {
                id: uuid::Uuid::new_v4(),
                set: catalog.code.clone(),
                entries: [("en-47a", "en", "foil", 1), ("de-47a", "de", "nonfoil", 2)]
                    .map(|(id, language, finish, quantity)| Entry {
                        printing_id: id.into(),
                        language: language.into(),
                        finish: finish.into(),
                        quantity,
                    })
                    .to_vec(),
            },
        )?;
        let (mut app, _) = App::open_at(path, tmp.path().join("art"), true);
        let _ = app.apply_gallery_filter(|filters| filters.language = Some("en".into()));
        let _ = app.update(Message::InspectCollection(
            catalog.code,
            "en-47a".into(),
            "foil".into(),
            "en".into(),
        ));
        let renderer = iced::futures::executor::block_on(iced::Renderer::new(
            brand::BODY_FONT,
            iced::Pixels(16.0),
            Some("tiny-skia"),
        ))
        .context("headless renderer")?;
        let click = {
            let mut view = app.view();
            let mut tree = Tree::new(view.as_widget());
            let widget = view.as_widget_mut();
            let size = Size::new(1050.0, 770.0);
            let node = widget.layout(&mut tree, &renderer, &Limits::new(size, size));
            let layout = Layout::new(&node);
            let mut visible = VisibleText::default();
            widget.operate(&mut tree, layout, &renderer, &mut visible);
            assert!(visible.0.contains_key("Other versions of this printing"));
            assert!(!visible.0.contains_key("Related in your collection"));
            let target = visible
                .0
                .iter()
                .find_map(|(label, bounds)| {
                    (label.replace(['\u{2068}', '\u{2069}'], "") == "German · Nonfoil · 2 copies")
                        .then_some(bounds)
                })
                .context("owned German nonfoil variant with its count")?;
            let mut messages = Vec::new();
            for event in [
                mouse::Event::ButtonPressed(mouse::Button::Left),
                mouse::Event::ButtonReleased(mouse::Button::Left),
            ] {
                widget.update(
                    &mut tree,
                    &Event::Mouse(event),
                    layout,
                    mouse::Cursor::Available(target.center()),
                    &renderer,
                    &mut clipboard::Null,
                    &mut Shell::new(&mut messages),
                    &node.bounds(),
                );
            }
            assert_eq!(messages.len(), 1);
            messages.pop().context("variant click")?
        };
        let _ = app.update(click);
        let (catalog, printing) = app.detail_printing().context("variant details")?;
        assert_eq!(printing.display_name(), "Papierlaterne");
        let copies = app.detail_copies(catalog, printing);
        assert_eq!(copies.len(), 1);
        assert_eq!(
            (
                copies[0].language.as_str(),
                copies[0].finish.as_str(),
                copies[0].quantity
            ),
            ("de", "nonfoil", 2)
        );
        assert_eq!(app.detail_back, View::Collection);
        assert_eq!(
            app.collection_gallery.filters.language.as_deref(),
            Some("en")
        );
        Ok(())
    }

    #[test]
    fn internal_variant_links_use_the_displayed_snapshot_but_external_links_refresh()
    -> anyhow::Result<()> {
        use anyhow::Context;

        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("copies.db");
        let mut external = Store::open(&path)?;
        let catalog = deck_fixture()?;
        external.cache_full_set(catalog.clone())?;
        let add = |external: &mut Store, finishes: &[&str]| {
            external.apply(
                &catalog,
                &Batch {
                    id: uuid::Uuid::new_v4(),
                    set: catalog.code.clone(),
                    entries: finishes
                        .iter()
                        .map(|&finish| Entry {
                            printing_id: "en-47a".into(),
                            language: "en".into(),
                            finish: finish.into(),
                            quantity: 1,
                        })
                        .collect(),
                },
            )
        };
        add(&mut external, &["nonfoil", "foil"])?;
        let (mut app, _) = App::open_at(path, tmp.path().join("art"), true);
        let _ = app.open_link("sleeveleaf://variant/demo/47a/nonfoil/en");
        assert_eq!(app.detail_finish, "nonfoil");

        // Simulate an MCP write before the next inventory poll.
        add(&mut external, &["foil"])?;
        let foil_link = "sleeveleaf://variant/demo/47a/foil/en";
        let quantity = |app: &App| -> anyhow::Result<u32> {
            let (catalog, printing) = app.detail_printing().context("variant details")?;
            Ok(app
                .detail_copies(catalog, printing)
                .iter()
                .map(|e| e.quantity)
                .sum())
        };
        let _ = app.update(Message::InspectRelated(foil_link.into()));
        assert_eq!(app.detail_finish, "foil");
        assert_eq!(quantity(&app)?, 1);

        let _ = app.open_link(foil_link);
        assert_eq!(quantity(&app)?, 2);
        Ok(())
    }

    #[test]
    fn card_details_preview_limits_only_other_printings_and_expands_in_year_order()
    -> anyhow::Result<()> {
        use anyhow::Context;
        use iced::{
            Size,
            advanced::{
                layout::{Layout, Limits},
                renderer::Headless,
                widget::Tree,
            },
        };
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("copies.db");
        let mut store = Store::open(&path)?;
        let source = uuid::Uuid::from_u128(1);
        let token = uuid::Uuid::from_u128(2);
        let oracle = uuid::Uuid::from_u128(3);
        let names = [
            (1, Some(1980)),
            (2, Some(2000)),
            (3, Some(2020)),
            (4, Some(2019)),
            (5, Some(2021)),
            (6, Some(2018)),
            (7, None),
        ];
        let mut printings: Vec<_> = names
            .into_iter()
            .map(|(number, year)| {
                let id = uuid::Uuid::from_u128(if number == 1 { 1 } else { number + 10 });
                serde_json::json!({
                    "id": id, "set": "demo", "number": number.to_string(), "name": "Lantern Maker",
                    "lang": "en", "finishes": ["nonfoil"], "release_year": year,
                    "classification": { "oracle_id": oracle },
                    "related_parts": (number == 1).then(|| vec![
                        serde_json::json!({"id": token, "component": "token"})
                    ]),
                })
            })
            .collect();
        printings.push(serde_json::json!({
            "id": token, "set": "demo", "number": "8", "name": "Paper Coin",
            "lang": "en", "finishes": ["nonfoil"], "release_year": 2022,
        }));
        let catalog: Catalog = serde_json::from_value(serde_json::json!({
            "code": "demo", "name": "Paper Garden", "release_year": 1970, "printings": printings,
        }))?;
        store.cache_full_set(catalog.clone())?;
        store.apply(
            &catalog,
            &Batch {
                id: uuid::Uuid::new_v4(),
                set: catalog.code.clone(),
                entries: catalog
                    .printings
                    .iter()
                    .map(|p| Entry {
                        printing_id: p.id.clone(),
                        language: "en".into(),
                        finish: "nonfoil".into(),
                        quantity: 1,
                    })
                    .collect(),
            },
        )?;
        let (mut app, _) = App::open_at(path, tmp.path().join("art"), true);
        let _ = app.update(Message::InspectCollection(
            "demo".into(),
            source.to_string(),
            "nonfoil".into(),
            "en".into(),
        ));
        let renderer = iced::futures::executor::block_on(iced::Renderer::new(
            brand::BODY_FONT,
            iced::Pixels(16.0),
            Some("tiny-skia"),
        ))
        .context("headless renderer")?;
        let visible = |app: &App| -> anyhow::Result<VisibleText> {
            let (_, printing) = app.detail_printing().context("card details")?;
            let mut view = app
                .related_cards_view(printing)
                .context("related cards widget")?;
            let mut tree = Tree::new(view.as_widget());
            let widget = view.as_widget_mut();
            let node = widget.layout(
                &mut tree,
                &renderer,
                &Limits::new(Size::ZERO, Size::new(700.0, 1200.0)),
            );
            let mut visible = VisibleText::default();
            widget.operate(&mut tree, Layout::new(&node), &renderer, &mut visible);
            visible.0 = visible
                .0
                .into_iter()
                .map(|(label, bounds)| (label.replace(['\u{2068}', '\u{2069}'], ""), bounds))
                .collect();
            Ok(visible)
        };
        let order = [
            "Paper Garden · 2021 · #5",
            "Paper Garden · 2020 · #3",
            "Paper Garden · 2019 · #4",
            "Paper Garden · 2018 · #6",
            "Paper Garden · 2000 · #2",
            "Paper Garden · #7",
        ];
        let check_order = |visible: &VisibleText, labels: &[&str]| -> anyhow::Result<()> {
            let mut previous = 0.0;
            for label in labels {
                let bounds = visible.0.get(*label).with_context(|| (*label).to_owned())?;
                assert!(bounds.y > previous, "{label}");
                previous = bounds.y;
            }
            Ok(())
        };
        let collapsed = visible(&app)?;
        check_order(&collapsed, &order[..4])?;
        assert!(
            order[4..]
                .iter()
                .all(|label| !collapsed.0.contains_key(*label))
        );
        check_order(&collapsed, &["Show 2 more", "Paper Garden · 2021 · #5"])?;
        assert!(collapsed.0.contains_key("Paper Garden · 2022 · #8 · Token"));

        let _ = app.update(Message::ToggleRelatedPrintings);
        let expanded = visible(&app)?;
        check_order(&expanded, &order)?;
        assert!(expanded.0.contains_key("Show fewer printings"));
        assert!(expanded.0.contains_key("Paper Garden · 2022 · #8 · Token"));

        let _ = app.update(Message::InspectRelated(
            "sleeveleaf://card/demo/5/nonfoil".into(),
        ));
        let next = visible(&app)?;
        assert!(next.0.contains_key("Show 2 more"));
        assert!(!next.0.contains_key("Show fewer printings"));
        Ok(())
    }

    #[test]
    fn navigation_underlines_the_current_section_in_both_themes() -> anyhow::Result<()> {
        use anyhow::Context;
        use iced::{
            Event, Point, Size,
            advanced::{
                Shell, clipboard,
                layout::{Layout, Limits},
                renderer::{Headless, Renderer as _, Style},
                widget::Tree,
            },
            mouse,
        };

        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("copies.db");
        let mut store = Store::open(&path)?;
        let deck = store.create_deck("Travel")?;
        store.add_manual_cards(
            uuid::Uuid::new_v4(),
            &[sleeveleaf::catalog::ManualCard {
                name: "Paper Lantern".into(),
                set: Some("garden".into()),
                collector_number: Some("1".into()),
                language: "en".into(),
                quantity: 1,
                ..Default::default()
            }],
        )?;

        let (mut app, _) = App::open_at(path, tmp.path().join("art"), true);
        let mut renderer = iced::futures::executor::block_on(iced::Renderer::new(
            brand::BODY_FONT,
            iced::Pixels(16.0),
            Some("tiny-skia"),
        ))
        .context("headless renderer")?;
        let mut verify = |app: &App, selected: &str| -> anyhow::Result<()> {
            let mut header = app.header();
            let mut tree = Tree::new(header.as_widget());
            let widget = header.as_widget_mut();
            let bounds = Rectangle::with_size(Size::new(880.0, 50.0));
            let node = widget.layout(
                &mut tree,
                &renderer,
                &Limits::new(Size::ZERO, bounds.size()),
            );
            let layout = Layout::new(&node);
            let mut visible = VisibleText::default();
            widget.operate(&mut tree, layout, &renderer, &mut visible);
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
                layout,
                mouse::Cursor::Unavailable,
                &bounds,
            );
            let rgba = renderer.screenshot(Size::new(880, 50), 1.0, palette.background);
            let image = ::image::RgbaImage::from_raw(880, 50, rgba).context("rendered header")?;
            let [r, g, b, a] = palette.primary.into_rgba8();
            for label in ["Collection", "Sets", "Decks", "About", "Settings"] {
                let tab = visible.0.get(label).context("navigation tab")?;
                let underlined = image.enumerate_pixels().any(|(x, y, pixel)| {
                    let (x, y) = (f64::from(x), f64::from(y));
                    *pixel == ::image::Rgba([r, g, b, a])
                        && x > f64::from(tab.x)
                        && x < f64::from(tab.x + tab.width)
                        && y >= f64::from(tab.y + tab.height).floor()
                });
                assert_eq!(
                    underlined,
                    label == selected,
                    "{label} with {selected} active"
                );
            }
            let about = visible.0.get("About").context("About tab")?;
            let right_edge = Point::new(bounds.width - 12.0, about.center_y());
            assert!(right_edge.x > about.x + about.width);
            let mut messages = Vec::new();
            for event in [
                mouse::Event::ButtonPressed(mouse::Button::Left),
                mouse::Event::ButtonReleased(mouse::Button::Left),
            ] {
                widget.update(
                    &mut tree,
                    &Event::Mouse(event),
                    layout,
                    mouse::Cursor::Available(right_edge),
                    &renderer,
                    &mut clipboard::Null,
                    &mut Shell::new(&mut messages),
                    &bounds,
                );
            }
            assert!(
                matches!(
                    messages.as_slice(),
                    [Message::SetAppearance(next)]
                        if next.dark(app.system_dark) != app.appearance.dark(app.system_dark)
                ),
                "the control after About should switch themes"
            );
            Ok(())
        };

        verify(&app, "Collection")?;
        let _ = app.update(Message::View(View::Sets));
        verify(&app, "Sets")?;
        let _ = app.update(Message::OpenSavedSet("garden".into()));
        verify(&app, "Sets")?;
        let printing = app
            .album_cards()
            .first()
            .context("owned set card")?
            .printing
            .id
            .clone();
        let _ = app.update(Message::Inspect(printing, "nonfoil".into(), "en".into()));
        verify(&app, "Sets")?;
        let _ = app.update(Message::View(View::Decks));
        verify(&app, "Decks")?;
        let _ = app.update(Message::Deck(decks_view::Action::Open(deck.id)));
        let _ = app.update(Message::Deck(decks_view::Action::StartAdd));
        verify(&app, "Decks")?;
        let _ = app.update(Message::View(View::About));
        verify(&app, "About")?;
        let _ = app.update(Message::SetAppearance(Appearance::Light));
        let _ = app.update(Message::View(View::Settings));
        verify(&app, "Settings")
    }

    #[test]
    fn legacy_cached_set_numbers_show_progress_while_reference_list_is_pending()
    -> anyhow::Result<()> {
        use anyhow::Context;
        use iced::{
            Size,
            advanced::{
                layout::{Layout, Limits},
                renderer::Headless,
                widget::Tree,
            },
        };

        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("collection.sqlite3");
        let mut db = Store::open(&path)?;
        for (id, language, finish, quantity) in [
            ("lamp-en", "en", "nonfoil", 4),
            ("lamp-en", "en", "foil", 1),
            ("lamp-de", "de", "nonfoil", 2),
        ] {
            let printing = serde_json::from_value(serde_json::json!({
                "id": id, "set": "demo", "number": "1", "name": "Paper Lantern",
                "lang": language, "finishes": ["nonfoil", "foil"],
            }))?;
            db.add_printing(
                &sources::CardMatch {
                    set_name: "Paper Garden".into(),
                    printing,
                },
                uuid::Uuid::new_v4(),
                Entry {
                    printing_id: id.into(),
                    language: language.into(),
                    finish: finish.into(),
                    quantity,
                },
            )?;
        }
        let saved = db.set_catalog("demo")?.context("partial set")?;
        let inventory = db.copies()?;
        let (mut app, _) = App::open_at(path.clone(), tmp.path().join("images"), true);
        assert_eq!(
            app.coverage(&saved.catalog),
            SetCoverage::Unknown { owned: 1 }
        );
        let _ = app.update(Message::View(View::Sets));
        rusqlite::Connection::open(&path)?.execute(
            "INSERT INTO set_numbers(code, body) VALUES (?1, ?2)",
            ["demo", r#"["1","2","2a"]"#],
        )?;
        let _ = app.update(Message::CheckInventory);
        let renderer = iced::futures::executor::block_on(iced::Renderer::new(
            brand::BODY_FONT,
            iced::Pixels(16.0),
            Some("tiny-skia"),
        ))
        .context("headless renderer")?;
        let verify_progress = |app: &App| {
            let mut view = app.view();
            let mut tree = Tree::new(view.as_widget());
            let widget = view.as_widget_mut();
            let node = widget.layout(
                &mut tree,
                &renderer,
                &Limits::new(Size::ZERO, Size::new(1080.0, 770.0)),
            );
            let mut visible = VisibleText::default();
            widget.operate(&mut tree, Layout::new(&node), &renderer, &mut visible);
            assert!(
                visible
                    .0
                    .keys()
                    .any(|label| label.replace(['\u{2068}', '\u{2069}'], "") == "33.3%")
            );
        };
        verify_progress(&app);
        let _ = app.update(Message::OpenSavedSet("demo".into()));
        assert_eq!(app.album_cards().len(), 3);
        let _ = app.update(Message::Search("not a card".into()));
        assert!(app.album_cards().is_empty());
        verify_progress(&app);
        assert_eq!(db.copies()?, inventory);
        let after = db.set_catalog("demo")?.context("partial set")?;
        assert!(!after.complete);
        assert_eq!(after.catalog, saved.catalog);
        let (reopened, _) = App::open_at(path, tmp.path().join("images"), true);
        assert_eq!(reopened.coverage(&saved.catalog).fraction(), Some((1, 3)));
        Ok(())
    }

    #[test]
    fn sets_filter_only_owned_albums_by_name_or_code_and_use_the_page_width() -> anyhow::Result<()>
    {
        use anyhow::Context;
        use iced::{
            Size,
            advanced::{
                layout::{Layout, Limits},
                renderer::Headless,
                widget::Tree,
            },
        };

        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("collection.sqlite3");
        let mut db = Store::open(&path)?;
        db.cache_full_set(deck_fixture()?)?;
        let copies = [
            (Some("wood"), Some("Birch Grove")),
            (Some("sky"), Some("Échos in the Sky")),
            (None, None),
        ]
        .map(|(code, name)| sleeveleaf::catalog::ManualCard {
            set: code.map(str::to_owned),
            set_name: name.map(str::to_owned),
            name: "Paper Lantern".into(),
            language: "en".into(),
            quantity: 1,
            ..Default::default()
        });
        db.add_manual_cards(uuid::Uuid::new_v4(), &copies)?;

        let (mut app, _) = App::open_at(path, tmp.path().join("art"), true);
        let _ = app.update(Message::View(View::Sets));
        let renderer = iced::futures::executor::block_on(iced::Renderer::new(
            brand::BODY_FONT,
            iced::Pixels(16.0),
            Some("tiny-skia"),
        ))
        .context("headless renderer")?;
        let render = |app: &App| {
            let mut view = app.view();
            let mut tree = Tree::new(view.as_widget());
            let widget = view.as_widget_mut();
            let node = widget.layout(
                &mut tree,
                &renderer,
                &Limits::new(Size::ZERO, Size::new(1280.0, 770.0)),
            );
            let mut visible = VisibleText::default();
            widget.operate(&mut tree, Layout::new(&node), &renderer, &mut visible);
            visible.0
        };
        let all = render(&app);
        assert!(all.contains_key("Birch Grove"));
        assert!(all.contains_key("Échos in the Sky"));
        assert!(!all.contains_key("Paper Garden"));
        assert!(!all.contains_key("Open set"));
        let arrow = all.get("›").context("album row action")?;
        assert!(
            arrow.x + arrow.width > 1200.0,
            "row stops before the right margin: {arrow:?}"
        );

        for (query, expected) in [("  ÉCHOS ", "Échos in the Sky"), (" OoD ", "Birch Grove")] {
            let _ = app.update(Message::SetQuery(query.into()));
            let filtered = render(&app);
            assert!(filtered.contains_key(expected));
            assert_eq!(app.set_rows().len(), 1);
        }
        let _ = app.update(Message::SetQuery("demo".into()));
        assert!(render(&app).contains_key(&app.l.t("sets-no-matches")));
        let _ = app.update(Message::SetQuery(String::new()));
        assert_eq!(app.set_rows().len(), 2);
        assert_eq!(db.copies()?.len(), 3);
        Ok(())
    }

    #[test]
    fn sets_page_after_filtering_and_sorting_all_owned_sets() -> anyhow::Result<()> {
        use anyhow::Context;
        use iced::{
            Size,
            advanced::{renderer::Headless, widget::Tree},
        };

        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("copies.db");
        let mut store = Store::open(&path)?;
        let fixture = deck_fixture()?;
        let total = 2 * PAGE + 3;
        let title = |number| format!("Paper Set {number:02}");
        for number in 1..=total {
            let mut catalog = fixture.clone();
            catalog.code = format!("q{number:02}");
            catalog.name = title(number);
            catalog.release_year = Some(1980 + u16::try_from(number)?);
            let printing = &mut catalog.printings[0];
            printing.set = catalog.code.clone();
            printing.id = format!("card-{number}");
            let batch = Batch {
                id: uuid::Uuid::new_v4(),
                set: catalog.code.clone(),
                entries: vec![Entry {
                    printing_id: printing.id.clone(),
                    language: "en".into(),
                    finish: "nonfoil".into(),
                    quantity: 1,
                }],
            };
            store.cache_full_set(catalog.clone())?;
            store.apply(&catalog, &batch)?;
        }

        let renderer = iced::futures::executor::block_on(iced::Renderer::new(
            brand::BODY_FONT,
            iced::Pixels(16.0),
            Some("tiny-skia"),
        ))
        .context("headless renderer")?;
        let redraw = |app: &App, tree: &mut Tree, scroll| {
            redraw_scrolled(
                app,
                &renderer,
                tree,
                sets_view::SET_LIST_ID,
                scroll,
                Size::new(1080.0, 770.0),
            )
        };
        let titles = |visible: &VisibleText| {
            let mut items: Vec<_> = (1..=total)
                .filter_map(|number| {
                    visible
                        .0
                        .get(&title(number))
                        .map(|bounds| (number, bounds.y))
                })
                .collect();
            items.sort_by(|a, b| a.1.total_cmp(&b.1));
            items
                .into_iter()
                .map(|(number, _)| number)
                .collect::<Vec<_>>()
        };
        let (mut app, _) = App::open_at(path, tmp.path().join("art"), true);
        let _ = app.update(Message::View(View::Sets));
        let mut tree = Tree::empty();
        let (messages, visible) = redraw(&app, &mut tree, 0.0);
        assert!(messages.is_empty() && !visible.0.contains_key("Load more"));
        assert_eq!(titles(&visible), (1..=PAGE).collect::<Vec<_>>());

        for end in [2 * PAGE, total] {
            let (messages, _) = redraw(&app, &mut tree, 10_000.0);
            let [next] = messages.as_slice() else {
                anyhow::bail!("expected one request for the next page of sets");
            };
            let _ = app.update(next.clone());
            let _ = app.update(next.clone());
            let (_, visible) = redraw(&app, &mut tree, 0.0);
            assert_eq!(titles(&visible), (1..=end).collect::<Vec<_>>());
        }
        assert!(redraw(&app, &mut tree, 10_000.0).0.is_empty());

        let _ = app.update(Message::SetUniverse(Choice {
            key: UniverseFilter::Unknown,
            label: String::new(),
        }));
        assert_eq!(
            titles(&redraw(&app, &mut Tree::empty(), 0.0).1),
            (1..=PAGE).collect::<Vec<_>>()
        );
        let _ = app.update(Message::SetSort(Choice {
            key: SetSort::Newest,
            label: String::new(),
        }));
        let (messages, visible) = redraw(&app, &mut Tree::empty(), 10_000.0);
        assert_eq!(messages.len(), 1);
        assert_eq!(
            titles(&visible),
            (total - PAGE + 1..=total).rev().collect::<Vec<_>>()
        );
        for message in messages {
            let _ = app.update(message);
        }
        let _ = app.update(Message::SetQuery("q01".into()));
        let (messages, visible) = redraw(&app, &mut Tree::empty(), 10_000.0);
        assert!(messages.is_empty() && !visible.0.contains_key("Load more"));
        assert_eq!(titles(&visible), [1]);

        let _ = app.update(Message::SetInfiniteScroll(false));
        let _ = app.update(Message::SetQuery(String::new()));
        let (messages, visible) = redraw(&app, &mut Tree::empty(), 10_000.0);
        assert!(messages.is_empty() && visible.0.contains_key("Load more"));
        assert_eq!(titles(&visible).len(), PAGE);
        Ok(())
    }

    #[test]
    fn sets_universe_filter_combines_with_search_and_keeps_mixed_albums_whole() -> anyhow::Result<()>
    {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("collection.sqlite3");
        let mut db = Store::open(&path)?;
        let mixed: Catalog = serde_json::from_value(serde_json::json!({
            "code": "iko", "name": "Paper Monsters", "printings": [
                {"id": "fox", "set": "iko", "number": "17", "name": "Paper Fox",
                 "lang": "en", "finishes": ["nonfoil"]},
                {"id": "lizard", "set": "iko", "number": "370", "name": "Paper Lizard",
                 "lang": "en", "finishes": ["nonfoil"]},
            ],
        }))?;
        db.cache_full_set(mixed.clone())?;
        db.apply(
            &mixed,
            &Batch {
                id: uuid::Uuid::new_v4(),
                set: mixed.code.clone(),
                entries: ["fox", "lizard"]
                    .map(|id| Entry {
                        printing_id: id.into(),
                        language: "en".into(),
                        finish: "nonfoil".into(),
                        quantity: 1,
                    })
                    .to_vec(),
            },
        )?;
        let companions = [("tmt", "Paper Team"), ("new", "Paper Unknown")].map(|(code, name)| {
            sleeveleaf::catalog::ManualCard {
                set: Some(code.into()),
                set_name: Some(name.into()),
                collector_number: Some("1".into()),
                name: "Paper Turtle".into(),
                language: "en".into(),
                quantity: 1,
                ..Default::default()
            }
        });
        db.add_manual_cards(uuid::Uuid::new_v4(), &companions)?;
        let (mut app, _) = App::open_at(path, tmp.path().join("art"), false);
        let _ = app.update(Message::View(View::Sets));
        let select = |key| {
            Message::SetUniverse(Choice {
                key,
                label: String::new(),
            })
        };
        let codes = |app: &App| {
            app.set_rows()
                .into_iter()
                .map(|row| row.catalog.code.clone())
                .collect::<Vec<_>>()
        };
        let _ = app.update(select(UniverseFilter::Magic));
        assert_eq!(codes(&app), ["iko"]);
        let _ = app.update(select(UniverseFilter::Crossovers));
        assert_eq!(codes(&app), ["iko", "tmt"]);
        let _ = app.update(Message::SetQuery(" IkO ".into()));
        assert_eq!(codes(&app), ["iko"]);
        assert_eq!(app.coverage(&mixed).fraction(), Some((2, 2)));
        let _ = app.update(Message::OpenSavedSet("iko".into()));
        assert_eq!(app.album_cards().len(), 2);
        let _ = app.update(Message::View(View::Sets));
        assert_eq!(codes(&app), ["iko"]);
        let _ = app.update(select(UniverseFilter::Unknown));
        assert!(codes(&app).is_empty());
        let _ = app.update(Message::SetQuery(String::new()));
        assert_eq!(codes(&app), ["new"]);
        Ok(())
    }

    #[test]
    fn set_sort_orders_exact_completion_and_year_with_unknown_values_last() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("collection.sqlite3");
        let mut db = Store::open(&path)?;
        for (code, name, year, owned, total) in [
            ("a", "Apple", Some(2001), 2, 4),
            ("b", "Birch", Some(2004), 1, 1),
            ("c", "Cedar", Some(2004), 1, 5),
            ("d", "Dogwood", None, 1, 2),
        ] {
            let printings = (1..=total)
                .map(|n| {
                    serde_json::json!({
                        "id": format!("{code}-{n}"), "set": code, "number": n.to_string(),
                        "name": format!("Paper card {n}"), "lang": "en", "finishes": ["nonfoil"],
                    })
                })
                .collect::<Vec<_>>();
            let catalog: Catalog = serde_json::from_value(serde_json::json!({
                "code": code, "name": name, "release_year": year, "printings": printings,
            }))?;
            db.cache_full_set(catalog.clone())?;
            if owned > 0 {
                db.apply(
                    &catalog,
                    &Batch {
                        id: uuid::Uuid::new_v4(),
                        set: code.into(),
                        entries: (1..=owned)
                            .map(|n| Entry {
                                printing_id: format!("{code}-{n}"),
                                language: "en".into(),
                                finish: "nonfoil".into(),
                                quantity: 1,
                            })
                            .collect(),
                    },
                )?;
            }
        }
        db.add_manual_cards(
            uuid::Uuid::new_v4(),
            &[sleeveleaf::catalog::ManualCard {
                set: Some("ee".into()),
                set_name: Some("Alder".into()),
                name: "Paper Planter".into(),
                language: "en".into(),
                quantity: 1,
                ..Default::default()
            }],
        )?;
        let (mut app, _) = App::open_at(path, tmp.path().join("images"), true);
        let _ = app.update(Message::View(View::Sets));
        let rows = |app: &App| {
            app.set_rows()
                .into_iter()
                .map(|row| row.catalog.code.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(rows(&app), ["ee", "a", "b", "c", "d"]);
        for (sort, expected) in [
            (SetSort::Newest, ["b", "c", "a", "ee", "d"]),
            (SetSort::Oldest, ["a", "b", "c", "ee", "d"]),
            (SetSort::MostComplete, ["b", "a", "d", "c", "ee"]),
            (SetSort::LeastComplete, ["c", "a", "d", "b", "ee"]),
        ] {
            let _ = app.update(Message::SetSort(Choice {
                key: sort,
                label: String::new(),
            }));
            assert_eq!(rows(&app), expected);
        }
        Ok(())
    }

    #[test]
    fn sets_sort_by_total_saved_value_with_unpriced_sets_last() -> anyhow::Result<()> {
        use sleeveleaf::pricing::SetValueSort::{PriceAsc, PriceDesc};

        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("collection.sqlite3");
        let mut db = Store::open(&path)?;
        for (code, name, product, finish, quantity) in [
            ("aster", "Aster", 99, "nonfoil", 1),
            ("birch", "Birch Grove", 9, "nonfoil", 1),
            ("zinnia", "Zinnia Grove", 10, "foil", 4),
        ] {
            let id = format!("{code}-1");
            let catalog: Catalog = serde_json::from_value(serde_json::json!({
                "code": code, "name": name, "printings": [{
                    "id": id, "set": code, "number": "1", "name": "Paper Card",
                    "lang": "en", "finishes": ["nonfoil", "foil"], "marketplace_id": product,
                }],
            }))?;
            db.cache_full_set(catalog.clone())?;
            let mut entries = vec![Entry {
                printing_id: id.clone(),
                language: "en".into(),
                finish: finish.into(),
                quantity,
            }];
            if code == "zinnia" {
                entries.push(Entry {
                    printing_id: id,
                    language: "en".into(),
                    finish: "nonfoil".into(),
                    quantity: 1,
                });
            }
            db.apply(
                &catalog,
                &Batch {
                    id: uuid::Uuid::new_v4(),
                    set: code.into(),
                    entries,
                },
            )?;
        }
        db.save_prices(&PriceSnapshot {
            date: "2026-01-01".into(),
            quotes: vec![
                sources::Quote {
                    id: 9,
                    finish: "nonfoil",
                    cents: 700,
                },
                sources::Quote {
                    id: 10,
                    finish: "foil",
                    cents: 250,
                },
            ],
        })?;

        let (mut app, _) = App::open_at(path, tmp.path().join("images"), true);
        let _ = app.update(Message::View(View::Sets));
        let ordered = |app: &App| {
            app.set_rows()
                .into_iter()
                .map(|row| row.catalog.code.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(ordered(&app), ["aster", "birch", "zinnia"]);
        for (sort, expected) in [
            (PriceAsc, ["birch", "zinnia", "aster"]),
            (PriceDesc, ["zinnia", "birch", "aster"]),
        ] {
            let _ = app.update(Message::SetSort(Choice {
                key: SetSort::Value(sort),
                label: String::new(),
            }));
            assert_eq!(ordered(&app), expected);
        }
        let _ = app.update(Message::SetQuery("grove".into()));
        assert_eq!(ordered(&app), ["zinnia", "birch"]);
        Ok(())
    }

    #[test]
    fn card_zoom_requires_the_original_and_stays_with_one_details_page() -> anyhow::Result<()> {
        use card_art::{Key, Size};

        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("copies.db");
        let catalog: Catalog = serde_json::from_value(serde_json::json!({
            "code": "demo", "name": "Paper Garden", "printings": [
                {"id": "lamp", "set": "demo", "number": "1", "name": "Paper Lantern",
                 "lang": "en", "finishes": ["nonfoil"],
                 "image": "https://cards.scryfall.io/example.jpg"},
                {"id": "jar", "set": "demo", "number": "2", "name": "Rain Jar",
                 "lang": "en", "finishes": ["nonfoil"]}
            ]
        }))?;
        Store::open(&path)?.cache_full_set(catalog)?;
        let (mut app, _) = App::open_at(path, tmp.path().join("art"), false);
        let inspect = |id: &str| {
            Message::InspectCollection("demo".into(), id.into(), "nonfoil".into(), "en".into())
        };
        let _ = app.update(inspect("lamp"));
        app.art.insert(
            Key("lamp".into(), Size::Gallery),
            image::Handle::from_rgba(1, 1, vec![0; 4]),
        );
        let _ = app.update(Message::OpenCardZoom);
        assert!(app.card_zoom_overlay().is_none());

        let original = image::Handle::from_rgba(2, 3, vec![0; 24]);
        app.art
            .insert(Key("lamp".into(), Size::Original), original.clone());
        let _ = app.update(Message::OpenCardZoom);
        assert!(app.card_zoom_overlay().is_some());
        assert_eq!(
            app.detail_zoom_art().map(image::Handle::id),
            Some(original.id())
        );
        let _ = app.update(Message::CloseCardZoom);
        assert!(app.card_zoom_overlay().is_none());
        assert_eq!(app.view, View::Details);

        let _ = app.update(Message::OpenCardZoom);
        let _ = app.update(inspect("jar"));
        let _ = app.update(Message::OpenCardZoom);
        assert!(app.card_zoom_overlay().is_none());
        let _ = app.update(inspect("lamp"));
        assert!(app.card_zoom_overlay().is_none());
        Ok(())
    }

    #[test]
    fn gallery_copy_badges_keep_their_size_and_shrink_longer_numbers() -> anyhow::Result<()> {
        use anyhow::Context;
        use iced::advanced::{
            layout::{Layout, Limits},
            renderer::Headless,
            widget::Tree,
        };

        iced::advanced::graphics::text::font_system()
            .write()
            .map_err(|_| anyhow::anyhow!("could not load the bundled test font"))?
            .load_font(brand::TITLE_FONT_BYTES.into());
        let tmp = tempfile::tempdir()?;
        let (mut app, _) = App::open_at(tmp.path().join("copies.db"), tmp.path().join("art"), true);
        let renderer = iced::futures::executor::block_on(iced::Renderer::new(
            brand::BODY_FONT,
            iced::Pixels(16.0),
            Some("tiny-skia"),
        ))
        .context("headless renderer")?;

        for font_size in ["14", "16", "20"] {
            app.font = brand::FontSize::from_setting(font_size);
            let measure = |quantity: u32| -> anyhow::Result<(iced::Size, f32)> {
                let mut badge = app.copy_badge(quantity);
                let mut tree = Tree::new(badge.as_widget());
                let widget = badge.as_widget_mut();
                let node = widget.layout(
                    &mut tree,
                    &renderer,
                    &Limits::new(iced::Size::ZERO, iced::Size::new(140.0, 40.0)),
                );
                let mut visible = VisibleText::default();
                widget.operate(&mut tree, Layout::new(&node), &renderer, &mut visible);
                let count = visible
                    .0
                    .get(&app.format_count("tile-copy-quantity", quantity))
                    .context("visible copy count")?;
                assert!((count.center_x() - node.size().width * 0.5).abs() < 1.0);
                assert!(count.x >= 1.0 && count.x + count.width <= node.size().width - 1.0);
                Ok((node.size(), count.height))
            };
            let single = measure(1)?;
            assert_eq!(single, measure(99)?);
            let (medium_badge, medium_text) = measure(100)?;
            let (long_badge, long_text) = measure(u32::MAX)?;
            assert_eq!(single.0, medium_badge);
            assert_eq!(single.0, long_badge);
            assert!(single.1 > medium_text && medium_text > long_text);
        }
        Ok(())
    }

    #[test]
    fn gallery_copy_count_sits_to_the_right_of_the_artwork() -> anyhow::Result<()> {
        use anyhow::Context;
        use iced::advanced::{
            Shell, clipboard,
            layout::{Layout, Limits},
            renderer::{Headless, Renderer as _, Style},
            widget::Tree,
        };
        use iced::{Event, Size, mouse};

        struct ContainerAt {
            point: iced::Point,
            width: f32,
        }

        impl Operation for ContainerAt {
            fn traverse(&mut self, traverse: &mut dyn FnMut(&mut dyn Operation)) {
                traverse(self);
            }

            fn container(&mut self, _: Option<&Id>, bounds: Rectangle) {
                if bounds.contains(self.point) {
                    self.width = self.width.min(bounds.width);
                }
            }
        }

        let tmp = tempfile::tempdir()?;
        let (mut app, _) = App::open_at(tmp.path().join("copies.db"), tmp.path().join("art"), true);
        let catalog: Catalog = serde_json::from_value(serde_json::json!({
            "code": "demo", "name": "Paper Garden", "printings": [
                {"id": "lamp", "set": "demo", "number": "1", "name": "Paper Lantern",
                 "lang": "en", "finishes": ["nonfoil", "foil"], "rarity": "common",
                 "image": "https://cards.scryfall.io/example.jpg"}
            ]
        }))?;
        let printing = catalog.printing("lamp").context("lamp")?;
        let art_color = [255, 0, 255, 255];
        app.art.insert(
            card_art::Key("lamp".into(), card_art::Size::Gallery),
            image::Handle::from_rgba(100, 140, art_color.repeat(100 * 140)),
        );
        let mut renderer = iced::futures::executor::block_on(iced::Renderer::new(
            brand::BODY_FONT,
            iced::Pixels(16.0),
            Some("tiny-skia"),
        ))
        .context("headless renderer")?;
        let theme = app.theme();
        let palette = theme.palette();

        for (finish, quantity, width, reference_art, collection) in [
            ("nonfoil", 1, 340_u16, false, false),
            ("foil", 12, 194_u16, true, true),
        ] {
            let mut tile = app.tile(
                FinishCard {
                    catalog: &catalog,
                    printing,
                    printing_index: 0,
                    finish,
                    language: "en",
                    quantity,
                    last_added_at: None,
                    reference_art,
                },
                collection,
            );
            let mut tree = Tree::new(tile.as_widget());
            let widget = tile.as_widget_mut();
            let bounds = Rectangle::with_size(Size::new(f32::from(width), 400.0));
            let node = widget.layout(
                &mut tree,
                &renderer,
                &Limits::new(Size::ZERO, bounds.size()),
            );
            let mut visible = VisibleText::default();
            let layout = Layout::new(&node);
            widget.operate(&mut tree, layout, &renderer, &mut visible);

            let badge = visible.0.get(&quantity.to_string()).context("copy count")?;
            renderer.reset(bounds);
            widget.draw(
                &tree,
                &mut renderer,
                &theme,
                &Style {
                    text_color: palette.text,
                },
                layout,
                mouse::Cursor::Unavailable,
                &bounds,
            );
            let rgba =
                renderer.screenshot(Size::new(u32::from(width), 400), 1.0, palette.background);
            let tile_image = ::image::RgbaImage::from_raw(u32::from(width), 400, rgba)
                .context("rendered tile")?;
            let art_pixels = tile_image
                .enumerate_pixels()
                .filter(|&(_, _, pixel)| pixel.0 == art_color);
            let art_top = art_pixels
                .clone()
                .map(|(_, y, _)| y)
                .min()
                .context("art top")?;
            let art_right = art_pixels
                .map(|(x, _, _)| x)
                .max()
                .context("art right edge")?;
            assert!(f64::from(badge.x) > f64::from(art_right));
            assert!((f64::from(badge.y) - f64::from(art_top)).abs() < 15.0);
            let mut frame = ContainerAt {
                point: badge.center(),
                width: f32::INFINITY,
            };
            widget.operate(&mut tree, layout, &renderer, &mut frame);
            assert_eq!(frame.width, COPY_BADGE_WIDTH, "count badge was squeezed");
            assert!(!visible.0.contains_key(&app.count(quantity)));
            assert_eq!(visible.0.contains_key("Reference art"), reference_art);
            assert_eq!(visible.0.contains_key("Paper Garden"), collection);

            let mut messages = Vec::new();
            for event in [
                mouse::Event::ButtonPressed(mouse::Button::Left),
                mouse::Event::ButtonReleased(mouse::Button::Left),
            ] {
                widget.update(
                    &mut tree,
                    &Event::Mouse(event),
                    Layout::new(&node),
                    mouse::Cursor::Available(badge.center()),
                    &renderer,
                    &mut clipboard::Null,
                    &mut Shell::new(&mut messages),
                    &node.bounds(),
                );
            }
            assert!(match messages.as_slice() {
                [Message::InspectCollection(set, id, selected, _)] => {
                    collection && set == "demo" && id == "lamp" && selected == finish
                }
                [Message::Inspect(id, selected, _)] =>
                    !collection && id == "lamp" && selected == finish,
                _ => false,
            });
        }
        Ok(())
    }

    #[test]
    fn legacy_gallery_backfills_only_missing_owned_printing_metadata() -> anyhow::Result<()> {
        use iced::Size;
        use iced::advanced::{
            layout::{Layout, Limits},
            renderer::Headless,
            widget::Tree,
        };

        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("copies.db");
        let old = uuid::Uuid::new_v4();
        let cached = uuid::Uuid::new_v4();
        let unowned = uuid::Uuid::new_v4();
        let manual = "manual:offline";
        let mut store = Store::open(&path)?;
        let catalog: Catalog = serde_json::from_value(serde_json::json!({
            "code": "demo", "name": "Paper Garden", "printings": [
                {"id": old, "set": "demo", "number": "1", "name": "Lantern",
                 "lang": "en", "finishes": ["foil"], "rarity": "rare"},
                {"id": cached, "set": "demo", "number": "2", "name": "Hill",
                 "lang": "en", "finishes": ["nonfoil"], "mana_costs": [""], "related_parts": [],
                 "classification": {"mana_value": 0, "treatment": {"layout": "normal"}}},
                {"id": unowned, "set": "demo", "number": "3", "name": "Winter Lamp",
                 "lang": "en", "finishes": ["nonfoil"]},
                {"id": manual, "set": "demo", "number": "4", "name": "Found Card",
                 "lang": "en", "finishes": ["nonfoil"]}
            ]
        }))?;
        store.cache_full_set(catalog.clone())?;
        let entries = [
            (old.to_string(), "foil", 2),
            (cached.to_string(), "nonfoil", 1),
            (manual.to_owned(), "nonfoil", 1),
        ]
        .map(|(printing_id, finish, quantity)| Entry {
            printing_id,
            language: "en".into(),
            finish: finish.into(),
            quantity,
        })
        .to_vec();
        store.apply(
            &catalog,
            &Batch {
                id: uuid::Uuid::new_v4(),
                set: "demo".into(),
                entries,
            },
        )?;
        let (mut app, _) = App::open_at(path.clone(), tmp.path().join("art"), true);
        assert_eq!(
            app.missing_gallery_metadata(),
            (vec![old], vec!["demo".into()])
        );
        let copies_before = app.copies.clone();
        let _ = app.update(Message::GalleryMetadataFetched(HashMap::from([(
            "demo".into(),
            GalleryMetadata {
                release_year: Some(2001),
                printings: HashMap::from([
                    (
                        old.to_string(),
                        sleeveleaf::catalog::GalleryFields {
                            mana_costs: Some(vec!["{2}{U}".into()]),
                            classification: serde_json::from_value(serde_json::json!({
                                "mana_value": 3.0,
                                "color_identity": ["blue"],
                                "keywords": ["Flying"],
                                "faces": [{"power": "2", "toughness": "3", "types": {
                                    "type_line": "Creature — Wizard",
                                    "supertypes": [],
                                    "subtypes": ["Wizard"]
                                }}],
                                "treatment": {"full_art": true, "layout": "normal"}
                            }))?,
                            related_parts: Some(vec![]),
                        },
                    ),
                    (
                        cached.to_string(),
                        sleeveleaf::catalog::GalleryFields {
                            mana_costs: Some(vec!["{1}".into()]),
                            ..sleeveleaf::catalog::GalleryFields::default()
                        },
                    ),
                    (
                        manual.into(),
                        sleeveleaf::catalog::GalleryFields {
                            mana_costs: Some(vec!["{1}".into()]),
                            ..sleeveleaf::catalog::GalleryFields::default()
                        },
                    ),
                ]),
            },
        )])));
        let rows = app.collection_cards();
        let card = rows
            .iter()
            .find(|r| r.printing.id == old.to_string())
            .ok_or_else(|| anyhow::anyhow!("owned card not in gallery"))?;
        assert_eq!(card.printing.mana_costs, Some(vec!["{2}{U}".into()]));
        assert_eq!(
            card.printing.classification.keywords.as_deref(),
            Some(&["Flying".into()][..])
        );
        assert_eq!(card.catalog.release_year, Some(2001));
        assert!(app.mana_cost_view(card.printing).is_some());
        assert_eq!(app.missing_gallery_metadata(), (vec![], vec![]));
        let _ = app.update(Message::InspectCollection(
            "demo".into(),
            old.to_string(),
            "foil".into(),
            "en".into(),
        ));
        let renderer = iced::futures::executor::block_on(iced::Renderer::new(
            brand::BODY_FONT,
            iced::Pixels(16.0),
            Some("tiny-skia"),
        ))
        .ok_or_else(|| anyhow::anyhow!("no headless renderer"))?;
        let mut details = app.details();
        let mut tree = Tree::new(details.as_widget());
        let widget = details.as_widget_mut();
        let node = widget.layout(
            &mut tree,
            &renderer,
            &Limits::new(Size::ZERO, Size::new(1080.0, 770.0)),
        );
        let mut visible = VisibleText::default();
        widget.operate(&mut tree, Layout::new(&node), &renderer, &mut visible);
        for label in [
            "Card metadata",
            "Mana value",
            "Commander color identity",
            "Flying",
            "Creature — Wizard",
            "Printing traits",
        ] {
            assert!(!visible.0.contains_key(label), "unexpected detail: {label}");
        }
        assert!(visible.0.contains_key(&app.l.t("oracle-heading")));
        let title = visible
            .0
            .get("Lantern")
            .ok_or_else(|| anyhow::anyhow!("missing card title"))?;
        let mana = visible
            .0
            .get("2")
            .ok_or_else(|| anyhow::anyhow!("missing mana cost"))?;
        assert!(mana.x > title.x && mana.y < title.y + title.height);
        let saved = Store::open(&path)?;
        let set = saved
            .set_catalog("demo")?
            .ok_or_else(|| anyhow::anyhow!("saved set missing"))?;
        assert!(set.complete);
        assert_eq!(saved.copies()?, copies_before);
        assert_eq!(
            set.catalog.printing(&cached.to_string()),
            catalog.printing(&cached.to_string())
        );
        assert_eq!(
            set.catalog.printing(&unowned.to_string()),
            catalog.printing(&unowned.to_string())
        );
        assert_eq!(set.catalog.printing(manual), catalog.printing(manual));
        Ok(())
    }

    #[test]
    fn card_details_group_each_named_face_with_its_own_mana_type_and_rules() -> anyhow::Result<()> {
        use anyhow::Context;
        use iced::{
            Size,
            advanced::{
                layout::{Layout, Limits},
                renderer::Headless,
                widget::Tree,
            },
        };

        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("copies.db");
        let catalog: Catalog = serde_json::from_value(serde_json::json!({
            "code": "demo", "name": "Paper Garden", "printings": [{
                "id": "split", "set": "demo", "number": "12",
                "name": "Lantern Keeper // Light the Path", "printed_name": "Laternenwart // Weglicht",
                "lang": "de", "finishes": ["nonfoil"], "mana_costs": ["{2}{W}", "{1}{R}"],
                "oracle_text": [
                    {"heading": "Light the Path", "text": "Light the empty road."},
                    {"text": "A shared rule."},
                    {"heading": "Lantern Keeper", "text": "Make a paper lantern."}
                ],
                "classification": {"faces": [
                    {"name": "Light the Path", "types": {"type_line": "Instant — Adventure", "supertypes": [], "subtypes": ["Adventure"]}},
                    {"name": "Lantern Keeper", "types": {"type_line": "Creature — Wizard", "supertypes": [], "subtypes": ["Wizard"]}}
                ]}
            }]
        }))?;
        let mut store = Store::open(&path)?;
        store.cache_full_set(catalog.clone())?;
        store.apply(
            &catalog,
            &Batch {
                id: uuid::Uuid::new_v4(),
                set: catalog.code.clone(),
                entries: vec![Entry {
                    printing_id: "split".into(),
                    language: "de".into(),
                    finish: "nonfoil".into(),
                    quantity: 3,
                }],
            },
        )?;
        let (mut app, _) = App::open_at(path, tmp.path().join("art"), true);
        let _ = app.update(Message::InspectCollection(
            catalog.code,
            "split".into(),
            "nonfoil".into(),
            "de".into(),
        ));
        let renderer = iced::futures::executor::block_on(iced::Renderer::new(
            brand::BODY_FONT,
            iced::Pixels(16.0),
            Some("tiny-skia"),
        ))
        .context("headless renderer")?;
        let mut detail = app.details();
        let mut tree = Tree::new(detail.as_widget());
        let widget = detail.as_widget_mut();
        let node = widget.layout(
            &mut tree,
            &renderer,
            &Limits::new(Size::ZERO, Size::new(1080.0, 800.0)),
        );
        let mut visible = VisibleText::default();
        widget.operate(&mut tree, Layout::new(&node), &renderer, &mut visible);

        let bounds = |label| {
            visible
                .0
                .get(label)
                .with_context(|| format!("missing {label}"))
        };
        let mut prior = 0.0;
        for label in [
            "Laternenwart",
            "Creature — Wizard",
            "Make a paper lantern.",
            "Weglicht",
            "Instant — Adventure",
            "Light the empty road.",
            "A shared rule.",
        ] {
            let current = bounds(label)?.y;
            assert!(current > prior, "{label} is out of order");
            prior = current;
        }
        for (face, cost) in [("Laternenwart", "2"), ("Weglicht", "1")] {
            let (face, cost) = (bounds(face)?, bounds(cost)?);
            assert!(
                cost.x >= face.x + face.width && cost.y >= face.y && cost.y < face.y + face.height
            );
        }
        assert!(visible.0.contains_key(&app.count(3)));
        assert!(!visible.0.contains_key("Laternenwart // Weglicht"));
        assert!(!visible.0.contains_key("//"));
        Ok(())
    }

    #[test]
    fn gallery_mana_is_right_aligned_by_face_without_empty_lines() -> anyhow::Result<()> {
        use anyhow::Context;
        use iced::Size;
        use iced::advanced::{
            layout::{Layout, Limits},
            renderer::Headless,
            widget::Tree,
        };

        let tmp = tempfile::tempdir()?;
        let (app, _) = App::open_at(tmp.path().join("copies.db"), tmp.path().join("art"), true);
        let catalog: Catalog = serde_json::from_value(serde_json::json!({
            "code": "demo", "name": "Paper Garden", "printings": [
                {"id": "long-cost", "set": "demo", "number": "1", "name": "Gedankenlaterne",
                 "lang": "en", "finishes": ["nonfoil"],
                 "card_types": ["artifact", "creature"], "colors": ["red", "blue"],
                 "mana_costs": ["{X}{R}{U/P}{G}{B}{U}{G}{W}{W}{G}{G}{G}{10}"]},
                {"id": "split", "set": "demo", "number": "2",
                 "name": "Storm Journal // Discovery",
                 "lang": "en", "finishes": ["nonfoil"],
                 "image": "https://cards.scryfall.io/example.jpg",
                 "mana_costs": ["{X}{R}{U/P}", "{0}"]},
                {"id": "land", "set": "demo", "number": "3", "name": "Hill",
                 "lang": "en", "finishes": ["nonfoil"], "card_types": ["land"],
                 "mana_costs": [""]},
                {"id": "manual", "set": "demo", "number": "4", "name": "Found Card",
                 "lang": "en", "finishes": ["nonfoil"]},
                {"id": "back-only", "set": "demo", "number": "5", "name": "Lantern // Beacon",
                 "printed_name": "Laterne", "lang": "de", "finishes": ["nonfoil"],
                 "mana_costs": ["", "{7}"]},
                {"id": "single", "set": "demo", "number": "6", "name": "Marsh Archive",
                 "lang": "en", "finishes": ["nonfoil"], "mana_costs": ["{2}"]}
            ]
        }))?;
        let renderer = iced::futures::executor::block_on(iced::Renderer::new(
            brand::BODY_FONT,
            iced::Pixels(16.0),
            Some("tiny-skia"),
        ))
        .ok_or_else(|| anyhow::anyhow!("no headless renderer"))?;

        for printing in &catalog.printings {
            let finish = printing.finishes.first().map_or("nonfoil", String::as_str);
            let wrap = printing.id == "split";
            let mut tile = app.tile(
                FinishCard {
                    catalog: &catalog,
                    printing,
                    printing_index: 0,
                    finish,
                    language: "en",
                    quantity: 3,
                    last_added_at: None,
                    reference_art: wrap,
                },
                true,
            );
            let mut tree = Tree::new(tile.as_widget());
            let widget = tile.as_widget_mut();
            let node = widget.layout(
                &mut tree,
                &renderer,
                &Limits::new(Size::ZERO, Size::new(194.0, 334.0)),
            );
            let mut visible = VisibleText::default();
            widget.operate(&mut tree, Layout::new(&node), &renderer, &mut visible);

            let bounds = |label| {
                visible
                    .0
                    .get(label)
                    .with_context(|| format!("missing {label}"))
            };
            let art = bounds("3")?;
            assert!(!visible.0.contains_key("//"));
            let same_line = |title, symbol| -> anyhow::Result<()> {
                let (title, symbol) = (bounds(title)?, bounds(symbol)?);
                assert!(symbol.x >= title.x + title.width);
                assert!(title.y <= symbol.y && symbol.y + symbol.height <= title.y + title.height);
                Ok(())
            };
            let right_edge = |symbol| -> anyhow::Result<()> {
                let symbol = bounds(symbol)?;
                let inset = node.bounds().width - (symbol.x + symbol.width);
                assert!(
                    (10.0..19.0).contains(&inset),
                    "expected right edge, inset: {inset}"
                );
                Ok(())
            };
            match printing.id.as_str() {
                "long-cost" => {
                    let (label, title) = visible
                        .0
                        .iter()
                        .find(|(label, _)| label.starts_with("Gedank"))
                        .context("missing long title")?;
                    assert!(label.ends_with('…'));
                    let (first, last) = (bounds("X")?, bounds("10")?);
                    assert!(first.x >= title.x + title.width && last.x >= title.x + title.width);
                    assert!(last.y > first.y && last.y + last.height < art.y);
                    right_edge("10")?;
                    assert!(!visible.0.contains_key("U/P"));
                }
                "single" => {
                    same_line(&printing.name, "2")?;
                    right_edge("2")?;
                    let title = bounds(&printing.name)?;
                    assert!(art.y - (title.y + title.height) < title.height);
                }
                "split" => {
                    same_line("Storm Journal", "X")?;
                    same_line("Discovery", "0")?;
                    right_edge("0")?;
                    assert!(bounds("Storm Journal")?.y < bounds("Discovery")?.y);
                    assert!(!visible.0.contains_key(&printing.name));
                }
                "back-only" => {
                    same_line("Beacon", "7")?;
                    right_edge("7")?;
                    assert!(bounds("Lantern")?.y < bounds("7")?.y);
                }
                _ => {
                    let title = bounds(&printing.name)?;
                    assert!(!visible.0.contains_key("0"));
                    assert!(art.y - (title.y + title.height) < title.height);
                }
            }
            if wrap {
                let reference = visible
                    .0
                    .get("Reference art")
                    .ok_or_else(|| anyhow::anyhow!("missing reference label"))?;
                let set = visible
                    .0
                    .get("Paper Garden")
                    .ok_or_else(|| anyhow::anyhow!("missing set label"))?;
                assert!(reference.height > 0.0 && set.y < reference.y);
                assert!(set.height > 0.0 && set.y + set.height <= node.bounds().height);
            }
        }
        Ok(())
    }

    #[test]
    fn mana_cost_shows_a_single_split_icon_for_white_or_black() -> anyhow::Result<()> {
        use anyhow::Context;
        use iced::{
            Size,
            advanced::{
                layout::{Layout, Limits},
                renderer::{Headless, Renderer as _, Style},
                widget::Tree,
            },
            mouse,
        };

        let tmp = tempfile::tempdir()?;
        let (app, _) = App::open_at(tmp.path().join("copies.db"), tmp.path().join("art"), false);
        let printing: Printing = serde_json::from_value(serde_json::json!({
            "id": "p", "set": "demo", "number": "1", "name": "Paper Lantern",
            "lang": "en", "finishes": ["nonfoil"], "mana_costs": ["{W/B}"]
        }))?;
        let mut cost = app.mana_cost_view(&printing).context("mana cost")?;
        let mut renderer = iced::futures::executor::block_on(iced::Renderer::new(
            brand::BODY_FONT,
            iced::Pixels(16.0),
            Some("tiny-skia"),
        ))
        .context("headless renderer")?;
        let mut tree = Tree::new(cost.as_widget());
        let widget = cost.as_widget_mut();
        let size = Size::new(44., 22.);
        let bounds = Rectangle::with_size(size);
        let node = widget.layout(&mut tree, &renderer, &Limits::new(Size::ZERO, size));
        let layout = Layout::new(&node);
        let mut visible = VisibleText::default();
        widget.operate(&mut tree, layout, &renderer, &mut visible);
        assert!(
            !visible.0.contains_key("W/B"),
            "hybrid cost fell back to text"
        );
        assert!(node.bounds().width <= node.bounds().height + 1.);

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
            layout,
            mouse::Cursor::Unavailable,
            &bounds,
        );
        let pixels = renderer.screenshot(Size::new(44, 22), 1.0, palette.background);
        let (pixels, _) = pixels.as_chunks::<4>();
        for color in [CardColor::White, CardColor::Black] {
            let ([r, g, b], _) = summary_icons::mana_palette(Some(color));
            assert!(pixels.contains(&[r, g, b, 255]), "missing {color:?} half");
        }
        Ok(())
    }

    #[test]
    fn gallery_shows_the_saved_unit_price_below_the_set_year_without_color_tabs()
    -> anyhow::Result<()> {
        use iced::Size;
        use iced::advanced::{
            layout::{Layout, Limits},
            renderer::Headless,
            widget::Tree,
        };

        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("copies.db");
        Store::open(&path)?.save_prices(&PriceSnapshot {
            date: "2001-02-03".into(),
            quotes: vec![
                sources::Quote {
                    id: 8,
                    finish: "nonfoil",
                    cents: 125,
                },
                sources::Quote {
                    id: 8,
                    finish: "foil",
                    cents: 299,
                },
            ],
        })?;
        let (app, _) = App::open_at(path, tmp.path().join("art"), true);
        let catalog: Catalog = serde_json::from_value(serde_json::json!({
            "code": "demo", "name": "Paper Garden", "release_year": 1996, "printings": [
                {"id": "p", "set": "demo", "number": "1", "name": "Lantern",
                 "lang": "en", "marketplace_id": 8, "rarity": "rare", "release_year": 2001,
                 "card_types": ["artifact"], "colors": ["red"], "mana_costs": ["{1}{R}"],
                 "finishes": ["nonfoil", "foil", "etched"]}
            ]
        }))?;
        let printing = catalog
            .printing("p")
            .ok_or_else(|| anyhow::anyhow!("missing printing"))?;
        assert_eq!(
            gallery_badges(printing, "etched")
                .map(|(badge, _)| badge)
                .collect::<Vec<_>>(),
            [
                Badge::Rarity(Rarity::Rare),
                Badge::Type(CardType::Artifact),
                Badge::Etched
            ]
        );
        let renderer = iced::futures::executor::block_on(iced::Renderer::new(
            brand::BODY_FONT,
            iced::Pixels(16.0),
            Some("tiny-skia"),
        ))
        .ok_or_else(|| anyhow::anyhow!("no headless renderer"))?;

        for (finish, cents) in [
            ("nonfoil", Some(125)),
            ("foil", Some(299)),
            ("etched", None),
        ] {
            let mut tile = app.tile(
                FinishCard {
                    catalog: &catalog,
                    printing,
                    printing_index: 0,
                    finish,
                    language: "en",
                    quantity: 3,
                    last_added_at: None,
                    reference_art: false,
                },
                true,
            );
            let mut tree = Tree::new(tile.as_widget());
            let widget = tile.as_widget_mut();
            let node = widget.layout(
                &mut tree,
                &renderer,
                &Limits::new(Size::ZERO, Size::new(194.0, 334.0)),
            );
            let mut visible = VisibleText::default();
            widget.operate(&mut tree, Layout::new(&node), &renderer, &mut visible);
            let name = visible
                .0
                .get("Lantern")
                .ok_or_else(|| anyhow::anyhow!("missing title"))?;
            let set = visible
                .0
                .iter()
                .find(|(label, _)| {
                    label.replace(['\u{2068}', '\u{2069}'], "") == "Paper Garden · 1996"
                })
                .map(|(_, bounds)| bounds)
                .ok_or_else(|| anyhow::anyhow!("missing set year"))?;
            assert!(name.y + 150.0 < set.y);
            for quoted in [125, 299] {
                let price = visible.0.get(&app.price_label(quoted));
                assert_eq!(price.is_some(), cents == Some(quoted));
                if let Some(price) = price {
                    assert!(price.y >= set.y + set.height && price.height < set.height);
                }
            }
        }
        Ok(())
    }

    #[test]
    fn card_detail_arrows_follow_the_filtered_collection_across_pages_and_sets()
    -> anyhow::Result<()> {
        use anyhow::Context;
        use iced::{
            Event, Size,
            advanced::{
                Shell, clipboard,
                layout::{Layout, Limits},
                renderer::Headless,
                widget::Tree,
            },
            keyboard::{self, Key, Location, Modifiers, key},
            mouse,
        };

        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("copies.db");
        let mut store = Store::open(&path)?;
        let garden: Catalog = serde_json::from_value(serde_json::json!({
            "code": "demo", "name": "Paper Garden", "printings": [
                {"id": "lamp", "set": "demo", "number": "1", "name": "Lamp",
                 "lang": "en", "finishes": ["nonfoil", "foil"]},
                {"id": "fern", "set": "demo", "number": "2", "name": "Fern",
                 "lang": "de", "finishes": ["nonfoil"]},
                {"id": "desk", "set": "demo", "number": "3", "name": "Desk",
                 "lang": "en", "finishes": ["nonfoil"]},
                {"id": "unowned", "set": "demo", "number": "4", "name": "Vase",
                 "lang": "en", "finishes": ["nonfoil"]}
            ]
        }))?;
        let workshop: Catalog = serde_json::from_value(serde_json::json!({
            "code": "moon", "name": "Paper Workshop", "printings": [
                {"id": "bell", "set": "moon", "number": "1", "name": "Bell",
                 "lang": "en", "finishes": ["nonfoil"]}
            ]
        }))?;
        let entry = |id: &str, language: &str, finish: &str, quantity| Entry {
            printing_id: id.into(),
            language: language.into(),
            finish: finish.into(),
            quantity,
        };
        let lamp = entry("lamp", "en", "foil", 5);
        let desk = entry("desk", "en", "nonfoil", 2);
        for (catalog, entries) in [
            (
                &garden,
                vec![
                    lamp.clone(),
                    desk.clone(),
                    entry("fern", "de", "nonfoil", 4),
                    entry("lamp", "en", "nonfoil", 1),
                ],
            ),
            (&workshop, vec![entry("bell", "en", "nonfoil", 3)]),
        ] {
            store.cache_full_set(catalog.clone())?;
            store.apply(
                catalog,
                &Batch {
                    id: uuid::Uuid::new_v4(),
                    set: catalog.code.clone(),
                    entries,
                },
            )?;
        }
        let deck = store.create_deck("Paper tools")?;
        store.edit_deck(
            deck.id,
            &decks::DeckEdit::Attach {
                positions: [&desk, &lamp]
                    .into_iter()
                    .map(decks::DeckPosition::from)
                    .collect(),
            },
        )?;

        let renderer = iced::futures::executor::block_on(iced::Renderer::new(
            brand::BODY_FONT,
            iced::Pixels(16.0),
            Some("tiny-skia"),
        ))
        .context("headless renderer")?;
        let input =
            |app: &mut App, key_or_click: Option<Event>, label: &str| -> anyhow::Result<()> {
                let messages = {
                    let mut view = app.desktop_view();
                    let mut tree = Tree::new(view.as_widget());
                    let widget = view.as_widget_mut();
                    let size = Size::new(1080.0, 770.0);
                    let node = widget.layout(&mut tree, &renderer, &Limits::new(size, size));
                    let layout = Layout::new(&node);
                    let mut messages = Vec::new();
                    let (events, cursor) = if let Some(event) = key_or_click {
                        (vec![event], mouse::Cursor::Unavailable)
                    } else {
                        let mut visible = VisibleText::default();
                        widget.operate(&mut tree, layout, &renderer, &mut visible);
                        let target = visible.0.get(label).with_context(|| label.to_owned())?;
                        (
                            vec![
                                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
                                Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
                            ],
                            mouse::Cursor::Available(target.center()),
                        )
                    };
                    for event in events {
                        widget.update(
                            &mut tree,
                            &event,
                            layout,
                            cursor,
                            &renderer,
                            &mut clipboard::Null,
                            &mut Shell::new(&mut messages),
                            &node.bounds(),
                        );
                    }
                    messages
                };
                for message in messages {
                    let _ = app.update(message);
                }
                Ok(())
            };
        let arrow = |app: &mut App, right, modifiers| {
            let (named, code) = if right {
                (key::Named::ArrowRight, key::Code::ArrowRight)
            } else {
                (key::Named::ArrowLeft, key::Code::ArrowLeft)
            };
            input(
                app,
                Some(Event::Keyboard(keyboard::Event::KeyPressed {
                    key: Key::Named(named),
                    modified_key: Key::Named(named),
                    physical_key: key::Physical::Code(code),
                    modifiers,
                    location: Location::Standard,
                    text: None,
                    repeat: false,
                })),
                "",
            )
        };
        let current = |app: &App, id, finish| {
            assert_eq!(app.view, View::Details);
            assert_eq!(app.detail_printing().map(|(_, p)| p.id.as_str()), Some(id));
            assert_eq!(app.detail_finish, finish);
        };
        let (mut app, _) = App::open_at(path, tmp.path().join("art"), true);
        let _ = app.update(Message::GallerySort(Choice {
            key: GallerySort::QuantityDesc,
            label: String::new(),
        }));
        let _ = app.update(Message::GalleryLanguage(Choice {
            key: Some("en".into()),
            label: String::new(),
        }));
        app.collection_gallery.page = 1;
        input(&mut app, None, "Lamp")?;
        current(&app, "lamp", "foil");

        input(&mut app, None, "←")?;
        arrow(&mut app, false, Modifiers::NONE)?;
        arrow(&mut app, true, Modifiers::CTRL)?;
        current(&app, "lamp", "foil");
        let _ = app.update(Message::OpenCardNote);
        arrow(&mut app, true, Modifiers::NONE)?;
        current(&app, "lamp", "foil");
        assert!(matches!(app.detail_panel, DetailPanel::Note(_)));
        let _ = app.update(Message::CloseDetailPanel);
        let _ = app.update(Message::QuickSearch(quick_search_view::Action::Toggle));
        arrow(&mut app, true, Modifiers::NONE)?;
        current(&app, "lamp", "foil");
        let _ = app.update(Message::QuickSearch(quick_search_view::Action::Close));

        input(&mut app, None, "→")?;
        current(&app, "bell", "nonfoil");
        input(&mut app, None, "←")?;
        current(&app, "lamp", "foil");
        arrow(&mut app, true, Modifiers::NONE)?;
        current(&app, "bell", "nonfoil");
        arrow(&mut app, true, Modifiers::NONE)?;
        current(&app, "desk", "nonfoil");
        arrow(&mut app, true, Modifiers::NONE)?;
        current(&app, "lamp", "nonfoil");
        arrow(&mut app, true, Modifiers::NONE)?;
        current(&app, "lamp", "nonfoil");
        arrow(&mut app, false, Modifiers::NONE)?;
        current(&app, "desk", "nonfoil");
        input(&mut app, None, "Back")?;
        assert_eq!(app.view, View::Collection);
        assert_eq!(
            app.collection_gallery.filters.language.as_deref(),
            Some("en")
        );
        assert_eq!(app.visible_gallery_rows(View::Collection, 1).0, 4);

        let _ = app.update(Message::OpenSavedSet("demo".into()));
        let _ = app.update(Message::Inspect(
            "lamp".into(),
            "nonfoil".into(),
            "en".into(),
        ));
        arrow(&mut app, true, Modifiers::NONE)?;
        current(&app, "lamp", "foil");
        arrow(&mut app, true, Modifiers::NONE)?;
        current(&app, "fern", "nonfoil");
        input(&mut app, None, "Back")?;
        assert_eq!(app.view, View::Album);

        let _ = app.update(Message::Deck(decks_view::Action::Open(deck.id)));
        let _ = app.update(Message::GallerySort(Choice {
            key: GallerySort::QuantityDesc,
            label: String::new(),
        }));
        let _ = app.update(Message::InspectCollection(
            "demo".into(),
            "lamp".into(),
            "foil".into(),
            "en".into(),
        ));
        arrow(&mut app, true, Modifiers::NONE)?;
        current(&app, "desk", "nonfoil");
        arrow(&mut app, true, Modifiers::NONE)?;
        current(&app, "desk", "nonfoil");
        input(&mut app, None, "Back")?;
        assert_eq!(app.view, View::Deck);
        Ok(())
    }

    #[test]
    fn visible_gallery_keeps_page_order_and_refreshes_after_a_write() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("collection.sqlite3");
        let catalog: Catalog = serde_json::from_value(serde_json::json!({
            "code": "demo", "name": "Paper Garden", "printings": [
                {"id": "en-47a", "set": "demo", "number": "47a", "name": "Lamp",
                 "lang": "en", "finishes": ["nonfoil"]},
                {"id": "en-122", "set": "demo", "number": "122", "name": "Bell",
                 "lang": "en", "finishes": ["nonfoil"]}
            ]
        }))?;
        let mut writer = Store::open(&path)?;
        writer.cache_full_set(catalog.clone())?;
        let entry = |id: &str, quantity| Entry {
            printing_id: id.into(),
            language: "en".into(),
            finish: "nonfoil".into(),
            quantity,
        };
        let apply = |writer: &mut Store, entries| {
            writer.apply(
                &catalog,
                &Batch {
                    id: uuid::Uuid::new_v4(),
                    set: catalog.code.clone(),
                    entries,
                },
            )
        };
        apply(&mut writer, vec![entry("en-47a", 2), entry("en-122", 1)])?;
        let (mut app, _) = App::open_at(path, tmp.path().join("art"), true);
        let _ = app.update(Message::GallerySort(Choice {
            key: GallerySort::QuantityDesc,
            label: "Copies".into(),
        }));
        let visible = |app: &App, page| {
            let (total, rows) = app.visible_gallery_rows(View::Collection, page);
            (
                total,
                rows.into_iter()
                    .map(|row| (row.printing.id.clone(), row.quantity))
                    .collect::<Vec<_>>(),
            )
        };
        assert_eq!(visible(&app, 1), (2, vec![("en-47a".into(), 2)]));
        assert_eq!(
            visible(&app, 2),
            (2, vec![("en-47a".into(), 2), ("en-122".into(), 1)])
        );

        apply(&mut writer, vec![entry("en-122", 2)])?;
        let _ = app.update(Message::CheckInventory);
        assert_eq!(visible(&app, 1), (2, vec![("en-122".into(), 3)]));
        let _ = app.update(Message::Search("47a".into()));
        assert_eq!(visible(&app, 1), (1, vec![("en-47a".into(), 2)]));
        Ok(())
    }

    fn redraw_scrolled(
        app: &App,
        renderer: &iced::Renderer,
        tree: &mut iced::advanced::widget::Tree,
        id: &'static str,
        scroll: f32,
        size: iced::Size,
    ) -> (Vec<Message>, VisibleText) {
        use iced::{
            Event,
            advanced::{
                Shell, clipboard,
                layout::{Layout, Limits},
                widget::operation::scrollable::{AbsoluteOffset, scroll_by},
            },
            mouse, window,
        };

        let mut view = app.view();
        tree.diff(view.as_widget());
        let widget = view.as_widget_mut();
        let node = widget.layout(tree, renderer, &Limits::new(size, size));
        let layout = Layout::new(&node);
        widget.operate(
            tree,
            layout,
            renderer,
            &mut scroll_by(id.into(), AbsoluteOffset { x: 0.0, y: scroll }),
        );
        let mut messages = Vec::new();
        widget.update(
            tree,
            &Event::Window(window::Event::RedrawRequested(Instant::now())),
            layout,
            mouse::Cursor::Unavailable,
            renderer,
            &mut clipboard::Null,
            &mut Shell::new(&mut messages),
            &node.bounds(),
        );
        let mut visible = VisibleText::default();
        widget.operate(tree, layout, renderer, &mut visible);
        (messages, visible)
    }

    #[test]
    fn galleries_load_more_near_the_end_unless_infinite_scroll_is_disabled() -> anyhow::Result<()> {
        use anyhow::Context;
        use iced::{
            Size,
            advanced::{renderer::Headless, widget::Tree},
        };

        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("copies.db");
        let open = || App::open_at(path.clone(), tmp.path().join("art"), true).0;
        let card_count = 2 * PAGE + 3;
        let printings: Vec<_> = (1..=card_count)
            .map(|number| {
                serde_json::json!({
                    "id": format!("card-{number}"), "set": "demo", "number": number.to_string(),
                    "name": format!("Paper Card {number}"), "lang": "en", "finishes": ["nonfoil"]
                })
            })
            .collect();
        let catalog: Catalog = serde_json::from_value(serde_json::json!({
            "code": "demo", "name": "Paper Garden", "printings": printings
        }))?;
        let mut store = Store::open(&path)?;
        store.cache_full_set(catalog.clone())?;
        let deck = store.create_deck("Paper tools")?;
        store.apply_album_batch_to(
            &catalog,
            Batch {
                id: uuid::Uuid::new_v4(),
                set: catalog.code.clone(),
                entries: catalog
                    .printings
                    .iter()
                    .map(|printing| Entry {
                        printing_id: printing.id.clone(),
                        language: "en".into(),
                        finish: "nonfoil".into(),
                        quantity: 1,
                    })
                    .collect(),
            },
            Some(decks::DeckTarget::Existing(deck.id)),
        )?;

        let renderer = iced::futures::executor::block_on(iced::Renderer::new(
            brand::BODY_FONT,
            iced::Pixels(16.0),
            Some("tiny-skia"),
        ))
        .context("headless renderer")?;
        let redraw = |app: &App, tree: &mut Tree, scroll: f32, size: Size| {
            let (messages, visible) =
                redraw_scrolled(app, &renderer, tree, GALLERY_ID, scroll, size);
            (messages, visible.0.contains_key("Load more"))
        };
        let size = Size::new(1080.0, 770.0);
        let shown = |app: &App| {
            app.visible_gallery_rows(app.view, app.gallery_state(app.view).page)
                .1
                .len()
        };
        let mut app = open();
        for action in [
            Message::View(View::Collection),
            Message::OpenSavedSet(catalog.code),
            Message::Deck(decks_view::Action::Open(deck.id)),
        ] {
            let _ = app.update(action);
            let mut tree = Tree::empty();
            assert_eq!(shown(&app), PAGE);
            let (messages, button) = redraw(&app, &mut tree, 0.0, size);
            assert!(messages.is_empty() && !button);
            for expected in [2 * PAGE, card_count] {
                let (messages, button) = redraw(&app, &mut tree, 10_000.0, size);
                assert!(!button);
                let [next] = messages.as_slice() else {
                    anyhow::bail!("expected one page request from {:?}", app.view);
                };
                let _ = app.update(next.clone());
                let _ = app.update(next.clone());
                assert_eq!(shown(&app), expected);
            }
            assert!(redraw(&app, &mut tree, 10_000.0, size).0.is_empty());
            let _ = app.update(Message::Search("Paper Card".into()));
            assert_eq!(shown(&app), PAGE);
        }

        let tall = Size::new(1080.0, 2500.0);
        let (messages, button) = redraw(&open(), &mut Tree::empty(), 0.0, tall);
        assert_eq!(
            messages.len(),
            1,
            "fill a viewport taller than the first page"
        );
        assert!(!button);

        let _ = app.update(Message::SetInfiniteScroll(false));
        let mut app = open();
        let (messages, button) = redraw(&app, &mut Tree::empty(), 10_000.0, size);
        assert!(messages.is_empty() && button);
        assert_eq!(shown(&app), PAGE);
        let _ = app.update(Message::SetInfiniteScroll(true));
        let (messages, button) = redraw(&open(), &mut Tree::empty(), 10_000.0, size);
        assert_eq!(messages.len(), 1);
        assert!(!button);
        Ok(())
    }

    #[test]
    fn gallery_keeps_unowned_language_aliases_across_copy_edits_and_catalog_updates()
    -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("collection.sqlite3");
        let mut writer = Store::open(&path)?;
        let mut catalog: Catalog = serde_json::from_value(serde_json::json!({
            "code": "demo", "name": "Paper Garden", "printings": [
                {"id": "en-47a", "set": "demo", "number": "47a", "name": "Lamp",
                 "lang": "en", "finishes": ["nonfoil"]},
                {"id": "de-47a", "set": "demo", "number": "47a", "name": "Lamp",
                 "printed_name": "Papierlaterne", "lang": "de", "finishes": ["nonfoil"]}
            ]
        }))?;
        writer.cache_full_set(catalog.clone())?;
        let copy = Entry {
            printing_id: "en-47a".into(),
            language: "en".into(),
            finish: "nonfoil".into(),
            quantity: 1,
        };
        writer.apply(
            &catalog,
            &Batch {
                id: uuid::Uuid::new_v4(),
                set: catalog.code.clone(),
                entries: vec![copy.clone()],
            },
        )?;
        let (mut app, _) = App::open_at(path, tmp.path().join("images"), true);
        let visible = |app: &App| {
            app.collection_cards()
                .into_iter()
                .map(|r| (r.printing.id.clone(), r.quantity))
                .collect::<Vec<_>>()
        };
        let _ = app.update(Message::Search("Papierlaterne".into()));
        assert_eq!(visible(&app), [("en-47a".into(), 1)]);
        let _ = app.update(Message::CopyQty(copy, true));
        assert_eq!(visible(&app), [("en-47a".into(), 2)]);
        assert_eq!(app.collection_summary.copies, 2);

        catalog.printings[1].printed_name = Some("Gartenlaterne".into());
        writer.cache_full_set(catalog)?;
        let _ = app.update(Message::CheckInventory);
        assert!(visible(&app).is_empty());
        let _ = app.update(Message::Search("Gartenlaterne".into()));
        assert_eq!(visible(&app), [("en-47a".into(), 2)]);
        Ok(())
    }

    #[test]
    fn detail_arrows_follow_repriced_gallery_without_reopening_it() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("collection.sqlite3");
        let mut writer = Store::open(&path)?;
        let catalog: Catalog = serde_json::from_value(serde_json::json!({
            "code": "demo", "name": "Paper Garden", "printings": [
                {"id": "lamp", "set": "demo", "number": "1", "name": "Lamp",
                 "lang": "en", "finishes": ["nonfoil"], "marketplace_id": 1},
                {"id": "bell", "set": "demo", "number": "2", "name": "Bell",
                 "lang": "en", "finishes": ["nonfoil"], "marketplace_id": 2}
            ]
        }))?;
        writer.cache_full_set(catalog.clone())?;
        writer.apply(
            &catalog,
            &Batch {
                id: uuid::Uuid::new_v4(),
                set: catalog.code.clone(),
                entries: ["lamp", "bell"]
                    .map(|id| Entry {
                        printing_id: id.into(),
                        language: "en".into(),
                        finish: "nonfoil".into(),
                        quantity: 1,
                    })
                    .into(),
            },
        )?;
        let guide = |date: &str, lamp, bell| sources::PriceSnapshot {
            date: date.into(),
            quotes: [(1, lamp), (2, bell)]
                .map(|(id, cents)| sources::Quote {
                    id,
                    finish: "nonfoil",
                    cents,
                })
                .into(),
        };
        writer.set_setting("price-sync", "on")?;
        writer.save_prices(&guide("2026-01-01", 100, 200))?;

        let (mut app, _) = App::open_at(path, tmp.path().join("art"), true);
        let _ = app.update(Message::GallerySort(Choice {
            key: GallerySort::PriceAsc,
            label: String::new(),
        }));
        let _ = app.update(Message::InspectCollection(
            "demo".into(),
            "lamp".into(),
            "nonfoil".into(),
            "en".into(),
        ));
        assert!(
            app.detail_neighbors()
                .is_some_and(|(prev, next)| prev.is_none() && next.is_some())
        );

        writer.save_prices(&guide("2026-01-02", 300, 200))?;
        let _ = app.update(Message::Prices(
            PriceSource::Cardmarket,
            Ok(Some(PriceCheck::Saved {
                prices: writer.prices()?,
                changed: true,
            })),
        ));
        assert!(
            app.detail_neighbors()
                .is_some_and(|(prev, next)| prev.is_some() && next.is_none())
        );
        let _ = app.update(Message::StepCard(CardStep::Previous));
        assert_eq!(app.detail, "bell");
        Ok(())
    }

    #[test]
    fn release_year_order_and_filter_use_owned_printing_years() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("collection.sqlite3");
        let mut store = Store::open(&path)?;
        let catalog: Catalog = serde_json::from_value(serde_json::json!({
            "code": "demo", "name": "Paper Garden", "release_year": 1996, "printings": [
                {"id": "recent", "set": "demo", "number": "1", "name": "Paper Kite",
                 "lang": "en", "finishes": ["nonfoil"], "release_year": 2024},
                {"id": "old", "set": "demo", "number": "2", "name": "Paper Lantern",
                 "lang": "en", "finishes": ["nonfoil"], "release_year": 2001},
                {"id": "unknown", "set": "demo", "number": "3", "name": "Paper Boat",
                 "lang": "en", "finishes": ["nonfoil"]},
                {"id": "unowned", "set": "demo", "number": "4", "name": "Paper Plane",
                 "lang": "en", "finishes": ["nonfoil"], "release_year": 2011},
            ]
        }))?;
        store.cache_full_set(catalog.clone())?;
        store.apply(
            &catalog,
            &Batch {
                id: uuid::Uuid::new_v4(),
                set: "demo".into(),
                entries: ["recent", "old", "unknown"]
                    .into_iter()
                    .map(|id| Entry {
                        printing_id: id.into(),
                        language: "en".into(),
                        finish: "nonfoil".into(),
                        quantity: 1,
                    })
                    .collect(),
            },
        )?;
        let (mut app, _) = App::open_at(path, tmp.path().join("art"), true);
        let ids = |rows: Vec<FinishCard<'_>>| {
            rows.into_iter()
                .map(|row| row.printing.id.clone())
                .collect::<Vec<_>>()
        };
        let sort = |key| {
            Message::GallerySort(Choice {
                key,
                label: String::new(),
            })
        };
        let year = |key| {
            Message::GalleryYear(Choice {
                key,
                label: String::new(),
            })
        };

        let _ = app.update(sort(GallerySort::YearAsc));
        assert_eq!(ids(app.collection_cards()), ["old", "recent", "unknown"]);
        let _ = app.update(sort(GallerySort::YearDesc));
        assert_eq!(ids(app.collection_cards()), ["recent", "old", "unknown"]);
        let _ = app.update(year(Some(2001)));
        assert_eq!(ids(app.collection_cards()), ["old"]);
        let _ = app.update(Message::Search("Kite".into()));
        assert!(app.collection_cards().is_empty());
        let _ = app.update(year(None));
        assert_eq!(ids(app.collection_cards()), ["recent"]);
        let _ = app.update(year(Some(1996)));
        assert!(app.collection_cards().is_empty());
        let _ = app.update(Message::ClearFilters);
        assert_eq!(ids(app.collection_cards()), ["recent", "old", "unknown"]);

        let _ = app.update(Message::OpenSavedSet("demo".into()));
        let _ = app.update(sort(GallerySort::YearAsc));
        assert_eq!(ids(app.album_cards()), ["old", "recent", "unknown"]);
        Ok(())
    }

    #[test]
    fn gallery_sort_uses_saved_finish_prices_and_keeps_search_and_defaults() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("collection.sqlite3");
        let mut store = Store::open(&path)?;
        let catalog: Catalog = serde_json::from_value(serde_json::json!({
            "code": "demo", "name": "Paper Garden", "printings": [
                {"id": "lamp", "set": "demo", "number": "1", "name": "Paper Lantern",
                 "lang": "en", "finishes": ["nonfoil", "foil"], "marketplace_id": 9},
                {"id": "kite", "set": "demo", "number": "2", "name": "Paper Kite",
                 "lang": "en", "finishes": ["nonfoil"]},
                {"id": "boat", "set": "demo", "number": "3", "name": "Toy Boat",
                 "lang": "en", "finishes": ["nonfoil"]}
            ]
        }))?;
        store.cache_full_set(catalog.clone())?;
        store.apply(
            &catalog,
            &Batch {
                id: uuid::Uuid::new_v4(),
                set: catalog.code.clone(),
                entries: [
                    ("lamp", "nonfoil", 30),
                    ("lamp", "foil", 1),
                    ("kite", "nonfoil", 1),
                    ("boat", "nonfoil", 1),
                ]
                .into_iter()
                .map(|(id, finish, quantity)| Entry {
                    printing_id: id.into(),
                    language: "en".into(),
                    finish: finish.into(),
                    quantity,
                })
                .collect(),
            },
        )?;
        store.save_prices(&PriceSnapshot {
            date: "2026-01-01".into(),
            quotes: vec![
                sources::Quote {
                    id: 9,
                    finish: "nonfoil",
                    cents: 100,
                },
                sources::Quote {
                    id: 9,
                    finish: "foil",
                    cents: 500,
                },
            ],
        })?;
        // Keep the relative addition order independent of the test clock.
        rusqlite::Connection::open(&path)?.execute(
            "UPDATE inventory_dates SET last_added_at = CASE finish WHEN 'foil' THEN 5 ELSE 10 END",
            [],
        )?;
        let (mut app, _) = App::open_at(path, tmp.path().join("images"), true);
        let sort = |app: &mut App, key| {
            app.update(Message::GallerySort(Choice {
                key,
                label: String::new(),
            }))
        };
        let rows = |cards: Vec<FinishCard<'_>>| {
            cards
                .into_iter()
                .map(|row| format!("{} {}", row.printing.id, row.finish))
                .collect::<Vec<_>>()
        };
        let _ = app.update(Message::Search("Paper".into()));
        let _ = sort(&mut app, GallerySort::PriceDesc);
        assert_eq!(
            rows(app.collection_cards()),
            ["lamp foil", "lamp nonfoil", "kite nonfoil"]
        );
        let _ = sort(&mut app, GallerySort::PriceAsc);
        assert_eq!(
            rows(app.collection_cards()),
            ["lamp nonfoil", "lamp foil", "kite nonfoil"]
        );
        let _ = sort(&mut app, GallerySort::Name);
        assert_eq!(
            rows(app.collection_cards()),
            ["kite nonfoil", "lamp nonfoil", "lamp foil"]
        );

        let _ = app.update(Message::OpenSavedSet(catalog.code));
        assert_eq!(
            rows(app.album_cards()),
            ["lamp nonfoil", "lamp foil", "kite nonfoil", "boat nonfoil"]
        );
        let _ = sort(&mut app, GallerySort::PriceDesc);
        assert_eq!(
            rows(app.album_cards()),
            ["lamp foil", "lamp nonfoil", "kite nonfoil", "boat nonfoil"]
        );
        assert_eq!(
            rows(app.collection_cards()),
            ["kite nonfoil", "lamp nonfoil", "lamp foil"]
        );
        Ok(())
    }

    #[test]
    fn galleries_count_actual_languages_and_sort_matching_copies() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("collection.sqlite3");
        let mut store = Store::open(&path)?;
        for (code, printings, copies) in [
            (
                "demo",
                vec![
                    ("lamp", "1", "Paper Lantern", vec!["nonfoil", "foil"]),
                    ("kite", "2", "Paper Kite", vec!["nonfoil"]),
                ],
                vec![
                    ("lamp", "en", "nonfoil", 8),
                    ("lamp", "de", "nonfoil", 1),
                    ("lamp", "de", "foil", 3),
                    ("kite", "de", "nonfoil", 2),
                ],
            ),
            (
                "other",
                vec![("boat", "1", "Toy Boat", vec!["nonfoil"])],
                vec![("boat", "custom", "nonfoil", 4)],
            ),
        ] {
            let catalog: Catalog = serde_json::from_value(serde_json::json!({
                "code": code, "name": code, "printings": printings.into_iter()
                    .map(|(id, number, name, finishes)| serde_json::json!({
                        "id": id, "number": number, "name": name, "set": code,
                        "finishes": finishes, "lang": "en"
                    }))
                    .collect::<Vec<_>>(),
            }))?;
            store.cache_full_set(catalog.clone())?;
            store.apply(
                &catalog,
                &Batch {
                    id: uuid::Uuid::new_v4(),
                    set: code.into(),
                    entries: copies
                        .into_iter()
                        .map(|(id, language, finish, quantity)| Entry {
                            printing_id: id.into(),
                            language: language.into(),
                            finish: finish.into(),
                            quantity,
                        })
                        .collect(),
                },
            )?;
        }
        let (mut app, _) = App::open_at(path, tmp.path().join("images"), false);
        let german = || {
            Message::GalleryLanguage(Choice {
                key: Some("de".into()),
                label: "German".into(),
            })
        };
        let sort = |key| {
            Message::GallerySort(Choice {
                key,
                label: String::new(),
            })
        };
        let rows = |cards: Vec<FinishCard<'_>>| {
            cards
                .into_iter()
                .map(|r| (r.finish.to_owned(), r.quantity))
                .collect::<Vec<_>>()
        };
        let _ = app.update(german());
        let _ = app.update(Message::Search("Paper".into()));
        let _ = app.update(sort(GallerySort::QuantityAsc));
        assert_eq!(
            rows(app.collection_cards()),
            [
                ("nonfoil".into(), 1),
                ("nonfoil".into(), 2),
                ("foil".into(), 3),
            ]
        );
        assert_eq!(
            app.collection_summary.by_language,
            HashMap::from([("en".into(), 8), ("de".into(), 6), ("custom".into(), 4),])
        );
        let _ = app.update(Message::InspectCollection(
            "demo".into(),
            "lamp".into(),
            "nonfoil".into(),
            "de".into(),
        ));
        let (catalog, printing) = app
            .detail_printing()
            .ok_or_else(|| anyhow::anyhow!("no card detail"))?;
        let copies = app.detail_copies(catalog, printing);
        assert_eq!(copies.len(), 1);
        assert_eq!((copies[0].language.as_str(), copies[0].quantity), ("de", 1));

        let _ = app.update(Message::OpenSavedSet("demo".into()));
        let _ = app.update(german());
        let _ = app.update(sort(GallerySort::QuantityDesc));
        assert_eq!(
            rows(app.album_cards()),
            [
                ("foil".into(), 3),
                ("nonfoil".into(), 2),
                ("nonfoil".into(), 1),
            ]
        );
        assert_eq!(
            app.summary.by_language,
            HashMap::from([("en".into(), 8), ("de".into(), 6),])
        );
        let _ = app.update(Message::ClearFilters);
        assert_eq!(
            rows(app.album_cards()),
            [
                ("nonfoil".into(), 8),
                ("foil".into(), 3),
                ("nonfoil".into(), 2),
                ("nonfoil".into(), 1)
            ]
        );
        Ok(())
    }

    #[test]
    fn universe_filter_keeps_other_gallery_filters_and_collection_totals() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("collection.sqlite3");
        let mut store = Store::open(&path)?;
        for (code, numbers) in [
            ("iko", &["17", "370"][..]),
            ("tmt", &["1"][..]),
            ("new", &["1"][..]),
        ] {
            let printings: Vec<_> = numbers
                .iter()
                .map(|number| {
                    serde_json::json!({
                        "id": format!("{code}-{number}"), "set": code, "number": number,
                        "name": "Paper Fox", "lang": "en", "finishes": ["nonfoil"],
                    })
                })
                .collect();
            let catalog: Catalog = serde_json::from_value(serde_json::json!({
                "code": code, "name": code, "printings": printings,
            }))?;
            store.cache_full_set(catalog.clone())?;
            store.apply(
                &catalog,
                &Batch {
                    id: uuid::Uuid::new_v4(),
                    set: code.into(),
                    entries: catalog
                        .printings
                        .iter()
                        .map(|printing| Entry {
                            printing_id: printing.id.clone(),
                            language: "en".into(),
                            finish: "nonfoil".into(),
                            quantity: 1,
                        })
                        .collect(),
                },
            )?;
        }
        let (mut app, _) = App::open_at(path, dir.path().join("art"), false);
        let select = |key| {
            Message::GalleryUniverse(Choice {
                key,
                label: String::new(),
            })
        };
        let rows = |app: &App| {
            app.collection_cards()
                .iter()
                .map(|card| card.printing.id.clone())
                .collect::<Vec<_>>()
        };
        let _ = app.update(Message::Search("Paper".into()));
        let _ = app.update(select(UniverseFilter::Magic));
        assert_eq!(rows(&app), ["iko-17"]);
        assert_eq!(app.collection_gallery.filters.query, "Paper");
        assert_eq!(app.collection_summary.copies, 4);
        let _ = app.update(select(UniverseFilter::Franchise(
            Franchise::TeenageMutantNinjaTurtles,
        )));
        assert_eq!(rows(&app), ["tmt-1"]);
        let _ = app.update(select(UniverseFilter::Unknown));
        assert_eq!(rows(&app), ["new-1"]);
        let _ = app.update(Message::ClearFilters);
        assert_eq!(rows(&app).len(), 4);
        assert_eq!(app.collection_gallery.filters.universe, UniverseFilter::Any);
        Ok(())
    }

    #[test]
    fn universe_limits_set_choices_to_matching_owned_printings_in_each_gallery()
    -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("collection.sqlite3");
        let mut store = Store::open(&path)?;
        let card =
            |set: Option<&str>, number: Option<&str>, name: &str| sleeveleaf::catalog::ManualCard {
                set: set.map(str::to_owned),
                set_name: set.map(str::to_owned),
                collector_number: number.map(str::to_owned),
                name: name.into(),
                language: "en".into(),
                quantity: 1,
                ..Default::default()
            };
        store.add_manual_cards(
            uuid::Uuid::new_v4(),
            &[
                card(Some("iko"), Some("17"), "Paper Fox"),
                card(None, None, "Paper Kite"),
            ],
        )?;
        store.add_manual_cards_to(
            uuid::Uuid::new_v4(),
            &[
                card(Some("iko"), Some("370"), "Paper Lizard"),
                card(Some("dsk"), Some("2"), "Paper Lantern"),
                card(Some("tmt"), Some("3"), "Paper Turtle"),
            ],
            Some(sleeveleaf::decks::DeckTarget::Name("Paper Animals")),
        )?;
        let deck = store.deck_named("Paper Animals")?.deck.id;
        let (mut app, _) = App::open_at(path, dir.path().join("art"), false);
        let universe = |key| {
            Message::GalleryUniverse(Choice {
                key,
                label: String::new(),
            })
        };
        let set = |key: &str| {
            Message::CollectionSet(Choice {
                key: Some(key.into()),
                label: String::new(),
            })
        };
        let choices = |app: &App, view| {
            let deck_ids = app.deck_gallery_ids(view);
            app.gallery_catalogs(deck_ids.as_ref(), app.gallery_state(view).filters.universe)
                .map(|catalog| catalog.code.clone())
                .collect::<Vec<_>>()
        };

        let _ = app.update(Message::Search("Paper".into()));
        let _ = app.update(set("tmt"));
        let _ = app.update(universe(UniverseFilter::Magic));
        assert_eq!(choices(&app, View::Collection), ["dsk", "iko"]);
        assert_eq!(app.collection_gallery.set, None);
        assert_eq!(app.collection_gallery.filters.query, "Paper");
        let _ = app.update(set("iko"));
        assert_eq!(app.collection_cards()[0].display_name(), "Paper Fox");
        let _ = app.update(universe(UniverseFilter::Franchise(Franchise::Godzilla)));
        assert_eq!(choices(&app, View::Collection), ["iko"]);
        assert_eq!(app.collection_gallery.set.as_deref(), Some("iko"));
        assert_eq!(app.collection_cards()[0].display_name(), "Paper Lizard");
        let _ = app.update(universe(UniverseFilter::Unknown));
        assert_eq!(choices(&app, View::Collection), [""]);
        assert_eq!(app.collection_gallery.set, None);

        let _ = app.update(Message::Deck(decks_view::Action::Open(deck)));
        let _ = app.update(set("iko"));
        let _ = app.update(universe(UniverseFilter::Magic));
        assert_eq!(choices(&app, View::Deck), ["dsk"]);
        assert_eq!(app.deck_view.gallery.set, None);
        assert_eq!(app.deck_cards()[0].display_name(), "Paper Lantern");
        assert_eq!(
            app.collection_gallery.filters.universe,
            UniverseFilter::Unknown
        );
        Ok(())
    }

    #[test]
    fn appearance_switches_in_place_and_survives_restart() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let db_path = dir.path().join("collection.sqlite3");
        let cache = dir.path().join("images");
        let open = |system_dark| App::open_at(db_path.clone(), cache.clone(), system_dark).0;
        let light = rgb(246, 248, 243);
        let dark = rgb(22, 27, 24);

        let mut app = open(false);
        assert_eq!(app.theme().palette().background, light);
        let _ = app.update(Message::View(View::Manual));
        let _ = app.update(Message::SetAppearance(Appearance::Dark));
        assert_eq!(app.theme().palette().background, dark);
        assert_eq!(app.view, View::Manual);
        drop(app);

        let mut app = open(false);
        assert_eq!(app.theme().palette().background, dark);
        let _ = app.update(Message::SetAppearance(Appearance::Light));
        assert_eq!(app.theme().palette().background, light);
        drop(app);

        let mut app = open(true);
        assert_eq!(app.theme().palette().background, light);
        let _ = app.update(Message::SetAppearance(Appearance::System));
        assert_eq!(app.theme().palette().background, dark);
        drop(app);

        assert_eq!(open(false).theme().palette().background, light);
        assert_eq!(open(true).theme().palette().background, dark);
        Ok(())
    }

    #[test]
    fn appearance_font_size_changes_labels_and_headings_and_survives_restart() -> anyhow::Result<()>
    {
        use anyhow::Context;
        use iced::{
            Size,
            advanced::{
                layout::{Layout, Limits},
                renderer::Headless,
                widget::Tree,
            },
        };

        let dir = tempfile::tempdir()?;
        let path = dir.path().join("collection.sqlite3");
        let open = || App::open_at(path.clone(), dir.path().join("art"), false).0;
        let renderer = iced::futures::executor::block_on(iced::Renderer::new(
            brand::BODY_FONT,
            iced::Pixels(16.0),
            Some("tiny-skia"),
        ))
        .context("headless renderer")?;
        let fields = |app: &App| -> anyhow::Result<(f32, f32)> {
            let mut view = app.view();
            let mut tree = Tree::new(view.as_widget());
            let widget = view.as_widget_mut();
            let node = widget.layout(
                &mut tree,
                &renderer,
                &Limits::new(Size::ZERO, Size::new(1080.0, 770.0)),
            );
            let mut visible = VisibleText::default();
            widget.operate(&mut tree, Layout::new(&node), &renderer, &mut visible);
            let heading = visible.0.get("Appearance").context("appearance heading")?;
            let next_section = visible
                .0
                .get("Collection data")
                .context("collection data")?;
            for name in ["Interface language", "Theme", "Base font size"] {
                let label = visible.0.get(name).context(name)?;
                assert!(heading.y < label.y && label.y < next_section.y);
            }
            Ok((
                heading.height,
                visible
                    .0
                    .get("Base font size")
                    .context("font control")?
                    .height,
            ))
        };
        let mut app = open();
        let _ = app.update(Message::View(View::Settings));
        let normal = fields(&app)?;
        let _ = app.update(Message::SetFontSize(FontSize::from_setting("20")));
        let large = fields(&app)?;
        assert!(large.0 > normal.0 && large.1 > normal.1);
        drop(app);

        let mut app = open();
        let _ = app.update(Message::View(View::Settings));
        assert_eq!(fields(&app)?, large);
        let _ = app.update(Message::SetFontSize(FontSize::from_setting("14")));
        let small = fields(&app)?;
        assert!(small.0 < normal.0 && small.1 < normal.1);
        Ok(())
    }

    #[test]
    fn interface_language_switches_in_place_without_changing_card_languages() -> anyhow::Result<()>
    {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("collection.sqlite3");
        let cache = dir.path().join("images");
        let open = || App::open_at(path.clone(), cache.clone(), false).0;
        let mut db = Store::open(&path)?;
        db.set_setting("batch-language", "ja")?;
        db.add_manual_cards(
            uuid::Uuid::new_v4(),
            &[sleeveleaf::catalog::ManualCard {
                name: "Paper Lantern".into(),
                language: "de".into(),
                quantity: 1,
                ..Default::default()
            }],
        )?;

        let mut app = open();
        assert_eq!(app.l.t("collection"), "Collection");
        let _ = app.update(Message::View(View::Settings));
        let _ = app.update(Message::SetUiLanguage(UiLanguage::German));
        assert_eq!(app.l.t("settings"), "Einstellungen");
        assert_eq!(app.view, View::Settings);
        let _ = app.update(Message::SetUiLanguage(UiLanguage::Russian));
        assert_eq!(app.l.t("settings"), "Настройки");
        assert!(app.price_label(123).contains("1,23"));
        drop(app);

        let app = open();
        assert_eq!(app.l.t("collection"), "Коллекция");
        assert_eq!(app.copies[0].language, "de");
        assert_eq!(db.setting("batch-language")?.as_deref(), Some("ja"));
        drop(app);

        db.set_setting(UI_LANGUAGE_SETTING, "unsupported")?;
        assert_eq!(open().l.t("collection"), "Collection");
        Ok(())
    }

    #[test]
    fn first_card_can_be_added_manually_without_a_set_or_catalog() -> anyhow::Result<()> {
        use card_search::ManualAction as Edit;
        use sleeveleaf::catalog::ManualFinish;

        let dir = tempfile::tempdir()?;
        let db_path = dir.path().join("collection.sqlite3");
        let images = dir.path().join("images");
        let (mut app, _) = App::open_at(db_path.clone(), images.clone(), true);
        let _ = app.view();
        let _ = app.update(Message::View(View::Manual));
        assert_eq!(app.view, View::Manual);
        assert_eq!(app.manual_back, View::Collection);
        let _ = app.view();
        let _ = app.update(Message::Manual(Edit::Name("Papierlaterne".into())));
        let _ = app.update(Message::Manual(Edit::Save));
        assert!(app.copies.is_empty()); // Language must not be guessed from the name.
        let _ = app.update(Message::Manual(Edit::Language("de".into())));
        let _ = app.update(Message::Manual(Edit::Finish(ManualFinish::Foil)));
        let _ = app.update(Message::Manual(Edit::Quantity("2".into())));
        let _ = app.update(Message::Manual(Edit::Save));
        assert_eq!(app.view, View::Collection);
        assert_eq!(app.notice, Some("printing-saved"));

        let (mut app, _) = App::open_at(db_path, images, true);
        let owned = app.collection_cards();
        let [row] = owned.as_slice() else {
            anyhow::bail!("one card expected")
        };
        let [copy] = app.copies.as_slice() else {
            anyhow::bail!("one inventory entry expected")
        };
        let p = row.printing;
        assert_eq!(p.display_name(), "Papierlaterne");
        assert_eq!(p.collector_number(), None);
        assert!(p.set.is_empty() && p.is_manual());
        assert!(p.image.is_none() && p.oracle_text.is_none() && p.marketplace_id.is_none());
        assert_eq!(
            (&*copy.language, &*copy.finish, copy.quantity),
            ("de", "foil", 2)
        );
        let id = p.id.clone();
        let _ = app.update(Message::InspectCollection(
            String::new(),
            id,
            "foil".into(),
            "de".into(),
        ));
        assert_eq!(app.view, View::Details);
        let _ = app.view();
        Ok(())
    }

    #[test]
    fn printing_lookup_keeps_the_chosen_finish_and_its_own_collection_entry() -> anyhow::Result<()>
    {
        use card_search::Action;
        use sources::{CardMatch, PrintingPage};

        let tmp = tempfile::tempdir()?;
        let (mut app, _) = App::open_at(
            tmp.path().join("collection.sqlite3"),
            tmp.path().join("art"),
            true,
        );
        let printing: Printing = serde_json::from_value(serde_json::json!({
            "id": "de-12", "set": "demo", "number": "12", "name": "Paper Lantern",
            "printed_name": "Papierlaterne", "lang": "de", "finishes": ["nonfoil", "foil"]
        }))?;
        let lookup = |app: &mut App| {
            let _ = app.update(Message::View(View::FindCard));
            let _ = app.update(Message::Card(Action::Query("Papierlaterne".into())));
            let _ = app.update(Message::Card(Action::Results(
                "Papierlaterne".into(),
                1,
                Ok(PrintingPage {
                    cards: vec![CardMatch {
                        set_name: "Paper Garden".into(),
                        printing: printing.clone(),
                    }],
                    has_more: false,
                }),
            )));
        };
        lookup(&mut app);
        let _ = app.update(Message::Card(Action::Select("de-12".into())));
        let _ = app.update(Message::Card(Action::Finish("etched".into())));
        assert_eq!(app.notice, Some("finish-not-available"));
        assert!(app.copies.is_empty());

        for (finish, quantity) in [("foil", 2), ("nonfoil", 1)] {
            lookup(&mut app);
            let _ = app.view();
            let _ = app.update(Message::Card(Action::Select("de-12".into())));
            let _ = app.view();
            if quantity == 2 {
                let _ = app.update(Message::Card(Action::Finish("foil".into())));
                let _ = app.update(Message::Card(Action::Quantity(true)));
            }
            let _ = app.update(Message::Card(Action::Save));
            assert_eq!(app.notice, Some("printing-saved"));
            assert!(app.copies.iter().any(|e| e.finish == finish
                && e.quantity == quantity
                && e.printing_id == "de-12"
                && e.language == "de"));
        }
        let mut rows: Vec<_> = app
            .collection_cards()
            .into_iter()
            .map(|r| (r.finish, r.quantity))
            .collect();
        rows.sort();
        assert_eq!(rows, [("foil", 2), ("nonfoil", 1)]);
        Ok(())
    }

    #[test]
    fn changing_the_printing_changes_the_saved_copy_language() -> anyhow::Result<()> {
        use card_search::Action;
        use sources::{CardMatch, PrintingPage};

        let tmp = tempfile::tempdir()?;
        let (mut app, _) = App::open_at(
            tmp.path().join("collection.sqlite3"),
            tmp.path().join("art"),
            true,
        );
        let english: Printing = serde_json::from_value(serde_json::json!({
            "id": "en-12", "set": "demo", "number": "12", "name": "Paper Lantern",
            "lang": "en", "finishes": ["nonfoil", "foil"]
        }))?;
        let german = Printing {
            id: "de-12".into(),
            lang: "de".into(),
            printed_name: Some("Papierlaterne".into()),
            ..english.clone()
        };
        let query = "Paper Lantern";
        let _ = app.update(Message::Card(Action::Query(query.into())));
        let _ = app.update(Message::Card(Action::Results(
            query.into(),
            1,
            Ok(PrintingPage {
                cards: [english, german]
                    .into_iter()
                    .map(|printing| CardMatch {
                        set_name: "Paper Garden".into(),
                        printing,
                    })
                    .collect(),
                has_more: false,
            }),
        )));
        let _ = app.update(Message::Card(Action::Select("en-12".into())));
        let _ = app.update(Message::Card(Action::ChangePrinting));
        let _ = app.update(Message::Card(Action::Select("de-12".into())));
        let _ = app.update(Message::Card(Action::Finish("foil".into())));
        let _ = app.update(Message::Card(Action::Save));

        let [copy] = app.copies.as_slice() else {
            anyhow::bail!("expected exactly one saved copy");
        };
        assert_eq!(
            (
                copy.printing_id.as_str(),
                copy.language.as_str(),
                copy.finish.as_str()
            ),
            ("de-12", "de", "foil")
        );
        Ok(())
    }

    #[test]
    fn token_badge_filter_and_summary_keep_card_types_and_finishes() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("copies.db");
        let mut store = Store::open(&path)?;
        let token_id = uuid::Uuid::new_v4();
        let token = token_id.to_string();
        let catalog: Catalog = serde_json::from_value(serde_json::json!({
            "code": "demo", "name": "Paper Garden", "release_year": 2025, "printings": [
                {"id": token, "set": "demo", "number": "1", "name": "Paper Coin",
                 "lang": "en", "finishes": ["nonfoil", "foil"], "rarity": "common",
                 "card_types": ["artifact"], "mana_costs": [""], "related_parts": [],
                 "classification": {"mana_value": 0}},
                {"id": "ordinary", "set": "demo", "number": "2", "name": "Paper Clock",
                 "lang": "en", "finishes": ["nonfoil"], "rarity": "common",
                 "card_types": ["artifact"]}
            ]
        }))?;
        store.cache_full_set(catalog.clone())?;
        store.apply(
            &catalog,
            &Batch {
                id: uuid::Uuid::new_v4(),
                set: catalog.code.clone(),
                entries: [
                    (token.as_str(), "nonfoil", 2),
                    (token.as_str(), "foil", 1),
                    ("ordinary", "nonfoil", 1),
                ]
                .map(|(printing_id, finish, quantity)| Entry {
                    printing_id: printing_id.into(),
                    language: "en".into(),
                    finish: finish.into(),
                    quantity,
                })
                .to_vec(),
            },
        )?;
        let (mut app, _) = App::open_at(path, tmp.path().join("art"), true);
        assert_eq!(app.missing_gallery_metadata(), (vec![token_id], vec![]));
        let _ = app.update(Message::GalleryMetadataFetched(HashMap::from([(
            catalog.code.clone(),
            GalleryMetadata {
                printings: HashMap::from([(
                    token.clone(),
                    sleeveleaf::catalog::GalleryFields {
                        classification: serde_json::from_value(serde_json::json!({
                            "treatment": {"layout": "double_faced_token"}
                        }))?,
                        ..sleeveleaf::catalog::GalleryFields::default()
                    },
                )]),
                ..GalleryMetadata::default()
            },
        )])));
        assert_eq!(app.missing_gallery_metadata(), (vec![], vec![]));
        assert_eq!(app.collection_summary.tokens, 3);
        assert_eq!(app.collection_summary.of_rarity(Rarity::Common), 1);
        assert_eq!(app.collection_summary.unknown_rarity, 0);
        assert_eq!(app.collection_summary.of_type(CardType::Artifact), 4);
        for album in [false, true] {
            if album {
                let _ = app.update(Message::OpenSavedSet(catalog.code.clone()));
            }
            let _ = app.update(Message::Tokens);
            let _ = app.update(Message::CardType(Choice {
                key: TypeFilter::Exact(CardType::Artifact),
                label: "Artifact".into(),
            }));
            let rows = if album {
                app.album_cards()
            } else {
                app.collection_cards()
            };
            assert_eq!(rows.len(), 2);
            for card in rows {
                assert_eq!(card.printing.id, token);
                assert_eq!(
                    gallery_badges(card.printing, card.finish)
                        .map(|(badge, _)| badge)
                        .collect::<Vec<_>>(),
                    [Badge::Token, Badge::Type(CardType::Artifact)]
                );
            }
            let _ = app.update(Message::Rarity(Choice {
                key: Some(Rarity::Common),
                label: "Common".into(),
            }));
            let rows = if album {
                app.album_cards()
            } else {
                app.collection_cards()
            };
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].printing.id, "ordinary");
        }
        Ok(())
    }

    #[test]
    fn lookup_and_detail_badges_distinguish_unknown_metadata_from_colorless() -> anyhow::Result<()>
    {
        let mut p: Printing = serde_json::from_value(serde_json::json!({
            "id": "demo-1", "set": "demo", "number": "1", "name": "Paper Lantern",
            "lang": "en", "finishes": ["nonfoil"]
        }))?;
        assert_eq!(printing_badges(&p).count(), 0);
        p.rarity = Some(Rarity::Rare);
        p.card_types = vec![CardType::Artifact, CardType::Creature];
        p.colors = Some(vec![CardColor::Black, CardColor::Blue]);
        assert_eq!(
            printing_badges(&p)
                .map(|(badge, _)| badge)
                .collect::<Vec<_>>(),
            [
                Badge::Rarity(Rarity::Rare),
                Badge::Type(CardType::Artifact),
                Badge::Type(CardType::Creature),
                Badge::Color(Some(CardColor::Black)),
                Badge::Color(Some(CardColor::Blue)),
            ]
        );
        p.colors = Some(vec![]);
        assert!(printing_badges(&p).any(|(badge, _)| badge == Badge::Color(None)));
        Ok(())
    }

    #[test]
    fn first_card_search_builds_one_collection_without_preselecting_a_set() -> anyhow::Result<()> {
        use card_search::Action;
        use sources::{CardMatch, PrintingPage};

        let tmp = tempfile::tempdir()?;
        let db_path = tmp.path().join("collection.sqlite3");
        let images = tmp.path().join("images");
        let (mut app, _) = App::open_at(db_path.clone(), images.clone(), true);
        assert_eq!(app.view, View::Collection);
        assert!(app.collection_cards().is_empty());
        assert!(app.sets.is_empty());
        let _ = app.view();

        for (code, lang, name, translated) in [
            ("wood", "de", "Paper Lantern", Some("Papierlaterne")),
            ("moon", "en", "Paper Sail", None),
        ] {
            let id = format!("{code}-1");
            let card = CardMatch {
                set_name: format!("Set {code}"),
                printing: Printing {
                    id: id.clone(),
                    set: code.into(),
                    number: "1".into(),
                    name: name.into(),
                    printed_name: translated.map(str::to_owned),
                    lang: lang.into(),
                    finishes: vec!["foil".into()],
                    image: None,
                    marketplace_id: None,
                    rarity: None,
                    card_types: vec![],
                    colors: None,
                    factions: vec![],
                    oracle_text: None,
                    mana_costs: None,
                    classification: Default::default(),
                    related_parts: None,
                    artists: vec![],
                    release_year: None,
                },
            };
            let query = translated.unwrap_or(name).to_owned();
            let _ = app.update(Message::Card(Action::Query(query.clone())));
            let _ = app.update(Message::Card(Action::Search));
            let _ = app.update(Message::Card(Action::Results(
                query,
                1,
                Ok(PrintingPage {
                    cards: vec![card],
                    has_more: false,
                }),
            )));
            let _ = app.view();
            let _ = app.update(Message::Card(Action::Select(id)));
            let _ = app.view();
            if code == "wood" {
                let _ = app.update(Message::Card(Action::Quantity(true)));
            }
            let _ = app.update(Message::Card(Action::Save));
            assert_eq!(app.view, View::Collection);
            assert_eq!(app.notice, Some("printing-saved"));
            if code == "wood" {
                let _ = app.update(Message::View(View::FindCard));
            }
        }

        let (mut app, _) = App::open_at(db_path, images, true);
        let mut saved: Vec<_> = app
            .collection_cards()
            .into_iter()
            .flat_map(|row| {
                let p = row.printing;
                app.copies
                    .iter()
                    .filter(move |e| e.printing_id == p.id)
                    .map(move |copy| {
                        (
                            p.set.as_str(),
                            p.number.as_str(),
                            copy.language.as_str(),
                            copy.finish.as_str(),
                            copy.quantity,
                        )
                    })
            })
            .collect();
        saved.sort_unstable();
        assert_eq!(
            saved,
            [
                ("moon", "1", "en", "foil", 1),
                ("wood", "1", "de", "foil", 2)
            ]
        );
        assert!(app.sets.iter().all(|set| !set.complete));
        let _ = app.update(Message::InspectCollection(
            "moon".into(),
            "moon-1".into(),
            "foil".into(),
            "de".into(),
        ));
        assert_eq!(app.view, View::Details);
        assert_eq!(app.detail_back, View::Collection);
        let _ = app.view();
        Ok(())
    }

    #[test]
    fn desktop_price_source_is_persisted_and_does_not_fall_back_to_euros() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("collection.sqlite3");
        let images = tmp.path().join("art");
        let mut db = Store::open(&path)?;
        db.save_prices(&PriceSnapshot {
            date: "2026-01-01".into(),
            quotes: vec![sources::Quote {
                id: 17,
                finish: "foil",
                cents: 350,
            }],
        })?;
        let printing: Printing = serde_json::from_value(serde_json::json!({
            "id": uuid::Uuid::new_v4(), "name": "Paper Card", "lang": "en", "set": "demo",
            "number": "1", "marketplace_id": 17, "finishes": ["foil"]
        }))?;
        let (mut app, _) = App::open_at(path.clone(), images.clone(), true);
        app.detail_finish = "foil".into();
        assert_eq!(app.detail_price(&printing), Some((350, "2026-01-01")));
        let visible_amount = |app: &App| app.price_label(350).replace(['\u{2068}', '\u{2069}'], "");
        let _ = app.update(Message::SetPriceSource(PriceSource::Scryfall));
        assert_eq!(app.detail_price(&printing), None);
        assert_eq!(visible_amount(&app), "$3.50");
        assert!(!app.prices_on);

        let (mut reopened, _) = App::open_at(path, images, true);
        reopened.detail_finish = "foil".into();
        assert_eq!(visible_amount(&reopened), "$3.50");
        assert_eq!(reopened.detail_price(&printing), None);
        let _ = reopened.update(Message::SetPriceSource(PriceSource::Cardmarket));
        assert_eq!(reopened.detail_price(&printing), Some((350, "2026-01-01")));
        Ok(())
    }

    #[test]
    fn marketplace_lookup_can_finish_after_saving_a_localized_foil() -> anyhow::Result<()> {
        use anyhow::Context;
        use card_search::Action;
        use sources::{CardMatch, PrintingPage, Quote};

        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("collection.sqlite3");
        let mut db = Store::open(&path)?;
        db.set_setting("price-sync", "on")?;
        db.save_prices(&PriceSnapshot {
            date: "2001-01-01".into(),
            quotes: vec![
                Quote {
                    id: 42,
                    finish: "nonfoil",
                    cents: 129,
                },
                Quote {
                    id: 42,
                    finish: "foil",
                    cents: 699,
                },
            ],
        })?;
        // Simulate today's attempt so the app test never schedules a guide download.
        db.set_setting("last-price-attempt", &i64::MAX.to_string())?;
        let (mut app, _) = App::open_at(path, tmp.path().join("art"), true);
        let printing: Printing = serde_json::from_value(serde_json::json!({
            "id": "de-12", "set": "demo", "number": "12", "name": "Paper Lantern",
            "lang": "de", "finishes": ["nonfoil", "foil"]
        }))?;
        let _ = app.update(Message::View(View::FindCard));
        let _ = app.update(Message::Card(Action::Query("Paper Lantern".into())));
        let _ = app.update(Message::Card(Action::Results(
            "Paper Lantern".into(),
            1,
            Ok(PrintingPage {
                cards: vec![CardMatch {
                    set_name: "Paper Garden".into(),
                    printing,
                }],
                has_more: false,
            }),
        )));
        let _ = app.update(Message::Card(Action::Select("de-12".into())));
        let _ = app.update(Message::Card(Action::Finish("foil".into())));
        let _ = app.view();
        let _ = app.update(Message::Card(Action::Save));
        assert_eq!(app.view, View::Collection);
        let _ = app.update(Message::Card(Action::MarketplaceProduct(
            "demo".into(),
            "de-12".into(),
            Some(42),
        )));
        let _ = app.update(Message::InspectCollection(
            "demo".into(),
            "de-12".into(),
            "foil".into(),
            "de".into(),
        ));
        let (_, printing) = app.detail_printing().context("saved localized printing")?;
        assert_eq!(app.detail_price(printing), Some((699, "2001-01-01")));
        assert_eq!(app.copies.len(), 1);
        assert_eq!(app.copies[0].finish, "foil");
        Ok(())
    }

    #[test]
    fn summary_values_saved_quotes_by_finish_and_counts_missing_copies() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("collection.sqlite3");
        let mut store = Store::open(&path)?;
        for (code, product, inventory) in [
            (
                "garden",
                101,
                vec![("nonfoil", 2), ("foil", 3), ("etched", 1)],
            ),
            ("moon", 202, vec![("nonfoil", 1)]),
        ] {
            let catalog: Catalog = serde_json::from_value(serde_json::json!({
                "code": code, "name": code, "printings": [{
                    "id": code, "set": code, "number": "1", "name": "Paper Card",
                    "lang": "en", "marketplace_id": product, "finishes": ["nonfoil", "foil", "etched"],
                }],
            }))?;
            store.cache_full_set(catalog.clone())?;
            store.apply(
                &catalog,
                &Batch {
                    id: uuid::Uuid::new_v4(),
                    set: code.into(),
                    entries: inventory
                        .into_iter()
                        .map(|(finish, quantity)| Entry {
                            printing_id: code.into(),
                            language: "de".into(),
                            finish: finish.into(),
                            quantity,
                        })
                        .collect(),
                },
            )?;
        }
        let images = tmp.path().join("images");
        let (unpriced, _) = App::open_at(path.clone(), images.clone(), true);
        let quote_label = |app: &App| {
            app.collection_value_label()
                .map(|label| label.replace(['\u{2068}', '\u{2069}'], ""))
        };
        assert_eq!(quote_label(&unpriced).as_deref(), Some("No saved prices"));

        store.save_prices(&PriceSnapshot {
            date: "2001-01-01".into(),
            quotes: vec![
                sources::Quote {
                    id: 101,
                    finish: "nonfoil",
                    cents: 125,
                },
                sources::Quote {
                    id: 101,
                    finish: "foil",
                    cents: 399,
                },
                sources::Quote {
                    id: 202,
                    finish: "nonfoil",
                    cents: 89,
                },
            ],
        })?;
        let (mut app, _) = App::open_at(path, images, true);
        assert!(!app.prices_on);
        let _ = app.update(Message::CollectionSet(Choice {
            key: Some("moon".into()),
            label: "Moon".into(),
        }));
        assert_eq!(app.collection_cards().len(), 1);
        assert_eq!(
            quote_label(&app).as_deref(),
            Some("Saved estimate €15.36 · 6 of 7 copies priced")
        );
        let _ = app.view();
        let _ = app.update(Message::OpenSavedSet("moon".into()));
        let price = app
            .selected_catalog()
            .and_then(|c| app.set_value_label(c))
            .map(|label| label.replace(['\u{2068}', '\u{2069}'], ""));
        assert_eq!(price.as_deref(), Some("Saved estimate €0.89"));
        let _ = app.view();
        Ok(())
    }

    #[test]
    fn deck_and_set_views_show_saved_value_for_all_their_own_copies() -> anyhow::Result<()> {
        use anyhow::Context;
        use iced::{
            Size,
            advanced::{
                layout::{Layout, Limits},
                renderer::Headless,
                widget::Tree,
            },
        };
        use sleeveleaf::decks::DeckTarget;

        let dir = tempfile::tempdir()?;
        let path = dir.path().join("collection.sqlite3");
        let mut store = Store::open(&path)?;
        let deck = store.create_deck("Travel")?;
        store.create_deck("Empty")?;
        for (code, product, rows) in [
            (
                "garden",
                101,
                vec![
                    ("en", "nonfoil", 2, true),
                    ("de", "foil", 1, true),
                    ("fr", "nonfoil", 4, false),
                ],
            ),
            (
                "moon",
                202,
                vec![("en", "etched", 1, true), ("en", "nonfoil", 1, false)],
            ),
        ] {
            let catalog: Catalog = serde_json::from_value(serde_json::json!({
                "code": code, "name": code, "printings": [{
                    "id": code, "set": code, "number": "1", "name": "Paper Card",
                    "lang": "en", "marketplace_id": product, "finishes": ["nonfoil", "foil", "etched"],
                }],
            }))?;
            store.cache_full_set(catalog.clone())?;
            for (language, finish, quantity, member) in rows {
                store.apply_album_batch_to(
                    &catalog,
                    Batch {
                        id: uuid::Uuid::new_v4(),
                        set: code.into(),
                        entries: vec![Entry {
                            printing_id: code.into(),
                            language: language.into(),
                            finish: finish.into(),
                            quantity,
                        }],
                    },
                    member.then_some(DeckTarget::Existing(deck.id)),
                )?;
            }
        }
        store.save_prices(&PriceSnapshot {
            date: "2001-01-01".into(),
            quotes: vec![
                sources::Quote {
                    id: 101,
                    finish: "nonfoil",
                    cents: 125,
                },
                sources::Quote {
                    id: 101,
                    finish: "foil",
                    cents: 399,
                },
                sources::Quote {
                    id: 202,
                    finish: "nonfoil",
                    cents: 89,
                },
            ],
        })?;
        let (mut app, _) = App::open_at(path, dir.path().join("images"), true);
        let renderer = iced::futures::executor::block_on(iced::Renderer::new(
            brand::BODY_FONT,
            iced::Pixels(16.0),
            Some("tiny-skia"),
        ))
        .context("headless renderer")?;
        let estimate_labels = |app: &App| {
            let mut view = app.view();
            let mut tree = Tree::new(view.as_widget());
            let widget = view.as_widget_mut();
            let node = widget.layout(
                &mut tree,
                &renderer,
                &Limits::new(Size::ZERO, Size::new(1080.0, 770.0)),
            );
            let mut visible = VisibleText::default();
            widget.operate(&mut tree, Layout::new(&node), &renderer, &mut visible);
            let mut labels: Vec<_> = visible
                .0
                .into_keys()
                .filter(|text| text.starts_with("Saved estimate") || text == "No saved prices")
                .map(|text| text.replace(['\u{2068}', '\u{2069}'], ""))
                .collect();
            labels.sort();
            labels
        };
        let _ = app.update(Message::View(View::Decks));
        let deck_estimate = ["Saved estimate €6.49 · 3 of 4 copies priced"];
        assert_eq!(estimate_labels(&app), deck_estimate);
        let _ = app.update(Message::Deck(decks_view::Action::Open(deck.id)));
        let _ = app.update(Message::Search("never matches".into()));
        assert!(app.deck_cards().is_empty());
        assert_eq!(estimate_labels(&app), deck_estimate);

        let _ = app.update(Message::View(View::Sets));
        assert_eq!(
            estimate_labels(&app),
            [
                "Saved estimate €0.89 · 1 of 2 copies priced",
                "Saved estimate €11.49"
            ]
        );
        let _ = app.update(Message::OpenSavedSet("garden".into()));
        let _ = app.update(Message::Search("never matches".into()));
        assert!(app.album_cards().is_empty());
        assert_eq!(estimate_labels(&app), ["Saved estimate €11.49"]);
        Ok(())
    }

    #[test]
    fn collection_and_set_stat_labels_stay_independent_of_gallery_filters() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("collection.sqlite3");
        let mut store = Store::open(&path)?;
        for (code, finish, quantity, colors) in [
            ("demo", "foil", 1, vec!["red"]),
            ("other", "nonfoil", 2, vec![]),
        ] {
            let catalog: Catalog = serde_json::from_value(serde_json::json!({
                "code": code, "name": code, "printings": [{
                    "id": code, "set": code, "number": "1", "name": "Paper Card",
                    "lang": "en", "finishes": [finish], "colors": colors
                }]
            }))?;
            store.cache_full_set(catalog.clone())?;
            store.apply(
                &catalog,
                &Batch {
                    id: uuid::Uuid::new_v4(),
                    set: code.into(),
                    entries: vec![Entry {
                        printing_id: code.into(),
                        language: "en".into(),
                        finish: finish.into(),
                        quantity,
                    }],
                },
            )?;
        }
        let (mut app, _) = App::open_at(path, tmp.path().join("images"), true);
        let labels = |app: &App, summary: &CollectionSummary| {
            app.summary_counts(summary)
                .map(|label| label.replace(['\u{2068}', '\u{2069}'], ""))
        };
        let _ = app.update(Message::Search("never matches".into()));
        assert!(app.collection_cards().is_empty());
        assert_eq!(
            labels(&app, &app.collection_summary),
            ["2 unique cards", "3 copies total", "1 foil"]
        );
        assert_eq!(app.collection_summary.colorless, 2);
        let _ = app.view();

        let _ = app.update(Message::OpenSavedSet("demo".into()));
        let _ = app.update(Message::Search("never matches".into()));
        assert!(app.album_cards().is_empty());
        assert_eq!(
            labels(&app, &app.summary),
            ["1 unique card", "1 copy total", "1 foil"]
        );
        assert_eq!(app.summary.of_color(CardColor::Red), 1);
        assert_eq!(app.summary.colorless, 0);
        let _ = app.view();
        Ok(())
    }

    fn click_summary_label(
        app: &App,
        renderer: &iced::Renderer,
        label: &str,
    ) -> anyhow::Result<Message> {
        use anyhow::Context;
        use iced::{
            Event, Size,
            advanced::{
                Shell, clipboard,
                layout::{Layout, Limits},
                widget::Tree,
            },
            mouse,
        };

        let mut view = app.view();
        let mut tree = Tree::new(view.as_widget());
        let widget = view.as_widget_mut();
        let size = Size::new(1080., 770.);
        let node = widget.layout(&mut tree, renderer, &Limits::new(size, size));
        let layout = Layout::new(&node);
        let mut visible = VisibleText::default();
        widget.operate(&mut tree, layout, renderer, &mut visible);
        let bounds = visible
            .0
            .iter()
            .find(|(text, _)| text.replace(['\u{2068}', '\u{2069}'], "") == label)
            .map(|(_, bounds)| bounds)
            .with_context(|| label.to_owned())?;
        let mut messages = Vec::new();
        for event in [
            mouse::Event::ButtonPressed(mouse::Button::Left),
            mouse::Event::ButtonReleased(mouse::Button::Left),
        ] {
            widget.update(
                &mut tree,
                &Event::Mouse(event),
                layout,
                mouse::Cursor::Available(bounds.center()),
                renderer,
                &mut clipboard::Null,
                &mut Shell::new(&mut messages),
                &node.bounds(),
            );
        }
        assert_eq!(messages.len(), 1, "clicking {label} should emit one action");
        messages.pop().context("summary button click")
    }

    fn activity_labels(app: &App, renderer: &iced::Renderer) -> HashSet<String> {
        use iced::{
            Size,
            advanced::{
                layout::{Layout, Limits},
                widget::Tree,
            },
        };

        let mut view = app.view();
        let mut tree = Tree::new(view.as_widget());
        let widget = view.as_widget_mut();
        let size = Size::new(1080., 770.);
        let node = widget.layout(&mut tree, renderer, &Limits::new(size, size));
        let mut visible = VisibleText::default();
        widget.operate(&mut tree, Layout::new(&node), renderer, &mut visible);
        visible
            .0
            .into_keys()
            .map(|text| text.replace(['\u{2068}', '\u{2069}'], ""))
            .collect()
    }

    #[test]
    fn activity_estimates_use_saved_finish_prices_and_all_added_copies() -> anyhow::Result<()> {
        use anyhow::Context;
        use iced::advanced::renderer::Headless;
        use sources::Quote;

        let temp = tempfile::tempdir()?;
        let path = temp.path().join("collection.sqlite3");
        let mut db = Store::open(&path)?;
        let mut catalog = deck_fixture()?;
        let template = catalog.printings[0].clone();
        catalog.printings = (0..=40)
            .map(|index| Printing {
                id: format!("demo-{index:02}"),
                number: index.to_string(),
                marketplace_id: match index {
                    0 => Some(1),
                    40 => Some(2),
                    _ => None,
                },
                ..template.clone()
            })
            .collect();
        db.cache_full_set(catalog.clone())?;
        let entries: Vec<_> = catalog
            .printings
            .iter()
            .enumerate()
            .map(|(index, printing)| Entry {
                printing_id: printing.id.clone(),
                language: "en".into(),
                finish: if index == 0 { "foil" } else { "nonfoil" }.into(),
                quantity: match index {
                    0 => 3,
                    40 => 2,
                    _ => 1,
                },
            })
            .collect();
        for entries in [
            vec![Entry {
                quantity: 7,
                ..entries[0].clone()
            }],
            entries,
        ] {
            db.apply(
                &catalog,
                &Batch {
                    id: uuid::Uuid::new_v4(),
                    set: catalog.code.clone(),
                    entries,
                },
            )?;
        }
        db.save_prices(&PriceSnapshot {
            date: "2026-01-01".into(),
            quotes: [(1, "foil", 250), (1, "nonfoil", 900), (2, "nonfoil", 125)]
                .map(|(id, finish, cents)| Quote { id, finish, cents })
                .to_vec(),
        })?;
        let (mut app, _) = App::open_at(path, temp.path().join("art"), true);
        let renderer = iced::futures::executor::block_on(iced::Renderer::new(
            brand::BODY_FONT,
            iced::Pixels(16.0),
            Some("tiny-skia"),
        ))
        .context("headless renderer")?;
        let click = |app: &mut App, label| -> anyhow::Result<()> {
            let _ = app.update(click_summary_label(app, &renderer, label)?);
            Ok(())
        };
        let batch_value = "Saved estimate €10.00 · 5 of 44 copies priced";

        click(&mut app, "Activity")?;
        assert!(activity_labels(&app, &renderer).contains(batch_value));
        let labels = activity_labels(&app, &renderer);
        for expected in ["44", "7", "3", "EN"] {
            assert!(labels.contains(expected), "missing {expected}: {labels:?}");
        }
        assert!(!labels.contains("Artifact · 44"));
        assert!(!labels.contains("English · 44"));
        click(&mut app, "44 copies")?;
        let labels = activity_labels(&app, &renderer);
        for expected in [batch_value, "≈€7.50", "€2.50 per copy", "No saved price"] {
            assert!(labels.contains(expected), "missing {expected}");
        }
        assert!(!labels.contains("€1.25 per copy"));
        click(&mut app, "Next page")?;
        let labels = activity_labels(&app, &renderer);
        for expected in [batch_value, "≈€2.50", "€1.25 per copy"] {
            assert!(labels.contains(expected), "missing {expected}");
        }

        let _ = app.update(Message::SetPriceSource(PriceSource::Scryfall));
        let labels = activity_labels(&app, &renderer);
        assert!(labels.contains("No saved prices"));
        assert!(labels.contains("No saved price"));
        assert!(!labels.contains(batch_value));
        let _ = app.update(Message::SetPriceSource(PriceSource::Cardmarket));
        click(&mut app, "Preview undo")?;
        click(&mut app, "Undo this batch")?;
        assert!(activity_labels(&app, &renderer).contains(batch_value));
        Ok(())
    }

    #[test]
    fn activity_previews_saved_variants_before_undoing_and_refreshes_the_collection()
    -> anyhow::Result<()> {
        use anyhow::Context;
        use iced::advanced::renderer::Headless;

        let temp = tempfile::tempdir()?;
        let path = temp.path().join("collection.sqlite3");
        let mut writer = Store::open(&path)?;
        let catalog = deck_fixture()?;
        writer.cache_full_set(catalog.clone())?;
        let copies = Entry {
            printing_id: "en-47a".into(),
            language: "de".into(),
            finish: "foil".into(),
            quantity: 3,
        };
        writer.apply(
            &catalog,
            &Batch {
                id: uuid::Uuid::new_v4(),
                set: catalog.code.clone(),
                entries: vec![Entry {
                    quantity: 1,
                    ..copies.clone()
                }],
            },
        )?;
        let (mut app, _) = App::open_at(path, temp.path().join("art"), true);
        let renderer = iced::futures::executor::block_on(iced::Renderer::new(
            brand::BODY_FONT,
            iced::Pixels(16.0),
            Some("tiny-skia"),
        ))
        .context("headless renderer")?;
        let labels = |app: &App| activity_labels(app, &renderer);
        let click = |app: &mut App, label| -> anyhow::Result<()> {
            let action = click_summary_label(app, &renderer, label)?;
            let _ = app.update(action);
            Ok(())
        };

        click(&mut app, "Activity")?;
        writer.apply(
            &catalog,
            &Batch {
                id: uuid::Uuid::new_v4(),
                set: catalog.code.clone(),
                entries: vec![copies.clone()],
            },
        )?;
        let _ = app.update(Message::CheckInventory);
        click(&mut app, "3 copies")?;
        assert!(labels(&app).contains("DEMO · #47a · German · Foil"));
        assert!(labels(&app).contains("+3"));
        click(&mut app, "Preview undo")?;
        assert!(labels(&app).contains("4 → 1"));
        assert!(labels(&app).contains("Undo this batch"));
        assert_eq!(writer.copies()?[0].quantity, 4);
        click(&mut app, "Back")?;
        assert!(labels(&app).contains("+3"));
        assert_eq!(writer.copies()?[0].quantity, 4);
        click(&mut app, "Preview undo")?;
        click(&mut app, "Undo this batch")?;
        assert!(labels(&app).contains("Undone"));
        assert!(labels(&app).contains("Batch undone."));
        assert_eq!(app.copies[0].quantity, 1);
        assert_eq!(writer.copies()?[0].quantity, 1);
        Ok(())
    }

    #[test]
    fn card_detail_controls_open_the_album_and_keep_deck_actions_in_the_menu() -> anyhow::Result<()>
    {
        use anyhow::Context;
        use iced::{
            Event, Point, Size,
            advanced::{
                Shell, clipboard,
                layout::{Layout, Limits},
                renderer::Headless,
                widget::Tree,
            },
            mouse,
        };

        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("copies.db");
        let mut store = Store::open(&path)?;
        let catalog = deck_fixture()?;
        store.cache_full_set(catalog.clone())?;
        let entries =
            [("en", "nonfoil", 2), ("en", "foil", 5)].map(|(language, finish, quantity)| Entry {
                printing_id: "en-47a".into(),
                language: language.into(),
                finish: finish.into(),
                quantity,
            });
        store.apply(
            &catalog,
            &Batch {
                id: uuid::Uuid::new_v4(),
                set: catalog.code.clone(),
                entries: entries.to_vec(),
            },
        )?;
        store.create_deck("Paper tools")?;
        let (mut app, _) = App::open_at(path, tmp.path().join("art"), true);
        let _ = app.update(Message::InspectCollection(
            catalog.code.clone(),
            "en-47a".into(),
            "nonfoil".into(),
            "en".into(),
        ));
        let renderer = iced::futures::executor::block_on(iced::Renderer::new(
            brand::BODY_FONT,
            iced::Pixels(16.0),
            Some("tiny-skia"),
        ))
        .context("headless renderer")?;

        {
            let mut view = app.view();
            let mut tree = Tree::new(view.as_widget());
            let widget = view.as_widget_mut();
            let size = Size::new(1080., 770.);
            let node = widget.layout(&mut tree, &renderer, &Limits::new(size, size));
            let mut visible = VisibleText::default();
            widget.operate(&mut tree, Layout::new(&node), &renderer, &mut visible);
            let art = visible
                .0
                .get(&app.fmt("card-number", &[("number", "47a".into())]))
                .context("art placeholder")?;
            let count = visible.0.get(&app.count(2)).context("copy count")?;
            let title = visible.0.get("Paper Lantern").context("card title")?;
            assert!(count.y > art.y + art.height && count.x < title.x);
            assert!(!visible.0.contains_key(&app.l.t("deck-attach")));
        }

        let _ = app.update(click_summary_label(&app, &renderer, "+1")?);
        assert!(
            app.copies
                .iter()
                .any(|entry| entry.finish == "nonfoil" && entry.quantity == 3)
        );
        assert!(app.copies.contains(&entries[1]));
        let _ = app.update(click_summary_label(&app, &renderer, "⋯")?);
        let _ = app.update(click_summary_label(&app, &renderer, "Add to deck…")?);
        assert!(matches!(app.detail_panel, DetailPanel::DeckPicker));
        let _ = app.update(Message::CloseDetailPanel);

        let album = {
            let (c, p) = app.detail_printing().context("opened card")?;
            let mut caption = app.detail_caption(c, p, Some("en"));
            let mut tree = Tree::new(caption.as_widget());
            let widget = caption.as_widget_mut();
            let node = widget.layout(
                &mut tree,
                &renderer,
                &Limits::new(Size::ZERO, Size::new(500., 50.)),
            );
            let layout = Layout::new(&node);
            let cursor = mouse::Cursor::Available(Point::new(10., node.bounds().center().y));
            let mut messages = Vec::new();
            for event in [
                mouse::Event::ButtonPressed(mouse::Button::Left),
                mouse::Event::ButtonReleased(mouse::Button::Left),
            ] {
                widget.update(
                    &mut tree,
                    &Event::Mouse(event),
                    layout,
                    cursor,
                    &renderer,
                    &mut clipboard::Null,
                    &mut Shell::new(&mut messages),
                    &node.bounds(),
                );
            }
            messages.pop().context("linked set name")?
        };
        let _ = app.update(album);
        assert_eq!(app.view, View::Album);
        assert_eq!(
            app.selected_catalog().context("opened album")?.code,
            catalog.code
        );
        assert_eq!(app.album_cards().len(), 2);
        Ok(())
    }

    #[test]
    fn logo_opens_the_unfiltered_collection_without_changing_sort() -> anyhow::Result<()> {
        use anyhow::Context;
        use iced::advanced::renderer::Headless;
        use sleeveleaf::catalog::ManualCard;

        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("copies.db");
        Store::open(&path)?.add_manual_cards(
            uuid::Uuid::new_v4(),
            &[("Bell", "demo", "en"), ("Lantern", "moon", "de")].map(|(name, set, language)| {
                ManualCard {
                    name: name.into(),
                    set: Some(set.into()),
                    language: language.into(),
                    quantity: 1,
                    ..ManualCard::default()
                }
            }),
        )?;
        let (mut app, _) = App::open_at(path, tmp.path().join("art"), true);
        let visible = |app: &App| {
            app.collection_cards()
                .iter()
                .map(|row| row.display_name().to_owned())
                .collect::<Vec<_>>()
        };
        let _ = app.update(Message::GallerySort(Choice {
            key: GallerySort::Name,
            label: String::new(),
        }));
        let _ = app.update(Message::CollectionSet(Choice {
            key: Some("moon".into()),
            label: String::new(),
        }));
        let _ = app.update(Message::GalleryLanguage(Choice {
            key: Some("de".into()),
            label: String::new(),
        }));
        let _ = app.update(Message::Search("Lantern".into()));
        assert_eq!(visible(&app), ["Lantern"]);

        let renderer = iced::futures::executor::block_on(iced::Renderer::new(
            brand::BODY_FONT,
            iced::Pixels(16.0),
            Some("tiny-skia"),
        ))
        .context("headless renderer")?;
        let _ = app.update(Message::View(View::Settings));
        let _ = app.update(click_summary_label(&app, &renderer, "Collection")?);
        assert_eq!(visible(&app), ["Lantern"]);
        let _ = app.update(Message::View(View::Settings));
        let _ = app.update(click_summary_label(&app, &renderer, "Sleeveleaf")?);
        assert_eq!(app.view, View::Collection);
        assert_eq!(visible(&app), ["Bell", "Lantern"]);
        assert_eq!(app.collection_gallery.sort, GallerySort::Name);
        assert_eq!(app.collection_gallery.page, PAGE);

        let _ = app.update(Message::Search("Bell".into()));
        assert_eq!(visible(&app), ["Bell"]);
        let _ = app.update(click_summary_label(&app, &renderer, "Sleeveleaf")?);
        assert_eq!(visible(&app), ["Bell", "Lantern"]);
        Ok(())
    }

    #[test]
    fn logo_asks_before_discarding_an_unsaved_batch() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("copies.db");
        let catalog = deck_fixture()?;
        Store::open(&path)?.cache_full_set(catalog.clone())?;
        let (mut app, _) = App::open_at(path, tmp.path().join("art"), true);
        let _ = app.update(Message::OpenSavedSet(catalog.code));
        let _ = app.update(Message::View(View::Draft));
        let _ = app.update(Message::Choose("en-47a".into()));
        assert_eq!(app.draft.len(), 1);

        let _ = app.update(Message::CollectionHome);
        assert_eq!(app.view, View::Draft);
        assert!(app.draft_discard.is_some());
        let _ = app.update(Message::KeepEditing);
        assert!(app.draft_discard.is_none());
        assert_eq!(app.draft.len(), 1);

        let _ = app.update(Message::CollectionHome);
        let _ = app.update(Message::ConfirmDiscard);
        assert_eq!(app.view, View::Collection);
        assert!(app.draft.is_empty());
        assert!(app.copies.is_empty());
        Ok(())
    }

    #[test]
    fn summary_shortcuts_toggle_one_gallery_filter_at_a_time() -> anyhow::Result<()> {
        use anyhow::Context;
        use iced::advanced::renderer::Headless;

        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("collection.sqlite3");
        let mut store = Store::open(&path)?;
        let catalog: Catalog = serde_json::from_value(serde_json::json!({
            "code": "demo", "name": "Paper Garden", "printings": [
                {"id":"fox", "set":"demo", "number":"1", "name":"Paper Fox", "lang":"en",
                 "finishes":["nonfoil"], "rarity":"rare", "card_types":["creature"],
                 "colors":["red"], "classification":{"treatment":{"layout":"normal"}}},
                {"id":"spark", "set":"demo", "number":"2", "name":"Paper Spark", "lang":"en",
                 "finishes":["nonfoil"], "rarity":"rare", "card_types":["sorcery"],
                 "colors":["red","blue"], "classification":{"treatment":{"layout":"normal"}}},
                {"id":"token", "set":"demo", "number":"3", "name":"Paper Token", "lang":"en",
                 "finishes":["nonfoil"], "rarity":"common", "card_types":["creature"],
                 "colors":["red"], "classification":{"treatment":{"layout":"token"}}}
            ]
        }))?;
        store.cache_full_set(catalog.clone())?;
        store.apply_album_batch_to(
            &catalog,
            Batch {
                id: uuid::Uuid::new_v4(),
                set: catalog.code.clone(),
                entries: [
                    ("fox", "en", 3),
                    ("fox", "de", 1),
                    ("spark", "en", 1),
                    ("token", "en", 2),
                ]
                .map(|(id, language, quantity)| Entry {
                    printing_id: id.into(),
                    language: language.into(),
                    finish: "nonfoil".into(),
                    quantity,
                })
                .to_vec(),
            },
            Some(decks::DeckTarget::Name("Night Watch")),
        )?;
        let (mut app, _) = App::open_at(path, tmp.path().join("images"), true);
        let renderer = iced::futures::executor::block_on(iced::Renderer::new(
            brand::BODY_FONT,
            iced::Pixels(16.),
            Some("tiny-skia"),
        ))
        .context("initialize the software UI renderer")?;
        let rows = |app: &App| {
            app.collection_cards()
                .into_iter()
                .fold(BTreeMap::new(), |mut totals, card| {
                    *totals.entry(card.printing.id.clone()).or_default() += card.quantity;
                    totals
                })
        };
        let red = SummaryFilter::Color(ColorFilter::Includes(CardColor::Red));
        let spells = SummaryFilter::Type(TypeFilter::InstantOrSorcery);
        let german = SummaryFilter::Language("de".into());
        let rare = SummaryFilter::Rarity(RarityChoice::Rarity(Some(Rarity::Rare)));
        let tokens = SummaryFilter::Rarity(RarityChoice::Tokens);
        let _ = app.update(Message::Search("Paper".into()));
        for filter in [&red, &spells, &german] {
            let _ = app.update(Message::SummaryFilter(filter.clone()));
            assert!(filter.is_selected(&app.collection_gallery.filters));
        }
        assert!(rows(&app).is_empty());
        let _ = app.update(Message::SummaryFilter(spells));
        assert_eq!(rows(&app), BTreeMap::from([("fox".into(), 1)]));
        let _ = app.update(click_summary_label(&app, &renderer, "German · 1")?);
        let _ = app.update(click_summary_label(&app, &renderer, "5")?);
        assert_eq!(
            rows(&app),
            BTreeMap::from([("fox".into(), 4), ("spark".into(), 1)])
        );
        let _ = app.update(Message::SummaryFilter(tokens.clone()));
        assert!(!rare.is_selected(&app.collection_gallery.filters));
        assert_eq!(rows(&app), BTreeMap::from([("token".into(), 2)]));
        let _ = app.update(Message::SummaryFilter(tokens));
        assert_eq!(rows(&app).len(), 3);
        assert!(red.is_selected(&app.collection_gallery.filters));
        assert_eq!(app.collection_gallery.filters.query, "Paper");
        assert_eq!(app.collection_summary.copies, 7);

        let _ = app.update(Message::OpenSavedSet(catalog.code.clone()));
        let _ = app.update(Message::SummaryFilter(german));
        assert_eq!(
            app.album_cards()
                .into_iter()
                .map(|card| (card.printing.id.as_str(), card.quantity))
                .collect::<Vec<_>>(),
            [("fox", 1)]
        );

        let id = store.deck_named("Night Watch")?.deck.id;
        let _ = app.update(Message::View(View::Decks));
        let _ = app.update(click_summary_label(&app, &renderer, "5")?);
        assert_eq!(app.active_deck().map(|deck| deck.deck.id), Some(id));
        assert_eq!(app.deck_cards().len(), 3);
        assert!(!rare.is_selected(&app.collection_gallery.filters));
        let _ = app.update(Message::SummaryFilter(rare));
        assert_eq!(app.deck_cards().len(), 4);
        Ok(())
    }

    #[test]
    fn foil_count_toggles_owned_foils_and_etched_in_each_gallery() -> anyhow::Result<()> {
        use anyhow::Context;
        use iced::advanced::renderer::Headless;

        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("copies.db");
        let mut store = Store::open(&path)?;
        let catalog: Catalog = serde_json::from_value(serde_json::json!({
            "code":"demo", "name":"Paper Garden", "printings":[{
                "id":"kite", "set":"demo", "number":"1", "name":"Paper Kite",
                "lang":"en", "finishes":["nonfoil", "foil", "etched"]
            }]
        }))?;
        store.cache_full_set(catalog.clone())?;
        store.apply_album_batch_to(
            &catalog,
            Batch {
                id: uuid::Uuid::new_v4(),
                set: catalog.code.clone(),
                entries: [
                    ("de", "nonfoil", 1),
                    ("de", "foil", 2),
                    ("en", "foil", 3),
                    ("de", "etched", 4),
                ]
                .map(|(language, finish, quantity)| Entry {
                    printing_id: "kite".into(),
                    language: language.into(),
                    finish: finish.into(),
                    quantity,
                })
                .to_vec(),
            },
            Some(decks::DeckTarget::Name("Travel")),
        )?;
        let deck = store.deck_named("Travel")?.deck.id;
        let (mut app, _) = App::open_at(path, tmp.path().join("art"), true);
        let renderer = iced::futures::executor::block_on(iced::Renderer::new(
            brand::BODY_FONT,
            iced::Pixels(16.),
            Some("tiny-skia"),
        ))
        .context("initialize the software UI renderer")?;
        let rows = |app: &App| {
            app.visible_gallery_rows(app.view, PAGE)
                .1
                .into_iter()
                .map(|card| {
                    (
                        (card.finish.to_owned(), card.language.to_owned()),
                        card.quantity,
                    )
                })
                .collect::<BTreeMap<_, _>>()
        };
        for open in [
            Message::View(View::Collection),
            Message::OpenSavedSet(catalog.code.clone()),
            Message::Deck(decks_view::Action::Open(deck)),
        ] {
            let _ = app.update(open);
            let _ = app.update(Message::SummaryFilter(SummaryFilter::Language("de".into())));
            let unfiltered = rows(&app);
            assert_eq!(unfiltered.get(&("nonfoil".into(), "de".into())), Some(&1));
            let _ = app.update(click_summary_label(&app, &renderer, "9 foils")?);
            assert_eq!(
                rows(&app),
                BTreeMap::from([
                    (("etched".into(), "de".into()), 4),
                    (("foil".into(), "de".into()), 2)
                ])
            );
            let _ = app.update(click_summary_label(&app, &renderer, "9 foils")?);
            assert_eq!(rows(&app), unfiltered);
        }
        let _ = app.update(click_summary_label(&app, &renderer, "9 foils")?);
        let _ = app.update(click_summary_label(&app, &renderer, "Clear filters")?);
        assert_eq!(
            rows(&app),
            BTreeMap::from([
                (("etched".into(), "de".into()), 4),
                (("foil".into(), "de".into()), 2),
                (("foil".into(), "en".into()), 3),
                (("nonfoil".into(), "de".into()), 1)
            ])
        );
        Ok(())
    }

    #[test]
    fn collection_gallery_keeps_filters_on_return_from_card_details() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("collection.sqlite3");
        let mut store = Store::open(&path)?;
        let printing = |id: &str, lang: &str, printed_name: Option<&str>| Printing {
            id: id.into(),
            set: "demo".into(),
            number: "47a".into(),
            name: "Paper Lantern".into(),
            printed_name: printed_name.map(str::to_owned),
            lang: lang.into(),
            finishes: vec!["nonfoil".into()],
            image: None,
            marketplace_id: None,
            rarity: Some(Rarity::Rare),
            card_types: vec![CardType::Artifact],
            colors: Some(vec![]),
            factions: vec![],
            oracle_text: None,
            mana_costs: None,
            classification: Default::default(),
            related_parts: None,
            artists: vec![],
            release_year: None,
        };
        let demo = Catalog {
            code: "demo".into(),
            name: "Paper Garden".into(),
            release_year: None,
            printings: vec![
                printing("en-47a", "en", None),
                printing("de-47a", "de", Some("Papierlaterne")),
            ],
        };
        let mut moon = demo.clone();
        moon.code = "moon".into();
        moon.name = "Moon".into();
        for p in &mut moon.printings {
            p.id = format!("moon-{}", p.id);
            p.set.clone_from(&moon.code);
        }
        for (c, id, lang, quantity) in [
            (&demo, "de-47a", "de", 2),
            (&demo, "en-47a", "en", 1),
            (&moon, "moon-en-47a", "en", 1),
        ] {
            store.cache_full_set(c.clone())?;
            store.apply(
                c,
                &Batch {
                    id: uuid::Uuid::new_v4(),
                    set: c.code.clone(),
                    entries: vec![Entry {
                        printing_id: id.into(),
                        language: lang.into(),
                        finish: "nonfoil".into(),
                        quantity,
                    }],
                },
            )?;
        }
        let fixture = rusqlite::Connection::open(&path)?;
        fixture.execute_batch(
            "UPDATE inventory_dates SET last_added_at=CASE
            printing_id WHEN 'moon-en-47a' THEN 20 ELSE 10 END;",
        )?;
        let (mut app, _) = App::open_at(path, tmp.path().join("images"), true);
        assert_eq!(app.view, View::Collection);
        let visible = |app: &App| {
            app.collection_cards()
                .into_iter()
                .map(|r| (r.catalog.code.clone(), r.quantity))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            visible(&app),
            [("moon".into(), 1), ("demo".into(), 2), ("demo".into(), 1)]
        );
        assert_eq!(app.collection_summary.copies, 4);
        assert_eq!(app.collection_summary.of_type(CardType::Artifact), 4);
        let _ = app.view();
        let _ = app.update(Message::CollectionSet(Choice {
            key: Some("demo".into()),
            label: "Paper Garden".into(),
        }));
        let _ = app.update(Message::Search("Papierlaterne".into()));
        assert_eq!(visible(&app), [("demo".into(), 2), ("demo".into(), 1)]);
        let _ = app.update(Message::Rarity(Choice {
            key: Some(Rarity::Common),
            label: "Common".into(),
        }));
        assert!(visible(&app).is_empty());
        assert_eq!(app.collection_summary.copies, 4);
        let _ = app.view();
        let _ = app.update(Message::Rarity(Choice {
            key: Some(Rarity::Rare),
            label: "Rare".into(),
        }));
        let rows = app.collection_cards();
        let row = rows
            .first()
            .ok_or_else(|| anyhow::anyhow!("visible card"))?;
        let _ = app.update(Message::InspectCollection(
            "demo".into(),
            row.printing.id.clone(),
            row.finish.into(),
            row.language.into(),
        ));
        assert_eq!(app.view, View::Details);
        let _ = app.update(Message::View(app.detail_back));
        assert_eq!(visible(&app), [("demo".into(), 2), ("demo".into(), 1)]);
        assert_eq!(app.collection_gallery.filters.query, "Papierlaterne");
        let _ = app.update(Message::ClearFilters);
        assert_eq!(app.collection_gallery.set, None);
        assert_eq!(
            visible(&app),
            [("moon".into(), 1), ("demo".into(), 2), ("demo".into(), 1)]
        );
        let _ = app.update(Message::OpenSavedSet("demo".into()));
        assert_eq!(app.view, View::Album);
        assert_eq!(app.album_cards().len(), 2);
        Ok(())
    }

    fn deck_fixture() -> anyhow::Result<Catalog> {
        Ok(serde_json::from_value(serde_json::json!({
            "code": "demo", "name": "Paper Garden", "printings": [
                {"id": "en-47a", "set": "demo", "number": "47a", "name": "Paper Lantern",
                 "lang": "en", "finishes": ["nonfoil", "foil"], "card_types": ["artifact"]}
            ]
        }))?)
    }

    #[test]
    fn local_links_open_the_saved_set_and_exact_owned_finish() -> anyhow::Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("collection.sqlite3");
        let mut store = Store::open(&path)?;
        let catalog = deck_fixture()?;
        store.cache_full_set(catalog.clone())?;
        store.apply(
            &catalog,
            &Batch {
                id: uuid::Uuid::new_v4(),
                set: "demo".into(),
                entries: [("nonfoil", 3), ("foil", 1)]
                    .into_iter()
                    .map(|(finish, quantity)| Entry {
                        printing_id: "en-47a".into(),
                        language: "en".into(),
                        finish: finish.into(),
                        quantity,
                    })
                    .collect(),
            },
        )?;
        let (mut app, _) = App::open_at(path, temp.path().join("images"), true);
        let _ = app.open_link("sleeveleaf://card/demo/47a/foil");
        assert_eq!(app.view, View::Details);
        let (set, printing) = app
            .detail_printing()
            .ok_or_else(|| anyhow::anyhow!("resolved card"))?;
        assert_eq!(
            (set.code.as_str(), printing.number.as_str()),
            ("demo", "47a")
        );
        assert_eq!(app.detail_finish, "foil");
        assert_eq!(app.detail_back, View::Album);
        let _ = app.open_link("sleeveleaf://card/demo/47a/etched");
        assert_eq!(app.view, View::Details);
        assert_eq!(app.detail_finish, "foil");
        assert_eq!(app.notice, Some("link-not-found"));
        let _ = app.open_link("sleeveleaf://set/demo");
        assert_eq!(app.view, View::Album);
        assert_eq!(app.album_cards().len(), 2);
        assert_eq!(app.summary.copies, 4);
        assert_eq!(
            store
                .copies()?
                .iter()
                .map(|copy| copy.quantity)
                .sum::<u32>(),
            4
        );
        Ok(())
    }

    #[test]
    fn deck_gallery_and_details_follow_its_owned_positions_and_external_changes()
    -> anyhow::Result<()> {
        use anyhow::Context;
        use decks_view::Action;
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("collection.sqlite3");
        let (mut app, _) = App::open_at(path.clone(), temp.path().join("art"), true);
        let mut external = Store::open(&path)?;
        let catalog = deck_fixture()?;
        external.cache_full_set(catalog.clone())?;
        let position = |language: &str, finish: &str, quantity| Entry {
            printing_id: "en-47a".into(),
            language: language.into(),
            finish: finish.into(),
            quantity,
        };
        external.apply(
            &catalog,
            &Batch {
                id: uuid::Uuid::new_v4(),
                set: "demo".into(),
                entries: vec![
                    position("en", "nonfoil", 3),
                    position("de", "nonfoil", 7),
                    position("en", "foil", 9),
                ],
            },
        )?;
        let _ = app.update(Message::CheckInventory);
        let _ = app.update(Message::View(View::Decks));
        let _ = app.update(Message::Deck(Action::Name("Night Watch".into())));
        let _ = app.update(Message::Deck(Action::Create));
        assert_eq!(app.view, View::Deck);
        assert!(app.deck_cards().is_empty());
        let id = app.active_deck().context("open deck")?.deck.id;

        external.apply_album_batch_to(
            &catalog,
            Batch {
                id: uuid::Uuid::new_v4(),
                set: "demo".into(),
                entries: vec![position("en", "nonfoil", 2)],
            },
            Some(decks::DeckTarget::Name("Night Watch")),
        )?;
        let _ = app.update(Message::CheckInventory);
        let visible = app.deck_cards();
        assert_eq!(visible.len(), 1);
        assert_eq!(visible.first().context("visible card")?.quantity, 5);
        let counts = |app: &App| {
            decks::summaries(&app.decks, app.sets.iter().map(|s| &s.catalog), &app.prices)
                .find(|summary| summary.deck.id == id)
                .map(|summary| {
                    (
                        summary.counts.copies,
                        summary.counts.of_type(CardType::Artifact),
                    )
                })
        };
        let _ = app.update(Message::Search("unknown card".into()));
        assert!(app.deck_cards().is_empty());
        assert_eq!(counts(&app), Some((5, 5)));
        let _ = app.update(Message::ClearFilters);
        let _ = app.update(Message::InspectCollection(
            "demo".into(),
            "en-47a".into(),
            "nonfoil".into(),
            "en".into(),
        ));
        let (c, p) = app.detail_printing().context("deck card details")?;
        assert_eq!(app.detail_copies(c, p), vec![&position("en", "nonfoil", 5)]);
        let _ = app.update(Message::Deck(Action::Detach(position("en", "nonfoil", 5))));
        assert_eq!(app.view, View::Deck);
        assert!(app.deck_cards().is_empty());
        assert_eq!(
            external.copies()?.iter().map(|e| e.quantity).sum::<u32>(),
            21
        );
        let _ = app.update(Message::View(View::Collection));
        let _ = app.update(Message::InspectCollection(
            "demo".into(),
            "en-47a".into(),
            "foil".into(),
            "en".into(),
        ));
        let _ = app.update(Message::Deck(Action::Attach(id, position("en", "foil", 9))));
        let _ = app.update(Message::Deck(Action::Open(id)));
        assert_eq!(
            app.deck_cards().first().context("attached finish")?.finish,
            "foil"
        );
        external.edit_deck(id, &sleeveleaf::decks::DeckEdit::Delete)?;
        let _ = app.update(Message::CheckInventory);
        assert_eq!(app.view, View::Decks);
        assert!(app.decks.is_empty());
        Ok(())
    }

    #[test]
    fn desktop_add_flows_can_target_a_deck_without_remembering_the_selection() -> anyhow::Result<()>
    {
        use anyhow::Context;
        use decks_view::Action;
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("collection.sqlite3");
        let mut external = Store::open(&path)?;
        let id = external.create_deck("Travel")?.id;
        let catalog = deck_fixture()?;
        external.cache_full_set(catalog.clone())?;
        let (mut app, _) = App::open_at(path, temp.path().join("art"), true);
        let _ = app.update(Message::Deck(Action::Open(id)));
        let _ = app.update(Message::Deck(Action::StartAdd));
        let _ = app.update(Message::View(View::Manual));
        for action in [
            card_search::ManualAction::Name("Manual card".into()),
            card_search::ManualAction::Language("en".into()),
            card_search::ManualAction::Save,
        ] {
            let _ = app.update(Message::Manual(action));
        }
        assert_eq!(app.view, View::Deck);
        assert!(app.deck_add_target().is_none());
        assert_eq!(
            app.deck_cards()
                .first()
                .context("manual card in deck")?
                .quantity,
            1
        );

        let _ = app.update(Message::OpenSavedSet("demo".into()));
        let _ = app.update(Message::View(View::Draft));
        let _ = app.update(Message::Deck(Action::Target(Some(id))));
        app.draft.push(Entry {
            printing_id: "en-47a".into(),
            language: "en".into(),
            finish: "foil".into(),
            quantity: 2,
        });
        let _ = app.update(Message::Save);
        assert_eq!(app.view, View::Album);
        assert!(app.deck_add_target().is_none());

        let _ = app.update(Message::View(View::FindCard));
        let _ = app.update(Message::Deck(Action::Target(Some(id))));
        let _ = app.update(Message::Card(card_search::Action::Query(
            "Paper Lantern".into(),
        )));
        let _ = app.update(Message::Card(card_search::Action::Results(
            "Paper Lantern".into(),
            1,
            Ok(sources::PrintingPage {
                cards: vec![sources::CardMatch {
                    set_name: catalog.name.clone(),
                    printing: catalog.printing("en-47a").context("fixture")?.clone(),
                }],
                has_more: false,
            }),
        )));
        let _ = app.update(Message::Card(card_search::Action::Select("en-47a".into())));
        let _ = app.update(Message::Card(card_search::Action::Save));
        assert!(app.deck_add_target().is_none());
        let deck = external.deck_named("Travel")?;
        assert_eq!(deck.entries.iter().map(|e| e.quantity).sum::<u32>(), 4);
        assert!(
            deck.entries
                .iter()
                .any(|e| e.printing_id == "en-47a" && e.finish == "nonfoil")
        );
        Ok(())
    }

    #[test]
    fn open_album_picks_up_external_adds_without_overwriting_them() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("collection.sqlite3");
        let mut external = Store::open(&path)?;
        let catalog = Catalog {
            code: "demo".into(),
            name: "Paper Garden".into(),
            release_year: None,
            printings: vec![Printing {
                id: "en-1".into(),
                set: "demo".into(),
                number: "1".into(),
                name: "Paper Lantern".into(),
                printed_name: None,
                lang: "en".into(),
                finishes: vec!["nonfoil".into()],
                image: None,
                marketplace_id: None,
                rarity: None,
                card_types: vec![],
                colors: None,
                factions: vec![],
                oracle_text: None,
                mana_costs: None,
                classification: Default::default(),
                related_parts: None,
                artists: vec![],
                release_year: None,
            }],
        };
        external.cache_full_set(catalog.clone())?;
        let (mut app, _) = App::open_at(path, tmp.path().join("images"), true);
        assert!(app.album_cards().is_empty());
        let batch = || Batch {
            id: uuid::Uuid::new_v4(),
            set: "demo".into(),
            entries: vec![Entry {
                printing_id: "en-1".into(),
                language: "en".into(),
                finish: "nonfoil".into(),
                quantity: 1,
            }],
        };
        external.apply_album_batch(&catalog, batch())?;
        let _ = app.update(Message::CheckInventory);
        assert_eq!(app.album_cards().len(), 1);
        assert_eq!(app.summary.copies, 1);
        let stale_copy = app.copies[0].clone();
        external.apply_album_batch(&catalog, batch())?;
        let _ = app.update(Message::CopyQty(stale_copy, true));
        assert_eq!(app.summary.copies, 3);
        let stale_copy = app.copies[0].clone();
        external.apply_album_batch(&catalog, batch())?;
        let _ = app.update(Message::CopyQty(stale_copy, false));
        assert_eq!(app.summary.copies, 3);
        for _ in 0..3 {
            let _ = app.update(Message::CopyQty(app.copies[0].clone(), false));
        }
        assert!(app.album_cards().is_empty());
        assert!(external.copies()?.is_empty());
        Ok(())
    }

    #[test]
    fn adding_first_card_loads_the_set_in_background_without_adding_unowned_cards()
    -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("collection.sqlite3");
        let catalog: Catalog = serde_json::from_value(serde_json::json!({
            "code": "demo", "name": "Paper Garden", "printings": [
                {"id": "en-47a", "set": "demo", "number": "47a", "name": "Paper Lantern",
                 "lang": "en", "finishes": ["nonfoil", "foil"]},
                {"id": "en-51", "set": "demo", "number": "51", "name": "Kite",
                 "lang": "en", "finishes": ["nonfoil"]}
            ]
        }))?;
        let entry = Entry {
            printing_id: "en-47a".into(),
            language: "en".into(),
            finish: "nonfoil".into(),
            quantity: 1,
        };
        let (mut app, _) = App::open_at(path.clone(), tmp.path().join("images"), true);
        let db = Store::open(&path)?;
        let _ = app.update(Message::Card(card_search::Action::Query(
            "Paper Lantern".into(),
        )));
        let _ = app.update(Message::Card(card_search::Action::Results(
            "Paper Lantern".into(),
            1,
            Ok(sources::PrintingPage {
                cards: vec![sources::CardMatch {
                    set_name: catalog.name.clone(),
                    printing: catalog.printings[0].clone(),
                }],
                has_more: false,
            }),
        )));
        let _ = app.update(Message::Card(card_search::Action::Select(
            entry.printing_id.clone(),
        )));
        let task = app.update(Message::Card(card_search::Action::Save));
        assert!(task.units() > 0);
        assert_eq!(db.copies()?, std::slice::from_ref(&entry));
        assert_eq!(app.view, View::Collection);
        assert_eq!(
            app.set_catalog_pending.as_deref(),
            Some(catalog.code.as_str())
        );
        let _ = app.update(Message::OpenSavedSet(catalog.code.clone()));
        assert!(!app.album_complete());
        let _ = app.update(Message::SetCatalogFetched(
            catalog.code.clone(),
            Ok(Some(catalog.clone())),
        ));
        assert_eq!(app.view, View::Album);
        assert!(app.album_complete());
        assert_eq!(app.coverage(&catalog).fraction(), Some((1, 2)));
        assert_eq!(db.set_catalog(&catalog.code)?.unwrap().catalog, catalog);
        let rows = app.album_cards();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].printing.id, entry.printing_id);
        assert_eq!(rows[0].finish, "nonfoil");
        assert_eq!(rows[0].quantity, 1);

        let _ = app.update(Message::Inspect(
            entry.printing_id.clone(),
            entry.finish.clone(),
            entry.language.clone(),
        ));
        let _ = app.update(Message::CopyQty(entry, false));
        assert_eq!(app.view, View::Album);
        assert!(app.album_cards().is_empty());
        assert_eq!(db.set_catalog(&catalog.code)?.unwrap().catalog, catalog);
        Ok(())
    }

    #[test]
    fn oracle_rules_text_filters_each_owned_gallery() -> anyhow::Result<()> {
        use serde_json::json;

        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("collection.sqlite3");
        let catalog: Catalog = serde_json::from_value(json!({
            "code": "demo", "name": "Paper Garden", "printings": [
                {"id":"lamp", "set":"demo", "number":"1", "name":"Paper Lamp",
                 "lang":"en", "finishes":["foil", "nonfoil"], "oracle_text":[
                    {"heading":"Paper Lamp", "text":"Mark a page"},
                    {"heading":"Paper Map", "text":"Copy the\nmap."}
                ]},
                {"id":"notes", "set":"demo", "number":"2", "name":"Paper Notes",
                 "lang":"en", "finishes":["foil"], "oracle_text":[{"text":"Copy the map."}]},
                {"id":"map", "set":"demo", "number":"3", "name":"Copy the Map",
                 "lang":"en", "finishes":["nonfoil"]}
            ]
        }))?;
        let mut store = Store::open(&path)?;
        store.cache_full_set(catalog.clone())?;
        let deck = store.create_deck("Paper tools")?;
        let entry = |id: &str, finish: &str| Entry {
            printing_id: id.into(),
            language: "en".into(),
            finish: finish.into(),
            quantity: 1,
        };
        store.apply_album_batch_to(
            &catalog,
            Batch {
                id: uuid::Uuid::new_v4(),
                set: catalog.code.clone(),
                entries: vec![entry("lamp", "foil"), entry("lamp", "nonfoil")],
            },
            Some(decks::DeckTarget::Existing(deck.id)),
        )?;
        store.apply(
            &catalog,
            &Batch {
                id: uuid::Uuid::new_v4(),
                set: catalog.code.clone(),
                entries: vec![entry("notes", "foil"), entry("map", "nonfoil")],
            },
        )?;

        let (mut app, _) = App::open_at(path, tmp.path().join("images"), true);
        let shown = |app: &App| {
            let rows = match app.view {
                View::Collection => app.collection_cards(),
                View::Album => app.album_cards(),
                View::Deck => app.deck_cards(),
                _ => unreachable!(),
            };
            let mut rows: Vec<_> = rows
                .iter()
                .map(|r| (r.printing.id.clone(), r.finish.to_owned()))
                .collect();
            rows.sort();
            rows
        };
        for (open, total, matching) in [
            (Message::View(View::Collection), 4, 3),
            (Message::OpenSavedSet(catalog.code), 4, 3),
            (Message::Deck(decks_view::Action::Open(deck.id)), 2, 2),
        ] {
            let _ = app.update(open);
            let _ = app.update(Message::OracleText("  COPY   the map  ".into()));
            assert_eq!(shown(&app).len(), matching);
            let _ = app.update(Message::Search("Paper Lamp".into()));
            let _ = app.update(Message::SummaryFilter(SummaryFilter::Foils));
            assert_eq!(shown(&app), [("lamp".into(), "foil".into())]);
            let _ = app.update(Message::OracleText("page copy".into()));
            assert!(shown(&app).is_empty());
            let _ = app.update(Message::ClearFilters);
            assert_eq!(shown(&app).len(), total);
        }
        Ok(())
    }

    #[test]
    fn owned_album_filters_compose_with_localized_search() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("collection.sqlite3");
        let make = |id: &str, number: &str, lang: &str, printed: &str, r, card_types| Printing {
            id: id.into(),
            set: "demo".into(),
            number: number.into(),
            name: format!("Paper {number}"),
            printed_name: Some(printed.into()),
            lang: lang.into(),
            finishes: vec!["nonfoil".into()],
            image: None,
            marketplace_id: None,
            rarity: Some(r),
            card_types,
            colors: None,
            factions: vec![],
            oracle_text: None,
            mana_costs: None,
            classification: Default::default(),
            related_parts: None,
            artists: vec![],
            release_year: None,
        };
        let catalog = Catalog {
            code: "demo".into(),
            name: "Paper Garden".into(),
            release_year: None,
            printings: vec![
                make(
                    "en-1",
                    "1",
                    "en",
                    "Paper Land",
                    Rarity::Rare,
                    vec![CardType::Land, CardType::Artifact],
                ),
                make(
                    "de-1",
                    "1",
                    "de",
                    "Papierland",
                    Rarity::Rare,
                    vec![CardType::Land, CardType::Artifact],
                ),
                make(
                    "en-2",
                    "2",
                    "en",
                    "Paper Spell",
                    Rarity::Uncommon,
                    vec![CardType::Sorcery],
                ),
                make(
                    "en-3",
                    "3",
                    "en",
                    "Paper Trick",
                    Rarity::Rare,
                    vec![CardType::Instant],
                ),
            ],
        };
        let mut db = Store::open(&path)?;
        db.cache_full_set(catalog.clone())?;
        db.apply(
            &catalog,
            &Batch {
                id: uuid::Uuid::new_v4(),
                set: catalog.code.clone(),
                entries: [("de-1", "de"), ("en-2", "en")]
                    .map(|(id, lang)| Entry {
                        printing_id: id.into(),
                        language: lang.into(),
                        finish: "nonfoil".into(),
                        quantity: 1,
                    })
                    .to_vec(),
            },
        )?;
        let (mut app, _) = App::open_at(path, tmp.path().join("images"), true);
        let _ = app.update(Message::OpenSavedSet(catalog.code.clone()));
        let shown = |a: &App| {
            a.album_cards()
                .iter()
                .map(|row| row.printing.number.clone())
                .collect::<Vec<_>>()
        };
        let rare = Message::Rarity(Choice {
            key: Some(Rarity::Rare),
            label: "Rare".into(),
        });
        let spells = Message::CardType(Choice {
            key: TypeFilter::InstantOrSorcery,
            label: "Instant or sorcery".into(),
        });
        assert_eq!(shown(&app), ["1", "2"]);
        let mut dispatch = |message| {
            let _ = app.update(message);
            shown(&app)
        };
        assert_eq!(dispatch(spells.clone()), ["2"]);
        assert!(dispatch(rare.clone()).is_empty());
        assert_eq!(dispatch(Message::ClearFilters), ["1", "2"]);
        assert_eq!(dispatch(Message::Search("Papierland".into())), ["1"]);
        assert_eq!(dispatch(rare), ["1"]);
        let land = Message::CardType(Choice {
            key: TypeFilter::Exact(CardType::Land),
            label: "Land".into(),
        });
        assert_eq!(dispatch(land), ["1"]);
        assert!(dispatch(spells).is_empty());
        assert_eq!(
            store::progress(app.selected_catalog().unwrap(), &app.copies),
            (2, 3)
        );
        Ok(())
    }

    #[test]
    fn color_and_faction_filters_keep_manual_labels_per_number_offline() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("collection.sqlite3");
        let mut catalog: Catalog = serde_json::from_value(serde_json::json!({
            "code": "demo", "name": "Example",
            "printings": [
                {"id": "both", "set": "demo", "number": "1", "name": "Example", "lang": "en",
                 "finishes": ["nonfoil"], "colors": ["blue", "red"], "factions": ["Izzet"]},
                {"id": "localized", "set": "demo", "number": "1", "name": "Example", "printed_name": "Beispiel",
                 "lang": "de", "finishes": ["nonfoil"]},
                {"id": "land", "set": "demo", "number": "2", "name": "Forest", "lang": "en",
                 "finishes": ["nonfoil"], "colors": []},
                {"id": "none", "set": "demo", "number": "3", "name": "Unknown", "lang": "en",
                 "finishes": ["nonfoil"]}
            ]
        }))?;
        catalog.printings[1].card_types = vec![CardType::Creature];
        let mut db = Store::open(&path)?;
        db.cache_full_set(catalog.clone())?;
        db.apply(
            &catalog,
            &Batch {
                id: uuid::Uuid::new_v4(),
                set: catalog.code.clone(),
                entries: catalog
                    .printings
                    .iter()
                    .map(|p| Entry {
                        printing_id: p.id.clone(),
                        language: p.lang.clone(),
                        finish: "nonfoil".into(),
                        quantity: 1,
                    })
                    .collect(),
            },
        )?;
        let (mut app, _) = App::open_at(path.clone(), tmp.path().join("images"), true);
        let _ = app.update(Message::OpenSavedSet(catalog.code.clone()));
        let show = |app: &App| {
            app.album_cards()
                .into_iter()
                .map(|row| row.printing.number.clone())
                .collect::<Vec<_>>()
        };
        let color = |key| {
            Message::CardColor(Choice {
                key,
                label: String::new(),
            })
        };
        let faction = |key| {
            Message::Faction(Choice {
                key,
                label: String::new(),
            })
        };
        let izzet = FactionFilter::Named("izzet".into());
        let custom = FactionFilter::Named("cloudspire".into());
        let _ = app.update(color(ColorFilter::Colorless));
        assert_eq!(show(&app), ["2"]);
        let _ = app.update(color(ColorFilter::Multicolor));
        assert_eq!(show(&app), ["1", "1"]);
        let _ = app.update(color(ColorFilter::Includes(CardColor::Blue)));
        let _ = app.update(faction(izzet.clone()));
        let _ = app.update(Message::Search("Beispiel".into()));
        assert_eq!(show(&app), ["1", "1"]);
        let _ = app.update(Message::Inspect(
            "localized".into(),
            "nonfoil".into(),
            "de".into(),
        ));
        assert!(matches!(app.detail_panel, DetailPanel::Closed));
        let _ = app.update(Message::ToggleCardActions);
        assert!(matches!(app.detail_panel, DetailPanel::Actions));
        let _ = app.update(Message::OpenCustomFaction);
        let _ = app.update(Message::FactionLabel(" Cloudspire ".into()));
        let _ = app.update(Message::SaveFaction);
        assert!(matches!(app.detail_panel, DetailPanel::Closed));
        assert!(show(&app).is_empty());
        let _ = app.update(faction(custom.clone()));
        assert_eq!(show(&app), ["1", "1"]);
        let (mut reopened, _) = App::open_at(path, tmp.path().join("images"), true);
        let _ = reopened.update(Message::OpenSavedSet(catalog.code));
        let _ = reopened.update(faction(custom.clone()));
        assert_eq!(show(&reopened), ["1", "1"]);
        let _ = reopened.update(Message::Inspect(
            "both".into(),
            "nonfoil".into(),
            "en".into(),
        ));
        let _ = reopened.update(Message::ToggleCardActions);
        let _ = reopened.update(Message::OpenCustomFaction);
        assert!(
            matches!(&reopened.detail_panel, DetailPanel::Faction(label) if label == "Cloudspire")
        );
        let _ = reopened.update(Message::FactionLabel(String::new()));
        let _ = reopened.update(Message::SaveFaction);
        assert!(show(&reopened).is_empty());
        let _ = reopened.update(faction(izzet));
        assert_eq!(show(&reopened), ["1", "1"]);
        let _ = reopened.update(faction(FactionFilter::Unassigned));
        assert_eq!(show(&reopened), ["2", "3"]);
        Ok(())
    }

    #[test]
    fn desktop_storage_add_edit_search_and_clear_respect_language_and_finish() -> anyhow::Result<()>
    {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("collection.sqlite3");
        let (mut app, _) = App::open_at(path.clone(), temp.path().join("images"), true);
        let add = |app: &mut App, language: &str, finish, location: &str| {
            use card_search::ManualAction as Field;
            for action in [
                Field::Name("Paper Kite".into()),
                Field::Set("demo".into()),
                Field::Number("007a".into()),
                Field::Language(language.into()),
                Field::Finish(finish),
                Field::StorageLocation(location.into()),
                Field::Save,
            ] {
                let _ = app.update(Message::Manual(action));
            }
        };
        add(&mut app, "en", ManualFinish::Foil, "Sapphire Binder");
        add(&mut app, "en", ManualFinish::Foil, "");
        add(&mut app, "de", ManualFinish::Nonfoil, "Filing box");
        let _ = app.update(Message::Search("SAPPHIRE".into()));
        let rows = app.collection_cards();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].language, "en");
        assert_eq!(rows[0].quantity, 2);
        let printing = rows[0].printing.id.clone();
        let _ = app.update(Message::InspectCollection(
            "demo".into(),
            printing,
            "foil".into(),
            "en".into(),
        ));
        let _ = app.update(Message::OpenStorageLocation);
        assert!(
            matches!(&app.detail_panel, DetailPanel::StorageLocation(value) if value == "Sapphire Binder")
        );
        let _ = app.update(Message::EditStorageLocation("Blue box".into()));
        let _ = app.update(Message::SaveStorageLocation);
        assert!(
            app.projected_gallery(View::Collection)
                .unwrap_or_default()
                .is_empty()
        );
        let _ = app.update(Message::OpenStorageLocation);
        let _ = app.update(Message::EditStorageLocation(String::new()));
        let _ = app.update(Message::SaveStorageLocation);
        let db = Store::open(&path)?;
        let catalog = db.set_catalog("demo")?.unwrap().catalog;
        assert_eq!(
            db.storage_locations()?
                .get(&catalog.printings[0], "en", "foil"),
            None
        );
        assert_eq!(
            db.storage_locations()?
                .get(&catalog.printings[0], "de", "nonfoil"),
            Some("Filing box")
        );
        Ok(())
    }

    #[test]
    fn card_notes_are_local_to_a_finish_and_survive_reopening() -> anyhow::Result<()> {
        use text_editor::{Action, Edit};

        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("collection.sqlite3");
        let art = tmp.path().join("images");
        let catalog: Catalog = serde_json::from_value(serde_json::json!({
            "code": "demo", "name": "Paper Garden", "printings": [
                {"id": "en-1", "set": "demo", "number": "1", "name": "Paper Lantern",
                 "lang": "en", "finishes": ["nonfoil", "foil"]},
                {"id": "de-1", "set": "demo", "number": "1", "name": "Paper Lantern",
                 "printed_name": "Papierlaterne", "lang": "de", "finishes": ["nonfoil", "foil"]}
            ]
        }))?;
        Store::open(&path)?.cache_full_set(catalog.clone())?;
        let inspect = |id: &str, finish: &str| {
            Message::InspectCollection("demo".into(), id.into(), finish.into(), "en".into())
        };
        let edit = |app: &mut App, body: &str| {
            let _ = app.update(Message::ToggleCardActions);
            let _ = app.update(Message::OpenCardNote);
            let _ = app.update(Message::EditCardNote(Action::SelectAll));
            let action = if body.is_empty() {
                Edit::Backspace
            } else {
                Edit::Paste(Arc::new(body.into()))
            };
            let _ = app.update(Message::EditCardNote(Action::Edit(action)));
        };
        let (mut app, _) = App::open_at(path.clone(), art.clone(), true);
        let _ = app.update(inspect("en-1", "foil"));
        assert!(app.detail_note.is_none());
        edit(&mut app, "A gift.\nSmall mark on the back.");
        let _ = app.view();
        let _ = app.update(Message::SaveCardNote);
        assert!(matches!(app.detail_panel, DetailPanel::Closed));
        assert_eq!(
            app.detail_note.as_deref(),
            Some("A gift.\nSmall mark on the back.")
        );
        let _ = app.update(inspect("en-1", "nonfoil"));
        assert!(app.detail_note.is_none());
        edit(&mut app, "Binder copy");
        let _ = app.update(Message::SaveCardNote);
        let _ = app.update(inspect("de-1", "foil"));
        assert_eq!(
            app.detail_note.as_deref(),
            Some("A gift.\nSmall mark on the back.")
        );
        edit(&mut app, "Discard this change");
        let _ = app.update(Message::CloseDetailPanel);
        drop(app);

        let (mut reopened, _) = App::open_at(path.clone(), art, true);
        let _ = reopened.update(inspect("de-1", "foil"));
        assert_eq!(
            reopened.detail_note.as_deref(),
            Some("A gift.\nSmall mark on the back.")
        );
        edit(&mut reopened, "");
        let _ = reopened.update(Message::SaveCardNote);
        assert!(reopened.detail_note.is_none());
        assert_eq!(Store::open(&path)?.card_note("demo", "1", "foil")?, None);
        let _ = reopened.update(inspect("en-1", "nonfoil"));
        assert_eq!(reopened.detail_note.as_deref(), Some("Binder copy"));
        Ok(())
    }

    #[test]
    fn card_price_refresh_fills_missing_product_and_uses_the_saved_guide_during_cooldown()
    -> anyhow::Result<()> {
        use anyhow::Context;
        use sleeveleaf::sources::Quote;

        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("collection.sqlite3");
        let catalog: Catalog = serde_json::from_value(serde_json::json!({
            "code": "demo", "name": "Paper Garden", "printings": [
                {"id": "de-1", "set": "demo", "number": "1", "name": "Paper Lantern",
                 "printed_name": "Papierlaterne", "lang": "de", "finishes": ["nonfoil", "foil"]}
            ]
        }))?;
        let mut db = Store::open(&path)?;
        db.cache_full_set(catalog.clone())?;
        db.apply(
            &catalog,
            &Batch {
                id: uuid::Uuid::new_v4(),
                set: "demo".into(),
                entries: vec![Entry {
                    printing_id: "de-1".into(),
                    language: "de".into(),
                    finish: "foil".into(),
                    quantity: 1,
                }],
            },
        )?;
        db.set_setting("price-sync", "on")?;
        db.save_prices(&PriceSnapshot {
            date: "2001-01-02".into(),
            quotes: vec![
                Quote {
                    id: 19,
                    finish: "nonfoil",
                    cents: 100,
                },
                Quote {
                    id: 19,
                    finish: "foil",
                    cents: 500,
                },
            ],
        })?;
        let now = i64::try_from(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())?;
        assert!(db.reserve_price_sync(now, store::PriceSync::Automatic)?);
        let before = db.copies()?;
        let (mut app, _) = App::open_at(path, tmp.path().join("images"), true);
        let _ = app.update(Message::InspectCollection(
            "demo".into(),
            "de-1".into(),
            "foil".into(),
            "de".into(),
        ));
        assert!(
            app.detail_price(app.detail_printing().context("details")?.1)
                .is_none()
        );
        let _ = app.update(Message::ToggleCardActions);
        let _ = app.view();
        let _ = app.update(Message::RefreshCardPrice);
        assert!(matches!(app.detail_panel, DetailPanel::Closed));
        assert_eq!(app.notice, Some("price-loading"));
        let _ = app.update(Message::CardPriceProduct(
            "demo".into(),
            "de-1".into(),
            Ok(Some(19)),
        ));
        assert_eq!(
            app.detail_price(app.detail_printing().context("details")?.1),
            Some((500, "2001-01-02"))
        );
        assert_eq!(app.notice, Some("price-refresh-throttled"));
        assert!(!app.prices_loading);
        assert_eq!(db.setting("last-price-attempt")?, Some(now.to_string()));
        assert_eq!(db.copies()?, before);
        Ok(())
    }

    #[test]
    fn finish_details_keep_their_own_price_and_quantity_and_link_to_the_artist()
    -> anyhow::Result<()> {
        use anyhow::Context;
        use sleeveleaf::sources::Quote;

        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("collection.sqlite3");
        let catalog: Catalog = serde_json::from_value(serde_json::json!({
            "code": "demo", "name": "Paper Garden", "printings": [
                {"id": "lantern", "set": "demo", "number": "1", "name": "Paper Lantern",
                 "lang": "en", "marketplace_id": 101, "finishes": ["nonfoil", "foil", "etched"],
                 "artists": [{"name": "Casey Bell", "face": "Front"}], "release_year": 2001},
                {"id": "drum", "set": "demo", "number": "2", "name": "Paper Drum",
                 "lang": "en", "finishes": ["nonfoil"], "artists": [{"name": "Casey Bells"}]},
                {"id": "kite", "set": "demo", "number": "3", "name": "Paper Kite",
                 "lang": "en", "finishes": ["nonfoil"]}
            ]
        }))?;
        let mut db = Store::open(&path)?;
        db.cache_full_set(catalog.clone())?;
        let entry = |id: &str, finish: &str, quantity| Entry {
            printing_id: id.into(),
            language: "en".into(),
            finish: finish.into(),
            quantity,
        };
        db.apply(
            &catalog,
            &Batch {
                id: uuid::Uuid::new_v4(),
                set: "demo".into(),
                entries: vec![
                    entry("lantern", "nonfoil", 2),
                    entry("lantern", "foil", 1),
                    entry("drum", "nonfoil", 1),
                ],
            },
        )?;
        db.save_prices(&PriceSnapshot {
            date: "2001-01-19".into(),
            quotes: vec![
                Quote {
                    id: 101,
                    finish: "nonfoil",
                    cents: 149,
                },
                Quote {
                    id: 101,
                    finish: "foil",
                    cents: 749,
                },
            ],
        })?;
        let (mut app, _) = App::open_at(path, tmp.path().join("art"), true);
        assert_eq!(app.collection_cards().len(), 3);
        let _ = app.update(Message::Search("Paper Lantern".into()));
        for (finish, cents, quantity) in [("nonfoil", 149, 2), ("foil", 749, 1)] {
            let _ = app.update(Message::InspectCollection(
                "demo".into(),
                "lantern".into(),
                finish.into(),
                "en".into(),
            ));
            let c = app.selected_catalog().context("set catalog")?;
            let p = c.printing("lantern").context("selected printing")?;
            assert_eq!(app.detail_price(p), Some((cents, "2001-01-19")));
            let copies = app.detail_copies(c, p);
            assert_eq!(copies, [&entry("lantern", finish, quantity)]);
            let _ = app.view();
            if finish == "foil" {
                let _ = app.update(Message::CopyQty((*copies[0]).clone(), true));
            } else {
                let _ = app.update(Message::View(app.detail_back));
            }
        }
        let _ = app.update(Message::BrowseArtist("CASEY BELL".into()));
        assert_eq!(app.view, View::Collection);
        assert!(app.collection_gallery.filters.query.is_empty());
        let shown = |a: &App| {
            a.collection_cards()
                .into_iter()
                .map(|r| (r.printing.id.clone(), r.finish.to_owned(), r.quantity))
                .collect::<Vec<_>>()
        };
        let mut matching = shown(&app);
        matching.sort();
        assert_eq!(
            matching,
            [
                ("lantern".into(), "foil".into(), 2),
                ("lantern".into(), "nonfoil".into(), 2)
            ]
        );
        let _ = app.update(Message::Search("kite".into()));
        assert!(shown(&app).is_empty());
        let _ = app.update(Message::ClearFilters);
        assert_eq!(shown(&app).len(), 3);
        let _ = app.update(Message::OpenSavedSet("demo".into()));
        assert_eq!(app.album_cards().len(), 3);
        let _ = app.update(Message::Inspect(
            "lantern".into(),
            "foil".into(),
            "en".into(),
        ));
        let _ = app.update(Message::BrowseArtist("Casey Bell".into()));
        assert_eq!(app.view, View::Album);
        assert_eq!(app.album_cards().len(), 2);
        let _ = app.update(Message::ClearArtist);
        let _ = app.update(Message::Search("kite".into()));
        assert!(app.album_cards().is_empty());
        let c = app.selected_catalog().context("set catalog")?;
        assert_eq!(app.coverage(c).fraction(), Some((2, 3)));
        Ok(())
    }

    #[test]
    fn card_detail_refresh_reviews_conflicts_and_honors_either_choice() -> anyhow::Result<()> {
        use anyhow::Context;

        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("collection.sqlite3");
        let id = uuid::Uuid::new_v4().to_string();
        let old: Catalog = serde_json::from_value(serde_json::json!({
            "code": "demo", "name": "Paper Garden", "printings": [{
                "id": id, "set": "demo", "number": "12", "name": "Paper Lantern",
                "lang": "en", "finishes": ["nonfoil"], "release_year": 2001
            }]
        }))?;
        Store::open(&path)?.cache_full_set(old.clone())?;
        let (mut app, _) = App::open_at(path.clone(), tmp.path().join("art"), false);
        let _ = app.update(Message::InspectCollection(
            "demo".into(),
            id.clone(),
            "nonfoil".into(),
            "en".into(),
        ));
        let _ = app.view();

        let mut fetched = old;
        let p = fetched.printings.first_mut().context("fetched printing")?;
        p.release_year = Some(2002);
        p.artists = vec![ArtistCredit {
            name: "Example Artist".into(),
            face: None,
        }];
        let _ = app.update(Message::CardDetailsRefreshed(Ok(fetched.clone())));
        assert!(app.refresh_review.is_some());
        let _ = app.view();
        let _ = app.update(Message::KeepSavedDetails);
        assert!(app.refresh_review.is_none());
        assert_eq!(app.view, View::Details);
        let stored = Store::open(&path)?.catalog()?.context("cached catalog")?;
        let p = stored.printing(&id).context("saved printing")?;
        assert_eq!(p.release_year, Some(2001));
        assert_eq!(p.artists, fetched.printings[0].artists);

        let _ = app.update(Message::CardDetailsRefreshed(Ok(fetched)));
        let _ = app.update(Message::ReplaceSavedDetails);
        assert!(app.refresh_review.is_none());
        assert_eq!(app.view, View::Details);
        let stored = Store::open(&path)?.catalog()?.context("cached catalog")?;
        assert_eq!(
            stored.printing(&id).context("saved printing")?.release_year,
            Some(2002)
        );
        let _ = app.view();
        Ok(())
    }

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
            rarity: None,
            card_types: vec![],
            colors: None,
            factions: vec![],
            oracle_text: None,
            mana_costs: None,
            classification: Default::default(),
            related_parts: None,
            artists: vec![],
            release_year: None,
        };
        Store::open(&path)?.cache_full_set(Catalog {
            code: "demo".into(),
            name: "Paper Garden".into(),
            release_year: None,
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
            store::progress(app.selected_catalog().unwrap(), &stored),
            (1, 2)
        );
        assert!(stored.iter().any(|e| e.language == "ja"));
        assert!(stored.iter().any(|e| e.language == "ancient greek"));
        assert_eq!(app.summary.copies, 2);
        assert_eq!(app.summary.unknown_type, 2);
        assert_eq!(app.summary.unknown_rarity, 2);
        let mut enriched = app.selected_catalog().cloned().unwrap();
        for p in &mut enriched.printings {
            p.card_types = vec![CardType::Creature, CardType::Artifact];
            p.rarity = Some(Rarity::Rare);
        }
        let _ = app.update(Message::CardDetailsRefreshed(Ok(enriched)));
        let _ = app.update(Message::Search("no matching card".into()));
        assert_eq!(
            app.summary_total(&app.summary)
                .replace(['\u{2068}', '\u{2069}'], ""),
            "2 copies total"
        );
        assert_eq!(app.summary.of_type(CardType::Creature), 2);
        assert_eq!(app.summary.of_type(CardType::Artifact), 2);
        assert_eq!(app.summary.of_rarity(Rarity::Rare), 2);
        assert_eq!(app.summary.unknown_type, 0);
        let _ = app.update(Message::CopyQty(stored[0].clone(), false));
        assert_eq!(
            app.summary_total(&app.summary)
                .replace(['\u{2068}', '\u{2069}'], ""),
            "1 copy total"
        );
        assert_eq!(app.summary.of_rarity(Rarity::Rare), 1);

        Ok(())
    }
}
