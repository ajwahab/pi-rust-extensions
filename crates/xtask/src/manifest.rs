//! The workspace version in `Cargo.toml` and the extension versions in `marketplace.json`.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::version::Version;

/// The `version` of `[workspace.package]`.
pub fn workspace_version(manifest: &str) -> Result<Version, String> {
    let mut in_package = false;
    for line in manifest.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_package = trimmed == "[workspace.package]";
        } else if in_package && trimmed.starts_with("version") && trimmed.contains('=') {
            let value = trimmed.split_once('=').map_or("", |(_, v)| v);
            return value.trim().trim_matches('"').parse();
        }
    }
    Err("no version in [workspace.package]".into())
}

/// `manifest` with the `[workspace.package]` version set to `version`.
pub fn set_workspace_version(manifest: &str, version: &Version) -> Result<String, String> {
    let mut in_package = false;
    let mut replaced = false;
    let lines: Vec<String> = manifest
        .lines()
        .map(|line| {
            let trimmed = line.trim();
            if trimmed.starts_with('[') {
                in_package = trimmed == "[workspace.package]";
            } else if in_package
                && !replaced
                && trimmed.starts_with("version")
                && trimmed.contains('=')
            {
                replaced = true;
                return format!("version = \"{version}\"");
            }
            line.to_string()
        })
        .collect();
    if !replaced {
        return Err("no version in [workspace.package]".into());
    }
    Ok(lines.join("\n") + "\n")
}

fn parse_catalog(text: &str) -> Result<Value, String> {
    let catalog: Value =
        serde_json::from_str(text).map_err(|error| format!("marketplace.json: {error}"))?;
    if !catalog["extensions"].is_array() {
        return Err("marketplace.json has no extensions array".into());
    }
    Ok(catalog)
}

fn launch_args(entry: &Value, name: &str) -> Value {
    entry
        .get("args")
        .cloned()
        .unwrap_or_else(|| serde_json::json!([name]))
}

pub fn set_catalog_versions(
    catalog: &str,
    version: &Version,
    previous: Option<(&str, &str)>,
    changed: &BTreeSet<String>,
) -> Result<String, String> {
    let mut prior = BTreeMap::new();
    if let Some((tag, text)) = previous {
        let catalog = parse_catalog(text)?;
        for entry in catalog["extensions"].as_array().unwrap() {
            let name = entry["name"].as_str().ok_or("missing extension name")?;
            let old = entry["version"]
                .as_str()
                .unwrap_or(tag.trim_start_matches('v'));
            prior.insert(
                name.to_string(),
                (old.to_string(), launch_args(entry, name)),
            );
        }
    }

    let mut catalog = parse_catalog(catalog)?;
    let next = version.to_string();
    for entry in catalog["extensions"].as_array_mut().unwrap() {
        let name = entry["name"].as_str().ok_or("missing extension name")?;
        let selected = match prior.get(name) {
            Some((old, args)) if !changed.contains(name) && *args == launch_args(entry, name) => {
                old
            }
            _ => &next,
        };
        entry["version"] = Value::String(selected.clone());
    }
    serde_json::to_string_pretty(&catalog)
        .map(|text| text + "\n")
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str = "[workspace]\nmembers = [\"crates/*\"]\n\n[workspace.package]\nversion = \"0.5.0\"\nedition = \"2024\"\n\n[profile.release]\nversion = \"9\"\n";

    #[test]
    fn reads_and_sets_the_workspace_version() {
        assert_eq!(workspace_version(MANIFEST).unwrap().to_string(), "0.5.0");
        let next: Version = "0.5.1".parse().unwrap();
        let updated = set_workspace_version(MANIFEST, &next).unwrap();
        assert_eq!(
            updated,
            MANIFEST.replace("version = \"0.5.0\"", "version = \"0.5.1\"")
        );
        assert!(workspace_version("[package]\nversion = \"1.0.0\"\n").is_err());
    }

    #[test]
    fn sets_catalog_versions_and_keeps_the_layout() {
        let catalog = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../marketplace.json"
        ))
        .unwrap();
        let next: Version = "9.9.9".parse().unwrap();
        let updated = set_catalog_versions(
            &catalog,
            &next,
            Some(("v1.0.0", &catalog)),
            &BTreeSet::new(),
        )
        .unwrap();
        assert_eq!(
            updated, catalog,
            "unchanged catalog must keep its layout and versions"
        );
    }

    #[test]
    fn only_new_changed_or_reconfigured_entries_advance() {
        let prior = r#"{"extensions":[
            {"name":"todo","version":"1.0.0","description":"old"},
            {"name":"hooks","version":"1.2.0"},
            {"name":"lens","args":["lens"]},
            {"name":"goal"}
        ]}"#;
        let current = r#"{"extensions":[
            {"name":"todo","version":"1.0.0","description":"new","binary":"pi-rust-ext-extra"},
            {"name":"hooks","version":"1.2.0"},
            {"name":"lens","args":["lens","--mode"]},
            {"name":"goal","args":["goal"]},
            {"name":"new"}
        ]}"#;
        let next = "1.5.0".parse().unwrap();
        let changed = BTreeSet::from(["hooks".to_string()]);
        let update =
            |text| set_catalog_versions(text, &next, Some(("v1.4.0", prior)), &changed).unwrap();
        let updated = update(current);
        assert_eq!(update(&updated), updated);
        let catalog = parse_catalog(&updated).unwrap();
        let versions: Vec<_> = catalog["extensions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["version"].as_str().unwrap())
            .collect();
        assert_eq!(versions, ["1.0.0", "1.5.0", "1.5.0", "1.4.0", "1.5.0"]);
    }

    #[test]
    fn first_release_versions_every_entry() {
        let catalog = r#"{"extensions":[{"name":"todo"},{"name":"hooks","version":"0.0.1"}]}"#;
        let updated =
            set_catalog_versions(catalog, &"1.0.0".parse().unwrap(), None, &BTreeSet::new())
                .unwrap();
        assert_eq!(updated.matches("\"version\": \"1.0.0\"").count(), 2);
    }
}
