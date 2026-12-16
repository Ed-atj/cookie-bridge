//! Orchestration: export cookies, then create one Diting session per domain.

use std::net::Ipv4Addr;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde::Serialize;
use url::Url;

use crate::cdp::{self, DomainRequest, ExportOptions};
use crate::config::Settings;
use crate::cookie::cookie_names;
use crate::diting::DitingClient;
use crate::domain::{is_blocked, normalize_domain};

#[derive(Debug, Clone, Default)]
pub struct SyncRequest {
    pub domains: Vec<String>,
    pub url: Option<String>,
    pub dry_run: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct DomainResult {
    pub domain: String,
    pub landing_url: String,
    pub cookie_count: usize,
    pub cookie_names: Vec<String>,
    pub session_id: Option<String>,
    pub verified: bool,
    pub missing: Vec<String>,
    pub dry_run: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

pub async fn run(settings: &Settings, request: SyncRequest) -> Result<Vec<DomainResult>> {
    let mut domains = Vec::new();
    for input in &request.domains {
        let domain =
            normalize_domain(input).with_context(|| format!("invalid domain or URL: {input}"))?;
        if is_blocked(&domain, &settings.blocked_domains) {
            bail!(
                "refusing {domain}: blocked by policy ({})",
                settings.blocked_domains.join(", ")
            );
        }
        if !domains.contains(&domain) {
            domains.push(domain);
        }
    }
    if domains.is_empty() {
        bail!("no domains supplied");
    }
    if request.url.is_some() && domains.len() > 1 {
        bail!("--url accepts only one domain");
    }

    let mut landing = Vec::with_capacity(domains.len());
    for domain in &domains {
        let url = landing_url(domain, request.url.as_deref())?;
        landing.push(DomainRequest {
            domain: domain.clone(),
            landing_url: url,
        });
    }

    let exported = cdp::export(
        &ExportOptions {
            chromium: &settings.chromium,
            profile: &settings.profile,
            blocked: &settings.blocked_domains,
            wait_ms: settings.navigation_wait_ms,
            timeout: Duration::from_secs(settings.chromium_timeout_secs),
        },
        &landing,
    )
    .await?;

    let client = DitingClient::new(&settings.diting_url)?;
    let health = if request.dry_run {
        None
    } else {
        Some(client.health().await.context(
            "Diting is not running or not reachable; start it with `DITING_BIND=127.0.0.1:8089 diting`",
        )?)
    };
    if let Some(health) = &health {
        tracing::debug!(status = %health.status, "Diting is ready");
    }

    let dry_run = request.dry_run;
    let mut results = Vec::with_capacity(domains.len());
    for request in &landing {
        let cookies = exported
            .by_domain
            .get(&request.domain)
            .cloned()
            .unwrap_or_default();
        let mut result = DomainResult {
            domain: request.domain.clone(),
            landing_url: request.landing_url.clone(),
            cookie_count: cookies.len(),
            cookie_names: cookie_names(&cookies),
            session_id: None,
            verified: false,
            missing: Vec::new(),
            dry_run,
            error: None,
        };
        if dry_run {
            results.push(result);
            continue;
        }
        if cookies.is_empty() {
            result.error = Some("no cookies found for this domain".to_string());
            results.push(result);
            continue;
        }
        match client.create_session(&request.landing_url, &cookies).await {
            Ok(outcome) => {
                result.session_id = Some(outcome.session_id);
                result.verified =
                    outcome.missing.is_empty() && outcome.verified_count == outcome.cookie_count;
                result.missing = outcome.missing;
                result.cookie_count = outcome.cookie_count;
            }
            Err(error) => {
                result.error = Some(format!("{error:#}"));
            }
        }
        results.push(result);
    }
    Ok(results)
}

fn landing_url(domain: &str, override_url: Option<&str>) -> Result<String> {
    if let Some(url) = override_url {
        let parsed = Url::parse(url).with_context(|| format!("invalid --url {url:?}"))?;
        if !matches!(parsed.scheme(), "http" | "https") {
            bail!("--url must be http or https");
        }
        let host = parsed.host_str().context("--url has no host")?;
        let host = normalize_domain(host).context("--url has an invalid host")?;
        if host != domain && !host.ends_with(&format!(".{domain}")) {
            bail!("--url host {host} does not match domain {domain}");
        }
        return Ok(url.to_string());
    }
    if domain.parse::<Ipv4Addr>().is_ok() {
        return Ok(format!("http://{domain}/"));
    }
    Ok(format!("https://{domain}/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn landing_uses_https_for_names_and_http_for_ipv4() {
        assert_eq!(
            landing_url("example.com", None).unwrap(),
            "https://example.com/"
        );
        assert_eq!(landing_url("127.0.0.1", None).unwrap(), "http://127.0.0.1/");
    }

    #[test]
    fn landing_rejects_non_http() {
        assert!(landing_url("example.com", Some("ftp://example.com")).is_err());
    }

    #[test]
    fn landing_host_must_match_domain() {
        assert!(landing_url("github.com", Some("https://evil.example/")).is_err());
        assert!(landing_url("github.com", Some("https://api.github.com/")).is_ok());
        assert!(landing_url("api.github.com", Some("https://github.com/")).is_err());
    }
}
