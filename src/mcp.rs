use crate::{
    album::{self, ColorFilter, FactionFilter, Filters, Scope, TypeFilter},
    catalog::{Batch, Catalog, Entry, Printing, Rarity, normalize},
    store::{MAX_BATCH, Receipt, Store},
};
use anyhow::{Context, Result, ensure};
use rmcp::{
    ServerHandler, ServiceExt,
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{CallToolResult, ContentBlock, Implementation, ServerCapabilities, ServerConfig},
    tool, tool_handler, tool_router,
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::HashMap, path::PathBuf};
use uuid::Uuid;

const MAX_PAGE: usize = 100;
const NO_SET: &str = "No set loaded. Load a set in Sleeveleaf first.";

#[derive(Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
struct SearchCards {
    /// Collector number, English name, or any available printed name.
    query: String,
    scope: Scope,
    rarity: Option<Rarity>,
    card_type: TypeFilter,
    /// Single colors include multicolor cards of that color. Uses card colors, not color identity.
    color: ColorFilter,
    /// Exact faction name, case-insensitive, including local overrides.
    faction: Option<String>,
    /// Only cards without a faction. Cannot be combined with a faction name.
    no_faction: bool,
    /// Skip this many matching collector numbers.
    offset: usize,
    #[schemars(range(min = 1, max = MAX_PAGE))]
    limit: usize,
}

impl Default for SearchCards {
    fn default() -> Self {
        Self {
            query: String::new(),
            scope: Scope::All,
            rarity: None,
            card_type: TypeFilter::Any,
            color: ColorFilter::Any,
            faction: None,
            no_faction: false,
            offset: 0,
            limit: 20,
        }
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct AddCards {
    /// A new UUID for this addition. Reuse it with the same entries if retrying.
    batch_id: Uuid,
    /// Set code returned by search_cards.
    set: String,
    /// Use printing IDs and supported finishes returned by search_cards.
    #[schemars(length(min = 1, max = MAX_BATCH))]
    entries: Vec<Entry>,
}

struct Mcp {
    db: PathBuf,
    router: ToolRouter<Self>,
}

#[tool_handler(router = self.router)]
impl ServerHandler for Mcp {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("sleeveleaf", env!("CARGO_PKG_VERSION")))
    }
}

#[tool_router]
impl Mcp {
    fn new(db: PathBuf) -> Self {
        Self {
            db,
            router: Self::tool_router(),
        }
    }

    #[tool(
        description = "Search Sleeveleaf's loaded set, or list it with an empty query. Combine ownership scope, rarity, type, color and faction. Returns one row per collector number, with available printing IDs and owned copies.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn search_cards(&self, Parameters(input): Parameters<SearchCards>) -> CallToolResult {
        self.with_store(false, move |db| search(db, input)).await
    }

    #[tool(
        description = "Add reviewed copies to the loaded Sleeveleaf collection. The whole batch succeeds or none is added. Reusing the same batch ID and entries does not add copies twice.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn add_cards(&self, Parameters(input): Parameters<AddCards>) -> CallToolResult {
        self.with_store(true, move |db| {
            let catalog = loaded_catalog(db)?;
            let batch = Batch {
                id: input.batch_id,
                set: input.set,
                entries: input.entries,
            };
            let receipt = db.apply_album_batch(&catalog, batch)?;
            Ok(json!({
                "batch_id": input.batch_id,
                "status": match receipt {
                    Receipt::Added => "added",
                    Receipt::Duplicate => "duplicate",
                },
            }))
        })
        .await
    }

    async fn with_store(
        &self,
        write: bool,
        operation: impl FnOnce(&mut Store) -> Result<Value> + Send + 'static,
    ) -> CallToolResult {
        let path = self.db.clone();
        let result = tokio::task::spawn_blocking(move || {
            ensure!(path.try_exists()?, NO_SET);
            operation(&mut Store::open_existing(&path, write)?)
        })
        .await;
        match result {
            Ok(Ok(value)) => CallToolResult::structured(value),
            Ok(Err(error)) => CallToolResult::error(vec![ContentBlock::text(error.to_string())]),
            Err(_) => CallToolResult::error(vec![ContentBlock::text("Collection task failed")]),
        }
    }
}

pub fn run(db: PathBuf) -> Result<()> {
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

fn loaded_catalog(db: &Store) -> Result<Catalog> {
    db.catalog()?.context(NO_SET)
}

fn search(db: &Store, input: SearchCards) -> Result<Value> {
    ensure!((1..=MAX_PAGE).contains(&input.limit), "invalid page limit");
    let faction = match (input.faction.as_deref().map(normalize), input.no_faction) {
        (None, false) => FactionFilter::Any,
        (None, true) => FactionFilter::Unassigned,
        (Some(name), false) if !name.is_empty() => FactionFilter::Named(name),
        _ => anyhow::bail!("Provide a nonempty faction name or select no_faction, not both."),
    };
    let filters = Filters {
        scope: input.scope,
        query: input.query,
        rarity: input.rarity,
        card_type: input.card_type,
        color: input.color,
        faction,
    };
    let catalog = loaded_catalog(db)?;
    let copies = db.copies()?;
    let overrides = db.faction_labels(&catalog.code)?;
    let owned = album::owned_by_number(&catalog, &copies);
    let matches = filters.cards(&catalog, &owned, &overrides);
    let factions = album::factions_by_number(&catalog, &overrides);
    let mut variants = HashMap::<&str, Vec<&Printing>>::new();
    for printing in &catalog.printings {
        variants.entry(&printing.number).or_default().push(printing);
    }
    let mut inventory = HashMap::<&str, Vec<&Entry>>::new();
    for entry in &copies {
        inventory.entry(&entry.printing_id).or_default().push(entry);
    }
    let cards: Vec<_> = matches
        .iter()
        .skip(input.offset)
        .take(input.limit)
        .map(|p| {
            let printings = variants.get(p.number.as_str()).into_iter().flatten();
            let owned_copies: Vec<_> = printings
                .clone()
                .flat_map(|p| inventory.get(p.id.as_str()).into_iter().flatten())
                .collect();
            let printings: Vec<_> = printings
                .map(|p| {
                    json!({
                        "printing_id": p.id,
                        "language": p.lang,
                        "printed_name": p.printed_name,
                        "finishes": p.finishes,
                    })
                })
                .collect();
            json!({
                "collector_number": p.number,
                "name": p.name,
                "rarity": p.rarity,
                "card_types": p.card_types,
                "colors": p.colors,
                "factions": factions.get(p.number.as_str()).map_or(&[][..], Vec::as_slice),
                "owned_quantity": owned.get(&p.number).copied().unwrap_or_default(),
                "owned_copies": owned_copies,
                "printings": printings,
            })
        })
        .collect();
    let end = input.offset.saturating_add(cards.len());
    Ok(json!({
        "set": catalog.code,
        "set_name": catalog.name,
        "total": matches.len(),
        "next_offset": (end < matches.len()).then_some(end),
        "cards": cards,
    }))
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
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(async {
                tokio::time::timeout(std::time::Duration::from_secs(10), async {
                    let temp = tempfile::tempdir()?;
                    let path = temp.path().join("collection.sqlite3");
                    let (client_io, server_io) = tokio::io::duplex(8192);
                    let server = tokio::spawn(Mcp::new(path.clone()).serve(server_io));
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
                .await?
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

            let db = Store::open(&path)?;
            let mut catalog = fixture::catalog();
            for p in &mut catalog.printings {
                if p.number == "47a" {
                    p.colors = Some(vec![CardColor::Blue, CardColor::Red]);
                    p.card_types.push(CardType::Instant);
                } else {
                    p.factions.clear();
                }
            }
            db.save_catalog(&catalog)?;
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
    fn protocol_add_is_atomic_retry_safe_and_searchable() -> Result<()> {
        protocol(async |mut client, path| {
            let db = Store::open(&path)?;
            db.save_catalog(&fixture::catalog())?;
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
