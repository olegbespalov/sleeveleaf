pub mod http;
mod numbered;

use crate::{
    album::{
        self, CardProperties, ColorFilter, FactionFilter, Filters, GallerySort, ReleaseYearSort,
        Scope, TypeFilter,
    },
    catalog::{
        Batch, Catalog, Entry, ManualCard, ManualFinish, Printing, Rarity, language_key, normalize,
    },
    collection_csv::CollectionCsv,
    decks::{self, DeckEdit, DeckPosition, DeckTarget},
    deep_link::DeepLink,
    pricing::{PriceSource, SetValueSort},
    quick_search::{CardKey, Query},
    relations::{OwnedRelations, other_variants, owned_variants},
    sources::{self, CardMatch, PrintingPage},
    store::{MAX_BATCH, Receipt, SavedPrices, Store, activity::AdditionSource},
    universe::{self, Universe, UniverseFilter},
};
use anyhow::{Context, Result, ensure};
use numbered::{AddCardsByNumber, OrganizeByNumber};
use rmcp::{
    ServerHandler, ServiceExt,
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{CallToolResult, ContentBlock, Implementation, ServerCapabilities, ServerConfig},
    tool, tool_handler, tool_router,
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
};
use uuid::Uuid;

const MAX_PAGE: usize = 100;
const NO_SET: &str = "No set loaded. Load a set in Sleeveleaf first.";

#[derive(Deserialize, JsonSchema)]
#[serde(untagged)]
enum ListSetSort {
    ReleaseYear(ReleaseYearSort),
    Value(SetValueSort),
}

#[derive(Deserialize, JsonSchema, Default)]
#[serde(default, deny_unknown_fields)]
struct ListSets {
    /// Optional case-insensitive substring of the set name or code.
    query: String,
    /// Include sets with at least one owned printing in this universe or franchise.
    universe: UniverseFilter,
    /// Defaults to name. Use year_asc or year_desc for set release year,
    /// or price_asc or price_desc for saved set value. Unknown values sort last.
    sort: Option<ListSetSort>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
struct SearchCards {
    /// Set true for "my collection" (owned cards across sets, newest additions first).
    /// False searches one cached set unless a deck is specified. Cannot use scope "missing" when true.
    collection: bool,
    /// Exact deck name, case-insensitive. Implies collection: true.
    deck: Option<String>,
    /// Optional set code. With collection: true, it narrows the collection ("" means no set).
    /// Otherwise omit it to use the original set or the first cached set.
    set: Option<String>,
    /// Collector number, English name, or any available printed name.
    query: String,
    /// Case-insensitive phrase in cached English Oracle rules text. Checks each face separately.
    /// Combines with query and other filters. Blank input leaves this filter off.
    oracle_text: String,
    /// Use the offline desktop quick-search ranking with typo tolerance for a collection or deck query.
    /// Relevance ranks first; the requested sort breaks ties.
    fuzzy: bool,
    scope: Scope,
    rarity: Option<Rarity>,
    /// Only catalog-confirmed physical tokens. Use instead of a rarity.
    tokens_only: bool,
    card_type: TypeFilter,
    /// Saved subtype, keyword, mana value, power and toughness filters.
    properties: CardProperties,
    /// Single colors include multicolor cards of that color. Uses card colors, not color identity.
    color: ColorFilter,
    /// Exact faction name, case-insensitive, including local overrides.
    faction: Option<String>,
    /// Magic worlds, all crossovers, one known franchise, or unknown. Offline, by printing.
    universe: UniverseFilter,
    /// Only cards without a faction. Cannot be combined with a faction name.
    no_faction: bool,
    /// Exact artist name, case-insensitive, including face-specific credits.
    artist: Option<String>,
    /// Exact saved printing release year. Requires collection: true or a deck.
    release_year: Option<u16>,
    /// Case-insensitive storage location substring. Requires collection: true or a deck.
    storage_location: Option<String>,
    /// Actual owned-copy language code or custom label. Includes only matching
    /// owned copies, independently of the languages available in the catalog.
    language: Option<String>,
    /// Include only owned Foil and Etched copies, excluding nonfoil and unowned finishes.
    foils_only: bool,
    /// Optional order: default, name, year_asc, year_desc, quantity_asc, quantity_desc, price_asc or price_desc.
    /// Non-default values require collection: true or a deck. Unknown values sort last.
    sort: GallerySort,
    /// Skip this many result rows.
    offset: usize,
    #[schemars(range(min = 1, max = MAX_PAGE))]
    limit: usize,
}

impl Default for SearchCards {
    fn default() -> Self {
        Self {
            collection: false,
            deck: None,
            set: None,
            query: String::new(),
            oracle_text: String::new(),
            fuzzy: false,
            scope: Scope::All,
            rarity: None,
            tokens_only: false,
            card_type: TypeFilter::Any,
            properties: CardProperties::default(),
            color: ColorFilter::Any,
            faction: None,
            universe: UniverseFilter::Any,
            no_faction: false,
            artist: None,
            release_year: None,
            storage_location: None,
            language: None,
            foils_only: false,
            sort: GallerySort::Default,
            offset: 0,
            limit: 20,
        }
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SetStorageLocation {
    /// Set code from a collection search result. Empty for an unknown set.
    set: String,
    /// Exact variant from an owned collection search result.
    position: DeckPosition,
    /// Free-text storage location, or null/empty to clear.
    storage_location: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct FindPrintings {
    /// Plain card name, not a Scryfall query.
    #[schemars(length(min = 2, max = 160))]
    name: String,
    /// Page to fetch when the previous page reports more printings.
    #[serde(default = "first_page")]
    #[schemars(range(min = 1))]
    page: u32,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ListRelatedCards {
    /// Set code from search_cards.
    set: String,
    /// Collector number from search_cards.
    collector_number: String,
    /// Owned finish from search_cards.
    finish: ManualFinish,
    /// Optional actual owned language of the source copy, from search_cards.
    language: Option<String>,
}

fn first_page() -> u32 {
    1
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct AddPrinting {
    /// Optional deck name. All added positions join this deck. Creates it if absent.
    deck: Option<String>,
    /// Optional storage location for this variant. Omit or leave blank to keep its saved location.
    storage_location: Option<String>,
    /// New UUID for adding this row. Reuse it with unchanged input on retry.
    batch_id: Uuid,
    /// Set code from the chosen result in find_printings.
    set: String,
    /// Printing ID, actual copy language, finish, and quantity.
    entry: Entry,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct RefreshCardPrice {
    /// Set code from search_cards.
    set: String,
    /// Cached paper printing ID from search_cards.
    printing_id: String,
    /// Finish to quote: nonfoil, foil, or etched (Scryfall only).
    finish: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct AddManualCards {
    /// Optional deck name. All added positions join this deck. Creates it if absent.
    deck: Option<String>,
    /// Reuse this UUID with unchanged entries to retry without adding duplicates.
    batch_id: Uuid,
    /// Reviewed cards. A batch can include cards from different sets.
    #[schemars(length(min = 1, max = MAX_BATCH))]
    entries: Vec<ManualCard>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ImportCollectionCsv {
    /// Reuse this UUID with identical CSV text to retry without adding copies again.
    batch_id: Uuid,
    /// UTF-8 Sleeveleaf collection CSV content, not a local file path.
    csv: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct AddCards {
    /// Optional deck name. All added positions join this deck. Creates it if absent.
    deck: Option<String>,
    /// A new UUID for this addition. Reuse it with the same entries if retrying.
    batch_id: Uuid,
    /// The one cached set these printings belong to, as returned by search_cards.
    set: String,
    /// Use printing IDs and supported finishes returned by search_cards.
    #[schemars(length(min = 1, max = MAX_BATCH))]
    entries: Vec<Entry>,
}

#[derive(serde::Serialize)]
struct DeckList<'a> {
    decks: Vec<decks::DeckSummary<'a>>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CreateDeck {
    /// Display name. An existing name is returned without creating a duplicate.
    name: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct EditDeck {
    /// Stable deck ID returned by list_decks or create_deck.
    deck_id: Uuid,
    /// Rename or delete a deck, or attach/detach exact owned inventory positions.
    edit: DeckEdit,
}

#[cfg(test)]
type ProductLookup = fn(&Printing) -> Result<Option<u64>>;

struct Mcp {
    db: PathBuf,
    router: ToolRouter<Self>,
    #[cfg(test)]
    product_lookup: Option<ProductLookup>,
    #[cfg(test)]
    catalog_lookup: Option<numbered::CatalogLookup>,
}

#[tool_handler(router = self.router)]
impl ServerHandler for Mcp {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("sleeveleaf", env!("CARGO_PKG_VERSION")))
            .with_instructions(
                "For owned cards across sets, call search_cards with collection: true. \
                 Use list_sets to discover sets with owned cards by name or code. \
                 For a cached set checklist, pass set and leave collection false. \
                 Use list_related_cards to find other printings and linked cards you own. \
                 For photos of binder pages, read each visible card's set, collector number, actual language and finish. \
                 Ask about uncertain cards and the storage location before saving. Call organize_cards_by_number \
                 with the location and all confirmed rows, using reconcile for copies already in the collection \
                 or of unknown inventory status, and add only for explicitly new copies. Use manual_entries for \
                 confirmed cards without a catalog match. Report each row's location, copies added, total owned, and card_url. \
                 For other photos or stacks with readable set codes and collector numbers, use \
                 add_cards_by_number with the actual language, finish and quantity. Sleeveleaf \
                 resolves the whole batch. Put confirmed cards without a catalog match in \
                 manual_entries within the same call. Use preview: true only to review without adding. \
                 Use find_printings and add_printing for lookup by name when identifiers \
                 are unavailable. \
                 Use add_cards for a batch of cached printings from one set, or \
                 add_manual_cards offline without a catalog match. \
                 Confirm uncertain printing, language, finish, or quantity before saving. \
                 Retry an addition with the same batch_id and unchanged arguments.",
            )
    }
}

#[tool_router]
impl Mcp {
    fn new(db: PathBuf) -> Self {
        Self {
            db,
            router: Self::tool_router(),
            #[cfg(test)]
            product_lookup: None,
            #[cfg(test)]
            catalog_lookup: None,
        }
    }

    #[tool(
        description = "List sets with owned cards. Filter by set name or code and by universe (magic, crossovers, unknown, or a franchise such as star_trek), or sort by release year or saved total value. A set matches if it contains an owned printing in that universe. Includes full-set owned estimates and local album links without loading new sets or refreshing prices.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn list_sets(&self, Parameters(input): Parameters<ListSets>) -> CallToolResult {
        match self.db.try_exists() {
            Ok(false) => CallToolResult::structured(json!({ "sets": [] })),
            Ok(true) => {
                self.with_store(false, move |db| {
                    let (sets, copies) = db.collection_snapshot()?;
                    let owned_ids: HashSet<_> = copies
                        .iter()
                        .filter(|entry| entry.quantity > 0)
                        .map(|entry| entry.printing_id.as_str())
                        .collect();
                    let catalogs: Vec<_> = sets
                        .iter()
                        .map(|set| &set.catalog)
                        .filter(|catalog| {
                            !catalog.code.is_empty()
                                && catalog.matches_set_query(&input.query)
                                && catalog.printings.iter().any(|p| {
                                    owned_ids.contains(p.id.as_str()) && input.universe.accepts(p)
                                })
                        })
                        .collect();
                    let prices = db.prices_for_printings(
                        db.price_source()?,
                        catalogs
                            .iter()
                            .flat_map(|catalog| &catalog.printings)
                            .filter(|p| owned_ids.contains(p.id.as_str())),
                    )?;
                    let mut totals = prices.totals_by_set(catalogs.iter().copied(), &copies);
                    let mut rows: Vec<_> = catalogs
                        .into_iter()
                        .map(|catalog| {
                            (
                                catalog,
                                totals.remove(catalog.code.as_str()).unwrap_or_default(),
                            )
                        })
                        .collect();
                    // The collection snapshot is already ordered by name and code.
                    match input.sort {
                        Some(ListSetSort::ReleaseYear(sort)) => {
                            rows.sort_by_key(|(catalog, _)| sort.key(catalog.release_year));
                        }
                        Some(ListSetSort::Value(sort)) => {
                            rows.sort_by(|(_, a), (_, b)| sort.compare(a, b));
                        }
                        None => {}
                    }
                    let rows: Vec<_> = rows
                        .into_iter()
                        .map(|(catalog, total)| {
                            json!({
                                "set": catalog.code,
                                "set_name": catalog.name,
                                "release_year": catalog.release_year,
                                "set_url": DeepLink::set_url(&catalog.code),
                                "estimate": prices.estimate(total),
                            })
                        })
                        .collect();
                    Ok(json!({ "sets": rows }))
                })
                .await
            }
            Err(error) => tool_error(error.into()),
        }
    }

    #[tool(
        description = "List saved decks, including empty decks, with IDs, sets, copy counts by type, rarity and color, and a saved estimate in the configured price source's currency when priced.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn list_decks(&self) -> CallToolResult {
        match self.db.try_exists() {
            Ok(false) => CallToolResult::structured(json!({ "decks": [] })),
            Ok(true) => {
                self.with_store(false, |db| {
                    let decks = db.decks()?;
                    let sets = db.sets()?;
                    let owned: HashSet<_> = decks
                        .iter()
                        .flat_map(|deck| {
                            deck.entries.iter().map(|entry| entry.printing_id.as_str())
                        })
                        .collect();
                    let printings = sets
                        .iter()
                        .flat_map(|set| &set.catalog.printings)
                        .filter(|printing| owned.contains(printing.id.as_str()));
                    let prices = db.prices_for_printings(db.price_source()?, printings)?;
                    let summaries =
                        decks::summaries(&decks, sets.iter().map(|s| &s.catalog), &prices)
                            .collect::<Vec<_>>();
                    Ok(serde_json::to_value(DeckList { decks: summaries })?)
                })
                .await
            }
            Err(error) => tool_error(error.into()),
        }
    }

    #[tool(
        description = "Create an empty deck, or return the existing deck with that exact name, case-insensitively.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn create_deck(&self, Parameters(input): Parameters<CreateDeck>) -> CallToolResult {
        self.with_writable_collection(move |db| {
            Ok(serde_json::to_value(db.create_deck(&input.name)?)?)
        })
        .await
    }

    #[tool(
        description = "Rename or delete a deck, or attach/detach owned positions by printing ID, actual language and finish. Never changes inventory quantities.",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            open_world_hint = false
        )
    )]
    async fn edit_deck(&self, Parameters(input): Parameters<EditDeck>) -> CallToolResult {
        self.with_store(true, move |db| {
            db.edit_deck(input.deck_id, &input.edit)?;
            Ok(json!({ "deck_id": input.deck_id, "status": "updated" }))
        })
        .await
    }

    #[tool(
        title = "Search the collection or a saved set",
        description = "Use collection: true for owned cards across all sets, or deck to search a named deck. By default it searches one cached set and can include cards you do not own. Use fuzzy: true with a collection or deck for typo-tolerant offline ranking. Use oracle_text for an offline phrase filter on cached English rules, including individual faces. Owned gallery results are split by actual copy language and finish and can sort by latest addition, printing release year, name, copy count or saved unit price. Combine search, set, rarity or tokens_only, type, color, faction, universe, exact artist name, actual owned-copy language and foils_only (owned Foil and Etched). Use release_year for an exact year and storage_location for a location substring in a collection or deck. Set universe to magic for confirmed Magic worlds or crossovers for any known crossover. Returns printing IDs, owned copies, and local Sleeveleaf links. Use card_url on an owned gallery row to open its exact language and finish.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn search_cards(&self, Parameters(input): Parameters<SearchCards>) -> CallToolResult {
        self.with_store(false, move |db| db.read_snapshot(|db| search(db, input)))
            .await
    }

    #[tool(
        title = "List related cards in the collection",
        description = "For an owned card finish (and optionally language), find the other owned languages and finishes of the same set and collector number. Separately, find other printings and explicit Scryfall links such as tokens and meld cards across your collection. Uses only local data and returns Sleeveleaf detail links.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn list_related_cards(
        &self,
        Parameters(input): Parameters<ListRelatedCards>,
    ) -> CallToolResult {
        self.with_store(false, move |db| list_related(db, input))
            .await
    }

    #[tool(
        title = "Look up exact card versions online",
        description = "Look up physical card printings by name on Scryfall without changing the collection. Use the set, collector number, language, supported finishes, known release year and image URL to select the exact version before calling add_printing with the chosen printing ID. Includes cached quotes when price sync is enabled.",
        annotations(read_only_hint = true, open_world_hint = true)
    )]
    async fn find_printings(&self, Parameters(input): Parameters<FindPrintings>) -> CallToolResult {
        match sources::find_printings(&input.name, input.page).await {
            Ok(result) => {
                let path = self.db.clone();
                let printings: Vec<_> = result
                    .cards
                    .iter()
                    .map(|card| card.printing.clone())
                    .collect();
                let prices = tokio::task::spawn_blocking(move || {
                    let db = Store::open_existing(&path, false).ok()?;
                    let source = db.price_source().ok()?;
                    db.price_sync_active(source)
                        .ok()?
                        .then(|| db.prices_for_printings(source, &printings).ok())
                        .flatten()
                })
                .await
                .ok()
                .flatten();
                CallToolResult::structured(printing_results(input.page, result, prices.as_ref()))
            }
            Err(error) => tool_error(error),
        }
    }

    #[tool(
        title = "Add one exact printing",
        description = "Save copies of one reviewed printing from find_printings without downloading its full set. Optionally save a storage location and attach the variant to a deck in the same operation. Verifies an uncached printing on Scryfall and may resolve a missing Cardmarket ID when Cardmarket sync is enabled. A failed price lookup never blocks the addition. Reuse the same batch ID and input on retry.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    async fn add_printing(&self, Parameters(input): Parameters<AddPrinting>) -> CallToolResult {
        match self.add_reviewed_printing(input).await {
            Ok(output) => CallToolResult::structured(output),
            Err(error) => tool_error(error),
        }
    }

    #[tool(
        title = "Get a saved price for a finish",
        description = "Return the selected finish's dated quote from the saved snapshot for a cached paper printing when price sync is enabled. May fill a missing Cardmarket ID when using Cardmarket. Never downloads a new price guide, adds copies, or changes settings.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    async fn refresh_card_price(
        &self,
        Parameters(input): Parameters<RefreshCardPrice>,
    ) -> CallToolResult {
        match self.refresh_cached_card_price(input).await {
            Ok(output) => CallToolResult::structured(output),
            Err(error) => tool_error(error),
        }
    }

    #[tool(
        title = "Add cards without a catalog match",
        description = "Add reviewed paper cards offline without a catalog match. No Scryfall ID or loaded set is required. Leave unknown set codes and collector numbers unset. All entries across sets are saved together, or none is saved.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn add_manual_cards(
        &self,
        Parameters(input): Parameters<AddManualCards>,
    ) -> CallToolResult {
        self.with_writable_collection(move |db| {
            let receipt = db.add_manual_cards_to(
                input.batch_id,
                &input.entries,
                input.deck.as_deref().map(DeckTarget::Name),
            )?;
            Ok(receipt_json(input.batch_id, receipt))
        })
        .await
    }

    #[tool(
        description = "Add reviewed paper copies offline from inline Sleeveleaf CSV. Required columns: name, language, finish (nonfoil, foil, or etched), quantity. Optional columns: set, set_name, collector_number, scryfall_id. All rows are added in one transaction. Reuse the same batch ID on retry.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn import_collection_csv(
        &self,
        Parameters(input): Parameters<ImportCollectionCsv>,
    ) -> CallToolResult {
        self.with_writable_collection(move |db| {
            let csv = CollectionCsv::parse(input.csv.as_bytes())?;
            let counts = csv.counts();
            let receipt = db.import_collection_csv(input.batch_id, &csv)?;
            Ok(json!({
                "batch_id": input.batch_id,
                "status": receipt_status(receipt),
                "positions": counts.positions,
                "copies": counts.copies,
            }))
        })
        .await
    }

    #[tool(
        title = "Add a batch from a saved set",
        description = "Save a reviewed batch of printings from one cached set without going online. Use printing IDs already saved locally and returned by search_cards. The whole batch succeeds or none is added. Reuse the same batch ID and input on retry.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn add_cards(&self, Parameters(input): Parameters<AddCards>) -> CallToolResult {
        self.with_store(true, move |db| {
            let catalog = set_catalog(db, Some(&input.set))?;
            let batch = Batch {
                id: input.batch_id,
                set: input.set,
                entries: input.entries,
            };
            let receipt = db.apply_album_batch_to(
                &catalog,
                batch,
                input.deck.as_deref().map(DeckTarget::Name),
            )?;
            Ok(receipt_json(input.batch_id, receipt))
        })
        .await
    }

    #[tool(
        description = "Add one atomic batch across sets by set code, collector number, actual language, finish and quantity. Uses the local catalog first. For a confirmed token without an exact localization, can use a unique English reference while preserving the owned language. Put confirmed cards without a catalog match in optional manual_entries in the same call. An added receipt includes rarity, is_token and saved unit_price for numbered positions, plus an estimate for added copies with price coverage. Use preview: true to resolve without adding. If any row needs review, no copies are added. Retry with the same batch ID and unchanged input.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    async fn add_cards_by_number(
        &self,
        Parameters(input): Parameters<AddCardsByNumber>,
    ) -> CallToolResult {
        match self.add_numbered(input).await {
            Ok(result) => CallToolResult::structured(result),
            Err(error) => tool_error(error),
        }
    }

    #[tool(
        title = "Organize cards from binder pages",
        description = "Save a free-text storage location for exact card variants read by the agent from photos. Each row has a card and an optional mode. Reconcile (default) adds only copies missing from the collection. Add counts explicitly new copies. Sum repeated sightings before reconciling. Use preview to review, then save atomically with a new batch_id. Retry the same batch ID and input. Unresolved rows block the whole save.",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    async fn organize_cards_by_number(
        &self,
        Parameters(input): Parameters<OrganizeByNumber>,
    ) -> CallToolResult {
        match self.organize_numbered(input).await {
            Ok(result) => CallToolResult::structured(result),
            Err(error) => tool_error(error),
        }
    }

    #[tool(
        title = "Set or clear a card's storage location",
        description = "Set one free-text storage location shared by all owned copies of a printing's collector number, actual language and finish. Use an owned result from search_cards. Pass null to clear.",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn set_storage_location(
        &self,
        Parameters(input): Parameters<SetStorageLocation>,
    ) -> CallToolResult {
        self.with_store(true, move |db| {
            let position = input.position;
            let location = input
                .storage_location
                .as_deref()
                .map(crate::store::storage::parse_location)
                .transpose()?
                .flatten();
            db.set_storage_location(
                &input.set,
                &position.printing_id,
                &position.language,
                &position.finish,
                location,
            )?;
            Ok(json!({"status": "updated", "storage_location": location}))
        })
        .await
    }

    async fn add_reviewed_printing(&self, input: AddPrinting) -> Result<Value> {
        let path = self.db.clone();
        let code = input.set.trim().to_ascii_lowercase();
        ensure!(!code.is_empty(), "set code required");
        let id = input.entry.printing_id.clone();
        let (cached, prices_on, has_set_year) =
            tokio::task::spawn_blocking(move || -> Result<_> {
                if !path.try_exists()? {
                    return Ok((None, false, false));
                }
                let db = Store::open_existing(&path, false)?;
                let set = db.set_catalog(&code)?;
                let has_set_year = set
                    .as_ref()
                    .is_some_and(|s| s.catalog.release_year.is_some());
                let cached = set.and_then(|set| {
                    set.catalog
                        .printing(&id)
                        .cloned()
                        .map(|printing| CardMatch {
                            set_name: set.catalog.name,
                            printing,
                        })
                });
                Ok((
                    cached,
                    db.price_sync_active(PriceSource::Cardmarket)?,
                    has_set_year,
                ))
            })
            .await??;
        let fetch_year = cached.is_none() && !has_set_year;
        let mut card = match cached {
            Some(card) => card,
            None => {
                sources::find_printing(
                    input
                        .entry
                        .printing_id
                        .parse()
                        .context("invalid printing ID")?,
                )
                .await?
            }
        };
        ensure!(
            card.printing.set.eq_ignore_ascii_case(input.set.trim())
                && card.printing.finishes.contains(&input.entry.finish),
            "wrong set or finish for printing"
        );
        if prices_on && card.printing.marketplace_id.is_none() {
            // Pricing is optional. Offline or failed lookups must not lose copies.
            card.printing.marketplace_id = self.price_product(&card.printing).await.ok().flatten();
        }
        let year = if fetch_year {
            sources::fetch_set_year(&card.printing.set).await
        } else {
            None
        };
        self.write_collection(move |db| {
            let receipt = db.add_printing_at(
                &card,
                input.batch_id,
                input.entry,
                input.deck.as_deref().map(DeckTarget::Name),
                year,
                input.storage_location.as_deref().unwrap_or_default(),
            )?;
            Ok(receipt_json(input.batch_id, receipt))
        })
        .await
    }

    async fn price_product(&self, printing: &Printing) -> Result<Option<u64>> {
        #[cfg(test)]
        if printing.marketplace_id.is_none()
            && let Some(lookup) = self.product_lookup
        {
            return lookup(printing);
        }
        sources::resolve_marketplace_product(printing).await
    }

    async fn refresh_cached_card_price(&self, input: RefreshCardPrice) -> Result<Value> {
        let path = self.db.clone();
        let code = input.set.trim().to_ascii_lowercase();
        let id = input.printing_id;
        let (printing, source, prices_on) = tokio::task::spawn_blocking(move || -> Result<_> {
            let db = Store::open_existing(&path, false)?;
            let source = db.price_source()?;
            let catalog = set_catalog(&db, Some(&code))?;
            let printing = catalog.printing(&id).context("printing is not cached")?;
            ensure!(!printing.is_manual(), "manual card has no market printing");
            Ok((printing.clone(), source, db.price_sync_active(source)?))
        })
        .await??;
        ensure!(
            source.supports_finish(&input.finish),
            "unsupported price finish"
        );
        ensure!(
            printing.finishes.contains(&input.finish),
            "finish is not available for printing"
        );
        if !prices_on {
            return Ok(json!({"status": "sync_disabled", (quote_key(source)): null}));
        }
        if source == PriceSource::Scryfall {
            let path = self.db.clone();
            return tokio::task::spawn_blocking(move || {
                let db = Store::open_existing(&path, false)?;
                if !db.price_sync_active(source)? {
                    return Ok(json!({"status": "sync_disabled", (quote_key(source)): null}));
                }
                let prices = db.prices_for_printings(source, [&printing])?;
                let quote = prices.printing_quote(&printing, &input.finish)
                    .map(|(cents, date)| price_quote(source, &input.finish, cents, date));
                Ok(json!({"status": if quote.is_some() { "quoted" } else { "no_quote" }, (quote_key(source)): quote}))
            }).await?;
        }
        let product = self.price_product(&printing).await?;
        self.write_collection(move |db| {
            if !db.price_sync_active(source)? {
                return Ok(json!({"status": "sync_disabled", "cardmarket_trend": null}));
            }
            if let Some(product) = product {
                if printing.marketplace_id.is_none() {
                    db.fill_marketplace_id(&printing.set, &printing.id, product)?;
                }
                let quote = db
                    .saved_quote(product, &input.finish)?
                    .map(|(cents, date)| price_quote(source, &input.finish, cents, &date));
                return Ok(
                    json!({"status": if quote.is_some() { "quoted" } else { "no_quote" },
                    "cardmarket_trend": quote}),
                );
            }
            Ok(json!({"status": "unmatched", "cardmarket_trend": null}))
        })
        .await
    }

    async fn write_collection<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&mut Store) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let path = self.db.clone();
        tokio::task::spawn_blocking(move || {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            operation(&mut Store::open(&path)?.with_addition_source(AdditionSource::Mcp))
        })
        .await?
    }

    async fn with_writable_collection(
        &self,
        operation: impl FnOnce(&mut Store) -> Result<Value> + Send + 'static,
    ) -> CallToolResult {
        match self.write_collection(operation).await {
            Ok(value) => CallToolResult::structured(value),
            Err(error) => tool_error(error),
        }
    }

    async fn with_store(
        &self,
        write: bool,
        operation: impl FnOnce(&mut Store) -> Result<Value> + Send + 'static,
    ) -> CallToolResult {
        let path = self.db.clone();
        let result = tokio::task::spawn_blocking(move || {
            ensure!(path.try_exists()?, NO_SET);
            operation(
                &mut Store::open_existing(&path, write)?.with_addition_source(AdditionSource::Mcp),
            )
        })
        .await;
        match result {
            Ok(Ok(value)) => CallToolResult::structured(value),
            Ok(Err(error)) => tool_error(error),
            Err(_) => CallToolResult::error(vec![ContentBlock::text("Collection task failed")]),
        }
    }
}

fn quote_key(source: PriceSource) -> &'static str {
    match source {
        PriceSource::Cardmarket => "cardmarket_trend",
        PriceSource::Scryfall => "scryfall_usd",
    }
}

fn price_quote(source: PriceSource, finish: &str, cents: i64, date: &str) -> Value {
    json!({"finish": finish, "cents": cents, "currency": source.currency(), "date": date})
}

fn printing_results(page: u32, result: PrintingPage, prices: Option<&SavedPrices>) -> Value {
    let printings: Vec<_> = result
        .cards
        .into_iter()
        .map(|card| {
            let p = card.printing;
            let mut fields = json!({
                "printing_id": p.id, "set": p.set, "set_name": card.set_name,
                "collector_number": p.number, "name": p.name, "printed_name": p.printed_name,
                "language": p.lang, "finishes": p.finishes,
                "rarity": p.rarity, "card_types": p.card_types, "colors": p.colors,
                "is_token": p.token_status(),
                "artists": p.artists, "release_year": p.release_year,
                "image_url": p.image,
                "mana_costs": p.mana_costs,
                "classification": (!p.classification.is_empty()).then_some(&p.classification),
            });
            if let Some(prices) = prices {
                let quotes: Vec<_> = p
                    .finishes
                    .iter()
                    .filter_map(|finish| {
                        prices
                            .printing_quote(&p, finish)
                            .map(|(cents, date)| price_quote(prices.source(), finish, cents, date))
                    })
                    .collect();
                if !quotes.is_empty()
                    && let Some(row) = fields.as_object_mut()
                {
                    row.insert(quote_key(prices.source()).into(), json!(quotes));
                }
            }
            fields
        })
        .collect();
    json!({ "page": page, "has_more": result.has_more, "printings": printings })
}

fn receipt_json(id: Uuid, receipt: Receipt) -> Value {
    json!({ "batch_id": id, "status": receipt_status(receipt) })
}

fn receipt_status(receipt: Receipt) -> &'static str {
    match receipt {
        Receipt::Added => "added",
        Receipt::Duplicate => "duplicate",
    }
}

fn tool_error(error: anyhow::Error) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(format!("{error:#}"))])
}

pub fn run(db: PathBuf) -> Result<()> {
    if db.try_exists()? {
        Store::open(&db)?;
    }
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            Mcp::new(db)
                .serve(rmcp::transport::stdio())
                .await?
                .waiting()
                .await?;
            Ok(())
        })
}

fn set_catalog(db: &Store, code: Option<&str>) -> Result<Catalog> {
    match code {
        Some(code) => db.set_catalog(code)?.map(|set| set.catalog).context(NO_SET),
        None => db.catalog()?.context(NO_SET),
    }
}

fn list_related(db: &Store, input: ListRelatedCards) -> Result<Value> {
    let (sets, copies) = db.collection_snapshot()?;
    let set = input.set.to_ascii_lowercase();
    let language = input
        .language
        .as_deref()
        .map(|language| language_key(language).context("invalid language"))
        .transpose()?;
    let variants = sets
        .iter()
        .find(|saved| saved.catalog.code == set)
        .map(|saved| owned_variants(&saved.catalog, &input.collector_number, &copies))
        .unwrap_or_default();
    if let Some(language) = &language
        && !variants
            .iter()
            .any(|row| row.finish == input.finish && row.language == language)
    {
        return Ok(json!({ "cards": [], "variants": [] }));
    }
    let variants: Vec<_> = other_variants(variants, input.finish, language.as_deref())
        .into_iter()
        .map(|row| {
            json!({
                "language": row.language,
                "finish": row.finish,
                "quantity": row.quantity,
                "card_url": DeepLink::variant_url(&set, &input.collector_number, row.finish, row.language),
            })
        })
        .collect();
    let index = OwnedRelations::new(sets.iter().map(|set| &set.catalog), &copies);
    let cards: Vec<_> = index
        .for_card(&set, &input.collector_number, input.finish)
        .into_iter()
        .flatten()
        .map(|row| {
            let card = row.card;
            let urls: serde_json::Map<String, Value> = card
                .finishes
                .iter()
                .filter_map(|finish| {
                    let url = DeepLink::card_url(&card.set, &card.number, finish.key())?;
                    Some((finish.key().into(), Value::String(url)))
                })
                .collect();
            json!({
                "relation": row.relation,
                "name": card.name,
                "set": card.set,
                "set_name": card.set_name,
                "collector_number": card.number,
                "release_year": card.release_year,
                "card_urls": urls,
            })
        })
        .collect();
    Ok(json!({ "cards": cards, "variants": variants }))
}

fn search(db: &Store, mut input: SearchCards) -> Result<Value> {
    ensure!((1..=MAX_PAGE).contains(&input.limit), "invalid page limit");
    ensure!(
        !input.fuzzy || input.collection || input.deck.is_some(),
        "Fuzzy search requires collection: true or a deck."
    );
    ensure!(
        !input.tokens_only || input.rarity.is_none(),
        "Select tokens_only or a rarity, not both."
    );
    input.properties.validate()?;
    let faction = match (input.faction.as_deref().map(normalize), input.no_faction) {
        (None, false) => FactionFilter::Any,
        (None, true) => FactionFilter::Unassigned,
        (Some(name), false) if !name.is_empty() => FactionFilter::Named(name),
        _ => anyhow::bail!("Provide a nonempty faction name or select no_faction, not both."),
    };
    let filters = Filters {
        scope: input.scope,
        query: if input.fuzzy {
            String::new()
        } else {
            std::mem::take(&mut input.query)
        },
        oracle_text: std::mem::take(&mut input.oracle_text),
        rarity: input.rarity,
        tokens_only: input.tokens_only,
        card_type: input.card_type,
        properties: std::mem::take(&mut input.properties),
        color: input.color,
        faction,
        universe: input.universe,
        artist: input
            .artist
            .as_deref()
            .map(normalize)
            .filter(|key| !key.is_empty()),
        release_year: input.release_year,
        language: input
            .language
            .as_deref()
            .map(|language| language_key(language).context("invalid language"))
            .transpose()?,
        foils_only: input.foils_only,
    };
    if input.collection || input.deck.is_some() {
        ensure!(
            filters.scope != Scope::Missing,
            "Collection search only includes owned cards."
        );
        return search_collection(db, input, filters);
    }
    ensure!(
        input.sort == GallerySort::Default,
        "Gallery sorting requires collection: true or a deck."
    );
    ensure!(
        filters.release_year.is_none(),
        "Filtering by release year requires collection: true or a deck."
    );
    ensure!(
        input.storage_location.is_none(),
        "Filtering by storage location requires collection: true or a deck."
    );
    let catalog = set_catalog(db, input.set.as_deref())?;
    let copies = db.copies()?;
    let overrides = db.faction_labels(&catalog.code)?;
    let oracle = filters.oracle_matches(catalog.printings.iter());
    let owned = album::owned_by_number(
        &catalog,
        copies
            .iter()
            .filter(|e| filters.matches_copy(e) && oracle.contains(&e.printing_id)),
    );
    let matches = filters.cards_with_oracle(&catalog, &owned, &overrides, &oracle);
    let factions = album::factions_by_number(&catalog, &overrides);
    let mut variants = HashMap::<&str, Vec<&Printing>>::new();
    for printing in catalog.printings.iter().filter(|p| oracle.contains(&p.id)) {
        variants.entry(&printing.number).or_default().push(printing);
    }
    let inventory = album::index_inventory(&copies, &filters);
    let cards: Vec<_> = matches
        .iter()
        .skip(input.offset)
        .take(input.limit)
        .map(|p| {
            let printings = variants.get(p.number.as_str()).into_iter().flatten();
            search_row(
                p,
                printings.copied(),
                &inventory,
                factions
                    .get(p.number.as_str())
                    .map_or(&[][..], Vec::as_slice),
                owned.get(&p.number).copied().unwrap_or_default(),
                None,
            )
        })
        .collect();
    let end = input.offset.saturating_add(cards.len());
    Ok(json!({
        "set": catalog.code,
        "set_url": DeepLink::set_url(&catalog.code),
        "set_name": catalog.name,
        "set_release_year": catalog.release_year,
        "total": matches.len(),
        "next_offset": (end < matches.len()).then_some(end),
        "cards": cards,
    }))
}

fn search_collection(db: &Store, input: SearchCards, mut filters: Filters) -> Result<Value> {
    let SearchCards {
        deck,
        set,
        sort,
        fuzzy,
        query,
        storage_location,
        offset,
        limit,
        ..
    } = input;
    let set = set.as_deref();
    filters.scope = Scope::Owned;
    let sets = match set {
        Some(code) => db.set_catalog(code)?.into_iter().collect(),
        None => db.sets()?,
    };
    let deck = deck
        .as_deref()
        .map(|name| db.deck_named(name))
        .transpose()?;
    let copies = match &deck {
        Some(deck) => deck.entries.as_slice(),
        None => &db.copies()?,
    };
    let overrides = db.all_faction_labels()?;
    let inventory = album::index_inventory(copies, &filters);
    let owned_printings = album::OwnedPrintings::new(sets.iter().map(|s| &s.catalog), copies);
    let mut matches = owned_printings.collection_cards(
        sets.iter().map(|s| &s.catalog),
        set,
        &filters,
        copies,
        &db.latest_finish_additions()?,
        &overrides,
    );
    let locations = db.storage_locations()?;
    if let Some(query) = storage_location
        .as_deref()
        .map(normalize)
        .filter(|q| !q.is_empty())
    {
        matches.retain(|row| {
            crate::store::storage::location_matches(
                locations.get(row.printing, row.language, row.finish),
                &query,
            )
        });
    }
    let prices = sort
        .by_price()
        .then(|| {
            db.prices_for_printings(db.price_source()?, matches.iter().map(|row| row.printing))
        })
        .transpose()?;
    sort.apply(&mut matches, |row| {
        prices.as_ref()?.finish_cents(row.printing, row.finish)
    });
    if fuzzy && !query.trim().is_empty() {
        let query = Query::new(&query);
        let keys = CardKey::for_rows(&matches, &owned_printings);
        let mut ranked: Vec<_> = matches
            .into_iter()
            .zip(keys)
            .filter_map(|(row, key)| key?.rank(&query).map(|rank| (rank, row)))
            .collect();
        ranked.sort_by_key(|(rank, _)| *rank);
        matches = ranked.into_iter().map(|(_, row)| row).collect();
    }
    let empty = HashMap::new();
    let mut factions_by_set = HashMap::new();
    let mut oracle_by_set = HashMap::new();
    let cards: Vec<_> = matches
        .iter()
        .skip(offset)
        .take(limit)
        .map(|row| {
            let p = row.printing;
            let catalog = row.catalog;
            let factions = factions_by_set.entry(&catalog.code).or_insert_with(|| {
                album::factions_by_number(catalog, overrides.get(&catalog.code).unwrap_or(&empty))
            });
            let oracle = oracle_by_set
                .entry(&catalog.code)
                .or_insert_with(|| filters.oracle_matches(owned_printings.printings(catalog)));
            let mut result = search_row(
                p,
                catalog.printings.iter().filter(|v| {
                    v.number == p.number
                        && filters.matches_artist(v)
                        && filters.matches_release_year(v)
                        && oracle.contains(&v.id)
                }),
                &inventory,
                factions
                    .get(p.number.as_str())
                    .map_or(&[][..], Vec::as_slice),
                row.quantity,
                Some((row.finish, row.language)),
            );
            if let Some(fields) = result.as_object_mut() {
                fields.insert("set".into(), json!(catalog.code));
                fields.insert("set_url".into(), json!(DeepLink::set_url(&catalog.code)));
                fields.insert("set_name".into(), json!(catalog.name));
                fields.insert("set_release_year".into(), json!(catalog.release_year));
                fields.insert("release_year".into(), json!(p.release_year));
                fields.insert("last_added_at".into(), json!(row.last_added_at));
                fields.insert("finish".into(), json!(row.finish));
                fields.insert("language".into(), json!(row.language));
                fields.insert("printing_id".into(), json!(p.id));
                fields.insert(
                    "storage_location".into(),
                    json!(locations.get(p, row.language, row.finish)),
                );
                fields.insert("display_name".into(), json!(row.display_name()));
                let url = p.collector_number().and_then(|number| {
                    let finish = ManualFinish::ALL
                        .into_iter()
                        .find(|f| f.key() == row.finish)?;
                    DeepLink::variant_url(&catalog.code, number, finish, row.language)
                });
                fields.insert("card_url".into(), json!(url));
            }
            result
        })
        .collect();
    let end = offset.saturating_add(cards.len());
    let mut result = json!({
        "set": set,
        "total": matches.len(),
        "next_offset": (end < matches.len()).then_some(end),
        "cards": cards,
    });
    if let (Some(deck), Some(fields)) = (deck, result.as_object_mut()) {
        fields.insert("deck".into(), serde_json::to_value(deck.deck)?);
    }
    Ok(result)
}

fn search_row<'a>(
    printing: &Printing,
    variants: impl Iterator<Item = &'a Printing> + Clone,
    inventory: &album::Inventory<'_>,
    factions: &[&str],
    quantity: u32,
    variant: Option<(&str, &str)>,
) -> Value {
    let owned_copies: Vec<_> = variants
        .clone()
        .flat_map(|p| inventory.get(p.id.as_str()).into_iter().flatten())
        .filter(|e| {
            variant.is_none_or(|(finish, language)| e.finish == finish && e.language == language)
        })
        .collect();
    let card_urls: serde_json::Map<String, Value> = owned_copies
        .iter()
        .filter_map(|copy| {
            let url =
                DeepLink::card_url(&printing.set, printing.collector_number()?, &copy.finish)?;
            Some((copy.finish.clone(), Value::String(url)))
        })
        .collect();
    let printings: Vec<_> = variants
        .filter(|p| {
            variant.is_none_or(|(f, _)| {
                p.finishes.iter().any(|key| key == f)
                    || inventory
                        .get(p.id.as_str())
                        .is_some_and(|copies| copies.iter().any(|e| e.finish == f))
            })
        })
        .map(|p| {
            json!({
                "printing_id": p.id,
                "manual": p.is_manual(),
                "language": p.lang,
                "printed_name": p.printed_name,
                "finishes": p.finishes,
                "artists": p.artists,
                "release_year": p.release_year,
                "mana_costs": p.mana_costs,
                "classification": (!p.classification.is_empty()).then_some(&p.classification),
            })
        })
        .collect();
    let (universe, franchise) = match universe::classify(printing) {
        Universe::Magic => ("magic", None),
        Universe::Crossover(franchise) => ("crossover", Some(franchise)),
        Universe::Unknown => ("unknown", None),
    };
    json!({
        "collector_number": printing.collector_number(),
        "name": printing.name,
        "universe": universe,
        "franchise": franchise,
        "rarity": printing.rarity,
        "is_token": printing.token_status(),
        "card_types": printing.card_types,
        "colors": printing.colors,
        "factions": factions,
        "owned_quantity": quantity,
        "owned_copies": owned_copies,
        "card_urls": card_urls,
        "printings": printings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{CardColor, CardType, fixture};
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream};

    struct Client(BufReader<DuplexStream>);

    impl Client {
        async fn write(&mut self, message: Value) -> Result<()> {
            self.0
                .get_mut()
                .write_all(format!("{message}\n").as_bytes())
                .await?;
            Ok(())
        }

        async fn request(&mut self, method: &str, params: Value) -> Result<Value> {
            self.write(json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}))
                .await?;
            let mut line = String::new();
            self.0.read_line(&mut line).await?;
            let reply: Value = serde_json::from_str(&line)?;
            assert_eq!(reply["id"], 1);
            reply
                .get("result")
                .cloned()
                .with_context(|| format!("MCP error: {reply}"))
        }

        async fn call(&mut self, tool: &str, arguments: Value) -> Result<Value> {
            self.request("tools/call", json!({"name": tool, "arguments": arguments}))
                .await
        }
    }

    fn protocol(test: impl AsyncFnOnce(Client, PathBuf) -> Result<()>) -> Result<()> {
        protocol_with_price_lookup(None, test)
    }

    #[test]
    fn automatically_cached_reference_cards_are_searchable_but_not_owned() -> Result<()> {
        protocol(async |mut client, db_path| {
            let mut store = Store::open(&db_path)?;
            let catalog = fixture::catalog();
            let owned = catalog.printing("en-47a").context("fixture printing")?;
            store.add_printing(
                &sources::CardMatch {
                    set_name: catalog.name.clone(),
                    printing: owned.clone(),
                },
                Uuid::new_v4(),
                Entry {
                    printing_id: owned.id.clone(),
                    language: "en".into(),
                    finish: "nonfoil".into(),
                    quantity: 1,
                },
            )?;
            assert!(store.complete_owned_set(catalog)?);
            for (collection, expected) in [(false, 1), (true, 0)] {
                let result = client
                    .call(
                        "search_cards",
                        json!({"collection": collection, "set": "demo", "query": "122"}),
                    )
                    .await?;
                assert_eq!(result["structuredContent"]["total"], expected, "{result}");
            }
            Ok(())
        })
    }

    #[test]
    fn scoped_owned_search_does_not_read_other_catalogs() -> Result<()> {
        protocol(async |mut client, db_path| {
            let mut store = Store::open(&db_path)?;
            let saved = fixture::catalog();
            store.cache_full_set(saved.clone())?;
            store.apply(
                &saved,
                &Batch {
                    id: Uuid::new_v4(),
                    set: saved.code.clone(),
                    entries: vec![Entry {
                        printing_id: "en-47a".into(),
                        language: "en".into(),
                        finish: "nonfoil".into(),
                        quantity: 1,
                    }],
                },
            )?;
            // A set-filtered query must not load even an unreadable unrelated
            // cached set. A full collection search still reads both sets.
            rusqlite::Connection::open(&db_path)?.execute(
                "INSERT INTO set_catalogs(code, body, complete) VALUES ('other', 'invalid', 1)",
                [],
            )?;

            for (set, total) in [("demo", 1), ("unknown", 0)] {
                let result = client
                    .call("search_cards", json!({"collection": true, "set": set}))
                    .await?;
                assert_eq!(result["structuredContent"]["total"], total, "{result}");
            }
            let full = client
                .call("search_cards", json!({"collection": true}))
                .await?;
            assert_eq!(full["isError"], true, "{full}");
            Ok(())
        })
    }

    #[test]
    fn client_guidance_distinguishes_collection_search_and_adding_modes() -> Result<()> {
        let instructions = Mcp::new(PathBuf::new())
            .get_info()
            .instructions
            .context("MCP clients should receive server-wide guidance")?;
        assert!(instructions.contains("collection: true"));
        assert!(instructions.contains("add_printing"));
        assert!(instructions.contains("add_cards"));

        protocol(async |mut client, _| {
            let listing = client.request("tools/list", json!({})).await?;
            let tools = listing["tools"].as_array().context("MCP tool list")?;
            for (name, guidance) in [
                ("search_cards", "By default it searches one cached set"),
                ("add_printing", "from find_printings"),
                ("add_cards", "one cached set"),
                ("add_manual_cards", "without a catalog match"),
            ] {
                let description = tools
                    .iter()
                    .find(|tool| tool["name"] == name)
                    .and_then(|tool| tool["description"].as_str())
                    .with_context(|| format!("{name} description"))?;
                assert!(description.contains(guidance), "{name}: {description}");
            }
            Ok(())
        })
    }

    #[test]
    fn successful_mcp_additions_each_appear_once_in_desktop_activity() -> Result<()> {
        protocol(async |mut client, path| {
            let store = Store::open(&path)?;
            let mut writer = Store::open(&path)?;
            writer.cache_full_set(fixture::catalog())?;
            let printing = json!({
                "printing_id": "en-122", "language": "en", "finish": "nonfoil", "quantity": 2
            });
            let manual = json!({
                "name": "Paper Fox", "language": "fr", "finish": "foil", "quantity": 1
            });
            let numbered = json!({
                "set": "demo", "collector_number": "47a", "language": "de",
                "finish": "foil", "quantity": 4
            });
            let preview = client.call("add_cards_by_number", json!({
                "preview": true, "entries": [numbered.clone()], "manual_entries": [manual.clone()]
            })).await?;
            assert_eq!(preview["structuredContent"]["status"], "preview");
            assert!(store.inventory_activity(10)?.is_empty());

            let calls = [
                (
                    "add_printing",
                    json!({"batch_id": Uuid::new_v4(), "set": "demo", "entry": printing.clone()}),
                ),
                (
                    "add_cards",
                    json!({"batch_id": Uuid::new_v4(), "set": "demo", "entries": [printing]}),
                ),
                (
                    "add_manual_cards",
                    json!({"batch_id": Uuid::new_v4(), "entries": [manual.clone()]}),
                ),
                (
                    "add_cards_by_number",
                    json!({
                        "batch_id": Uuid::new_v4(), "entries": [numbered], "manual_entries": [manual]
                    }),
                ),
                (
                    "import_collection_csv",
                    json!({
                        "batch_id": Uuid::new_v4(), "csv": "name,language,finish,quantity\nExample,en,foil,3\n"
                    }),
                ),
            ];
            for (tool, args) in calls {
                let saved = client.call(tool, args.clone()).await?;
                assert_eq!(
                    saved["structuredContent"]["status"], "added",
                    "{tool}: {saved}"
                );
                let retried = client.call(tool, args).await?;
                assert_eq!(
                    retried["structuredContent"]["status"], "duplicate",
                    "{tool}: {retried}"
                );
            }
            let history = store.inventory_activity(10)?;
            assert_eq!(
                history
                    .iter()
                    .map(|b| (b.source, b.positions, b.copies))
                    .collect::<Vec<_>>(),
                [
                    (AdditionSource::McpCsv, 1, 3),
                    (AdditionSource::Mcp, 2, 5),
                    (AdditionSource::Mcp, 1, 1),
                    (AdditionSource::Mcp, 1, 2),
                    (AdditionSource::Mcp, 1, 2),
                ]
            );
            Ok(())
        })
    }

    #[test]
    fn csv_tool_is_retry_safe_and_never_partially_adds_invalid_rows() -> Result<()> {
        protocol(async |mut client, path| {
            let arguments = json!({
                "batch_id": Uuid::new_v4(),
                "csv": "name,language,finish,quantity\nExample,en,foil,2\n"
            });
            let first = client
                .call("import_collection_csv", arguments.clone())
                .await?;
            assert_eq!(first["structuredContent"]["status"], "added");
            assert_eq!(first["structuredContent"]["copies"], 2);
            let retry = client.call("import_collection_csv", arguments).await?;
            assert_eq!(retry["structuredContent"]["status"], "duplicate");
            let invalid = client
                .call(
                    "import_collection_csv",
                    json!({
                        "batch_id": Uuid::new_v4(),
                        "csv": "name,language,finish,quantity\nExample,en,foil,3\nOther,en,foil,0\n"
                    }),
                )
                .await?;
            assert_eq!(invalid["isError"], true);
            let inventory = Store::open_existing(&path, false)?.copies()?;
            assert_eq!(inventory.len(), 1);
            assert_eq!(inventory.first().map(|entry| entry.quantity), Some(2));
            Ok(())
        })
    }

    fn protocol_with_price_lookup(
        lookup: Option<ProductLookup>,
        test: impl AsyncFnOnce(Client, PathBuf) -> Result<()>,
    ) -> Result<()> {
        protocol_with_lookups(lookup, None, test)
    }

    fn protocol_with_lookups(
        lookup: Option<ProductLookup>,
        catalog_lookup: Option<numbered::CatalogLookup>,
        test: impl AsyncFnOnce(Client, PathBuf) -> Result<()>,
    ) -> Result<()> {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(async {
                // This covers the full scenario, including multiple SQLite commits
                // on a shared CI runner.
                tokio::time::timeout(std::time::Duration::from_secs(60), async {
                    let temp = tempfile::tempdir()?;
                    let path = temp.path().join("collection.sqlite3");
                    let (client_io, server_io) = tokio::io::duplex(8192);
                    let mut mcp = Mcp::new(path.clone());
                    mcp.product_lookup = lookup;
                    mcp.catalog_lookup = catalog_lookup;
                    let server = tokio::spawn(mcp.serve(server_io));
                    let mut client = Client(BufReader::new(client_io));
                    let hello = client
                        .request(
                            "initialize",
                            json!({
                                "protocolVersion": "2025-11-25",
                                "capabilities": {},
                                "clientInfo": {"name": "sleeveleaf-test", "version": "1"}
                            }),
                        )
                        .await?;
                    assert_eq!(hello["serverInfo"]["name"], "sleeveleaf");
                    client
                        .write(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
                        .await?;
                    let server = server.await??;
                    test(client, path).await?;
                    server.waiting().await?;
                    Ok(())
                })
                .await
                .context("MCP protocol test exceeded its deadline")?
            })
    }

    #[test]
    fn binder_organize_reconciles_then_adds_and_preserves_a_later_move_on_retry() -> Result<()> {
        protocol(async |mut client, path| {
            let mut store = Store::open(&path)?;
            let catalog = fixture::catalog();
            store.cache_full_set(catalog.clone())?;
            let entry = |id: &str, language: &str, finish: &str, quantity| Entry {
                printing_id: id.into(),
                language: language.into(),
                finish: finish.into(),
                quantity,
            };
            store.apply_album_batch_to(
                &catalog,
                Batch {
                    id: Uuid::new_v4(),
                    set: "demo".into(),
                    entries: vec![
                        entry("en-47a", "en", "nonfoil", 2),
                        entry("de-47a", "de", "nonfoil", 2),
                        entry("en-47a", "en", "foil", 1),
                    ],
                },
                Some(DeckTarget::Name("Travel")),
            )?;
            let date = store.latest_finish_additions()?["de-47a"]["nonfoil"]["de"];
            let row = |number, language, finish, quantity, mode| {
                json!({
                    "card": {"set":"demo", "collector_number":number,"language":language,"finish":finish,"quantity":quantity}, "mode":mode
                })
            };
            let batch_id = Uuid::new_v4();
            let payload = json!({
                "batch_id": batch_id, "storage_location":"Blue Binder, page 4",
                "entries":[row("47a","en","nonfoil",1,"reconcile"), row("047a","en","nonfoil",2,"reconcile"),
                    row("47a","en","nonfoil",1,"add"), row("47a","de","nonfoil",1,"reconcile"),
                    row("122","en","foil",1,"reconcile")],
                "manual_entries":[{"card":{"name":"Unknown Example","language":"en","finish":"nonfoil","quantity":1}}]
            });
            let mut preview = payload.clone();
            preview["preview"] = json!(true);
            let result = client.call("organize_cards_by_number", preview).await?;
            let result = &result["structuredContent"];
            assert_eq!(result["copies_to_add"], 4, "{result}");
            assert_eq!(result["copies_added"], 0);
            assert_eq!(result["positions"][0]["owned_quantity"], 4);
            assert_eq!(store.inventory_activity(10)?.len(), 1);
            let mut invalid = payload.clone();
            invalid["entries"]
                .as_array_mut()
                .context("entries")?
                .push(row("999", "en", "nonfoil", 1, "reconcile"));
            let result = client.call("organize_cards_by_number", invalid).await?;
            assert_eq!(result["structuredContent"]["status"], "needs_review");
            assert!(
                store
                    .storage_locations()?
                    .get(&catalog.printings[0], "en", "nonfoil")
                    .is_none()
            );

            let result = client
                .call("organize_cards_by_number", payload.clone())
                .await?;
            let result = &result["structuredContent"];
            assert_eq!(result["copies_added"], 4, "{result}");
            assert_eq!(result["positions"][0]["copies_added"], 2);
            assert_eq!(result["positions"][1]["owned_quantity"], 2);
            assert_eq!(result["positions"][1]["copies_added"], 0);
            assert!(result["positions"][1]["card_url"].is_string());
            assert_eq!(
                result["positions"][3]["storage_location"],
                "Blue Binder, page 4"
            );
            assert_eq!(store.inventory_activity(10)?[0].copies, 4);
            assert_eq!(
                store.latest_finish_additions()?["de-47a"]["nonfoil"]["de"],
                date
            );

            let found = client
                .call(
                    "search_cards",
                    json!({
                        "deck":"Travel","storage_location":"bINDER","language":"de","query":"47a",
                    }),
                )
                .await?;
            let found = &found["structuredContent"];
            assert_eq!(found["total"], 1);
            assert_eq!(found["cards"][0]["owned_quantity"], 2);
            assert_eq!(found["cards"][0]["storage_location"], "Blue Binder, page 4");
            let found = client
                .call(
                    "search_cards",
                    json!({
                        "collection":true,"storage_location":"binder","foils_only":true,
                    }),
                )
                .await?;
            assert_eq!(found["structuredContent"]["total"], 1);

            let edit = json!({"set":"demo","position":{"printing_id":"de-47a","language":"de","finish":"nonfoil"},"storage_location":"Box Y"});
            let moved = client.call("set_storage_location", edit.clone()).await?;
            assert_eq!(moved["structuredContent"]["storage_location"], "Box Y");
            let retry = client
                .call("organize_cards_by_number", payload.clone())
                .await?;
            assert_eq!(retry["structuredContent"]["status"], "duplicate");
            assert_eq!(
                store
                    .storage_locations()?
                    .get(&catalog.printings[2], "de", "nonfoil"),
                Some("Box Y")
            );
            let mut conflicting = payload;
            conflicting["storage_location"] = json!("Another binder");
            assert_eq!(
                client.call("organize_cards_by_number", conflicting).await?["isError"],
                true
            );
            let mut clear = edit;
            clear["storage_location"] = Value::Null;
            let cleared = client.call("set_storage_location", clear).await?;
            assert_eq!(cleared["structuredContent"]["status"], "updated");
            assert!(
                store
                    .storage_locations()?
                    .get(&catalog.printings[2], "de", "nonfoil")
                    .is_none()
            );
            assert_eq!(store.inventory_activity(10)?.len(), 2);
            Ok(())
        })
    }

    #[test]
    fn numbered_receipt_prices_only_added_copies_and_reports_partial_coverage() -> Result<()> {
        protocol(async |mut client, path| {
            let mut store = Store::open(&path)?;
            store.cache_full_set(fixture::catalog())?;
            let foil = json!({"set":"demo","collector_number":"47a","language":"de","finish":"foil","quantity":2});
            let add = |entries: Value| json!({"batch_id":Uuid::new_v4(), "entries":entries});
            let first = client
                .call("add_cards_by_number", add(json!([foil])))
                .await?;
            let first = &first["structuredContent"];
            assert_eq!(first["status"], "added");
            assert_eq!(first["positions"][0]["rarity"], "rare");
            assert!(first["estimate"].is_null());

            store.save_prices(&sources::PriceSnapshot {
                date: "2026-01-03".into(),
                quotes: vec![sources::Quote {
                    id: 19,
                    finish: "foil",
                    cents: 245,
                }],
            })?;
            let mut payload = add(json!([
                foil, foil,
                {"set":"demo","collector_number":"47a","language":"de","finish":"nonfoil","quantity":1}
            ]));
            payload["manual_entries"] = json!([
                {"name":"Paper Sketch","language":"en","finish":"nonfoil","quantity":2}
            ]);
            let result = client.call("add_cards_by_number", payload).await?;
            let saved = &result["structuredContent"];
            let foil = &saved["positions"][0];
            assert_eq!(foil["owned_quantity"], 6);
            assert_eq!(
                foil["unit_price"],
                json!({
                    "finish":"foil", "cents":245, "currency":"EUR", "date":"2026-01-03"
                })
            );
            assert!(saved["positions"][1]["unit_price"].is_null());
            assert_eq!(
                saved["estimate"],
                json!({
                    "amount":"9.80", "currency":"EUR", "date":"2026-01-03",
                    "priced_copies":4, "total_copies":7
                })
            );
            Ok(())
        })
    }

    #[test]
    fn numbered_receipt_uses_selected_market_and_distinguishes_tokens() -> Result<()> {
        protocol(async |mut client, path| {
            let mut store = Store::open(&path)?;
            let id = Uuid::new_v4();
            let mut catalog = fixture::catalog();
            let card = &mut catalog.printings[0];
            card.id = id.to_string();
            card.finishes.push("etched".into());
            card.rarity = Some(Rarity::Mythic);
            catalog.printings[3].classification.treatment.layout = Some("token".into());
            store.cache_full_set(catalog)?;
            store.save_prices(&sources::PriceSnapshot {
                date: "2026-01-01".into(),
                quotes: vec![sources::Quote {
                    id: 19,
                    finish: "nonfoil",
                    cents: 500,
                }],
            })?;
            store.set_price_source(PriceSource::Scryfall)?;
            store.set_setting("price-sync", "on")?;
            store.finish_usd_sync(
                &sources::UsdSnapshot {
                    date: "2026-01-02".into(),
                    quotes: vec![sources::UsdQuote {
                        id,
                        finish: "etched",
                        cents: 310,
                    }],
                },
                None,
            )?;
            let result = client.call("add_cards_by_number", json!({
                "batch_id":Uuid::new_v4(),
                "entries":[
                    {"set":"demo","collector_number":"47a","language":"en","finish":"etched","quantity":1},
                    {"set":"demo","collector_number":"122","language":"en","finish":"nonfoil","quantity":1}
                ]
            })).await?;
            let saved = &result["structuredContent"];
            assert_eq!(saved["positions"][0]["rarity"], "mythic");
            assert_eq!(
                saved["positions"][0]["unit_price"],
                json!({
                    "finish":"etched","cents":310,"currency":"USD","date":"2026-01-02"
                })
            );
            assert_eq!(saved["positions"][1]["is_token"], true);
            assert!(saved["positions"][1]["unit_price"].is_null());
            assert_eq!(saved["estimate"]["amount"], "3.10");
            Ok(())
        })
    }

    #[test]
    fn numbered_mcp_batch_previews_then_commits_multiple_sets_exactly_once() -> Result<()> {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static FETCHES: AtomicUsize = AtomicUsize::new(0);
        protocol_with_lookups(
            None,
            Some(|set| {
                ensure!(set == "cold", "unexpected catalog fetch for {set}");
                FETCHES.fetch_add(1, Ordering::Relaxed);
                let mut catalog = fixture::catalog();
                catalog.code = set;
                for p in &mut catalog.printings {
                    p.set.clone_from(&catalog.code);
                    p.id = format!("cold-{}", p.id);
                }
                Ok(Some(catalog))
            }),
            async |mut client, path| {
                let mut store = Store::open(&path)?;
                let catalog = fixture::catalog();
                store.cache_full_set(catalog.clone())?;
                store.apply_album_batch(
                    &catalog,
                    Batch {
                        id: Uuid::new_v4(),
                        set: catalog.code.clone(),
                        entries: vec![Entry {
                            printing_id: "en-47a".into(),
                            language: "en".into(),
                            finish: "nonfoil".into(),
                            quantity: 3,
                        }],
                    },
                )?;
                let entries = json!([
                    {"set":"DEMO", "collector_number":"0047A", "language":"en", "finish":"nonfoil", "quantity":1},
                    {"set":"demo", "collector_number":"47a", "language":"EN", "finish":"nonfoil", "quantity":2},
                    {"set":"cold", "collector_number":"47a", "language":"de", "finish":"foil", "quantity":1},
                    {"set":"cold", "collector_number":"122", "language":"en", "finish":"nonfoil", "quantity":1}
                ]);
                let preview = client
                    .call(
                        "add_cards_by_number",
                        json!({"preview": true, "deck": "Photo batch", "entries": entries}),
                    )
                    .await?;
                let preview = &preview["structuredContent"];
                assert_eq!(preview["status"], "preview", "{preview}");
                assert_eq!(preview["copies"], 5);
                assert_eq!(preview["positions"][1]["name"], "Papierlaterne");
                assert!(preview["positions"][1].get("card_url").is_none());
                assert_eq!(store.copies()?.len(), 1);
                assert!(store.decks()?.is_empty());
                assert_eq!(FETCHES.load(Ordering::Relaxed), 1);

                let payload =
                    json!({"batch_id":Uuid::new_v4(), "deck": "Photo batch", "entries": entries});
                let result = client.call("add_cards_by_number", payload.clone()).await?;
                let result = &result["structuredContent"];
                assert_eq!(result["status"], "added", "{result}");
                assert_eq!(result["copies_added"], 5);
                assert_eq!(
                    result["positions"].as_array().context("positions")?.len(),
                    3
                );
                assert_eq!(result["positions"][0]["quantity"], 3);
                assert_eq!(result["positions"][0]["owned_quantity"], 6);
                assert_eq!(
                    result["positions"][1]["card_url"],
                    "sleeveleaf://variant/cold/47a/foil/de"
                );

                let retry = client.call("add_cards_by_number", payload.clone()).await?;
                assert_eq!(retry["structuredContent"]["status"], "duplicate");
                let mut conflict = payload;
                conflict["entries"][0]["quantity"] = json!(2);
                assert_eq!(
                    client.call("add_cards_by_number", conflict).await?["isError"],
                    true
                );
                assert_eq!(FETCHES.load(Ordering::Relaxed), 1);
                let copies = store.copies()?;
                assert_eq!(copies.iter().map(|p| p.quantity).sum::<u32>(), 8);
                assert!(copies.iter().any(|p| p.printing_id == "cold-de-47a"
                    && p.language == "de"
                    && p.finish == "foil"));
                let listed = client
                    .call("search_cards", json!({"deck":"Photo batch"}))
                    .await?;
                assert_eq!(listed["structuredContent"]["total"], 3);
                Ok(())
            },
        )
    }

    #[test]
    fn binder_reconciles_reference_copies_and_adds_to_the_newly_cached_localization() -> Result<()>
    {
        protocol(async |mut client, path| {
            let mut store = Store::open(&path)?;
            let mut catalog = fixture::catalog();
            let token: Printing = serde_json::from_value(json!({
                "id": "coin-en", "set": "demo", "number": "1", "name": "Paper Coin",
                "lang": "en", "finishes": ["nonfoil"],
                "classification": {"treatment": {"layout": "token"}}
            }))?;
            catalog.printings = vec![token.clone()];
            store.cache_full_set(catalog.clone())?;
            let card = json!({
                "set":"demo", "collector_number":"1", "language":"de", "finish":"nonfoil", "quantity":2
            });
            let initial = client
                .call(
                    "organize_cards_by_number",
                    json!({
                        "batch_id": Uuid::new_v4(), "storage_location":"Binder",
                        "entries":[{"card": card}]
                    }),
                )
                .await?;
            assert_eq!(initial["structuredContent"]["copies_added"], 2, "{initial}");
            let mut localized = token;
            localized.id = "coin-de".into();
            localized.lang = "de".into();
            localized.printed_name = Some("Papiermünze".into());
            catalog.printings.push(localized);
            store.cache_full_set(catalog)?;

            let mut new_card = card.clone();
            new_card["quantity"] = json!(1);
            let second = client
                .call(
                    "organize_cards_by_number",
                    json!({
                        "batch_id": Uuid::new_v4(), "storage_location":"Binder",
                        "entries":[{"card": card}, {"card": new_card, "mode":"add"}]
                    }),
                )
                .await?;
            assert_eq!(second["structuredContent"]["copies_added"], 1, "{second}");
            assert_eq!(
                second["structuredContent"]["positions"][0]["owned_quantity"],
                3
            );
            let copies: HashMap<_, _> = store
                .copies()?
                .into_iter()
                .map(|entry| (entry.printing_id, entry.quantity))
                .collect();
            assert_eq!(
                copies,
                HashMap::from([("coin-en".into(), 2), ("coin-de".into(), 1)])
            );
            let search = client
                .call(
                    "search_cards",
                    json!({
                        "collection": true, "language":"de", "storage_location":"binder"
                    }),
                )
                .await?;
            assert_eq!(search["structuredContent"]["total"], 1);
            assert_eq!(
                search["structuredContent"]["cards"][0]["printing_id"],
                "coin-de"
            );
            Ok(())
        })
    }

    #[test]
    fn numbered_mcp_batch_saves_token_references_and_manual_copies_together() -> Result<()> {
        protocol(async |mut client, path| {
            let mut store = Store::open(&path)?;
            let mut catalog = fixture::catalog();
            let token: Printing = serde_json::from_value(json!({
                "id": "coin-en", "set": "demo", "number": "1", "name": "Paper Coin",
                "lang": "en", "finishes": ["nonfoil"],
                "classification": {"treatment": {"layout": "token"}}
            }))?;
            let mut localized = token.clone();
            localized.id = "coin-fr".into();
            localized.lang = "fr".into();
            catalog.printings.extend([token, localized]);
            store.cache_full_set(catalog)?;

            let mut payload = json!({
                "deck": "Photo batch",
                "entries": [
                    {"set":"demo", "collector_number":"47a", "language":"en", "finish":"nonfoil", "quantity":1},
                    {"set":"demo", "collector_number":"1", "language":"de", "finish":"nonfoil", "quantity":2},
                    {"set":"demo", "collector_number":"1", "language":"fr", "finish":"nonfoil", "quantity":1}
                ],
                "manual_entries": [
                    {"name":"Paper Sketch", "set":"sketch", "collector_number":"5", "language":"en", "finish":"nonfoil", "quantity":1}
                ]
            });
            let mut preview = payload.clone();
            preview["preview"] = json!(true);
            let preview = client.call("add_cards_by_number", preview).await?;
            let preview = &preview["structuredContent"];
            assert_eq!(preview["status"], "preview", "{preview}");
            assert_eq!(preview["copies"], 5);
            assert_eq!(preview["positions"][1]["reference_language"], "en");
            assert_eq!(preview["manual_entries"], payload["manual_entries"]);
            assert!(store.copies()?.is_empty());
            assert!(store.decks()?.is_empty());

            payload["batch_id"] = json!(Uuid::new_v4());
            let result = client.call("add_cards_by_number", payload.clone()).await?;
            let result = &result["structuredContent"];
            assert_eq!(result["status"], "added", "{result}");
            assert_eq!(result["copies_added"], 5);
            let token = &result["positions"][1];
            assert_eq!(token["language"], "de");
            assert_eq!(token["reference_language"], "en");
            assert_eq!(token["owned_quantity"], 2);
            assert_eq!(token["card_url"], "sleeveleaf://variant/demo/1/nonfoil/de");
            assert!(result["positions"][2].get("reference_language").is_none());

            let deck = client
                .call("search_cards", json!({"deck":"Photo batch"}))
                .await?;
            let cards = deck["structuredContent"]["cards"]
                .as_array()
                .context("deck cards")?;
            assert_eq!(cards.len(), 4);
            assert!(
                cards
                    .iter()
                    .any(|card| card["display_name"] == "Paper Sketch")
            );
            assert!(cards.iter().any(|card| card["printing_id"] == "coin-fr"));
            let german = client
                .call(
                    "search_cards",
                    json!({
                        "collection": true, "tokens_only": true, "language": "de"
                    }),
                )
                .await?;
            let german = &german["structuredContent"];
            assert_eq!(german["total"], 1);
            assert_eq!(german["cards"][0]["owned_quantity"], 2);

            let retry = client.call("add_cards_by_number", payload.clone()).await?;
            assert_eq!(retry["structuredContent"]["status"], "duplicate");
            payload["manual_entries"][0]["quantity"] = json!(2);
            let conflict = client.call("add_cards_by_number", payload).await?;
            assert_eq!(conflict["isError"], true);
            assert_eq!(
                store
                    .copies()?
                    .iter()
                    .map(|copy| copy.quantity)
                    .sum::<u32>(),
                5
            );
            Ok(())
        })
    }

    #[test]
    fn numbered_mcp_batch_rolls_back_numbered_copies_if_a_manual_write_fails() -> Result<()> {
        protocol(async |mut client, path| {
            let mut store = Store::open(&path)?;
            store.cache_full_set(fixture::catalog())?;
            let mut manual = json!({
                "name":"Paper Sketch", "language":"en", "finish":"nonfoil",
                "quantity":crate::store::MAX_QUANTITY
            });
            let seeded = client
                .call(
                    "add_cards_by_number",
                    json!({
                        "batch_id":Uuid::new_v4(), "entries":[], "manual_entries":[manual]
                    }),
                )
                .await?;
            assert_eq!(seeded["structuredContent"]["status"], "added", "{seeded}");
            let original = store.copies()?;
            assert_eq!(original.len(), 1);
            assert_eq!(original[0].quantity, crate::store::MAX_QUANTITY);

            manual["quantity"] = json!(1);
            let response = client.call("add_cards_by_number", json!({
                "batch_id":Uuid::new_v4(), "deck":"Uncreated",
                "entries":[{"set":"demo", "collector_number":"47a", "language":"en", "finish":"nonfoil", "quantity":1}],
                "manual_entries":[manual]
            })).await?;
            assert_eq!(response["isError"], true, "{response}");
            assert_eq!(store.copies()?, original);
            assert!(store.decks()?.is_empty());
            Ok(())
        })
    }

    #[test]
    fn numbered_mcp_batch_reports_only_problem_rows_without_writing_copies() -> Result<()> {
        protocol_with_lookups(
            None,
            Some(|_| anyhow::bail!("offline")),
            async |mut client, path| {
                let mut store = Store::open(&path)?;
                let mut catalog = fixture::catalog();
                let mut ambiguous = catalog
                    .printing("en-47a")
                    .context("fixture printing")?
                    .clone();
                ambiguous.id = "another-printing".into();
                catalog.printings.push(ambiguous);
                store.cache_full_set(catalog)?;
                let response = client.call("add_cards_by_number", json!({"batch_id":Uuid::new_v4(), "deck":"Uncreated", "entries":[
                {"set":"demo", "collector_number":"122", "language":"en", "finish":"foil", "quantity":1},
                {"set":"demo", "collector_number":"47a", "language":"en", "finish":"foil", "quantity":1},
                {"set":"demo", "collector_number":"47a", "language":"it", "finish":"foil", "quantity":1},
                {"set":"demo", "collector_number":"47a", "language":"ja", "finish":"etched", "quantity":1},
                {"set":"demo", "collector_number":"47", "language":"en", "finish":"foil", "quantity":1},
                {"set":"cold", "collector_number":"122", "language":"en", "finish":"foil", "quantity":1}
            ]})).await?;
                let response = &response["structuredContent"];
                assert_eq!(response["status"], "needs_review", "{response}");
                assert_eq!(response["copies_added"], 0);
                let issues: Vec<_> = response["issues"]
                    .as_array()
                    .context("issue rows")?
                    .iter()
                    .map(|r| (r["row"].as_u64(), r["reason"].as_str()))
                    .collect();
                assert_eq!(
                    issues,
                    vec![
                        (Some(2), Some("ambiguous")),
                        (Some(3), Some("language_not_found")),
                        (Some(4), Some("finish_not_available")),
                        (Some(5), Some("number_not_found")),
                        (Some(6), Some("catalog_unavailable")),
                    ]
                );
                assert!(store.copies()?.is_empty());
                assert!(store.decks()?.is_empty());
                Ok(())
            },
        )
    }

    #[test]
    fn list_sets_filters_owned_sets_by_case_insensitive_name_or_code() -> Result<()> {
        protocol(async |mut client, path| {
            let empty = client.call("list_sets", json!({})).await?;
            assert_eq!(empty["structuredContent"]["sets"], json!([]));
            assert!(!path.exists());

            let mut store = Store::open(&path)?;
            store.cache_full_set(fixture::catalog())?;
            let copies =
                [("grove", "Birch Grove"), ("sky", "Échos in the Sky")].map(|(code, name)| {
                    ManualCard {
                        set: Some(code.into()),
                        set_name: Some(name.into()),
                        name: "Paper Lantern".into(),
                        language: "en".into(),
                        quantity: 1,
                        ..Default::default()
                    }
                });
            store.add_manual_cards(Uuid::new_v4(), &copies)?;

            for (query, expected) in [
                ("", json!(["grove", "sky"])),
                ("  ÉCHOS ", json!(["sky"])),
                (" RoVe ", json!(["grove"])),
                ("demo", json!([])),
            ] {
                let result = client.call("list_sets", json!({ "query": query })).await?;
                let rows = result["structuredContent"]["sets"]
                    .as_array()
                    .with_context(|| format!("set results for {query}: {result}"))?;
                assert_eq!(
                    json!(rows.iter().map(|row| &row["set"]).collect::<Vec<_>>()),
                    expected
                );
                for row in rows {
                    let code = row["set"].as_str().context("set code")?;
                    assert_eq!(row["set_url"], format!("sleeveleaf://set/{code}"));
                }
            }
            assert_eq!(store.copies()?.len(), 2);
            Ok(())
        })
    }

    #[test]
    fn list_sets_filters_by_the_universe_of_owned_printings() -> Result<()> {
        protocol(async |mut client, path| {
            let mut store = Store::open(&path)?;
            let mixed: Catalog = serde_json::from_value(json!({
                "code": "iko", "name": "Paper Monsters", "printings": [
                    {"id": "fox", "set": "iko", "number": "17", "name": "Paper Fox",
                     "lang": "en", "finishes": ["nonfoil"]},
                    {"id": "lizard", "set": "iko", "number": "370", "name": "Paper Lizard",
                     "lang": "en", "finishes": ["nonfoil"]},
                ],
            }))?;
            store.cache_full_set(mixed.clone())?;
            let batch = |id: &str| Batch {
                id: Uuid::new_v4(),
                set: "iko".into(),
                entries: vec![Entry {
                    printing_id: id.into(),
                    language: "en".into(),
                    finish: "nonfoil".into(),
                    quantity: 1,
                }],
            };
            store.apply(&mixed, &batch("lizard"))?;
            let result = client
                .call("list_sets", json!({"universe": "magic"}))
                .await?;
            assert_eq!(result["structuredContent"]["sets"], json!([]));

            store.apply(&mixed, &batch("fox"))?;
            let full = client.call("list_sets", json!({})).await?;
            let full_rows = &full["structuredContent"]["sets"];
            assert_eq!(full_rows[0]["set_url"], "sleeveleaf://set/iko");
            for universe in ["magic", "godzilla", "crossovers"] {
                let result = client
                    .call(
                        "list_sets",
                        json!({
                            "universe": universe, "query": "MONSTERS", "sort": "price_desc",
                        }),
                    )
                    .await?;
                assert_eq!(&result["structuredContent"]["sets"], full_rows);
            }
            let result = client
                .call(
                    "list_sets",
                    json!({
                        "universe": "godzilla", "query": "something else",
                    }),
                )
                .await?;
            assert_eq!(result["structuredContent"]["sets"], json!([]));
            assert_eq!(store.copies()?.len(), 2);
            Ok(())
        })
    }

    #[test]
    fn year_sorts_use_set_and_printing_dates_respectively() -> Result<()> {
        protocol(async |mut client, path| {
            let mut store = Store::open(&path)?;
            for (code, set_year, printing_year) in [
                ("birch", Some(2001), Some(2024)),
                ("cedar", Some(2024), Some(2001)),
                ("aster", None, None),
            ] {
                let catalog: Catalog = serde_json::from_value(json!({
                    "code": code, "name": code, "release_year": set_year, "printings": [{
                        "id": code, "set": code, "number": "1", "name": "Paper Card",
                        "lang": "en", "finishes": ["nonfoil"], "release_year": printing_year,
                    }],
                }))?;
                store.cache_full_set(catalog.clone())?;
                store.apply(
                    &catalog,
                    &Batch {
                        id: Uuid::new_v4(),
                        set: code.into(),
                        entries: vec![Entry {
                            printing_id: code.into(),
                            language: "en".into(),
                            finish: "nonfoil".into(),
                            quantity: 1,
                        }],
                    },
                )?;
            }
            for (sort, first_set, second_set) in [
                ("year_asc", "birch", "cedar"),
                ("year_desc", "cedar", "birch"),
            ] {
                let result = client.call("list_sets", json!({"sort": sort})).await?;
                let sets = &result["structuredContent"]["sets"];
                assert_eq!(sets[0]["set"], first_set);
                assert_eq!(sets[1]["set"], second_set);
                assert_eq!(sets[2]["set"], "aster");
                let result = client
                    .call("search_cards", json!({"collection": true, "sort": sort}))
                    .await?;
                let cards = &result["structuredContent"]["cards"];
                assert_eq!(cards[0]["set"], second_set);
                assert_eq!(cards[1]["set"], first_set);
                assert_eq!(cards[2]["set"], "aster");
                assert_eq!(cards[2].get("release_year"), Some(&Value::Null));
            }
            let result = client
                .call(
                    "search_cards",
                    json!({"collection": true, "release_year": 2001}),
                )
                .await?;
            assert_eq!(result["structuredContent"]["total"], 1);
            let card = &result["structuredContent"]["cards"][0];
            assert_eq!(card["set"], "cedar");
            assert_eq!(card["release_year"], 2001);
            assert_eq!(card["set_release_year"], 2024);
            let result = client
                .call(
                    "search_cards",
                    json!({"collection": true, "release_year": 2001, "set": "birch"}),
                )
                .await?;
            assert_eq!(result["structuredContent"]["total"], 0);
            Ok(())
        })
    }

    #[test]
    fn list_sets_sorts_by_saved_value_and_reports_partial_estimates() -> Result<()> {
        use crate::sources::{UsdQuote, UsdSnapshot};

        protocol(async |mut client, path| {
            let mut store = Store::open(&path)?;
            let zinnia = Uuid::new_v4();
            let birch = Uuid::new_v4();
            for (id, code, name, product, quantity) in [
                (Uuid::new_v4(), "aster", "Aster", 99, 1),
                (birch, "birch", "Birch Grove", 9, 1),
                (zinnia, "zinnia", "Zinnia Grove", 10, 4),
            ] {
                let catalog: Catalog = serde_json::from_value(json!({
                    "code": code, "name": name, "printings": [{
                        "id": id, "set": code, "number": "1", "name": "Paper Card",
                        "lang": "en", "finishes": ["nonfoil", "foil"], "marketplace_id": product,
                    }]
                }))?;
                let entries = [("nonfoil", quantity), ("foil", 1)]
                    .map(|(finish, quantity)| Entry {
                        printing_id: id.to_string(),
                        language: "en".into(),
                        finish: finish.into(),
                        quantity,
                    })
                    .to_vec();
                store.cache_full_set(catalog.clone())?;
                store.apply(
                    &catalog,
                    &crate::catalog::Batch {
                        id: Uuid::new_v4(),
                        set: code.into(),
                        entries,
                    },
                )?;
            }
            store.save_prices(&sources::PriceSnapshot {
                date: "2001-01-01".into(),
                quotes: vec![
                    sources::Quote {
                        id: 9,
                        finish: "nonfoil",
                        cents: 700,
                    },
                    sources::Quote {
                        id: 10,
                        finish: "nonfoil",
                        cents: 250,
                    },
                ],
            })?;
            for (sort, expected) in [
                ("price_asc", json!(["birch", "zinnia", "aster"])),
                ("price_desc", json!(["zinnia", "birch", "aster"])),
            ] {
                let result = client.call("list_sets", json!({"sort": sort})).await?;
                let rows = result["structuredContent"]["sets"]
                    .as_array()
                    .with_context(|| format!("set results for {sort}: {result}"))?;
                assert_eq!(
                    json!(rows.iter().map(|row| &row["set"]).collect::<Vec<_>>()),
                    expected
                );
                assert_eq!(rows[2]["estimate"], Value::Null);
            }
            let priced = client
                .call("list_sets", json!({"sort":"price_desc","query":"zinnia"}))
                .await?;
            assert_eq!(
                priced["structuredContent"]["sets"][0]["estimate"],
                json!({
                    "amount":"10.00","currency":"EUR","date":"2001-01-01",
                    "priced_copies":4,"total_copies":5,
                })
            );

            store.set_price_source(PriceSource::Scryfall)?;
            store.set_setting("price-sync", "on")?;
            store.finish_usd_sync(
                &UsdSnapshot {
                    date: "2001-01-02".into(),
                    quotes: vec![
                        UsdQuote {
                            id: birch,
                            finish: "foil",
                            cents: 500,
                        },
                        UsdQuote {
                            id: zinnia,
                            finish: "foil",
                            cents: 200,
                        },
                    ],
                },
                None,
            )?;
            let result = client
                .call("list_sets", json!({"sort":"price_desc","query":"grove"}))
                .await?;
            let rows = result["structuredContent"]["sets"]
                .as_array()
                .context("USD set estimates")?;
            assert_eq!(rows.len(), 2);
            assert_eq!(rows[0]["set"], "birch");
            assert_eq!(rows[0]["estimate"]["currency"], "USD");
            assert_eq!(rows[1]["set"], "zinnia");
            assert_eq!(rows[1]["estimate"]["amount"], "2.00");
            Ok(())
        })
    }

    #[test]
    fn list_decks_reports_partial_saved_value_without_counting_other_owned_positions() -> Result<()>
    {
        protocol(async |mut client, path| {
            let mut db = Store::open(&path)?;
            let catalog = fixture::catalog();
            db.cache_full_set(catalog.clone())?;
            let entries = [("en", "nonfoil", 2), ("de", "foil", 3)]
                .into_iter()
                .map(|(language, finish, quantity)| Entry {
                    printing_id: "en-47a".into(),
                    language: language.into(),
                    finish: finish.into(),
                    quantity,
                })
                .collect();
            db.apply_album_batch_to(
                &catalog,
                Batch {
                    id: Uuid::new_v4(),
                    set: catalog.code.clone(),
                    entries,
                },
                Some(DeckTarget::Name("Travel")),
            )?;
            db.apply(
                &catalog,
                &Batch {
                    id: Uuid::new_v4(),
                    set: catalog.code.clone(),
                    entries: vec![Entry {
                        printing_id: "en-47a".into(),
                        language: "fr".into(),
                        finish: "nonfoil".into(),
                        quantity: 7,
                    }],
                },
            )?;
            let unpriced = client.call("list_decks", json!({})).await?;
            assert_eq!(
                unpriced["structuredContent"]["decks"][0]["estimate"],
                Value::Null
            );
            db.save_prices(&sources::PriceSnapshot {
                date: "2001-01-01".into(),
                quotes: vec![sources::Quote {
                    id: 19,
                    finish: "nonfoil",
                    cents: 125,
                }],
            })?;
            let priced = client.call("list_decks", json!({})).await?;
            assert_eq!(
                priced["structuredContent"]["decks"][0]["estimate"],
                json!({
                    "amount":"2.50","currency":"EUR","date":"2001-01-01","priced_copies":2,"total_copies":5,
                })
            );
            Ok(())
        })
    }

    #[test]
    fn protocol_decks_can_be_empty_and_only_edit_owned_positions() -> Result<()> {
        protocol(async |mut client, path| {
            let empty = client.call("list_decks", json!({})).await?;
            assert_eq!(empty["structuredContent"]["decks"], json!([]));
            assert!(!path.exists());
            let created = client
                .call("create_deck", json!({"name":" Night Watch "}))
                .await?;
            let id = &created["structuredContent"]["id"];
            let repeated = client
                .call("create_deck", json!({"name":"night watch"}))
                .await?;
            assert_eq!(repeated["structuredContent"]["id"], *id);
            let before = client.call("list_decks", json!({})).await?;
            assert_eq!(
                before["structuredContent"]["decks"][0]["counts"]["copies"],
                0
            );
            let other = client.call("create_deck", json!({"name":"Other"})).await?;
            let other_id = &other["structuredContent"]["id"];

            let mut store = Store::open(&path)?;
            let catalog = fixture::catalog();
            store.cache_full_set(catalog.clone())?;
            let entry = Entry {
                printing_id: "en-47a".into(),
                language: "en".into(),
                finish: "nonfoil".into(),
                quantity: 1,
            };
            store.apply(
                &catalog,
                &Batch {
                    id: Uuid::new_v4(),
                    set: "demo".into(),
                    entries: vec![entry.clone()],
                },
            )?;

            let position = json!({"printing_id":"en-47a","language":"EN","finish":"nonfoil"});
            let missing = json!({"printing_id":"en-47a","language":"en","finish":"foil"});
            let invalid = client
                .call(
                    "edit_deck",
                    json!({
                        "deck_id":id, "edit":{"action":"attach","positions":[position, missing]}
                    }),
                )
                .await?;
            assert_eq!(invalid["isError"], true, "{invalid}");
            assert!(store.deck_named("Night Watch")?.entries.is_empty());
            for target in [id, other_id] {
                let attached = client
                    .call(
                        "edit_deck",
                        json!({
                            "deck_id":target, "edit":{"action":"attach","positions":[position]}
                        }),
                    )
                    .await?;
                assert_eq!(
                    attached["structuredContent"]["status"], "updated",
                    "{attached}"
                );
            }
            assert_eq!(store.deck_named("Other")?.entries, vec![entry.clone()]);
            let collision = client
                .call(
                    "edit_deck",
                    json!({
                        "deck_id":id, "edit":{"action":"rename","name":" OTHER "}
                    }),
                )
                .await?;
            assert_eq!(collision["isError"], true);
            let renamed = client
                .call(
                    "edit_deck",
                    json!({
                        "deck_id":id, "edit":{"action":"rename","name":"After Dark"}
                    }),
                )
                .await?;
            assert_eq!(renamed["structuredContent"]["deck_id"], *id);
            assert!(store.deck_named("Night Watch").is_err());
            assert_eq!(store.deck_named("AFTER DARK")?.entries, vec![entry.clone()]);

            let detached = client
                .call(
                    "edit_deck",
                    json!({
                        "deck_id":other_id, "edit":{"action":"detach","positions":[position]}
                    }),
                )
                .await?;
            assert_eq!(detached["structuredContent"]["status"], "updated");
            let deleted = client
                .call(
                    "edit_deck",
                    json!({
                        "deck_id":id, "edit":{"action":"delete"}
                    }),
                )
                .await?;
            assert_eq!(deleted["structuredContent"]["status"], "updated");
            assert_eq!(store.copies()?, vec![entry.clone()]);
            let empty = client.call("search_cards", json!({"deck":"Other"})).await?;
            assert_eq!(empty["structuredContent"]["cards"], json!([]));

            store.edit_deck(
                store.deck_named("Other")?.deck.id,
                &DeckEdit::Attach {
                    positions: vec![(&entry).into()],
                },
            )?;
            store.adjust_quantity(&entry, false)?;
            assert!(store.copies()?.is_empty());
            assert!(store.deck_named("Other")?.entries.is_empty());
            store.apply(
                &catalog,
                &Batch {
                    id: Uuid::new_v4(),
                    set: "demo".into(),
                    entries: vec![entry],
                },
            )?;
            assert!(
                store.deck_named("Other")?.entries.is_empty(),
                "re-adding must not revive a deleted link"
            );
            Ok(())
        })
    }

    #[test]
    fn protocol_deck_additions_are_atomic_retry_safe_and_search_exact_positions() -> Result<()> {
        protocol(async |mut client, path| {
            let mut store = Store::open(&path)?;
            let mut catalog = fixture::catalog();
            for p in &mut catalog.printings {
                p.colors = Some(vec![CardColor::Blue, CardColor::Red]);
                p.card_types.push(CardType::Creature);
            }
            store.cache_full_set(catalog.clone())?;
            let entries = [
                ("en-47a", "en", "nonfoil", 3),
                ("en-47a", "x-test", "nonfoil", 7),
                ("en-47a", "en", "foil", 9),
            ]
            .into_iter()
            .map(|(id, lang, finish, quantity)| Entry {
                printing_id: id.into(),
                language: lang.into(),
                finish: finish.into(),
                quantity,
            })
            .collect();
            let legacy = Batch {
                id: Uuid::new_v4(),
                set: "demo".into(),
                entries,
            };
            store.apply(&catalog, &legacy)?;
            let replay = client
                .call(
                    "add_cards",
                    json!({
                        "set":"demo","entries":legacy.entries,"batch_id":legacy.id
                    }),
                )
                .await?;
            assert_eq!(replay["structuredContent"]["status"], "duplicate");

            let tagged = json!({
                "set":"demo","deck":"Night Watch","batch_id":Uuid::new_v4(),
                "entries":[{"printing_id":"en-47a","language":"en","finish":"nonfoil","quantity":2}]
            });
            let mut rejected = tagged.clone();
            rejected["deck"] = json!("Rollback");
            rejected["entries"]
                .as_array_mut()
                .context("test entries")?
                .push(json!({
                    "printing_id":"bogus", "language":"en","finish":"foil","quantity":1
                }));
            assert_eq!(client.call("add_cards", rejected).await?["isError"], true);
            assert!(store.decks()?.is_empty());
            assert_eq!(store.copies()?.iter().map(|e| e.quantity).sum::<u32>(), 19);

            for expected in ["added", "duplicate"] {
                let receipt = client.call("add_cards", tagged.clone()).await?;
                assert_eq!(
                    receipt["structuredContent"]["status"], expected,
                    "{receipt}"
                );
            }
            let mut conflicting = tagged.clone();
            conflicting["deck"] = json!("Another");
            assert_eq!(
                client.call("add_cards", conflicting).await?["isError"],
                true
            );
            assert!(store.deck_named("Another").is_err());
            let first = client.call("search_cards", json!({
                "deck":" night watch ","set":"demo","language":"EN","rarity":"rare","color":"blue"
            })).await?;
            assert_eq!(first["structuredContent"]["total"], 1, "{first}");
            let row = &first["structuredContent"]["cards"][0];
            assert_eq!(row["owned_quantity"], 5);
            assert_eq!(
                row["owned_copies"],
                json!([
                    {"printing_id":"en-47a","language":"en","finish":"nonfoil","quantity":5}
                ])
            );
            assert_eq!(
                client
                    .call(
                        "search_cards",
                        json!({
                            "deck":"Night Watch","language":"x-test"
                        })
                    )
                    .await?["structuredContent"]["total"],
                0
            );

            let printing = json!({
                "set":"demo","deck":"night watch","batch_id":Uuid::new_v4(),
                "entry":{"printing_id":"en-122","language":"en","finish":"foil","quantity":1}
            });
            let mut manual = json!({
                "deck":"NIGHT WATCH","batch_id":Uuid::new_v4(),
                "entries":[
                    {"name":"Mist","set":"xyz","set_name":"Other Set","language":"en","finish":"etched","quantity":2},
                    {"name":"Island","language":"de","finish":"nonfoil","quantity":1}
                ]
            });
            for expected in ["added", "duplicate"] {
                for (tool, args) in [("add_printing", &printing), ("add_manual_cards", &manual)] {
                    let receipt = client.call(tool, args.clone()).await?;
                    assert_eq!(
                        receipt["structuredContent"]["status"], expected,
                        "{receipt}"
                    );
                }
            }
            let page = client
                .call(
                    "search_cards",
                    json!({
                        "deck":"Night Watch","sort":"quantity_desc","limit":1
                    }),
                )
                .await?;
            assert_eq!(page["structuredContent"]["total"], 4);
            assert_eq!(page["structuredContent"]["next_offset"], 1);
            assert_eq!(page["structuredContent"]["cards"][0]["owned_quantity"], 5);
            let listed = client.call("list_decks", json!({})).await?;
            let deck = &listed["structuredContent"]["decks"][0];
            assert_eq!(deck["name"], "Night Watch");
            assert_eq!(deck["counts"]["copies"], 9);
            assert_eq!(deck["counts"]["by_type"]["artifact"], 6);
            assert_eq!(deck["counts"]["by_type"]["creature"], 6);
            assert_eq!(deck["counts"]["by_rarity"]["rare"], 6);
            assert_eq!(deck["counts"]["multicolor"], 6);
            assert_eq!(deck["counts"]["unknown_color"], 3);
            assert_eq!(deck["counts"]["colorless"], 0);
            assert_eq!(
                deck["sets"],
                json!([
                    {"code":null,"name":null}, {"code":"demo","name":"Paper Garden"}, {"code":"xyz","name":"Other Set"}
                ])
            );
            let bad_manual = json!({
                "deck":"Manual Rollback","batch_id":Uuid::new_v4(),
                "entries":[
                    {"name":"Temporary","language":"en","finish":"etched","quantity":2},
                    {"name":"Invalid","language":"en","finish":"etched","quantity":0}
                ]
            });
            assert_eq!(
                client.call("add_manual_cards", bad_manual).await?["isError"],
                true
            );
            assert!(store.deck_named("Manual Rollback").is_err());
            assert_eq!(store.copies()?.iter().map(|e| e.quantity).sum::<u32>(), 25);

            let id = store.deck_named("Night Watch")?.deck.id;
            store.edit_deck(id, &DeckEdit::Delete)?;
            // A retry after deleting the deck must not recreate it.
            manual["deck"] = json!("Night Watch");
            let receipt = client.call("add_manual_cards", manual).await?;
            assert_eq!(receipt["structuredContent"]["status"], "duplicate");
            assert!(store.decks()?.is_empty());
            Ok(())
        })
    }

    #[test]
    fn related_cards_returns_only_owned_printing_links_over_mcp() -> Result<()> {
        protocol(async |mut client, path| {
            let mut store = Store::open(&path)?;
            let mut catalog = fixture::catalog();
            let original = &mut catalog.printings[0];
            original.classification.oracle_id = Some(Uuid::from_u128(1));
            let mut alternate = original.clone();
            alternate.id = "owned-reprint".into();
            alternate.number = "12".into();
            let mut missing = alternate.clone();
            missing.id = "missing-reprint".into();
            missing.number = "13".into();
            catalog.printings.extend([alternate, missing]);
            store.cache_full_set(catalog.clone())?;
            store.apply(
                &catalog,
                &Batch {
                    id: Uuid::new_v4(),
                    set: catalog.code.clone(),
                    entries: [("en-47a", "nonfoil"), ("owned-reprint", "foil")]
                        .map(|(id, finish)| Entry {
                            printing_id: id.into(),
                            language: "en".into(),
                            finish: finish.into(),
                            quantity: 1,
                        })
                        .to_vec(),
                },
            )?;
            let related = client
                .call(
                    "list_related_cards",
                    json!({"set": "demo", "collector_number": "47a", "finish": "nonfoil"}),
                )
                .await?;
            let rows = related["structuredContent"]["cards"]
                .as_array()
                .context("related cards")?;
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0]["relation"], "other_printing");
            assert_eq!(rows[0]["collector_number"], "12");
            assert_eq!(
                rows[0]["card_urls"],
                json!({"foil": "sleeveleaf://card/demo/12/foil"})
            );
            let missing = client
                .call(
                    "list_related_cards",
                    json!({"set": "demo", "collector_number": "47a", "finish": "foil"}),
                )
                .await?;
            assert_eq!(missing["structuredContent"]["cards"], json!([]));
            Ok(())
        })
    }

    #[test]
    fn related_cards_lists_owned_versions_separately_and_uses_actual_copy_language() -> Result<()> {
        protocol(async |mut client, path| {
            let mut store = Store::open(&path)?;
            let catalog = fixture::catalog();
            store.cache_full_set(catalog.clone())?;
            store.apply(
                &catalog,
                &Batch {
                    id: Uuid::new_v4(),
                    set: catalog.code.clone(),
                    entries: [
                        ("en-47a", "en", "foil", 1),
                        ("de-47a", "de", "foil", 2),
                        ("en-47a", "custom / deutsch", "nonfoil", 3),
                        ("en-122", "en", "nonfoil", 4),
                    ]
                    .map(|(id, language, finish, quantity)| Entry {
                        printing_id: id.into(),
                        language: language.into(),
                        finish: finish.into(),
                        quantity,
                    })
                    .to_vec(),
                },
            )?;
            let input = |language| json!({"set": "demo", "collector_number": "47a", "finish": "foil", "language": language});
            let result = client.call("list_related_cards", input(Some("en"))).await?;
            let result = &result["structuredContent"];
            assert_eq!(result["cards"], json!([]));
            assert_eq!(
                result["variants"],
                json!([
                    {
                        "language": "custom / deutsch",
                        "finish": "nonfoil",
                        "quantity": 3,
                        "card_url": "sleeveleaf://variant/demo/47a/nonfoil/custom%20%2F%20deutsch"
                    },
                    {
                        "language": "de",
                        "finish": "foil",
                        "quantity": 2,
                        "card_url": "sleeveleaf://variant/demo/47a/foil/de"
                    }
                ])
            );
            let unowned = client.call("list_related_cards", input(Some("ja"))).await?;
            assert_eq!(unowned["structuredContent"]["variants"], json!([]));
            let no_language = client.call("list_related_cards", input(None)).await?;
            assert!(
                no_language["structuredContent"]["variants"]
                    .as_array()
                    .context("variants for mixed-language finish")?
                    .iter()
                    .any(|variant| variant["language"] == "en" && variant["finish"] == "foil")
            );
            Ok(())
        })
    }

    #[test]
    fn collection_search_groups_by_set_and_pages_newest_owned_cards_first() -> Result<()> {
        protocol(async |mut client, path| {
            let mut store = Store::open(&path)?;
            let demo = fixture::catalog();
            let mut moon = demo.clone();
            moon.code = "moon".into();
            moon.name = "Moon".into();
            for p in &mut moon.printings {
                p.id = format!("moon-{}", p.id);
                p.set.clone_from(&moon.code);
            }
            for (catalog, id) in [(&demo, "de-47a"), (&moon, "moon-en-47a")] {
                store.cache_full_set(catalog.clone())?;
                store.apply(
                    catalog,
                    &Batch {
                        id: Uuid::new_v4(),
                        set: catalog.code.clone(),
                        entries: vec![Entry {
                            printing_id: id.into(),
                            language: if catalog.code == "demo" { "de" } else { "en" }.into(),
                            finish: "nonfoil".into(),
                            quantity: 1,
                        }],
                    },
                )?;
            }
            store.set_faction_label("demo", "47a", "Cloudspire")?;
            let fixture = rusqlite::Connection::open(&path)?;
            fixture.execute_batch(
                "UPDATE inventory_dates
                SET last_added_at=CASE printing_id WHEN 'de-47a' THEN 5 ELSE 10 END;",
            )?;

            let page = client.call("search_cards", json!({
                "collection": true, "query": "Papierlaterne", "card_type": "artifact", "limit": 1,
            })).await?;
            let page = &page["structuredContent"];
            assert_eq!(page["total"], 2);
            assert_eq!(page["next_offset"], 1);
            assert_eq!(page["cards"][0]["set"], "moon");
            assert_eq!(page["cards"][0]["last_added_at"], 10);
            let older = client
                .call(
                    "search_cards",
                    json!({
                        "collection": true, "offset": 1, "limit": 1,
                    }),
                )
                .await?;
            let older = &older["structuredContent"];
            assert_eq!(older["cards"][0]["set"], "demo");
            assert_eq!(older["cards"][0]["owned_copies"][0]["language"], "de");
            let narrow = client
                .call(
                    "search_cards",
                    json!({
                        "collection": true, "set": "demo", "query": "47a", "faction": "cloudspire",
                    }),
                )
                .await?;
            assert_eq!(narrow["structuredContent"]["total"], 1);
            let mismatch = client
                .call(
                    "search_cards",
                    json!({
                        "collection": true, "set": "moon", "faction": "cloudspire",
                    }),
                )
                .await?;
            assert_eq!(mismatch["structuredContent"]["total"], 0);
            let missing = client
                .call(
                    "search_cards",
                    json!({
                        "collection": true, "scope": "missing",
                    }),
                )
                .await?;
            assert_eq!(missing["isError"], true);
            Ok(())
        })
    }

    #[test]
    fn protocol_fuzzy_collection_search_ranks_owned_finishes_offline() -> Result<()> {
        protocol(async |mut client, path| {
            let mut db = Store::open(&path)?;
            let catalog = fixture::catalog();
            db.cache_full_set(catalog.clone())?;
            db.apply(
                &catalog,
                &Batch {
                    id: Uuid::new_v4(),
                    set: "demo".into(),
                    entries: ["nonfoil", "foil"]
                        .into_iter()
                        .map(|finish| Entry {
                            printing_id: "en-47a".into(),
                            language: "en".into(),
                            finish: finish.into(),
                            quantity: 1,
                        })
                        .collect(),
                },
            )?;
            for query in ["paepr lantern", "papierlatrne", "demo #047a"] {
                let result = client
                    .call(
                        "search_cards",
                        json!({
                            "collection": true, "fuzzy": true, "query": query, "limit": 1,
                            "language": "en"
                        }),
                    )
                    .await?;
                let page = &result["structuredContent"];
                assert_eq!(page["total"], 2, "{query}");
                assert_eq!(page["next_offset"], 1);
                assert_eq!(page["cards"][0]["collector_number"], "47a");
                let finish = page["cards"][0]["finish"]
                    .as_str()
                    .context("owned finish")?;
                assert_eq!(
                    page["cards"][0]["card_urls"][finish],
                    format!("sleeveleaf://card/demo/47a/{finish}")
                );
            }
            let search = |query, fuzzy| json!({"collection": true, "fuzzy": fuzzy, "query": query});
            let ordinary = client
                .call("search_cards", search("paepr lantern", false))
                .await?;
            assert_eq!(ordinary["structuredContent"]["total"], 0);
            let missing = client
                .call("search_cards", search("Winter Lantern", true))
                .await?;
            assert_eq!(missing["structuredContent"]["total"], 0);
            Ok(())
        })
    }

    #[test]
    fn protocol_search_links_only_to_matching_owned_finishes() -> Result<()> {
        protocol(async |mut client, path| {
            let mut db = Store::open(&path)?;
            let catalog = fixture::catalog();
            db.cache_full_set(catalog.clone())?;
            db.apply(
                &catalog,
                &Batch {
                    id: Uuid::new_v4(),
                    set: "demo".into(),
                    entries: [("en-47a", "en", "nonfoil"), ("de-47a", "de", "foil")]
                        .into_iter()
                        .map(|(id, lang, finish)| Entry {
                            printing_id: id.into(),
                            language: lang.into(),
                            finish: finish.into(),
                            quantity: 1,
                        })
                        .collect(),
                },
            )?;
            let set = client
                .call("search_cards", json!({"set": "demo", "query": "47a"}))
                .await?;
            let result = &set["structuredContent"];
            assert_eq!(result["set_url"], "sleeveleaf://set/demo");
            assert_eq!(
                result["cards"][0]["card_urls"],
                json!({
                    "nonfoil": "sleeveleaf://card/demo/47a/nonfoil",
                    "foil": "sleeveleaf://card/demo/47a/foil"
                })
            );
            let filtered = client
                .call(
                    "search_cards",
                    json!({"collection": true, "language": "de"}),
                )
                .await?;
            let row = &filtered["structuredContent"]["cards"][0];
            assert_eq!(row["set_url"], "sleeveleaf://set/demo");
            assert_eq!(
                row["card_urls"],
                json!({"foil": "sleeveleaf://card/demo/47a/foil"})
            );
            let missing = client
                .call("search_cards", json!({"scope": "missing", "set": "demo"}))
                .await?;
            let cards = missing["structuredContent"]["cards"]
                .as_array()
                .context("missing cards")?;
            assert!(!cards.is_empty());
            assert!(cards.iter().all(|card| card["card_urls"] == json!({})));
            Ok(())
        })
    }

    #[test]
    fn protocol_owned_search_separates_languages_of_the_same_finish() -> Result<()> {
        protocol(async |mut client, path| {
            let mut store = Store::open(&path)?;
            let catalog = fixture::catalog();
            store.cache_full_set(catalog.clone())?;
            store.apply_album_batch_to(
                &catalog,
                Batch {
                    id: Uuid::new_v4(),
                    set: "demo".into(),
                    entries: [("en-47a", "en", 3), ("de-47a", "de", 1)]
                        .map(|(id, language, quantity)| Entry {
                            printing_id: id.into(),
                            language: language.into(),
                            finish: "nonfoil".into(),
                            quantity,
                        })
                        .to_vec(),
                },
                Some(DeckTarget::Name("Lanterns")),
            )?;
            for args in [
                json!({"collection": true, "set": "demo", "query": "47a"}),
                json!({"deck": "Lanterns"}),
            ] {
                let result = client.call("search_cards", args).await?;
                let page = &result["structuredContent"];
                assert_eq!(page["total"], 2);
                for (id, language, name, quantity) in [
                    ("de-47a", "de", "Papierlaterne", 1),
                    ("en-47a", "en", "Paper Lantern", 3),
                ] {
                    let row = page["cards"]
                        .as_array()
                        .context("owned results")?
                        .iter()
                        .find(|row| row["language"] == language)
                        .context("exact owned language")?;
                    assert_eq!(row["display_name"], name);
                    assert_eq!(row["printing_id"], id);
                    assert_eq!(row["owned_quantity"], quantity);
                    assert_eq!(
                        row["owned_copies"],
                        json!([{
                            "printing_id": id, "language": language, "finish": "nonfoil",
                            "quantity": quantity
                        }])
                    );
                    assert_eq!(
                        row["card_url"],
                        format!("sleeveleaf://variant/demo/47a/nonfoil/{language}")
                    );
                }
            }
            let result = client
                .call("search_cards", json!({"set": "demo", "query": "47a"}))
                .await?;
            let page = &result["structuredContent"];
            assert_eq!(page["total"], 1);
            assert_eq!(page["cards"][0]["owned_quantity"], 4);
            Ok(())
        })
    }

    #[test]
    fn protocol_universe_filters_exact_printings_across_sets_and_in_a_cached_set() -> Result<()> {
        protocol(async |mut client, path| {
            let mut store = Store::open(&path)?;
            for (code, numbers) in [
                ("iko", &["17", "370"][..]),
                ("tmt", &["1"][..]),
                ("pza", &["1"][..]),
                ("trk", &["1"][..]),
                ("unmapped", &["1"][..]),
            ] {
                let printings: Vec<_> = numbers
                    .iter()
                    .map(|number| {
                        json!({
                            "id": format!("{code}-{number}"), "set": code, "number": number,
                            "name": "Paper Fox", "lang": "en", "finishes": ["nonfoil"],
                        })
                    })
                    .collect();
                let catalog: Catalog = serde_json::from_value(json!({
                    "code": code, "name": code, "printings": printings,
                }))?;
                store.cache_full_set(catalog.clone())?;
                store.apply_album_batch_to(
                    &catalog,
                    Batch {
                        id: Uuid::new_v4(),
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
                    Some(DeckTarget::Name("Paper Animals")),
                )?;
            }

            for (filter, universe, expected) in [
                ("magic", "magic", &["iko-17"][..]),
                (
                    "crossovers",
                    "crossover",
                    &["iko-370", "pza-1", "tmt-1", "trk-1"][..],
                ),
                (
                    "teenage_mutant_ninja_turtles",
                    "crossover",
                    &["pza-1", "tmt-1"][..],
                ),
                ("star_trek", "crossover", &["trk-1"][..]),
                ("unknown", "unknown", &["unmapped-1"][..]),
            ] {
                let result = client
                    .call(
                        "search_cards",
                        json!({"collection": true, "universe": filter, "query": "fox"}),
                    )
                    .await?;
                let mut ids = Vec::new();
                for row in result["structuredContent"]["cards"]
                    .as_array()
                    .context("missing cards")?
                {
                    assert_eq!(row["universe"], universe);
                    ids.push(row["printing_id"].as_str().context("missing printing ID")?);
                }
                ids.sort_unstable();
                assert_eq!(ids, expected);
            }
            let result = client
                .call(
                    "search_cards",
                    json!({"set": "iko", "universe": "godzilla"}),
                )
                .await?;
            let page = &result["structuredContent"];
            assert_eq!(page["total"], 1);
            assert_eq!(page["cards"][0]["collector_number"], "370");
            assert_eq!(page["cards"][0]["franchise"], "godzilla");

            let result = client
                .call(
                    "search_cards",
                    json!({"deck": "Paper Animals", "universe": "magic"}),
                )
                .await?;
            let page = &result["structuredContent"];
            assert_eq!(page["total"], 1);
            assert_eq!(page["cards"][0]["printing_id"], "iko-17");
            assert_eq!(page["cards"][0]["owned_quantity"], 1);
            Ok(())
        })
    }

    #[test]
    fn protocol_foils_only_filters_owned_quantities_finishes_and_links() -> Result<()> {
        protocol(async |mut client, path| {
            let mut db = Store::open(&path)?;
            let catalog: Catalog = serde_json::from_value(json!({
                "code":"demo", "name":"Paper Garden", "printings":[{
                    "id":"kite", "set":"demo", "number":"1", "name":"Paper Kite",
                    "lang":"en", "finishes":["nonfoil", "foil", "etched"]
                }, {
                    "id":"lantern", "set":"demo", "number":"2", "name":"Paper Lantern",
                    "lang":"en", "finishes":["foil"]
                }]
            }))?;
            db.cache_full_set(catalog.clone())?;
            db.apply_album_batch_to(
                &catalog,
                Batch {
                    id: Uuid::new_v4(),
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
                Some(DeckTarget::Name("Travel")),
            )?;

            for args in [
                json!({"collection": true, "foils_only": true, "language": "DE", "limit": 1}),
                json!({"deck": "Travel", "foils_only": true, "language": "DE", "limit": 1}),
            ] {
                let result = client.call("search_cards", args.clone()).await?;
                let page = &result["structuredContent"];
                assert_eq!(page["total"], 2);
                let mut next = args;
                next["offset"] = page["next_offset"].clone();
                let result = client.call("search_cards", next).await?;
                let mut rows = [&page["cards"][0], &result["structuredContent"]["cards"][0]];
                rows.sort_by_key(|row| row["finish"].as_str());
                for (row, (finish, quantity)) in rows.into_iter().zip([("etched", 4), ("foil", 2)])
                {
                    assert_eq!(row["finish"], finish);
                    assert_eq!(row["owned_quantity"], quantity);
                    assert_eq!(
                        row["owned_copies"],
                        json!([{
                            "printing_id":"kite", "language":"de", "finish":finish, "quantity":quantity
                        }])
                    );
                    assert_eq!(
                        row["card_urls"],
                        json!({(finish): format!("sleeveleaf://card/demo/1/{finish}")})
                    );
                }
            }

            let result = client
                .call("search_cards", json!({"set":"demo", "foils_only":true}))
                .await?;
            let page = &result["structuredContent"];
            assert_eq!(page["total"], 1);
            assert_eq!(page["cards"][0]["owned_quantity"], 9);
            assert_eq!(
                page["cards"][0]["card_urls"],
                json!({
                    "foil":"sleeveleaf://card/demo/1/foil", "etched":"sleeveleaf://card/demo/1/etched"
                })
            );
            Ok(())
        })
    }

    #[test]
    fn protocol_search_combines_filters_and_returns_printings() -> Result<()> {
        protocol(async |mut client, path| {
            let listing = client.request("tools/list", json!({})).await?;
            let tools = listing["tools"].as_array().unwrap();
            assert!(
                tools.iter().any(
                    |t| t["name"] == "search_cards" && t["annotations"]["readOnlyHint"] == true
                )
            );
            assert!(tools.iter().any(|t| t["name"] == "add_cards"
                && t["annotations"]["idempotentHint"] == true));
            let unloaded = client.call("search_cards", json!({})).await?;
            assert_eq!(unloaded["isError"], true);
            assert!(!path.exists());

            let mut db = Store::open(&path)?;
            let mut catalog = fixture::catalog();
            for p in &mut catalog.printings {
                if p.number == "47a" {
                    p.colors = Some(vec![CardColor::Blue, CardColor::Red]);
                    p.card_types.push(CardType::Instant);
                } else {
                    p.factions.clear();
                }
            }
            db.cache_full_set(catalog.clone())?;
            db.set_faction_label("demo", "47a", "Cloudspire")?;

            let result = client
                .call(
                    "search_cards",
                    json!({
                        "query": "PAPIERLATERNE", "scope": "missing", "rarity": "rare",
                        "card_type": "instant_or_sorcery", "color": "blue", "faction": "cloudspire"
                    }),
                )
                .await?;
            assert_eq!(result["isError"], false, "{result}");
            let found = &result["structuredContent"];
            assert_eq!(found["set"], "demo");
            assert_eq!(found["total"], 1);
            let row = &found["cards"][0];
            assert_eq!(row["collector_number"], "47a");
            assert_eq!(row["factions"], json!(["Cloudspire"]));
            assert!(
                row["printings"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|p| { p["printing_id"] == "de-47a" && p["language"] == "de" })
            );
            assert!(!result.to_string().contains("Synthetic Oracle text"));

            let first = client.call("search_cards", json!({"limit": 1})).await?;
            assert_eq!(first["structuredContent"]["next_offset"], 1);
            let second = client
                .call("search_cards", json!({"offset": 1, "limit": 1}))
                .await?;
            assert_eq!(
                second["structuredContent"]["cards"][0]["collector_number"],
                "122"
            );
            assert!(second["structuredContent"]["next_offset"].is_null());

            let unassigned = client
                .call(
                    "search_cards",
                    json!({"no_faction": true, "color": "colorless"}),
                )
                .await?;
            assert_eq!(unassigned["structuredContent"]["total"], 1);
            assert_eq!(
                unassigned["structuredContent"]["cards"][0]["collector_number"],
                "122"
            );
            Ok(())
        })
    }

    #[test]
    fn protocol_oracle_text_matches_cached_rules_on_individual_faces() -> Result<()> {
        protocol(async |mut client, path| {
            let mut store = Store::open(&path)?;
            let mut catalog = fixture::catalog();
            catalog.printings[0].oracle_text = Some(serde_json::from_value(json!([
                {"heading": "Paper Lantern", "text": "Mark a page"},
                {"heading": "Paper Map", "text": "Copy the\nmap."}
            ]))?);
            catalog.printings[2].oracle_text = None;
            catalog.printings[3].oracle_text = Some(serde_json::from_value(json!([
                {"text": "Copy the map."}
            ]))?);
            store.cache_full_set(catalog.clone())?;
            let deck = store.create_deck("Travel")?;
            store.apply_album_batch_to(
                &catalog,
                Batch {
                    id: Uuid::new_v4(),
                    set: catalog.code.clone(),
                    entries: vec![Entry {
                        printing_id: "de-47a".into(),
                        language: "de".into(),
                        finish: "foil".into(),
                        quantity: 2,
                    }],
                },
                Some(DeckTarget::Existing(deck.id)),
            )?;

            for mut args in [
                json!({"set":"demo", "scope":"owned"}),
                json!({"collection":true}),
                json!({"deck":"Travel"}),
            ] {
                args["oracle_text"] = json!(" COPY   the MAP ");
                args["query"] = json!("Papierlaterne");
                args["language"] = json!("de");
                args["foils_only"] = json!(true);
                let result = client.call("search_cards", args).await?;
                let found = &result["structuredContent"];
                assert_eq!(found["total"], 1, "{result}");
                assert_eq!(found["cards"][0]["collector_number"], "47a");
                assert_eq!(found["cards"][0]["owned_quantity"], 2);
            }
            for (phrase, expected) in [("copy the map", 2), ("paper map", 0), ("  ", 2)] {
                let result = client
                    .call("search_cards", json!({"set":"demo", "oracle_text":phrase}))
                    .await?;
                assert_eq!(result["structuredContent"]["total"], expected, "{result}");
            }
            Ok(())
        })
    }

    #[test]
    fn oracle_search_only_counts_copies_with_matching_card_identity() -> Result<()> {
        protocol(async |mut client, path| {
            let mut store = Store::open(&path)?;
            let mut catalog = fixture::catalog();
            let oracle_id = Uuid::new_v4();
            catalog.printings[0].classification.oracle_id = Some(oracle_id);
            catalog.printings[2].classification.oracle_id = Some(oracle_id);
            catalog.printings[2].oracle_text = None;
            // Even having the same canonical name and collector number cannot
            // override a conflicting saved Oracle ID.
            catalog.printings[1].classification.oracle_id = Some(Uuid::new_v4());
            catalog.printings[1].oracle_text = None;
            catalog.printings[3].oracle_text = None;
            store.cache_full_set(catalog.clone())?;
            let deck = store.create_deck("Travel")?;
            let target = Some(DeckTarget::Existing(deck.id));
            store.add_manual_cards_to(
                Uuid::new_v4(),
                &[ManualCard {
                    name: "Paper Map".into(),
                    set: Some(catalog.code.clone()),
                    collector_number: Some("47a".into()),
                    language: "de".into(),
                    finish: ManualFinish::Foil,
                    quantity: 3,
                    ..ManualCard::default()
                }],
                target,
            )?;
            let add_localization = |store: &mut Store, id: &str, language: &str, quantity| {
                store.apply_album_batch_to(
                    &catalog,
                    Batch {
                        id: Uuid::new_v4(),
                        set: catalog.code.clone(),
                        entries: vec![Entry {
                            printing_id: id.into(),
                            language: language.into(),
                            finish: "foil".into(),
                            quantity,
                        }],
                    },
                    target,
                )
            };
            add_localization(&mut store, "ja-47a", "ja", 4)?;
            let scopes = [
                json!({"set":"demo", "scope":"owned"}),
                json!({"collection":true}),
                json!({"deck":"Travel"}),
            ];
            for mut args in scopes.clone() {
                args["oracle_text"] = json!("synthetic oracle text");
                let result = client.call("search_cards", args).await?;
                assert_eq!(result["structuredContent"]["total"], 0, "{result}");
            }
            add_localization(&mut store, "de-47a", "de", 2)?;
            for mut args in scopes {
                args["oracle_text"] = json!("synthetic oracle text");
                let result = client.call("search_cards", args).await?;
                let found = &result["structuredContent"];
                assert_eq!(found["total"], 1, "{result}");
                let row = &found["cards"][0];
                assert_eq!(row["owned_quantity"], 2, "{row}");
                assert_eq!(
                    row["owned_copies"].as_array().map(Vec::len),
                    Some(1),
                    "{row}"
                );
                assert_eq!(row["owned_copies"][0]["printing_id"], "de-47a", "{row}");
            }
            Ok(())
        })
    }

    #[test]
    fn protocol_sorts_by_finish_price_before_pagination() -> Result<()> {
        protocol(async |mut client, path| {
            let mut store = Store::open(&path)?;
            let set: Catalog = serde_json::from_value(json!({
                "code": "demo", "name": "Paper Garden", "printings": [
                    {"id": "lamp", "set": "demo", "number": "1", "name": "Paper Lantern",
                     "lang": "en", "finishes": ["nonfoil", "foil"], "marketplace_id": 9},
                    {"id": "kite", "set": "demo", "number": "2", "name": "Paper Kite",
                     "lang": "en", "finishes": ["nonfoil"]}
                ]
            }))?;
            store.cache_full_set(set.clone())?;
            store.apply(
                &set,
                &Batch {
                    id: Uuid::new_v4(),
                    set: set.code.clone(),
                    entries: [
                        ("lamp", "foil", 1),
                        ("lamp", "nonfoil", 20),
                        ("kite", "nonfoil", 1),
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
            store.save_prices(&sources::PriceSnapshot {
                date: "2026-01-01".into(),
                quotes: vec![
                    sources::Quote {
                        id: 9,
                        finish: "nonfoil",
                        cents: 50,
                    },
                    sources::Quote {
                        id: 9,
                        finish: "foil",
                        cents: 400,
                    },
                ],
            })?;

            for (sort, first, second) in [
                ("price_desc", "foil", "nonfoil"),
                ("price_asc", "nonfoil", "foil"),
            ] {
                for (offset, number, finish) in
                    [(0, "1", first), (1, "1", second), (2, "2", "nonfoil")]
                {
                    let result = client
                        .call(
                            "search_cards",
                            json!({
                                "collection": true, "set": "demo", "query": "Paper", "sort": sort,
                                "offset": offset, "limit": 1,
                            }),
                        )
                        .await?;
                    let page = &result["structuredContent"];
                    assert_eq!(page["total"], 3);
                    assert_eq!(
                        page["next_offset"],
                        json!((offset < 2).then_some(offset + 1))
                    );
                    assert_eq!(page["cards"][0]["collector_number"], number);
                    assert_eq!(page["cards"][0]["finish"], finish);
                }
            }
            let by_name = client
                .call("search_cards", json!({"collection": true, "sort": "name"}))
                .await?;
            assert_eq!(
                by_name["structuredContent"]["cards"][0]["collector_number"],
                "2"
            );
            let unsplit = client
                .call("search_cards", json!({"sort": "price_desc"}))
                .await?;
            assert_eq!(unsplit["isError"], true);
            Ok(())
        })
    }

    #[test]
    fn protocol_filters_actual_copy_language_and_sorts_matching_quantities() -> Result<()> {
        protocol(async |mut client, path| {
            let catalog = fixture::catalog();
            let mut db = Store::open(&path)?;
            db.cache_full_set(catalog.clone())?;
            db.apply(
                &catalog,
                &Batch {
                    id: Uuid::new_v4(),
                    set: "demo".into(),
                    entries: [
                        ("en-47a", "en", "foil", 12),
                        ("en-47a", "custom", "foil", 1),
                        ("en-47a", "custom", "nonfoil", 4),
                    ]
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
            rusqlite::Connection::open(&path)?.execute(
                "UPDATE inventory_dates SET last_added_at=CASE language WHEN 'en' THEN 500 ELSE 300 END",
                [],
            )?;
            for (sort, first, quantity, second) in [
                ("quantity_asc", "foil", 1, "nonfoil"),
                ("quantity_desc", "nonfoil", 4, "foil"),
            ] {
                for (offset, finish) in [(0, first), (1, second)] {
                    let result = client
                        .call(
                            "search_cards",
                            json!({
                                "collection": true, "language": " CUSTOM ", "rarity": "rare",
                                "query": "Papierlaterne", "sort": sort, "limit": 1, "offset": offset
                            }),
                        )
                        .await?;
                    assert_eq!(result["isError"], false, "{result}");
                    let page = &result["structuredContent"];
                    assert_eq!(page["total"], 2);
                    let row = &page["cards"][0];
                    assert_eq!(row["finish"], finish);
                    assert_eq!(row["last_added_at"], 300);
                    if offset == 0 {
                        assert_eq!(page["next_offset"], 1);
                        assert_eq!(row["owned_quantity"], quantity);
                        assert_eq!(row["owned_copies"].as_array().unwrap().len(), 1);
                        assert_eq!(row["owned_copies"][0]["language"], "custom");
                    }
                }
            }
            let result = client
                .call("search_cards", json!({"language": "custom"}))
                .await?;
            let set = &result["structuredContent"];
            assert_eq!(set["total"], 1);
            assert_eq!(set["cards"][0]["owned_quantity"], 5);
            let result = client
                .call("search_cards", json!({"language": "de"}))
                .await?;
            assert_eq!(result["structuredContent"]["total"], 0);
            Ok(())
        })
    }

    #[test]
    fn search_combines_artist_with_other_filters_and_paginates_owned_finishes() -> Result<()> {
        protocol(async |mut client, path| {
            let mut store = Store::open(&path)?;
            let mut catalog = fixture::catalog();
            for p in &mut catalog.printings {
                p.artists.clear();
            }
            catalog.printings[2]
                .artists
                .push(crate::catalog::ArtistCredit {
                    name: "Front Artist".into(),
                    face: Some("Face A".into()),
                });
            store.cache_full_set(catalog.clone())?;
            store.apply(
                &catalog,
                &Batch {
                    id: Uuid::new_v4(),
                    set: "demo".into(),
                    entries: [
                        ("de-47a", "foil", 2),
                        ("de-47a", "nonfoil", 1),
                        ("en-47a", "foil", 5),
                    ]
                    .into_iter()
                    .map(|(id, finish, quantity)| Entry {
                        printing_id: id.into(),
                        language: if id == "de-47a" { "de" } else { "en" }.into(),
                        finish: finish.into(),
                        quantity,
                    })
                    .collect(),
                },
            )?;
            rusqlite::Connection::open(&path)?.execute_batch(
                "UPDATE inventory_dates SET last_added_at=CASE finish WHEN 'foil' THEN 150 ELSE 200 END;",
            )?;
            let find = |collection, offset| {
                json!({
                    "collection": collection, "query": "Papierlaterne", "card_type": "artifact",
                    "artist": " FRONT Artist ", "offset": offset, "limit": 1,
                })
            };
            let set = client.call("search_cards", find(false, 0)).await?;
            let set = &set["structuredContent"];
            assert_eq!(set["total"], 1);
            assert_eq!(set["cards"][0]["collector_number"], "47a");

            let first = client.call("search_cards", find(true, 0)).await?;
            let first = &first["structuredContent"];
            assert_eq!(first["total"], 2);
            assert_eq!(first["next_offset"], 1);
            assert_eq!(first["cards"][0]["finish"], "nonfoil");
            assert_eq!(first["cards"][0]["last_added_at"], 200);
            assert_eq!(first["cards"][0]["owned_quantity"], 1);
            let second = client.call("search_cards", find(true, 1)).await?;
            let second = &second["structuredContent"]["cards"][0];
            assert_eq!(second["finish"], "foil");
            assert_eq!(second["last_added_at"], 150);
            assert_eq!(second["owned_quantity"], 2);
            assert_eq!(
                second["owned_copies"]
                    .as_array()
                    .context("owned copies")?
                    .len(),
                1
            );
            assert_eq!(second["owned_copies"][0]["printing_id"], "de-47a");
            assert_eq!(second["owned_copies"][0]["finish"], "foil");
            let no_partial = client
                .call("search_cards", json!({"artist":"Front"}))
                .await?;
            assert_eq!(no_partial["structuredContent"]["total"], 0);
            Ok(())
        })
    }

    #[test]
    fn token_search_works_for_cached_sets_and_owned_finishes() -> Result<()> {
        protocol(async |mut client, path| {
            let mut store = Store::open(&path)?;
            let catalog: Catalog = serde_json::from_value(json!({
                "code": "demo", "name": "Paper Garden", "printings": [
                    {"id": "token", "set": "demo", "number": "1", "name": "Paper Coin",
                     "lang": "en", "finishes": ["nonfoil"], "rarity": "common",
                     "card_types": ["artifact"],
                     "classification": {"treatment": {"layout": "token"}}},
                    {"id": "ordinary", "set": "demo", "number": "2", "name": "Paper Clock",
                     "lang": "en", "finishes": ["nonfoil"], "rarity": "common",
                     "card_types": ["artifact"]}
                ]
            }))?;
            store.cache_full_set(catalog.clone())?;
            store.apply(
                &catalog,
                &Batch {
                    id: Uuid::new_v4(),
                    set: catalog.code.clone(),
                    entries: ["token", "ordinary"]
                        .map(|id| Entry {
                            printing_id: id.into(),
                            language: "en".into(),
                            finish: "nonfoil".into(),
                            quantity: 2,
                        })
                        .to_vec(),
                },
            )?;

            for collection in [false, true] {
                let result = client
                    .call(
                        "search_cards",
                        json!({
                            "collection": collection, "tokens_only": true, "card_type": "artifact",
                        }),
                    )
                    .await?;
                let result = &result["structuredContent"];
                assert_eq!(result["total"], 1);
                let card = &result["cards"][0];
                assert_eq!(card["name"], "Paper Coin");
                assert_eq!(card["is_token"], true);
                assert_eq!(card["rarity"], "common");
                assert_eq!(card["owned_quantity"], 2);
            }
            let common = client
                .call("search_cards", json!({"rarity": "common"}))
                .await?;
            assert_eq!(common["structuredContent"]["total"], 1);
            assert_eq!(
                common["structuredContent"]["cards"][0]["name"],
                "Paper Clock"
            );
            assert!(common["structuredContent"]["cards"][0]["is_token"].is_null());

            let conflicting = client
                .call(
                    "search_cards",
                    json!({"rarity": "common", "tokens_only": true}),
                )
                .await?;
            assert_eq!(conflicting["isError"], true);

            let live = printing_results(
                1,
                PrintingPage {
                    cards: vec![CardMatch {
                        set_name: catalog.name.clone(),
                        printing: catalog.printing("token").context("token printing")?.clone(),
                    }],
                    has_more: false,
                },
                None,
            );
            assert_eq!(live["printings"][0]["is_token"], true);
            Ok(())
        })
    }

    #[test]
    fn search_cards_combines_properties_in_sets_collection_and_decks() -> Result<()> {
        protocol(async |mut client, path| {
            let mut store = Store::open(&path)?;
            let mut catalog = fixture::catalog();
            catalog.printings[0].classification = serde_json::from_value(json!({
                "mana_value": 2.5,
                "keywords": ["Flying"],
                "faces": [
                    {"power": "2", "toughness": "4", "types": {
                        "type_line": "Creature — Time Lord", "supertypes": [], "subtypes": ["Time Lord"]
                    }},
                    {"power": "6", "toughness": "1+*", "types": {
                        "type_line": "Artifact — Vehicle", "supertypes": [], "subtypes": ["Vehicle"]
                    }}
                ]
            }))?;
            catalog.printings[0].card_types = vec![crate::catalog::CardType::Creature];
            let deck = store.create_deck("Sky patrol")?;
            let entry = |finish: &str| Entry {
                printing_id: "en-47a".into(),
                language: "en".into(),
                finish: finish.into(),
                quantity: 1,
            };
            store.cache_full_set(catalog.clone())?;
            store.apply_album_batch_to(
                &catalog,
                Batch {
                    id: Uuid::new_v4(),
                    set: catalog.code.clone(),
                    entries: vec![entry("foil"), entry("nonfoil")],
                },
                Some(DeckTarget::Existing(deck.id)),
            )?;

            for mut args in [
                json!({"set": "demo"}),
                json!({"collection": true}),
                json!({"deck": "Sky patrol"}),
            ] {
                args["foils_only"] = json!(true);
                args["card_type"] = json!("creature");
                args["properties"] = json!({
                    "subtype": "time LORD", "keyword": "FLYING", "mana_value": {"max": 2.5},
                    "power": {"min": 2}, "toughness": {"min": 4, "max": 4}
                });
                let result = client.call("search_cards", args).await?;
                assert_eq!(result["isError"], false, "{result}");
                let result = &result["structuredContent"];
                assert_eq!(result["total"], 1);
                assert_eq!(result["cards"][0]["collector_number"], "47a");
                assert_eq!(result["cards"][0]["owned_quantity"], 1);
                assert_eq!(
                    result["cards"][0]["printings"][0]["classification"]["faces"][0]["power"],
                    "2"
                );
            }
            for properties in [
                json!({"subtype": "Time"}),
                json!({"power": {"min": 6}, "toughness": {"min": 4}}),
                json!({"subtype": "Time Lord", "toughness": "variable"}),
                json!({"mana_value": {"max": 2}}),
            ] {
                let result = client
                    .call("search_cards", json!({"properties": properties}))
                    .await?;
                assert_eq!(result["isError"], false, "{result}");
                assert_eq!(result["structuredContent"]["total"], 0);
            }
            let result = client
                .call(
                    "search_cards",
                    json!({"properties": {"toughness": "variable"}}),
                )
                .await?;
            assert_eq!(result["structuredContent"]["total"], 1);
            let result = client
                .call(
                    "search_cards",
                    json!({"card_type": "creature", "properties": {"toughness": "variable"}}),
                )
                .await?;
            assert_eq!(result["structuredContent"]["total"], 0);
            for properties in [
                json!({"mana_value": {"max": -1}}),
                json!({"power": {"min": 5, "max": 3}}),
            ] {
                let result = client
                    .call("search_cards", json!({"properties": properties}))
                    .await?;
                assert_eq!(result["isError"], true, "{result}");
            }
            Ok(())
        })
    }

    #[test]
    fn search_and_lookup_share_the_printing_classification_contract() -> Result<()> {
        protocol(async |mut client, path| {
            let mut db = Store::open(&path)?;
            let mut catalog = fixture::catalog();
            let fields = json!({
                "mana_value": 2.5,
                "color_identity": [],
                "keywords": ["Crew"],
                "treatment": {"full_art": false, "frame_effects": ["showcase"]},
            });
            let printing = &mut catalog.printings[0];
            printing.classification = serde_json::from_value(fields.clone())?;
            let live = printing_results(
                1,
                PrintingPage {
                    cards: vec![CardMatch {
                        set_name: catalog.name.clone(),
                        printing: printing.clone(),
                    }],
                    has_more: false,
                },
                None,
            );
            assert_eq!(live["printings"][0]["classification"], fields);
            db.cache_full_set(catalog.clone())?;
            let saved = client.call("search_cards", json!({"query": "47a"})).await?;
            let variants = saved["structuredContent"]["cards"][0]["printings"]
                .as_array()
                .context("cached printings")?;
            for (id, classification) in [("en-47a", fields), ("ja-47a", Value::Null)] {
                let p = variants
                    .iter()
                    .find(|p| p["printing_id"] == id)
                    .context(id)?;
                assert_eq!(p.get("classification"), Some(&classification));
            }
            Ok(())
        })
    }

    #[test]
    fn search_and_lookup_expose_mana_costs_per_printing() -> Result<()> {
        protocol(async |mut client, path| {
            let mut db = Store::open(&path)?;
            let mut catalog = fixture::catalog();
            let cost = json!(["{X}{W/U}", "{0}"]);
            catalog.printings[0].mana_costs = Some(serde_json::from_value(cost.clone())?);
            catalog.release_year = Some(1996);
            db.cache_full_set(catalog.clone())?;

            let live = printing_results(
                1,
                PrintingPage {
                    cards: vec![CardMatch {
                        set_name: catalog.name.clone(),
                        printing: catalog.printings[0].clone(),
                    }],
                    has_more: false,
                },
                None,
            );
            assert_eq!(live["printings"][0]["mana_costs"], cost);
            let cached = client.call("search_cards", json!({"query": "47a"})).await?;
            assert_eq!(cached["structuredContent"]["set_release_year"], 1996);
            let variants = cached["structuredContent"]["cards"][0]["printings"]
                .as_array()
                .context("cached printings")?;
            for (id, expected) in [("en-47a", cost), ("ja-47a", Value::Null)] {
                let printing = variants
                    .iter()
                    .find(|p| p["printing_id"] == id)
                    .context(id)?;
                assert_eq!(printing.get("mana_costs"), Some(&expected));
            }
            Ok(())
        })
    }

    #[test]
    fn cached_printings_expose_artist_credits_and_their_own_release_year() -> Result<()> {
        protocol(async |mut client, path| {
            let mut db = Store::open(&path)?;
            let mut catalog = fixture::catalog();
            catalog.printings[0].artists = vec![crate::catalog::ArtistCredit {
                name: "Front Artist".into(),
                face: Some("First".into()),
            }];
            catalog.printings[1].artists.clear();
            catalog.printings[1].release_year = None;
            db.cache_full_set(catalog.clone())?;

            let result = client.call("search_cards", json!({"query": "47a"})).await?;
            let variants = result["structuredContent"]["cards"][0]["printings"]
                .as_array()
                .context("printing variants")?;
            let english = variants
                .iter()
                .find(|p| p["printing_id"] == "en-47a")
                .context("English printing")?;
            let japanese = variants
                .iter()
                .find(|p| p["printing_id"] == "ja-47a")
                .context("Japanese printing")?;
            assert_eq!(
                english["artists"],
                json!([{"name":"Front Artist","face":"First"}])
            );
            assert_eq!(english["release_year"], 2001);
            assert_eq!(japanese["artists"], json!([]));
            assert_eq!(japanese["release_year"], Value::Null);
            Ok(())
        })
    }

    #[test]
    fn protocol_initializes_an_offline_collection_with_an_atomic_multi_set_batch() -> Result<()> {
        protocol(async |mut client, path| {
            assert!(!path.exists());
            let mut rows = json!({
                "batch_id": Uuid::new_v4(),
                "entries": [
                    {"name":"Paper Lantern", "set":"DEMO", "set_name":"Demo Box", "collector_number":"47a",
                     "language":"de", "finish":"foil", "quantity":2},
                    {"name":"Moon Castle", "set":"moon", "language":"en", "finish":"nonfoil", "quantity":0},
                    {"name":"Unmarked Card", "collector_number":"47a", "language":"Ancient Greek", "finish":"etched", "quantity":1},
                    {"name":"Another Unmarked Card", "collector_number":"47a", "language":"en", "finish":"nonfoil", "quantity":1},
                ]
            });
            let listing = client.request("tools/list", json!({})).await?;
            assert!(
                listing["tools"]
                    .as_array()
                    .context("missing tools")?
                    .iter()
                    .any(|tool| {
                        tool["name"] == "add_manual_cards"
                            && tool["annotations"]["openWorldHint"] == false
                            && tool["annotations"]["idempotentHint"] == true
                    })
            );
            let invalid = client.call("add_manual_cards", rows.clone()).await?;
            assert_eq!(invalid["isError"], true);
            let db = Store::open(&path)?;
            assert!(db.copies()?.is_empty() && db.sets()?.is_empty());
            rows["entries"][1]["quantity"] = json!(3);
            let accepted = client.call("add_manual_cards", rows.clone()).await?;
            assert_eq!(
                accepted["structuredContent"]["status"], "added",
                "{accepted}"
            );
            let repeat = client.call("add_manual_cards", rows.clone()).await?;
            assert_eq!(repeat["structuredContent"]["status"], "duplicate");
            let stored = client
                .call("search_cards", json!({"set":"demo", "scope":"owned"}))
                .await?;
            let card = &stored["structuredContent"]["cards"][0];
            assert_eq!(card["collector_number"], "47a");
            assert_eq!(card["owned_quantity"], 2);
            assert_eq!(card["printings"][0]["manual"], true);
            let stored = client
                .call("search_cards", json!({"set":"moon", "scope":"owned"}))
                .await?;
            assert_eq!(stored["structuredContent"]["cards"][0]["owned_quantity"], 3);
            assert!(stored["structuredContent"]["cards"][0]["collector_number"].is_null());
            let unknown = client
                .call(
                    "search_cards",
                    json!({"set":"", "scope":"owned", "query":"47a"}),
                )
                .await?;
            assert_eq!(unknown["structuredContent"]["total"], 2);
            assert_eq!(
                unknown["structuredContent"]["cards"][0]["collector_number"],
                "47a"
            );
            rows["entries"][0]["quantity"] = json!(8);
            let conflict = client.call("add_manual_cards", rows).await?;
            assert_eq!(conflict["isError"], true);
            assert_eq!(db.copies()?.len(), 4);
            Ok(())
        })
    }

    #[test]
    fn find_printings_returns_known_badge_metadata_and_available_finishes() -> Result<()> {
        let make = |printing: Printing| CardMatch {
            set_name: "Paper Garden".into(),
            printing,
        };
        let catalog = fixture::catalog();
        let mut colorless = catalog.printing("en-47a").context("fixture")?.clone();
        colorless.finishes = vec!["nonfoil".into(), "foil".into()];
        colorless.rarity = Some(Rarity::Rare);
        colorless.card_types = vec![CardType::Artifact, CardType::Creature];
        colorless.colors = Some(vec![]);
        let mut unknown = catalog.printing("de-47a").context("fixture")?.clone();
        unknown.rarity = None;
        unknown.card_types.clear();
        unknown.colors = None;
        let result = printing_results(
            2,
            PrintingPage {
                cards: vec![make(colorless), make(unknown)],
                has_more: true,
            },
            None,
        );
        assert_eq!(result["page"], 2);
        assert_eq!(result["has_more"], true);
        let first = &result["printings"][0];
        assert_eq!(first["finishes"], json!(["nonfoil", "foil"]));
        assert_eq!(first["rarity"], "rare");
        assert_eq!(first["card_types"], json!(["artifact", "creature"]));
        assert_eq!(first["colors"], json!([]));
        let second = &result["printings"][1];
        assert!(second["rarity"].is_null());
        assert_eq!(second["card_types"], json!([]));
        assert!(second["colors"].is_null());
        Ok(())
    }

    #[test]
    fn find_printings_exposes_the_year_and_image_of_each_exact_version() -> Result<()> {
        let mut printings = fixture::catalog().printings;
        let mut illustrated = printings.remove(0);
        let url =
            "https://cards.scryfall.io/normal/front/0/0/00000000-0000-0000-0000-000000000001.jpg";
        illustrated.image = Some(url.into());
        illustrated.release_year = Some(1996);
        let mut without_metadata = printings.remove(0);
        without_metadata.image = None;
        without_metadata.release_year = None;
        let result = printing_results(
            1,
            PrintingPage {
                cards: [illustrated, without_metadata]
                    .into_iter()
                    .map(|printing| CardMatch {
                        set_name: "Paper Garden".into(),
                        printing,
                    })
                    .collect(),
                has_more: false,
            },
            None,
        );
        let rows = &result["printings"];
        assert_eq!(rows[0]["release_year"], 1996);
        assert_eq!(rows[0]["image_url"], url);
        assert_eq!(rows[1].get("release_year"), Some(&Value::Null));
        assert_eq!(rows[1].get("image_url"), Some(&Value::Null));
        Ok(())
    }

    #[test]
    fn find_printings_only_exposes_saved_quotes_for_offered_finishes() -> Result<()> {
        use crate::sources::{PriceSnapshot, Quote};

        let mut db = Store::open(std::path::Path::new(":memory:"))?;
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
        let mut printing = fixture::catalog()
            .printing("en-47a")
            .context("fixture")?
            .clone();
        printing.finishes = vec!["foil".into()];
        printing.marketplace_id = Some(19);
        let result = PrintingPage {
            cards: vec![CardMatch {
                set_name: "Paper Garden".into(),
                printing,
            }],
            has_more: false,
        };
        let without_prices = printing_results(1, result.clone(), None);
        assert!(
            without_prices["printings"][0]
                .get("cardmarket_trend")
                .is_none()
        );
        let prices = db.prices()?;
        let with_prices = printing_results(1, result, Some(&prices));
        assert_eq!(
            with_prices["printings"][0]["cardmarket_trend"],
            json!([
                {"finish":"foil", "cents":500, "currency":"EUR", "date":"2001-01-02"}
            ])
        );
        Ok(())
    }

    #[test]
    fn album_batch_can_be_retried_after_a_localization_enters_the_cache() -> Result<()> {
        protocol(async |mut client, path| {
            let mut store = Store::open(&path)?;
            let catalog = fixture::catalog();
            let printing = catalog.printing("en-47a").context("fixture")?.clone();
            store.add_printing(
                &CardMatch {
                    printing,
                    set_name: catalog.name.clone(),
                },
                Uuid::new_v4(),
                Entry {
                    printing_id: "en-47a".into(),
                    language: "en".into(),
                    finish: "nonfoil".into(),
                    quantity: 1,
                },
            )?;
            let reviewed = json!({
                "batch_id": Uuid::new_v4(),
                "set": "demo",
                "entries": [{"printing_id": "en-47a", "language": "de", "finish": "foil", "quantity": 2}],
            });
            let first = client.call("add_cards", reviewed.clone()).await?;
            assert_eq!(first["structuredContent"]["status"], "added", "{first}");
            store.cache_full_set(catalog)?;
            let retry = client.call("add_cards", reviewed.clone()).await?;
            assert_eq!(retry["structuredContent"]["status"], "duplicate", "{retry}");
            let mut changed = reviewed;
            changed["entries"][0]["printing_id"] = json!("de-47a");
            let conflict = client.call("add_cards", changed).await?;
            assert_eq!(conflict["isError"], true, "{conflict}");
            let copies = store.copies()?;
            assert_eq!(copies.len(), 2);
            assert!(copies.contains(&Entry {
                printing_id: "en-47a".into(),
                language: "de".into(),
                finish: "foil".into(),
                quantity: 2,
            }));
            Ok(())
        })
    }

    #[test]
    fn protocol_adds_a_reviewed_printing_without_loading_its_full_set() -> Result<()> {
        protocol(async |mut client, path| {
            let mut db = Store::open(&path)?;
            let legacy = fixture::catalog();
            db.cache_full_set(legacy.clone())?;
            let mut printing = legacy.printing("de-47a").context("fixture")?.clone();
            printing.set = "new".into();
            printing.id = "de-new".into();
            let card = CardMatch {
                printing,
                set_name: "New Set".into(),
            };
            db.add_printing(
                &card,
                Uuid::new_v4(),
                Entry {
                    printing_id: "de-new".into(),
                    language: "de".into(),
                    finish: "foil".into(),
                    quantity: 1,
                },
            )?;
            let invalid_search = client.call("find_printings", json!({"name": "a"})).await?;
            assert_eq!(invalid_search["isError"], true);
            let reviewed = json!({
                "batch_id": Uuid::new_v4(),
                "set": "new",
                "entry": {"printing_id": "de-new", "language": "Ancient Greek", "finish": "foil", "quantity": 2},
            });
            let added = client.call("add_printing", reviewed.clone()).await?;
            assert_eq!(added["structuredContent"]["status"], "added", "{added}");
            let repeated = client.call("add_printing", reviewed).await?;
            assert_eq!(repeated["structuredContent"]["status"], "duplicate");
            let selected = client
                .call("search_cards", json!({"set": "new", "scope": "owned"}))
                .await?;
            assert_eq!(
                selected["structuredContent"]["cards"][0]["owned_quantity"],
                3
            );
            assert!(!db.set_catalog("new")?.context("partial set")?.complete);
            let original = client
                .call("search_cards", json!({"scope": "owned"}))
                .await?;
            assert_eq!(original["structuredContent"]["total"], 0);
            Ok(())
        })
    }

    #[test]
    fn add_printing_saves_location_with_copies_and_deck_and_retries_safely() -> Result<()> {
        protocol(async |mut client, path| {
            let mut db = Store::open(&path)?;
            db.cache_full_set(fixture::catalog())?;
            let payload = json!({
                "batch_id": Uuid::new_v4(), "set": "demo",
                "entry": {"printing_id": "de-47a", "language": "de", "finish": "foil", "quantity": 2},
                "deck": "Travel", "storage_location": " Blue Binder "
            });
            let mut invalid = payload.clone();
            invalid["storage_location"] = json!("x".repeat(161));
            assert_eq!(client.call("add_printing", invalid).await?["isError"], true);
            assert!(db.copies()?.is_empty());
            assert!(db.decks()?.is_empty());
            assert!(db.inventory_activity(10)?.is_empty());

            let added = client.call("add_printing", payload.clone()).await?;
            assert_eq!(added["structuredContent"]["status"], "added", "{added}");
            let search = client
                .call(
                    "search_cards",
                    json!({
                        "deck":"Travel","storage_location":"blue binder"
                    }),
                )
                .await?;
            let row = &search["structuredContent"]["cards"][0];
            assert_eq!(row["storage_location"], "Blue Binder");
            assert_eq!(row["owned_quantity"], 2);
            assert_eq!(row["printing_id"], "de-47a");

            db.set_storage_location("demo", "de-47a", "de", "foil", Some("Box Y"))?;
            let retry = client.call("add_printing", payload.clone()).await?;
            assert_eq!(retry["structuredContent"]["status"], "duplicate");
            let mut conflict = payload.clone();
            conflict["storage_location"] = json!("Another binder");
            assert_eq!(
                client.call("add_printing", conflict).await?["isError"],
                true
            );
            assert_eq!(db.inventory_activity(10)?.len(), 1);

            let mut next = payload;
            next["batch_id"] = json!(Uuid::new_v4());
            next["storage_location"] = json!("  ");
            let added = client.call("add_printing", next).await?;
            assert_eq!(added["structuredContent"]["status"], "added");
            let search = client
                .call("search_cards", json!({"deck":"Travel"}))
                .await?;
            assert_eq!(search["structuredContent"]["cards"][0]["owned_quantity"], 4);
            assert_eq!(
                search["structuredContent"]["cards"][0]["storage_location"],
                "Box Y"
            );
            Ok(())
        })
    }

    #[test]
    fn protocol_addition_fills_missing_localized_price_id_without_requiring_a_guide() -> Result<()>
    {
        protocol_with_price_lookup(
            Some(|printing| {
                ensure!(
                    printing.lang == "de" && printing.number == "47a",
                    "unexpected lookup"
                );
                Ok(Some(19))
            }),
            async |mut client, path| {
                let mut db = Store::open(&path)?;
                let mut catalog = fixture::catalog();
                catalog.printings.retain(|p| p.id == "de-47a");
                catalog.printings[0].marketplace_id = None;
                db.cache_full_set(catalog.clone())?;
                let reviewed = json!({
                    "batch_id": Uuid::new_v4(), "set": "demo",
                    "entry": {"printing_id": "de-47a", "language": "de", "finish": "foil", "quantity": 1},
                });
                db.set_setting("price-sync", "on")?;
                let added = client.call("add_printing", reviewed.clone()).await?;
                assert_eq!(added["structuredContent"]["status"], "added", "{added}");
                let repeat = client.call("add_printing", reviewed).await?;
                assert_eq!(repeat["structuredContent"]["status"], "duplicate");
                let cached = db.set_catalog("demo")?.context("demo catalog")?.catalog;
                assert_eq!(
                    cached.printing("de-47a").context("fixture")?.marketplace_id,
                    Some(19)
                );
                assert_eq!(db.copies()?[0].quantity, 1);
                assert!(db.setting("last-price-guide")?.is_none());
                Ok(())
            },
        )
    }

    #[test]
    fn protocol_uses_scryfall_usd_for_finish_quotes_sort_and_deck_value() -> Result<()> {
        use crate::sources::{UsdQuote, UsdSnapshot};

        protocol(async |mut client, path| {
            let mut db = Store::open(&path)?;
            let id = Uuid::new_v4();
            let set: Catalog = serde_json::from_value(json!({
                "code": "demo", "name": "Paper Garden", "printings": [{
                    "id": id, "set": "demo", "number": "12", "name": "Paper Lantern",
                    "lang": "en", "finishes": ["nonfoil", "foil", "etched"], "marketplace_id": 9,
                }]
            }))?;
            db.cache_full_set(set.clone())?;
            db.apply_album_batch_to(
                &set,
                Batch {
                    id: Uuid::new_v4(),
                    set: set.code.clone(),
                    entries: [("nonfoil", 2), ("foil", 1), ("etched", 3)]
                        .into_iter()
                        .map(|(finish, quantity)| Entry {
                            printing_id: id.to_string(),
                            language: "en".into(),
                            finish: finish.into(),
                            quantity,
                        })
                        .collect(),
                },
                Some(DeckTarget::Name("Paper")),
            )?;
            db.save_prices(&sources::PriceSnapshot {
                date: "2026-01-01".into(),
                quotes: vec![sources::Quote {
                    id: 9,
                    finish: "foil",
                    cents: 100_000,
                }],
            })?;
            db.set_price_source(PriceSource::Scryfall)?;
            db.set_setting("price-sync", "on")?;
            db.finish_usd_sync(
                &UsdSnapshot {
                    date: "2026-01-03".into(),
                    quotes: vec![
                        UsdQuote {
                            id,
                            finish: "nonfoil",
                            cents: 100,
                        },
                        UsdQuote {
                            id,
                            finish: "etched",
                            cents: 400,
                        },
                    ],
                },
                Some("test-export"),
            )?;

            let quoted = client
                .call(
                    "refresh_card_price",
                    json!({"set":"demo", "printing_id": id, "finish":"etched"}),
                )
                .await?;
            assert_eq!(
                quoted["structuredContent"],
                json!({"status":"quoted", "scryfall_usd": {
                    "finish":"etched", "cents":400, "currency":"USD", "date":"2026-01-03",
                }})
            );
            let missing = client
                .call(
                    "refresh_card_price",
                    json!({"set":"demo", "printing_id": id, "finish":"foil"}),
                )
                .await?;
            assert_eq!(
                missing["structuredContent"],
                json!({"status":"no_quote", "scryfall_usd":null})
            );
            let result = client
                .call(
                    "search_cards",
                    json!({"collection": true, "sort":"price_desc"}),
                )
                .await?;
            let rows = result["structuredContent"]["cards"]
                .as_array()
                .context("sorted rows")?;
            assert_eq!(
                rows.iter()
                    .map(|card| card["finish"].as_str())
                    .collect::<Vec<_>>(),
                [Some("etched"), Some("nonfoil"), Some("foil")]
            );
            let decks = client.call("list_decks", json!({})).await?;
            assert_eq!(
                decks["structuredContent"]["decks"][0]["estimate"],
                json!({
                    "amount":"14.00", "currency":"USD", "date":"2026-01-03", "priced_copies":5, "total_copies":6,
                })
            );
            let result = PrintingPage {
                cards: vec![CardMatch {
                    set_name: set.name.clone(),
                    printing: set.printing(&id.to_string()).context("printing")?.clone(),
                }],
                has_more: false,
            };
            let details = printing_results(1, result, Some(&db.prices()?));
            assert_eq!(
                details["printings"][0]["scryfall_usd"]
                    .as_array()
                    .context("USD quotes")?
                    .len(),
                2
            );
            assert!(details["printings"][0].get("cardmarket_trend").is_none());
            Ok(())
        })
    }

    #[test]
    fn protocol_price_refresh_quotes_only_the_selected_finish_and_keeps_copies() -> Result<()> {
        use crate::sources::{PriceSnapshot, Quote};

        protocol_with_price_lookup(Some(|_| Ok(Some(19))), async |mut client, path| {
            let mut db = Store::open(&path)?;
            let mut catalog = fixture::catalog();
            catalog.printings.retain(|p| p.id == "de-47a");
            catalog.printings[0].marketplace_id = None;
            db.cache_full_set(catalog.clone())?;
            let args = json!({"set": "demo", "printing_id": "de-47a", "finish": "foil"});
            let batch = json!({
                "batch_id": Uuid::new_v4(), "set": "demo",
                "entries": [{"printing_id": "de-47a", "language": "de", "finish": "foil", "quantity": 2}],
            });
            let added = client.call("add_cards", batch).await?;
            assert_eq!(added["structuredContent"]["status"], "added");
            let before = db.copies()?;
            let disabled = client.call("refresh_card_price", args.clone()).await?;
            assert_eq!(disabled["structuredContent"]["status"], "sync_disabled");
            let cached = db.set_catalog("demo")?.context("demo catalog")?.catalog;
            assert_eq!(
                cached.printing("de-47a").context("fixture")?.marketplace_id,
                None
            );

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
            let refreshed = client.call("refresh_card_price", args).await?;
            assert_eq!(
                refreshed["structuredContent"],
                json!({"status":"quoted", "cardmarket_trend":
                    {"finish":"foil", "cents":500, "currency":"EUR", "date":"2001-01-02"}})
            );
            assert_eq!(db.copies()?, before);
            assert!(db.setting("last-price-attempt")?.is_none());
            Ok(())
        })
    }

    #[test]
    fn protocol_addition_still_saves_when_optional_price_lookup_fails() -> Result<()> {
        protocol_with_price_lookup(
            Some(|_| anyhow::bail!("fixture lookup unavailable")),
            async |mut client, path| {
                let mut db = Store::open(&path)?;
                let mut catalog = fixture::catalog();
                catalog.printings[2].marketplace_id = None;
                db.cache_full_set(catalog.clone())?;
                db.set_setting("price-sync", "on")?;
                let added = client.call("add_printing", json!({
                    "batch_id": Uuid::new_v4(), "set": "demo",
                    "entry": {"printing_id":"de-47a", "language":"de", "finish":"nonfoil", "quantity":1},
                })).await?;
                assert_eq!(added["structuredContent"]["status"], "added", "{added}");
                assert_eq!(db.copies()?[0].quantity, 1);
                Ok(())
            },
        )
    }

    #[test]
    fn protocol_add_is_atomic_retry_safe_and_searchable() -> Result<()> {
        protocol(async |mut client, path| {
            let mut db = Store::open(&path)?;
            db.cache_full_set(fixture::catalog())?;
            let mut batch = json!({
                "batch_id": Uuid::new_v4(),
                "set": "demo",
                "entries": [
                    {"printing_id": "en-47a", "language": "DE", "finish": "foil", "quantity": 2},
                    {"printing_id": "en-47a", "language": "Ancient Greek", "finish": "invalid", "quantity": 1}
                ]
            });
            let failed = client.call("add_cards", batch.clone()).await?;
            assert_eq!(failed["isError"], true);
            assert!(db.copies()?.is_empty());

            batch["entries"][1]["finish"] = json!("nonfoil");
            let added = client.call("add_cards", batch.clone()).await?;
            assert_eq!(added["structuredContent"]["status"], "added", "{added}");
            let repeat = client.call("add_cards", batch.clone()).await?;
            assert_eq!(repeat["structuredContent"]["status"], "duplicate");
            batch["entries"][0]["quantity"] = json!(3);
            assert_eq!(client.call("add_cards", batch).await?["isError"], true);

            let owned = client
                .call(
                    "search_cards",
                    json!({"query": "#0047a", "scope": "owned", "card_type": "artifact"}),
                )
                .await?;
            let row = &owned["structuredContent"]["cards"][0];
            assert_eq!(row["owned_quantity"], 3);
            assert_eq!(
                row["owned_copies"],
                json!([
                    {"printing_id": "en-47a", "language": "ancient greek", "finish": "nonfoil", "quantity": 1},
                    {"printing_id": "de-47a", "language": "de", "finish": "foil", "quantity": 2}
                ])
            );
            let missing = client
                .call("search_cards", json!({"scope": "missing", "query": "47a"}))
                .await?;
            assert_eq!(missing["structuredContent"]["total"], 0);
            Ok(())
        })
    }
}
