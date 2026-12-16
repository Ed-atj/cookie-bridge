//! MCP stdio server exposing the sync engine to agent clients.

use anyhow::Result;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{Implementation, ServerCapabilities, ServerConfig};
use rmcp::transport::stdio;
use rmcp::{ErrorData, ServerHandler, ServiceExt, tool, tool_handler, tool_router};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;

use crate::config::Settings;
use crate::diting::DitingClient;
use crate::profile;
use crate::sync::{self, SyncRequest};

#[derive(Debug, Clone)]
pub struct DitingCookieSyncServer {
    settings: Settings,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct SyncCookiesArgs {
    #[schemars(
        description = "Domain to sync, e.g. github.com or mail.google.com. Do not include a scheme or path."
    )]
    domain: String,
    #[schemars(
        description = "Optional landing URL; defaults to https://<domain>/ (http for IPv4)."
    )]
    url: Option<String>,
    #[schemars(
        description = "Only list the cookie names/count and do not create a Diting session."
    )]
    dry_run: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct ListDomainsArgs {
    #[schemars(description = "Include domains that are on the blocklist, marked as blocked.")]
    include_blocked: Option<bool>,
}

#[tool_router]
impl DitingCookieSyncServer {
    #[must_use]
    pub fn new(settings: Settings) -> Self {
        Self { settings }
    }

    #[tool(
        description = "Copy cookies for one domain from the local Chromium profile into a new Diting session. Only the named domain (and its parent-domain cookies) is exported. 1Password and related domains are always blocked. Cookie values are never returned."
    )]
    async fn sync_cookies(
        &self,
        Parameters(args): Parameters<SyncCookiesArgs>,
    ) -> Result<String, ErrorData> {
        let request = SyncRequest {
            domains: vec![args.domain],
            url: args.url,
            dry_run: args.dry_run.unwrap_or(false),
        };
        let results = sync::run(&self.settings, request)
            .await
            .map_err(mcp_error)?;
        serde_json::to_string_pretty(&results).map_err(mcp_error)
    }

    #[tool(
        description = "Check the local Chromium profile, Chromium binary, blocklist, and whether Diting is reachable. Use this before syncing cookies."
    )]
    async fn check_status(&self) -> Result<String, ErrorData> {
        let diting = DitingClient::new(&self.settings.diting_url).map_err(mcp_error)?;
        let health = diting.health().await;
        let payload = json!({
            "diting": {
                "url": self.settings.diting_url,
                "reachable": health.is_ok(),
                "status": health.as_ref().ok().map(|h| &h.status),
                "version": health.as_ref().ok().and_then(|h| h.version.as_deref()),
                "engine": health.as_ref().ok().and_then(|h| h.engine.as_deref()),
                "error": health.err().map(|e| format!("{e:#}")),
            },
            "chromium": {
                "binary": self.settings.chromium,
                "profile": self.settings.profile,
            },
            "blocked_domains": self.settings.blocked_domains,
            "security": "Cookies are bearer credentials. Only sync sites you trust this agent to drive. 1Password is always blocked.",
        });
        serde_json::to_string_pretty(&payload).map_err(mcp_error)
    }

    #[tool(
        description = "List cookie domains and counts from the Chromium profile without decrypting values. Domains on the blocklist are marked. This reveals browsing destinations to the caller."
    )]
    async fn list_cookie_domains(
        &self,
        Parameters(args): Parameters<ListDomainsArgs>,
    ) -> Result<String, ErrorData> {
        let include_blocked = args.include_blocked.unwrap_or(false);
        let domains = profile::list_domains(&self.settings.profile, &self.settings.blocked_domains)
            .map_err(mcp_error)?;
        let filtered: Vec<_> = domains
            .into_iter()
            .filter(|domain| include_blocked || !domain.blocked)
            .collect();
        serde_json::to_string_pretty(&filtered).map_err(mcp_error)
    }
}

#[allow(clippy::unused_async_trait_impl)]
#[tool_handler(
    name = "diting-cookie-sync",
    version = "0.1.0",
    instructions = "Sync cookies from the local Chromium profile into a temporary Diting session. Call check_status first, then sync_cookies with one domain. 1Password is always blocked; never ask to sync it. Cookies are bearer credentials, so only sync sites the user explicitly names."
)]
impl ServerHandler for DitingCookieSyncServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder().enable_tools().build(),
        )
        .with_server_info(Implementation::new("diting-cookie-sync", "0.1.0"))
        .with_instructions(
            "Sync cookies from the local Chromium profile into a temporary Diting session. Tools: check_status, sync_cookies, list_cookie_domains. 1Password is always blocked. Never sync a site the user did not explicitly name.",
        )
    }
}

pub async fn serve(settings: Settings) -> Result<()> {
    let server = DitingCookieSyncServer::new(settings);
    let service = server.serve(stdio()).await?;
    tracing::info!("diting-cookie-sync MCP server listening on stdio");
    service.waiting().await?;
    Ok(())
}

fn mcp_error(error: impl std::fmt::Display) -> ErrorData {
    ErrorData::internal_error(error.to_string(), None)
}
