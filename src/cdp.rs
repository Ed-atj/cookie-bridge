//! Launch a temporary headless Chromium and read decrypted cookies over CDP.

use std::collections::HashMap;
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::net::TcpStream;
use tokio::process::{Child, Command};
use tokio::time::sleep;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

use crate::cookie::{CdpCookie, select_cookies};
use crate::profile;

#[derive(Debug, Clone)]
pub struct DomainRequest {
    pub domain: String,
    pub landing_url: String,
}

pub struct ExportOptions<'a> {
    pub chromium: &'a Path,
    pub profile: &'a Path,
    pub blocked: &'a [String],
    pub wait_ms: u64,
    pub timeout: Duration,
}

#[derive(Debug, Default)]
pub struct ExportResult {
    pub by_domain: HashMap<String, Vec<CdpCookie>>,
}

/// Copy the profile, launch headless Chromium, and read cookies for each domain.
pub async fn export(opts: &ExportOptions<'_>, requests: &[DomainRequest]) -> Result<ExportResult> {
    let user_data = TempDir::new().context("creating temporary Chromium profile")?;
    profile::copy_profile(opts.profile, user_data.path())?;

    let port = free_port()?;
    let mut child = launch(opts.chromium, user_data.path(), port)?;
    let stderr = Arc::new(Mutex::new(String::new()));
    capture_stderr(&mut child, Arc::clone(&stderr));

    let outcome = async {
        let ws_url = wait_for_target(port, opts.timeout, &mut child, &stderr).await?;
        let mut cdp = Cdp::connect(&ws_url).await?;
        cdp.command("Network.enable", json!({})).await?;
        cdp.command("Page.enable", json!({})).await?;

        let mut result = ExportResult::default();
        for request in requests {
            let navigation = cdp
                .command("Page.navigate", json!({ "url": request.landing_url }))
                .await;
            if let Err(error) = navigation {
                tracing::warn!(
                    domain = %request.domain,
                    %error,
                    "navigation failed; cookie read may still work"
                );
            }
            sleep(Duration::from_millis(opts.wait_ms)).await;

            let urls = cookie_urls(&request.domain, &request.landing_url);
            let response = cdp
                .command("Network.getCookies", json!({ "urls": urls }))
                .await
                .with_context(|| format!("reading cookies for {}", request.domain))?;
            let cookies: Vec<CdpCookie> = serde_json::from_value(
                response
                    .get("cookies")
                    .cloned()
                    .unwrap_or_else(|| Value::Array(Vec::new())),
            )
            .with_context(|| format!("parsing cookies for {}", request.domain))?;
            let selected = select_cookies(cookies, &request.domain, opts.blocked);
            tracing::debug!(
                domain = %request.domain,
                count = selected.len(),
                "read cookies"
            );
            result.by_domain.insert(request.domain.clone(), selected);
        }
        Ok::<_, anyhow::Error>(result)
    }
    .await;

    let _ = child.kill().await;
    let _ = child.wait().await;
    drop(user_data);
    outcome
}

fn launch(chromium: &Path, user_data: &Path, port: u16) -> Result<Child> {
    let mut command = Command::new(chromium);
    command
        .arg("--headless=new")
        .arg("--disable-gpu")
        .arg("--disable-dev-shm-usage")
        .arg("--no-first-run")
        .arg("--no-default-browser-check")
        .arg("--disable-background-networking")
        .arg("--disable-sync")
        .arg("--disable-component-update")
        .arg(format!("--user-data-dir={}", user_data.display()))
        .arg(format!("--remote-debugging-port={port}"))
        .arg("about:blank")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    command
        .spawn()
        .with_context(|| format!("launching {}", chromium.display()))
}

fn capture_stderr(child: &mut Child, buffer: Arc<Mutex<String>>) {
    let Some(stderr) = child.stderr.take() else {
        return;
    };
    tokio::spawn(async move {
        let mut lines = BufReader::new(stderr).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let mut guard = buffer.lock().expect("stderr lock poisoned");
            guard.push_str(&line);
            guard.push('\n');
            if guard.len() > 8_192 {
                let keep = guard.len() - 4_096;
                guard.drain(..keep);
            }
        }
    });
}

fn stderr_snapshot(buffer: &Arc<Mutex<String>>) -> String {
    buffer
        .lock()
        .map(|value| value.trim().to_string())
        .unwrap_or_default()
}

async fn wait_for_target(
    port: u16,
    timeout: Duration,
    child: &mut Child,
    stderr: &Arc<Mutex<String>>,
) -> Result<String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(2))
        .build()
        .context("building DevTools HTTP client")?;
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(status) = child.try_wait()? {
            let details = stderr_snapshot(stderr);
            bail!(
                "Chromium exited with {status} before DevTools was ready{}{}",
                if details.is_empty() { "" } else { ": " },
                details
            );
        }
        for host in ["127.0.0.1", "[::1]"] {
            let url = format!("http://{host}:{port}/json/list");
            let Ok(response) = client.get(&url).send().await else {
                continue;
            };
            if !response.status().is_success() {
                continue;
            }
            let Ok(targets) = response.json::<Vec<DevToolsTarget>>().await else {
                continue;
            };
            if let Some(page) = targets
                .into_iter()
                .find(|target| target.kind == "page" && target.web_socket_url.is_some())
            {
                return Ok(page.web_socket_url.expect("checked above"));
            }
        }
        if Instant::now() >= deadline {
            let details = stderr_snapshot(stderr);
            bail!(
                "timed out waiting for Chromium DevTools{}{}",
                if details.is_empty() { "" } else { ": " },
                details
            );
        }
        sleep(Duration::from_millis(150)).await;
    }
}

#[derive(Debug, Deserialize)]
struct DevToolsTarget {
    #[serde(rename = "type")]
    kind: String,
    #[serde(rename = "webSocketDebuggerUrl")]
    web_socket_url: Option<String>,
}

fn free_port() -> Result<u16> {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0))
        .context("reserving a local port for Chromium")?;
    let port = listener
        .local_addr()
        .context("reading reserved port")?
        .port();
    drop(listener);
    Ok(port)
}

fn cookie_urls(domain: &str, landing: &str) -> Vec<String> {
    let mut urls = vec![landing.to_string()];
    for scheme in ["http", "https"] {
        let url = format!("{scheme}://{domain}/");
        if !urls.contains(&url) {
            urls.push(url);
        }
    }
    urls
}

struct Cdp {
    socket: WebSocketStream<MaybeTlsStream<TcpStream>>,
    next_id: u64,
}

impl Cdp {
    async fn connect(url: &str) -> Result<Self> {
        let (socket, _) = connect_async(url)
            .await
            .with_context(|| format!("connecting to Chromium DevTools at {url}"))?;
        Ok(Self { socket, next_id: 0 })
    }

    async fn command(&mut self, method: &str, params: Value) -> Result<Value> {
        self.next_id += 1;
        let id = self.next_id;
        let payload = json!({ "id": id, "method": method, "params": params }).to_string();
        self.socket
            .send(Message::Text(payload.into()))
            .await
            .with_context(|| format!("sending CDP {method}"))?;

        loop {
            let message = tokio::time::timeout(Duration::from_secs(20), self.socket.next())
                .await
                .with_context(|| format!("timed out waiting for CDP {method}"))?;
            match message {
                Some(Ok(Message::Text(text))) => {
                    let value: Value = serde_json::from_str(text.as_str())
                        .with_context(|| format!("parsing CDP {method} response"))?;
                    if value.get("id").and_then(Value::as_u64) != Some(id) {
                        continue;
                    }
                    if let Some(error) = value.get("error") {
                        bail!("CDP {method} failed: {error}");
                    }
                    return Ok(value.get("result").cloned().unwrap_or(Value::Null));
                }
                Some(Ok(Message::Ping(payload))) => {
                    self.socket.send(Message::Pong(payload)).await?;
                }
                Some(Ok(Message::Close(_))) | None => {
                    bail!("Chromium closed the CDP connection during {method}");
                }
                Some(Ok(_)) => {}
                Some(Err(error)) => return Err(error).context("CDP websocket error"),
            }
        }
    }
}
