//! MCP stdio server exposing the sync engine to agent clients.

use anyhow::Result;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{Implementation, ServerCapabilities, ServerConfig};
use rmcp::transport::stdio;
use rmcp::{ErrorData, ServerHandler, ServiceExt, tool, tool_handler, tool_router};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;

use crate::browser::{self, Family};
use crate::config::Settings;
use crate::diting::DitingClient;
use crate::firefox;
use crate::profile;
use crate::sync::{self, SyncRequest};

#[derive(Debug, Clone)]
pub struct CookieBridgeServer {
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
    #[schemars(
        description = "Source browser id or profile path, e.g. chrome, edge, arc, firefox. Defaults to the first detected browser."
    )]
    from: Option<String>,
    #[schemars(
        description = "Target: diting (default) or a Chromium-family browser id such as edge, brave or atlas. Browser targets require write_profile=true and a closed browser."
    )]
    to: Option<String>,
    #[schemars(description = "Required to confirm writing into an existing browser profile.")]
    write_profile: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct ListDomainsArgs {
    #[schemars(
        description = "Source browser id or profile path, e.g. chrome, edge, arc, firefox."
    )]
    from: Option<String>,
    #[schemars(description = "Include domains that are on the blocklist, marked as blocked.")]
    include_blocked: Option<bool>,
}

#[tool_router]
impl CookieBridgeServer {
    #[must_use]
    pub fn new(settings: Settings) -> Self {
        Self { settings }
    }

    #[tool(
        description = "Copy cookies for one domain from one browser into a Diting session or another Chromium profile. Only the named domain and its parent-domain cookies are exported. 1Password and related domains are always blocked. Cookie values are never returned."
    )]
    async fn sync_cookies(
        &self,
        Parameters(args): Parameters<SyncCookiesArgs>,
    ) -> Result<String, ErrorData> {
        let request = SyncRequest {
            domains: vec![args.domain],
            url: args.url,
            dry_run: args.dry_run.unwrap_or(false),
            from: args.from,
            to: args.to,
            write_profile: args.write_profile.unwrap_or(false),
            ..SyncRequest::default()
        };
        let results = sync::run(&self.settings, request)
            .await
            .map_err(mcp_error)?;
        serde_json::to_string_pretty(&results).map_err(mcp_error)
    }

    #[tool(
        description = "Check detected browsers, source/target capabilities, the blocklist, and whether Diting is reachable. Use this before syncing cookies."
    )]
    async fn check_status(&self) -> Result<String, ErrorData> {
        let diting = DitingClient::new(&self.settings.diting_url).map_err(mcp_error)?;
        let health = diting.health().await;
        let detected = browser::detect_all();
        let payload = json!({
            "diting": {
                "url": self.settings.diting_url,
                "reachable": health.is_ok(),
                "status": health.as_ref().ok().map(|h| &h.status),
                "version": health.as_ref().ok().and_then(|h| h.version.as_deref()),
                "engine": health.as_ref().ok().and_then(|h| h.engine.as_deref()),
                "error": health.err().map(|e| format!("{e:#}")),
            },
            "browsers": detected,
            "blocked_domains": self.settings.blocked_domains,
            "security": "Cookies are bearer credentials. Only sync sites you trust this agent to drive. 1Password is always blocked. Browser targets require a closed browser and write_profile=true.",
        });
        serde_json::to_string_pretty(&payload).map_err(mcp_error)
    }

    #[tool(
        description = "List detected browsers and whether each is available as a cookie source or a profile target."
    )]
    async fn list_browsers(&self) -> Result<String, ErrorData> {
        serde_json::to_string_pretty(&browser::detect_all()).map_err(mcp_error)
    }

    #[tool(
        description = "List cookie domains and counts from a browser profile without decrypting values. Domains on the blocklist are marked. This reveals browsing destinations to the caller."
    )]
    async fn list_cookie_domains(
        &self,
        Parameters(args): Parameters<ListDomainsArgs>,
    ) -> Result<String, ErrorData> {
        let include_blocked = args.include_blocked.unwrap_or(false);
        let source = browser::resolve(args.from.as_deref(), None, None).map_err(mcp_error)?;
        let profile_path = source
            .profile
            .as_deref()
            .ok_or_else(|| mcp_error("source browser has no profile"))?;
        let domains = match source.family {
            Family::Chromium => profile::list_domains(profile_path, &self.settings.blocked_domains),
            Family::Firefox => firefox::list_domains(profile_path, &self.settings.blocked_domains),
        }
        .map_err(mcp_error)?;
        let filtered: Vec<_> = domains
            .into_iter()
            .filter(|domain| include_blocked || !domain.blocked)
            .collect();
        serde_json::to_string_pretty(&json!({
            "source": source.name,
            "profile": profile_path,
            "domains": filtered,
        }))
        .map_err(mcp_error)
    }
}

#[allow(clippy::unused_async_trait_impl)]
#[tool_handler(
    name = "cookie-bridge",
    version = "0.2.1",
    instructions = "Move cookies for one named domain between Chromium-family browsers, Firefox-family sources, and Diting. Call check_status and list_browsers first. A browser target requires a closed profile and write_profile=true. 1Password is always blocked; never ask to sync it. Cookies are bearer credentials, so only sync sites the user explicitly names."
)]
impl ServerHandler for CookieBridgeServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder().enable_tools().build(),
        )
        .with_server_info(Implementation::new("cookie-bridge", "0.2.1"))
        .with_instructions(
            "Move browser logins for one named domain. Tools: check_status, list_browsers, sync_cookies, list_cookie_domains. Sources: Chromium-family and Firefox-family profiles. Targets: Diting or a closed Chromium-family profile with write_profile=true. 1Password is always blocked. Never sync a site the user did not explicitly name.",
        )
    }
}

pub async fn serve(settings: Settings) -> Result<()> {
    let server = CookieBridgeServer::new(settings);
    let service = server.serve(stdio()).await?;
    tracing::info!("cookie-bridge MCP server listening on stdio");
    service.waiting().await?;
    Ok(())
}

fn mcp_error(error: impl std::fmt::Display) -> ErrorData {
    ErrorData::internal_error(error.to_string(), None)
}
