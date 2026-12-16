//! Locating Chromium profiles and binaries across platforms.

use std::env;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

/// Expand a leading `~/` without pulling in a shell-expansion dependency.
pub fn expand_tilde(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix("~/")
        && let Some(home) = dirs::home_dir()
    {
        return home.join(rest);
    }
    path.to_path_buf()
}

/// The platform config directory for this tool.
pub fn default_config_path() -> PathBuf {
    dirs::config_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("diting-cookie-sync")
        .join("config.toml")
}

/// Path to the cookie database inside a Chromium profile.
pub fn cookie_db(profile: &Path) -> Option<PathBuf> {
    let direct = profile.join("Cookies");
    if direct.is_file() {
        return Some(direct);
    }
    let network = profile.join("Network").join("Cookies");
    network.is_file().then_some(network)
}

/// `Local State` lives next to the profile directory, not inside it.
pub fn local_state(profile: &Path) -> PathBuf {
    profile.parent().unwrap_or(profile).join("Local State")
}

/// Candidate Chromium-family profiles in priority order.
pub fn profile_candidates() -> Vec<PathBuf> {
    let Some(home) = dirs::home_dir() else {
        return Vec::new();
    };
    let mut candidates = Vec::new();
    #[cfg(target_os = "macos")]
    {
        let support = home.join("Library").join("Application Support");
        for browser in [
            "Chromium",
            "Google/Chrome",
            "BraveSoftware/Brave-Browser",
            "Microsoft Edge",
            "Vivaldi",
        ] {
            candidates.push(support.join(browser).join("Default"));
        }
    }
    #[cfg(target_os = "linux")]
    {
        let config = home.join(".config");
        for browser in [
            "chromium",
            "google-chrome",
            "BraveSoftware/Brave-Browser",
            "microsoft-edge",
            "vivaldi",
        ] {
            candidates.push(config.join(browser).join("Default"));
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Some(local) = env::var_os("LOCALAPPDATA") {
            let local = PathBuf::from(local);
            for browser in [
                "Chromium/User Data",
                "Google/Chrome/User Data",
                "BraveSoftware/Brave-Browser/User Data",
                "Microsoft/Edge/User Data",
                "Vivaldi/User Data",
            ] {
                candidates.push(local.join(browser).join("Default"));
            }
        }
    }
    candidates
}

/// Candidate Chromium-family binaries in priority order.
pub fn binary_candidates() -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    #[cfg(target_os = "macos")]
    {
        for path in [
            "/Applications/Chromium.app/Contents/MacOS/Chromium",
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
            "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
            "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
            "/Applications/Vivaldi.app/Contents/MacOS/Vivaldi",
        ] {
            candidates.push(PathBuf::from(path));
        }
    }
    #[cfg(target_os = "windows")]
    {
        for base in [
            env::var_os("PROGRAMFILES"),
            env::var_os("PROGRAMFILES(X86)"),
            env::var_os("LOCALAPPDATA"),
        ]
        .into_iter()
        .flatten()
        {
            let base = PathBuf::from(base);
            for path in [
                "Chromium/Application/chrome.exe",
                "Google/Chrome/Application/chrome.exe",
                "BraveSoftware/Brave-Browser/Application/brave.exe",
                "Microsoft/Edge/Application/msedge.exe",
                "Vivaldi/Application/vivaldi.exe",
            ] {
                candidates.push(base.join(path));
            }
        }
    }
    for name in [
        "ungoogled-chromium",
        "chromium",
        "chromium-browser",
        "google-chrome",
        "google-chrome-stable",
        "brave-browser",
        "microsoft-edge",
        "chrome",
    ] {
        if let Some(path) = find_in_path(name) {
            candidates.push(path);
        }
    }
    candidates
}

fn find_in_path(name: &str) -> Option<PathBuf> {
    let path = env::var_os("PATH")?;
    env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
}

/// Resolve an explicit profile or pick the first candidate with a cookie DB.
pub fn find_profile(explicit: Option<&Path>) -> Result<PathBuf> {
    if let Some(explicit) = explicit {
        let path = expand_tilde(explicit);
        if cookie_db(&path).is_none() {
            bail!(
                "no Cookies database under {} (pass a Chromium profile directory)",
                path.display()
            );
        }
        return Ok(path);
    }
    profile_candidates()
        .into_iter()
        .find(|path| cookie_db(path).is_some())
        .with_context(|| {
            "could not find a Chromium cookie database; pass --profile or set chromium_profile in config.toml"
        })
}

/// Resolve an explicit Chromium binary or pick the first existing candidate.
pub fn find_binary(explicit: Option<&Path>) -> Result<PathBuf> {
    if let Some(explicit) = explicit {
        let path = expand_tilde(explicit);
        if !path.is_file() {
            bail!("Chromium binary not found: {}", path.display());
        }
        return Ok(path);
    }
    binary_candidates()
        .into_iter()
        .find(|path| path.is_file())
        .context("could not find a Chromium binary; pass --chromium or set chromium_binary in config.toml")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cookie_db_prefers_direct_path() {
        let temp = tempfile::tempdir().unwrap();
        let profile = temp.path().join("Default");
        std::fs::create_dir_all(&profile).unwrap();
        std::fs::write(profile.join("Cookies"), b"db").unwrap();
        assert_eq!(cookie_db(&profile), Some(profile.join("Cookies")));
    }

    #[test]
    fn cookie_db_falls_back_to_network_path() {
        let temp = tempfile::tempdir().unwrap();
        let profile = temp.path().join("Default");
        std::fs::create_dir_all(profile.join("Network")).unwrap();
        std::fs::write(profile.join("Network").join("Cookies"), b"db").unwrap();
        assert_eq!(
            cookie_db(&profile),
            Some(profile.join("Network").join("Cookies"))
        );
    }
}
