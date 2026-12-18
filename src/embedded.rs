//! Detecting built-in browsers in Electron/VS Code-style AI apps.
//!
//! These apps do not expose normal browser profiles. Their embedded browsers
//! use Chromium partitions such as `Partitions/t3code-preview-*`. The reliable
//! way to read or write them is a live CDP endpoint after launching the app
//! with `--remote-debugging-port`.

use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct EmbeddedTarget {
    pub id: String,
    pub app: String,
    pub app_path: Option<PathBuf>,
    pub data_dir: Option<PathBuf>,
    pub partition: Option<String>,
    pub cookie_db: Option<PathBuf>,
    pub launch: Option<String>,
    pub note: Option<String>,
}

/// Filter the built-in app inventory without returning unrelated app paths.
pub fn matching(app: Option<&str>) -> Vec<EmbeddedTarget> {
    let mut targets = detect();
    if let Some(app) = app {
        targets.retain(|target| target.matches(app));
    }
    targets
}

impl EmbeddedTarget {
    pub fn matches(&self, name: &str) -> bool {
        self.id.eq_ignore_ascii_case(name)
            || self.app.eq_ignore_ascii_case(name)
            || (self.id == "t3code"
                && ["t3", "t3-code", "T3 Code"]
                    .iter()
                    .any(|alias| name.eq_ignore_ascii_case(alias)))
    }
}

fn t3_entry(apps: &Path, support: &Path) -> EmbeddedTarget {
    // Preserve the original choice when both channels are installed.
    let beta = "T3 Code (Beta)";
    let stable = "T3 Code";
    let app = if !apps.join(format!("{beta}.app")).is_dir()
        && apps.join(format!("{stable}.app")).is_dir()
    {
        stable
    } else {
        beta
    };
    entry(
        "t3code",
        app,
        apps,
        &support.join("t3code-v2"),
        Some("t3code-preview-"),
        &format!(r#"open -a "{app}" --args --remote-debugging-port=9222"#),
    )
}

/// Detect known AI/IDE apps with embedded Chromium browsers.
#[must_use]
pub fn detect() -> Vec<EmbeddedTarget> {
    let Some(home) = dirs::home_dir() else {
        return Vec::new();
    };
    let support = home.join("Library").join("Application Support");
    let apps = PathBuf::from("/Applications");
    let mut out = vec![
        t3_entry(&apps, &support),
        entry(
            "codex",
            "ChatGPT",
            &apps,
            &support.join("Codex"),
            Some("codex-browser-app"),
            "open -a \"ChatGPT\" --args --remote-debugging-port=9223",
        ),
        entry(
            "claude",
            "Claude",
            &apps,
            &support.join("Claude"),
            None,
            "open -a \"Claude\" --args --remote-debugging-port=9228",
        ),
        entry(
            "vscode",
            "Visual Studio Code",
            &apps,
            &support.join("Code"),
            None,
            "open -a \"Visual Studio Code\" --args --remote-debugging-port=9227",
        ),
        entry(
            "antigravity",
            "Antigravity",
            &apps,
            &support.join("Antigravity"),
            Some("hub-browser-"),
            "open -a \"Antigravity\" --args --remote-debugging-port=9224",
        ),
        entry(
            "cursor",
            "Cursor",
            &apps,
            &support.join("Cursor"),
            Some("cursor-browser"),
            "open -a \"Cursor\" --args --remote-debugging-port=9225",
        ),
        entry(
            "windsurf",
            "Windsurf",
            &apps,
            &support.join("Windsurf"),
            None,
            "launch Windsurf with --remote-debugging-port=9226",
        ),
    ];
    if support.join("JetBrains").is_dir() {
        out.push(EmbeddedTarget {
            id: "jetbrains".to_string(),
            app: "JetBrains IDEs".to_string(),
            app_path: None,
            data_dir: Some(support.join("JetBrains")),
            partition: None,
            cookie_db: None,
            launch: None,
            note: Some(
                "JCEF embedded browser; cookie sync needs JetBrains JVM/remote-debugging options and is not implemented."
                    .to_string(),
            ),
        });
    }
    if apps.join("PandaCode.app").exists() {
        out.push(EmbeddedTarget {
            id: "pandacode".to_string(),
            app: "PandaCode".to_string(),
            app_path: Some(apps.join("PandaCode.app")),
            data_dir: Some(support.join("ai.pandacode.desktop")),
            partition: None,
            cookie_db: None,
            launch: None,
            note: Some(
                "No Chromium Cookies store found; PandaCode appears to use WebKit/Tauri, so CDP cookie sync is unavailable."
                    .to_string(),
            ),
        });
    }
    out
}

fn entry(
    id: &str,
    app: &str,
    apps: &Path,
    data_dir: &Path,
    partition_prefix: Option<&str>,
    launch: &str,
) -> EmbeddedTarget {
    let app_path = ["app", "App"].iter().find_map(|suffix| {
        let path = apps.join(format!("{app}.{suffix}"));
        path.is_dir().then_some(path)
    });
    let partition = partition_prefix.and_then(|prefix| find_partition(data_dir, prefix));
    let cookie_db = partition
        .as_ref()
        .and_then(|partition| find_cookie_db(&data_dir.join("Partitions").join(partition)))
        .or_else(|| find_cookie_db(data_dir));
    let launch = app_path
        .as_ref()
        .map(|_| launch.to_string())
        .or_else(|| Some(launch.to_string()));
    EmbeddedTarget {
        id: id.to_string(),
        app: app.to_string(),
        app_path,
        data_dir: data_dir.is_dir().then(|| data_dir.to_path_buf()),
        partition,
        cookie_db,
        launch,
        note: None,
    }
}

fn find_partition(data_dir: &Path, prefix: &str) -> Option<String> {
    let entries = fs::read_dir(data_dir.join("Partitions")).ok()?;
    let mut matches = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().to_string();
            (name.starts_with(prefix) && entry.path().is_dir()).then_some(name)
        })
        .collect::<Vec<_>>();
    matches.sort();
    matches.into_iter().next()
}

fn find_cookie_db(dir: &Path) -> Option<PathBuf> {
    if dir.join("Cookies").is_file() {
        return Some(dir.join("Cookies"));
    }
    if dir.join("Network/Cookies").is_file() {
        return Some(dir.join("Network/Cookies"));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn t3_recognizes_both_bundles_and_keeps_beta_precedence() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let stable = root.join("T3 Code.app");
        let beta = root.join("T3 Code (Beta).app");
        fs::create_dir(&stable).unwrap();
        let target = t3_entry(root, root);
        assert_eq!(target.app_path, Some(stable));
        assert!(target.launch.unwrap().contains(r#""T3 Code""#));
        fs::create_dir(&beta).unwrap();
        let target = t3_entry(root, root);
        assert_eq!(target.app_path, Some(beta));
        for alias in ["t3", "T3 Code", "T3-Code", "t3code", "T3 Code (Beta)"] {
            assert!(target.matches(alias));
        }
        assert!(!target.matches("codex"));
    }
}
