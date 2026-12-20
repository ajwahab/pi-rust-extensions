//! API keys in `<agentDir>/ext/web-search/keys.json`, mode 0600. Env vars are the fallback.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::config::{Api, state_dir};

pub fn keys_path(agent_dir: &Path) -> PathBuf {
    state_dir(agent_dir).join("keys.json")
}

pub fn stored(agent_dir: &Path) -> BTreeMap<String, String> {
    let Ok(raw) = std::fs::read_to_string(keys_path(agent_dir)) else {
        return BTreeMap::new();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeySource {
    Stored,
    Env,
}

/// How a stored value resolves: a key, absent, or a `file://` path that
/// cannot be read.
pub enum StoredKey {
    Key(String),
    Missing,
    Broken(String),
}

fn expand_env_vars(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(idx) = rest.find('$') {
        out.push_str(&rest[..idx]);
        rest = &rest[idx + 1..];
        if let Some(inner) = rest.strip_prefix('{') {
            if let Some(end) = inner.find('}') {
                let name = &inner[..end];
                if !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                    if let Ok(val) = std::env::var(name) {
                        out.push_str(&val);
                    }
                    rest = &inner[end + 1..];
                    continue;
                }
            }
            out.push_str("${");
            rest = inner;
            continue;
        }
        let len = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .map(char::len_utf8)
            .sum::<usize>();
        if len == 0 {
            out.push('$');
        } else {
            let name = &rest[..len];
            if let Ok(val) = std::env::var(name) {
                out.push_str(&val);
            }
            rest = &rest[len..];
        }
    }
    out.push_str(rest);
    out
}

fn stored_key(agent_dir: &Path, api: Api) -> StoredKey {
    let Some(value) = stored(agent_dir).remove(api.id()) else {
        return StoredKey::Missing;
    };
    let value = value.trim();
    if value.is_empty() {
        return StoredKey::Missing;
    }
    let Some(path) = value.strip_prefix("file://") else {
        let expanded = expand_env_vars(value);
        if expanded.is_empty() {
            return StoredKey::Missing;
        }
        return StoredKey::Key(expanded);
    };
    let path = expand_env_vars(path);
    match std::fs::read_to_string(&path) {
        Ok(text) => {
            let key = text.trim();
            if key.is_empty() {
                StoredKey::Broken(path)
            } else {
                StoredKey::Key(key.to_owned())
            }
        }
        Err(_) => StoredKey::Broken(path),
    }
}

/// The `file://` path that could not be read, for display and error reporting.
pub fn broken_path(agent_dir: &Path, api: Api) -> Option<String> {
    match stored_key(agent_dir, api) {
        StoredKey::Broken(path) => Some(path),
        _ => None,
    }
}

/// The stored key, else the provider env var.
pub fn api_key(agent_dir: &Path, api: Api) -> Option<(String, KeySource)> {
    if let StoredKey::Key(key) = stored_key(agent_dir, api) {
        return Some((key, KeySource::Stored));
    }
    let env = std::env::var(api.env())
        .ok()
        .filter(|key| !key.trim().is_empty());
    env.map(|key| (key, KeySource::Env))
}

/// Stores `key`, or removes the stored key when `None`.
pub fn set_key(agent_dir: &Path, api: Api, key: Option<&str>) -> std::io::Result<()> {
    let mut keys = stored(agent_dir);
    match key.map(str::trim).filter(|key| !key.is_empty()) {
        Some(key) => keys.insert(api.id().to_owned(), key.to_owned()),
        None => keys.remove(api.id()),
    };
    let path = keys_path(agent_dir);
    let dir = state_dir(agent_dir);
    std::fs::create_dir_all(&dir)?;
    let text = serde_json::to_string_pretty(&keys).map_err(std::io::Error::other)?;
    let tmp = dir.join("keys.json.tmp");
    let mut file = private_file(&tmp)?;
    file.write_all(format!("{text}\n").as_bytes())?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&tmp, &path)
}

#[cfg(unix)]
fn private_file(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    Ok(file)
}

#[cfg(not(unix))]
fn private_file(path: &Path) -> std::io::Result<std::fs::File> {
    std::fs::File::create(path)
}

/// `abcd...wxyz` for display.
pub fn mask(key: &str) -> String {
    let chars: Vec<char> = key.chars().collect();
    if chars.len() <= 8 {
        return "*".repeat(chars.len());
    }
    let head: String = chars[..4].iter().collect();
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("{head}...{tail}")
}
