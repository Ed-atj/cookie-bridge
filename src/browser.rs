//! Installed-browser discovery and profile selection.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::Serialize;

use crate::paths;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Family {
    Chromium,
    Firefox,
}

#[derive(Debug, Clone, Serialize)]
pub struct Browser {
    pub id: String,
    pub name: String,
    pub family: Family,
    pub binary: Option<PathBuf>,
    pub profile: Option<PathBuf>,
}

impl Browser {
    #[must_use]
    pub fn can_source(&self) -> bool {
        self.profile
            .as_deref()
            .is_some_and(|profile| match self.family {
                Family::Chromium => self.binary.is_some() && paths::cookie_db(profile).is_some(),
                Family::Firefox => firefox_db(profile).is_some(),
            })
    }

    #[must_use]
    pub fn can_target(&self) -> bool {
        self.family == Family::Chromium
            && self.binary.is_some()
            && self
                .profile
                .as_deref()
                .is_some_and(|profile| paths::cookie_db(profile).is_some())
    }

    #[must_use]
    pub fn cookie_db(&self) -> Option<PathBuf> {
        self.profile
            .as_deref()
            .and_then(|profile| match self.family {
                Family::Chromium => paths::cookie_db(profile),
                Family::Firefox => firefox_db(profile),
            })
    }

    /// Chromium keeps a `SingletonLock` next to the profile; Firefox keeps a
    /// `lock` inside it. Refuse to touch a live profile.
    #[must_use]
    pub fn is_running(&self) -> bool {
        let Some(profile) = &self.profile else {
            return false;
        };
        match self.family {
            Family::Chromium => profile
                .parent()
                .is_some_and(|parent| parent.join("SingletonLock").exists()),
            Family::Firefox => profile.join("lock").exists(),
        }
    }
}

pub fn firefox_db(profile: &Path) -> Option<PathBuf> {
    let db = profile.join("cookies.sqlite");
    db.is_file().then_some(db)
}

struct Spec {
    id: &'static str,
    name: &'static str,
    family: Family,
    binaries: Vec<PathBuf>,
    profiles: Vec<PathBuf>,
}

#[must_use]
pub fn detect_all() -> Vec<Browser> {
    specs()
        .into_iter()
        .filter_map(|spec| {
            let binary = spec.binaries.iter().find_map(|path| binary_candidate(path));
            let profile = spec.profiles.into_iter().find(|path| match spec.family {
                Family::Chromium => paths::cookie_db(path).is_some(),
                Family::Firefox => firefox_db(path).is_some(),
            });
            if binary.is_none() && profile.is_none() {
                return None;
            }
            Some(Browser {
                id: spec.id.to_string(),
                name: spec.name.to_string(),
                family: spec.family,
                binary,
                profile,
            })
        })
        .collect()
}

/// Resolve `--from`/`--to`: a known browser id/name, a profile path, or auto.
pub fn resolve(
    selector: Option<&str>,
    profile_override: Option<&Path>,
    binary_override: Option<&Path>,
) -> Result<Browser> {
    let mut available = detect_all();
    let selector = selector.map(str::trim).filter(|value| !value.is_empty());

    if let Some(selector) = selector {
        let path = PathBuf::from(selector);
        if selector.contains('/') || selector.contains('\\') || path.is_dir() {
            let profile = paths::expand_tilde(&path);
            let family = if firefox_db(&profile).is_some() {
                Family::Firefox
            } else {
                Family::Chromium
            };
            if profile_override.is_some() {
                bail!(
                    "pass either a profile path as --from/--to or --source-profile/--target-profile, not both"
                );
            }
            let binary = binary_override
                .map(paths::expand_tilde)
                .or_else(|| default_binary(family));
            return Ok(Browser {
                id: profile.file_name().map_or_else(
                    || "custom".to_string(),
                    |name| name.to_string_lossy().into_owned(),
                ),
                name: "custom profile".to_string(),
                family,
                binary,
                profile: Some(profile),
            });
        }

        if let Some(index) = available.iter().position(|browser| {
            browser.id.eq_ignore_ascii_case(selector) || browser.name.eq_ignore_ascii_case(selector)
        }) {
            let mut browser = available.remove(index);
            if let Some(profile) = profile_override {
                browser.profile = Some(paths::expand_tilde(profile));
            }
            if let Some(binary) = binary_override {
                browser.binary = Some(paths::expand_tilde(binary));
            }
            return Ok(browser);
        }

        // Known id that is not installed still gets a useful error later.
        if let Some(spec) = specs()
            .into_iter()
            .find(|spec| spec.id.eq_ignore_ascii_case(selector))
        {
            return Ok(Browser {
                id: spec.id.to_string(),
                name: spec.name.to_string(),
                family: spec.family,
                binary: binary_override
                    .map(paths::expand_tilde)
                    .or_else(|| spec.binaries.iter().find_map(|path| binary_candidate(path))),
                profile: profile_override.map(paths::expand_tilde).or_else(|| {
                    spec.profiles.into_iter().find(|path| match spec.family {
                        Family::Chromium => paths::cookie_db(path).is_some(),
                        Family::Firefox => firefox_db(path).is_some(),
                    })
                }),
            });
        }
        bail!("unknown browser {selector:?}; run `cookie-bridge browsers` or pass a profile path");
    }

    let browser = available
        .iter()
        .find(|browser| browser.can_source())
        .cloned()
        .context("no installed browser profiles detected; pass --from or --source-profile")?;
    if let Some(profile) = profile_override {
        let mut browser = browser;
        browser.profile = Some(paths::expand_tilde(profile));
        return Ok(browser);
    }
    Ok(browser)
}

fn default_binary(family: Family) -> Option<PathBuf> {
    match family {
        Family::Chromium => paths::find_binary(None).ok(),
        Family::Firefox => None,
    }
}

#[allow(clippy::too_many_lines)]
fn specs() -> Vec<Spec> {
    let mut specs = Vec::new();
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    let Some(home) = dirs::home_dir() else {
        return specs;
    };

    #[cfg(target_os = "macos")]
    {
        let support = home.join("Library").join("Application Support");
        let mut push = |id, name, binary: &str, profile: PathBuf| {
            specs.push(Spec {
                id,
                name,
                family: Family::Chromium,
                binaries: vec![PathBuf::from(binary)],
                profiles: vec![profile],
            });
        };
        push(
            "chromium",
            "Chromium",
            "/Applications/Chromium.app/Contents/MacOS/Chromium",
            support.join("Chromium/Default"),
        );
        push(
            "chrome",
            "Google Chrome",
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
            support.join("Google/Chrome/Default"),
        );
        push(
            "edge",
            "Microsoft Edge",
            "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
            support.join("Microsoft Edge/Default"),
        );
        push(
            "brave",
            "Brave",
            "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
            support.join("BraveSoftware/Brave-Browser/Default"),
        );
        push(
            "vivaldi",
            "Vivaldi",
            "/Applications/Vivaldi.app/Contents/MacOS/Vivaldi",
            support.join("Vivaldi/Default"),
        );
        push(
            "opera",
            "Opera",
            "/Applications/Opera.app/Contents/MacOS/Opera",
            support.join("com.operasoftware.Opera/Default"),
        );
        push(
            "arc",
            "Arc",
            "/Applications/Arc.app/Contents/MacOS/Arc",
            support.join("Arc/User Data/Default"),
        );
        push(
            "atlas",
            "ChatGPT Atlas",
            "/Applications/ChatGPT Atlas.app/Contents/MacOS/ChatGPT Atlas",
            support.join("ChatGPT Atlas/Default"),
        );
        push(
            "comet",
            "Perplexity Comet",
            "/Applications/Comet.app/Contents/MacOS/Comet",
            support.join("Comet/Default"),
        );
        push(
            "dia",
            "Dia",
            "/Applications/Dia.app/Contents/MacOS/Dia",
            support.join("Dia/Default"),
        );
        let firefox = support.join("Firefox");
        specs.push(Spec {
            id: "firefox",
            name: "Firefox",
            family: Family::Firefox,
            binaries: vec![PathBuf::from(
                "/Applications/Firefox.app/Contents/MacOS/firefox",
            )],
            profiles: firefox_profiles(&firefox),
        });
        for (id, name, dir, binary) in [
            (
                "zen",
                "Zen",
                "zen",
                "/Applications/Zen.app/Contents/MacOS/zen",
            ),
            (
                "librewolf",
                "LibreWolf",
                "LibreWolf",
                "/Applications/LibreWolf.app/Contents/MacOS/librewolf",
            ),
            (
                "waterfox",
                "Waterfox",
                "Waterfox",
                "/Applications/Waterfox.app/Contents/MacOS/waterfox",
            ),
            (
                "mullvad",
                "Mullvad Browser",
                "Mullvad Browser",
                "/Applications/Mullvad Browser.app/Contents/MacOS/mullvad-browser",
            ),
        ] {
            specs.push(Spec {
                id,
                name,
                family: Family::Firefox,
                binaries: vec![PathBuf::from(binary)],
                profiles: firefox_profiles(&support.join(dir)),
            });
        }
    }

    #[cfg(target_os = "linux")]
    {
        let config = home.join(".config");
        let mut push = |id, name, binary: &str, profile: PathBuf| {
            specs.push(Spec {
                id,
                name,
                family: Family::Chromium,
                binaries: vec![PathBuf::from(binary)],
                profiles: vec![profile],
            });
        };
        push(
            "chromium",
            "Chromium",
            "chromium",
            config.join("chromium/Default"),
        );
        push(
            "chrome",
            "Google Chrome",
            "google-chrome",
            config.join("google-chrome/Default"),
        );
        push(
            "edge",
            "Microsoft Edge",
            "microsoft-edge",
            config.join("microsoft-edge/Default"),
        );
        push(
            "brave",
            "Brave",
            "brave-browser",
            config.join("BraveSoftware/Brave-Browser/Default"),
        );
        push(
            "vivaldi",
            "Vivaldi",
            "vivaldi",
            config.join("vivaldi/Default"),
        );
        push("opera", "Opera", "opera", config.join("opera/Default"));

        let firefox = home.join(".mozilla/firefox");
        specs.push(Spec {
            id: "firefox",
            name: "Firefox",
            family: Family::Firefox,
            binaries: vec![PathBuf::from("firefox")],
            profiles: firefox_profiles(&firefox),
        });
        let zen = home.join(".zen");
        specs.push(Spec {
            id: "zen",
            name: "Zen",
            family: Family::Firefox,
            binaries: vec![PathBuf::from("zen-browser")],
            profiles: firefox_profiles(&zen),
        });
    }

    #[cfg(target_os = "windows")]
    {
        let local = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_default();
        let program = std::env::var_os("PROGRAMFILES")
            .map(PathBuf::from)
            .unwrap_or_default();
        let mut push = |id, name, binary: PathBuf, profile: PathBuf| {
            specs.push(Spec {
                id,
                name,
                family: Family::Chromium,
                binaries: vec![binary],
                profiles: vec![profile],
            });
        };
        push(
            "chromium",
            "Chromium",
            program.join("Chromium/Application/chrome.exe"),
            local.join("Chromium/User Data/Default"),
        );
        push(
            "chrome",
            "Google Chrome",
            program.join("Google/Chrome/Application/chrome.exe"),
            local.join("Google/Chrome/User Data/Default"),
        );
        push(
            "edge",
            "Microsoft Edge",
            program.join("Microsoft/Edge/Application/msedge.exe"),
            local.join("Microsoft/Edge/User Data/Default"),
        );
        push(
            "brave",
            "Brave",
            program.join("BraveSoftware/Brave-Browser/Application/brave.exe"),
            local.join("BraveSoftware/Brave-Browser/User Data/Default"),
        );
        let firefox = std::env::var_os("APPDATA")
            .map_or_else(PathBuf::new, |v| PathBuf::from(v).join("Mozilla/Firefox"));
        specs.push(Spec {
            id: "firefox",
            name: "Firefox",
            family: Family::Firefox,
            binaries: vec![program.join("Mozilla Firefox/firefox.exe")],
            profiles: firefox_profiles(&firefox),
        });
    }

    specs
}

fn binary_candidate(path: &Path) -> Option<PathBuf> {
    if path.is_absolute() {
        return path.is_file().then(|| path.to_path_buf());
    }
    let name = path.to_str()?;
    std::env::var_os("PATH").and_then(|value| {
        std::env::split_paths(&value)
            .map(|dir| dir.join(name))
            .find(|candidate| candidate.is_file())
    })
}

fn firefox_profiles(data_dir: &Path) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    let ini = data_dir.join("profiles.ini");
    if let Ok(text) = fs::read_to_string(&ini) {
        let mut section_path: Option<String> = None;
        let mut relative = true;
        for line in text.lines().chain(std::iter::once("[")) {
            let line = line.trim();
            if line.starts_with('[') {
                if let Some(path) = section_path.take() {
                    let path = if relative {
                        data_dir.join(path)
                    } else {
                        PathBuf::from(path)
                    };
                    if !paths.contains(&path) {
                        paths.push(path);
                    }
                }
                relative = true;
                continue;
            }
            if let Some((key, value)) = line.split_once('=') {
                match key.trim() {
                    "Path" => section_path = Some(value.trim().to_string()),
                    "IsRelative" => relative = value.trim() != "0",
                    _ => {}
                }
            }
        }
    }
    if paths.is_empty()
        && let Ok(entries) = fs::read_dir(data_dir.join("Profiles"))
    {
        for entry in entries.flatten() {
            let path = entry.path();
            if firefox_db(&path).is_some() {
                paths.push(path);
            }
        }
    }
    paths
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn firefox_ini_resolves_relative_profiles() {
        let temp = tempfile::tempdir().unwrap();
        fs::create_dir_all(temp.path().join("Profiles/abc.default")).unwrap();
        fs::write(
            temp.path().join("profiles.ini"),
            "[Profile0]\nName=default\nIsRelative=1\nPath=Profiles/abc.default\nDefault=1\n",
        )
        .unwrap();
        let profiles = firefox_profiles(temp.path());
        assert_eq!(profiles, vec![temp.path().join("Profiles/abc.default")]);
    }

    #[test]
    fn running_lock_is_detected() {
        let temp = tempfile::tempdir().unwrap();
        let profile = temp.path().join("Default");
        fs::create_dir_all(&profile).unwrap();
        let browser = Browser {
            id: "test".into(),
            name: "Test".into(),
            family: Family::Chromium,
            binary: None,
            profile: Some(profile.clone()),
        };
        assert!(!browser.is_running());
        fs::write(temp.path().join("SingletonLock"), b"lock").unwrap();
        assert!(browser.is_running());
    }
}
