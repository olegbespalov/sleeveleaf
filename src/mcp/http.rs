use super::Mcp;
use axum::{
    Router,
    extract::{Request, State},
    http::{StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use rmcp::transport::streamable_http_server::{
    StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    io,
    net::{Ipv4Addr, SocketAddrV4, TcpListener},
    num::NonZeroU16,
    path::PathBuf,
};
use subtle::ConstantTimeEq;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

pub const SETTING: &str = "mcp-http";
const DEFAULT_PORT: u16 = 8765;

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Preference {
    pub enabled: bool,
    pub port: NonZeroU16,
    token: Option<Uuid>,
}

impl Default for Preference {
    fn default() -> Self {
        Self {
            enabled: false,
            port: NonZeroU16::new(DEFAULT_PORT).unwrap_or(NonZeroU16::MIN),
            token: None,
        }
    }
}

impl Preference {
    pub fn from_setting(value: Option<&str>) -> Self {
        value
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or_default()
    }

    pub fn configure(mut self, enabled: bool, port: NonZeroU16) -> Self {
        self.enabled = enabled;
        self.port = port;
        if enabled && self.token.is_none() {
            self.token = Some(Uuid::new_v4());
        }
        self
    }

    pub fn token(self) -> Option<String> {
        self.token.map(|token| token.simple().to_string())
    }
}

pub struct Server {
    pub id: Uuid,
    pub port: NonZeroU16,
    stop: CancellationToken,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

impl Server {
    pub fn bind(
        db: PathBuf,
        port: NonZeroU16,
        token: &str,
    ) -> io::Result<(Self, impl Future<Output = io::Result<()>> + use<>)> {
        let socket = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port.get()))?;
        Self::from_listener(db, socket, token)
    }

    fn from_listener(
        db: PathBuf,
        socket: TcpListener,
        token: &str,
    ) -> io::Result<(Self, impl Future<Output = io::Result<()>> + use<>)> {
        socket.set_nonblocking(true)?;
        let port = NonZeroU16::new(socket.local_addr()?.port())
            .ok_or_else(|| io::Error::other("MCP listener has no port"))?;
        let stop = CancellationToken::new();
        let server = Self {
            id: Uuid::new_v4(),
            port,
            stop: stop.clone(),
        };
        let auth: [u8; 32] = Sha256::digest(token.as_bytes()).into();
        Ok((server, serve(db, socket, stop, auth)))
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}/mcp", self.port)
    }
}

async fn serve(
    db: PathBuf,
    socket: TcpListener,
    stop: CancellationToken,
    auth: [u8; 32],
) -> io::Result<()> {
    let config = StreamableHttpServerConfig::default()
        .with_allowed_hosts(["127.0.0.1", "localhost"])
        .enforce_origin_validation()
        .with_legacy_session_mode(false)
        .with_json_response(true)
        .with_cancellation_token(stop.clone());
    let service = StreamableHttpService::new(
        move || Ok(Mcp::new(db.clone())),
        LocalSessionManager::default().into(),
        config,
    );
    let app = Router::new()
        .route_service("/mcp", service)
        .layer(middleware::from_fn_with_state(auth, authenticate));
    axum::serve(tokio::net::TcpListener::from_std(socket)?, app)
        .with_graceful_shutdown(stop.cancelled_owned())
        .await
}

async fn authenticate(State(expected): State<[u8; 32]>, request: Request, next: Next) -> Response {
    if request.headers().contains_key(header::ORIGIN) {
        // This endpoint is for native MCP clients, not browser origins.
        return StatusCode::FORBIDDEN.into_response();
    }
    let supplied = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("Bearer"))
        .map(|(_, token)| <[u8; 32]>::from(Sha256::digest(token.as_bytes())));
    if supplied.is_none_or(|supplied| !bool::from(expected.ct_eq(&supplied))) {
        return (
            StatusCode::UNAUTHORIZED,
            [(header::WWW_AUTHENTICATE, "Bearer")],
        )
            .into_response();
    }
    next.run(request).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;
    use serde_json::{Value, json};
    use std::time::Duration;

    #[test]
    fn new_install_does_not_enable_http_and_saved_token_survives_disabling() -> Result<()> {
        let default = Preference::from_setting(None);
        assert!(!default.enabled);
        assert!(default.token().is_none());
        let enabled = default.configure(true, default.port);
        assert!(enabled.token().is_some());
        let off = enabled.configure(false, enabled.port);
        let saved = serde_json::to_string(&off)?;
        let reopened = Preference::from_setting(Some(&saved));
        assert!(!reopened.enabled);
        assert_eq!(
            reopened.configure(true, reopened.port).token(),
            enabled.token()
        );
        Ok(())
    }

    #[test]
    fn http_requires_authentication_and_serves_the_same_collection_until_stopped() -> Result<()> {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(async {
                let root = tempfile::tempdir()?;
                let db = root.path().join("collection.sqlite3");
                let socket = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
                let address = socket.local_addr()?;
                let token = Uuid::new_v4().simple().to_string();
                let (server, run) = Server::from_listener(db.clone(), socket, &token)?;
                let serving = tokio::spawn(run);
                let client = reqwest::Client::builder()
                    .no_proxy()
                    // The loopback request can include database setup and writes.
                    .timeout(Duration::from_secs(30))
                    .build()?;
                let url = server.url();
                let init = json!({
                    "jsonrpc": "2.0", "id": 1, "method": "initialize",
                    "params": {
                        "protocolVersion": "2025-11-25",
                        "capabilities": {},
                        "clientInfo": {"name": "integration-test", "version": "1"}
                    }
                });
                let post = || {
                    client.post(&url)
                        .header(header::ACCEPT, "application/json, text/event-stream")
                        .header("MCP-Protocol-Version", "2025-11-25")
                };
                assert_eq!(
                    post().json(&init).send().await?.status(),
                    StatusCode::UNAUTHORIZED
                );
                assert_eq!(
                    post().bearer_auth("different").json(&init).send().await?.status(),
                    StatusCode::UNAUTHORIZED
                );
                assert_eq!(
                    post().bearer_auth(&token)
                        .header(header::ORIGIN, "https://not-local.example")
                        .json(&init).send().await?.status(),
                    StatusCode::FORBIDDEN
                );
                assert_eq!(
                    post().bearer_auth(&token)
                        .header(header::HOST, "not-local.example")
                        .json(&init).send().await?.status(),
                    StatusCode::FORBIDDEN
                );
                let hello: Value = post().bearer_auth(&token).json(&init).send().await?
                    .error_for_status()?.json().await?;
                assert_eq!(hello["result"]["serverInfo"]["name"], "sleeveleaf");
                let reply: Value = post().bearer_auth(&token).json(&json!({
                    "jsonrpc": "2.0", "id": 2, "method": "tools/call",
                    "params": {
                        "name": "add_manual_cards",
                        "arguments": {
                            "batch_id": Uuid::new_v4(),
                            "entries": [{"name": "Sample", "language": "en", "finish": "foil", "quantity": 2}]
                        }
                    }
                })).send().await?.error_for_status()?.json().await?;
                assert_eq!(reply["result"]["structuredContent"]["status"], "added");
                assert_eq!(crate::store::Store::open_existing(&db, false)?.copies()?.first().map(|row| row.quantity), Some(2));

                drop(server);
                tokio::time::timeout(Duration::from_secs(5), serving).await???;
                let rebound = TcpListener::bind(address)?;
                assert_eq!(rebound.local_addr()?, address);
                Ok(())
            })
    }
}
