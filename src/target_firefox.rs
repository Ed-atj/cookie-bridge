//! Writing a cookie set back into a closed Firefox-family profile.

use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use rusqlite::backup::Backup;
use rusqlite::types::Value;
use rusqlite::{Connection, OpenFlags, params_from_iter};
use serde::Serialize;

use crate::browser::{Browser, Family};
use crate::cookie::CdpCookie;

#[derive(Debug, Clone, Serialize)]
pub struct FirefoxWrite {
    pub profile: PathBuf,
    pub backup: PathBuf,
    pub written: usize,
    pub missing: Vec<String>,
}

/// Import cookies into a Firefox-family profile. The browser must be closed.
#[allow(clippy::too_many_lines, clippy::cast_possible_truncation)]
pub fn write_profile(browser: &Browser, cookies: &[CdpCookie]) -> Result<FirefoxWrite> {
    if browser.family != Family::Firefox {
        bail!("this is not a Firefox-family profile");
    }
    let profile = browser
        .profile
        .as_deref()
        .context("Firefox target has no profile")?;
    if browser.is_running() {
        bail!(
            "{} appears to be running; quit it before writing {}",
            browser.name,
            profile.display()
        );
    }
    let db = profile.join("cookies.sqlite");
    if !db.is_file() {
        bail!("no cookies.sqlite under {}", profile.display());
    }

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs());
    let backup = profile.join(format!("cookies.sqlite.bak-{stamp}"));
    {
        let source = Connection::open_with_flags(&db, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .with_context(|| format!("opening {}", db.display()))?;
        let mut destination =
            Connection::open(&backup).with_context(|| format!("creating {}", backup.display()))?;
        let backup_op =
            Backup::new(&source, &mut destination).context("starting Firefox backup")?;
        backup_op
            .run_to_completion(64, Duration::from_millis(10), None)
            .context("backing up Firefox cookies")?;
    }

    let conn = Connection::open(&db).with_context(|| format!("opening {}", db.display()))?;
    conn.busy_timeout(Duration::from_secs(5))?;
    let columns = table_columns(&conn)?;
    let now_micros = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| {
            i64::try_from(duration.as_micros()).unwrap_or(i64::MAX)
        });
    let mut written = 0;
    let mut missing = Vec::new();

    for cookie in cookies {
        let path = if cookie.path.is_empty() {
            "/".to_string()
        } else {
            cookie.path.clone()
        };
        let mut names = vec![
            "originAttributes",
            "name",
            "value",
            "host",
            "path",
            "expiry",
        ];
        if columns.contains("lastAccessed") {
            names.push("lastAccessed");
        }
        if columns.contains("creationTime") {
            names.push("creationTime");
        }
        if columns.contains("isSecure") {
            names.push("isSecure");
        }
        if columns.contains("isHttpOnly") {
            names.push("isHttpOnly");
        }
        if columns.contains("sameSite") {
            names.push("sameSite");
        }
        if columns.contains("rawSameSite") {
            names.push("rawSameSite");
        }
        let values = vec![
            Value::Text(String::new()),
            Value::Text(cookie.name.clone()),
            Value::Text(cookie.value.clone()),
            Value::Text(cookie.domain.clone()),
            Value::Text(path.clone()),
            Value::Integer(if cookie.session {
                0
            } else {
                cookie.expires.max(0.0) as i64
            }),
            Value::Integer(now_micros),
            Value::Integer(now_micros),
            Value::Integer(i64::from(cookie.secure)),
            Value::Integer(i64::from(cookie.http_only)),
            Value::Integer(same_site(cookie.same_site.as_str())),
            Value::Integer(same_site(cookie.same_site.as_str())),
        ];
        // Values are positional, so trim to the number of selected columns.
        let count = names.len();
        let values = &values[..count];
        let placeholders = vec!["?"; count].join(",");
        conn.execute(
            "DELETE FROM moz_cookies WHERE originAttributes = '' AND name = ? AND host = ? AND path = ?",
            rusqlite::params![cookie.name, cookie.domain, path],
        )
        .context("deleting an existing Firefox cookie")?;
        conn.execute(
            &format!(
                "INSERT INTO moz_cookies ({}) VALUES ({placeholders})",
                names.join(",")
            ),
            params_from_iter(values.iter()),
        )
        .context("inserting Firefox cookie")?;
        written += 1;
    }

    // Verify by name, then checkpoint any WAL writes into the main database.
    for cookie in cookies {
        let check_path = if cookie.path.is_empty() {
            "/"
        } else {
            &cookie.path
        };
        let present: i64 = conn.query_row(
            "SELECT count(*) FROM moz_cookies WHERE name = ? AND host = ? AND path = ?",
            rusqlite::params![cookie.name, cookie.domain, check_path],
            |row| row.get(0),
        )?;
        if present == 0 {
            missing.push(cookie.name.clone());
        }
    }
    let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
    drop(conn);

    Ok(FirefoxWrite {
        profile: profile.to_path_buf(),
        backup,
        written: written - missing.len(),
        missing,
    })
}

fn table_columns(conn: &Connection) -> Result<std::collections::HashSet<String>> {
    let mut stmt = conn.prepare("PRAGMA table_info(moz_cookies)")?;
    let rows = stmt.query_map([], |row| row.get::<_, String>(1))?;
    let mut columns = std::collections::HashSet::new();
    for row in rows {
        columns.insert(row?);
    }
    Ok(columns)
}

fn same_site(value: &str) -> i64 {
    match value {
        "None" => 1,
        "Lax" => 2,
        "Strict" => 3,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn fake_profile() -> (tempfile::TempDir, PathBuf) {
        let temp = tempfile::tempdir().unwrap();
        let profile = temp.path().join("profile");
        fs::create_dir_all(&profile).unwrap();
        let conn = Connection::open(profile.join("cookies.sqlite")).unwrap();
        conn.execute_batch(
            "CREATE TABLE moz_cookies (
                id INTEGER PRIMARY KEY, originAttributes TEXT NOT NULL DEFAULT '',
                name TEXT, value TEXT, host TEXT, path TEXT, expiry INTEGER,
                lastAccessed INTEGER, creationTime INTEGER, isSecure INTEGER,
                isHttpOnly INTEGER, sameSite INTEGER, rawSameSite INTEGER
            );
            CREATE UNIQUE INDEX moz_unique ON moz_cookies
                (originAttributes, name, host, path);",
        )
        .unwrap();
        (temp, profile)
    }

    #[test]
    fn writes_and_backs_up_firefox_cookies() {
        let (temp, profile) = fake_profile();
        let browser = Browser {
            id: "firefox".into(),
            name: "Firefox".into(),
            family: Family::Firefox,
            binary: None,
            profile: Some(profile.clone()),
        };
        let cookie = CdpCookie {
            name: "test".into(),
            value: "ok".into(),
            domain: ".example.com".into(),
            path: "/".into(),
            expires: 1_900_000_000.0,
            size: 0,
            http_only: true,
            secure: true,
            session: false,
            same_site: "Lax".into(),
            priority: String::new(),
            source_scheme: "Secure".into(),
            source_port: 443,
        };
        let result = write_profile(&browser, &[cookie]).unwrap();
        assert_eq!(result.written, 1);
        assert!(result.backup.is_file());
        let conn = Connection::open(profile.join("cookies.sqlite")).unwrap();
        let (value, secure): (String, i64) = conn
            .query_row(
                "SELECT value, isSecure FROM moz_cookies WHERE name='test'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(value, "ok");
        assert_eq!(secure, 1);
        drop(temp);
    }
}
