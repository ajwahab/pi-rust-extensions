use serde_json::{Value, json};

use crate::archives::{self, Archive, TARGETS};
use crate::catalog::{build_index, is_extension_name, is_version, render};

const DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn sample_archives() -> Vec<Archive> {
    archives::archive_keys()
        .map(|(binary, target)| Archive {
            binary,
            target,
            file_name: archives::archive_name(binary, target),
            sha256: DIGEST.to_string(),
            size: 10,
        })
        .collect()
}

fn sample_catalog() -> Value {
    json!({
        "schemaVersion": 1,
        "minPiVersion": "0.8.0",
        "extensions": [
            { "name": "todo", "displayName": "Todo", "description": "Tracks tasks.", "tags": ["tui"] }
        ]
    })
}

#[test]
fn repository_catalog_is_valid() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../marketplace.json");
    let catalog: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let version = env!("CARGO_PKG_VERSION");
    let index = build_index(
        &catalog,
        &format!("v{version}"),
        version,
        &sample_archives(),
    )
    .expect("marketplace.json must pass the release index generator");
    for binary in archives::BINARIES {
        let entries = index["extensions"].as_array().unwrap();
        assert!(entries.iter().any(|entry| entry["binary"] == binary));
    }
}

fn build_error(catalog: &Value) -> String {
    build_index(catalog, "v0.1.0", "0.1.0", &sample_archives()).unwrap_err()
}

#[test]
fn builds_contract_index() {
    let index = build_index(&sample_catalog(), "v0.1.0", "0.1.0", &sample_archives()).unwrap();
    let base = "https://github.com/yannelli/pi-rust-extensions/releases/download/v0.1.0";
    assert_eq!(index["schemaVersion"], 1);
    assert_eq!(index["repository"], "yannelli/pi-rust-extensions");
    assert_eq!(index["tag"], "v0.1.0");
    assert_eq!(index["protocolVersion"], 1);
    assert_eq!(index["minPiVersion"], "0.8.0");
    let binaries = index["binaries"]["pi-rust-ext"].as_object().unwrap();
    assert_eq!(binaries.len(), 5);
    assert_eq!(
        binaries["x86_64-pc-windows-msvc"],
        json!({ "url": format!("{base}/pi-rust-ext-x86_64-pc-windows-msvc.zip"), "sha256": DIGEST, "size": 10 })
    );
    assert_eq!(
        binaries["aarch64-apple-darwin"]["url"],
        format!("{base}/pi-rust-ext-aarch64-apple-darwin.tar.gz")
    );
    assert_eq!(
        index["extensions"][0],
        json!({
            "name": "todo", "displayName": "Todo", "description": "Tracks tasks.", "version": "0.1.0",
            "binary": "pi-rust-ext", "args": ["todo"], "tags": ["tui"], "platforms": TARGETS,
        })
    );
    let keys: Vec<&str> = index
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        [
            "schemaVersion",
            "repository",
            "tag",
            "protocolVersion",
            "minPiVersion",
            "binaries",
            "extensions"
        ]
    );
}

#[test]
fn separate_binaries_keep_their_own_archives() {
    let mut catalog = sample_catalog();
    let extra = "pi-rust-ext-extra";
    catalog["extensions"].as_array_mut().unwrap().push(json!({
        "name": "chrome", "displayName": "Chrome", "description": "Browser", "binary": extra
    }));
    let mut archives = sample_archives();
    for archive in &mut archives {
        if archive.binary == extra {
            archive.size = 321;
            archive.sha256 = "a".repeat(64);
        }
    }
    let index = build_index(&catalog, "v0.1.0", "0.1.0", &archives).unwrap();
    assert_eq!(index["extensions"][0]["binary"], "pi-rust-ext");
    assert_eq!(index["extensions"][1]["binary"], extra);
    assert_eq!(index["extensions"][1]["platforms"], json!(TARGETS));
    for target in TARGETS {
        let entry = &index["binaries"][extra][target];
        assert_eq!(entry["size"], 321);
        assert_eq!(entry["sha256"], "a".repeat(64));
        assert!(
            entry["url"]
                .as_str()
                .unwrap()
                .ends_with(&archives::archive_name(extra, target))
        );
        assert_eq!(index["binaries"]["pi-rust-ext"][target]["size"], 10);
    }
    archives.pop();
    assert!(build_index(&catalog, "v0.1.0", "0.1.0", &archives).is_err());
}

#[test]
fn defaults_min_pi_version_and_renders_trailing_newline() {
    let catalog = json!({ "schemaVersion": 1, "extensions": [] });
    let index = build_index(&catalog, "v0.1.0", "0.1.0", &sample_archives()).unwrap();
    assert_eq!(index["minPiVersion"], "0.7.7");
    let text = render(&index);
    assert!(text.ends_with("}\n"));
    assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), index);
}

#[test]
fn rejects_tag_that_does_not_match_version() {
    let archives = sample_archives();
    assert!(build_index(&sample_catalog(), "v0.2.0", "0.1.0", &archives).is_err());
    assert!(build_index(&sample_catalog(), "0.1.0", "0.1.0", &archives).is_err());
    assert!(build_index(&sample_catalog(), "v0.1.0/../x", "0.1.0/../x", &archives).is_err());
}

#[test]
fn rejects_invalid_catalogs() {
    let cases = [
        (
            json!({ "schemaVersion": 2, "extensions": [] }),
            "schemaVersion",
        ),
        (json!({ "schemaVersion": 1 }), "extensions must be an array"),
        (
            json!({ "schemaVersion": 1, "extensions": [], "extra": 1 }),
            "unknown field",
        ),
        (
            json!({ "schemaVersion": 1, "minPiVersion": "latest", "extensions": [] }),
            "minPiVersion",
        ),
        (
            json!({ "schemaVersion": 1, "protocolVersion": 0, "extensions": [] }),
            "protocolVersion",
        ),
    ];
    for (catalog, expected) in cases {
        let error = build_error(&catalog);
        assert!(error.contains(expected), "{error}");
    }
}

#[test]
fn rejects_invalid_extensions() {
    let entry = |extra: Value| {
        let mut base = json!({ "name": "todo", "displayName": "Todo", "description": "d" });
        base.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        json!({ "schemaVersion": 1, "extensions": [base] })
    };
    let cases = [
        (
            entry(json!({ "name": "../todo" })),
            "invalid extension name",
        ),
        (entry(json!({ "name": "Todo" })), "invalid extension name"),
        (entry(json!({ "binary": "other" })), "unknown binary"),
        (
            entry(json!({ "platforms": [] })),
            "unknown field \"platforms\"",
        ),
        (
            entry(json!({ "displayName": "" })),
            "displayName is required",
        ),
        (entry(json!({ "args": ["other"] })), "args must start"),
        (entry(json!({ "tags": [1] })), "tags must be an array"),
        (entry(json!({ "version": "1.0" })), "invalid version"),
    ];
    for (catalog, expected) in cases {
        let error = build_error(&catalog);
        assert!(error.contains(expected), "{error}");
    }
    let todo = json!({ "name": "todo", "displayName": "Todo", "description": "d" });
    let duplicate = json!({ "schemaVersion": 1, "extensions": [todo.clone(), todo] });
    assert!(build_error(&duplicate).contains("duplicate extension"));
}

#[test]
fn validates_names_and_versions() {
    assert!(is_extension_name("todo"));
    assert!(is_extension_name("git-status2"));
    for bad in ["", "-a", "a-", "a/b", "a.b", "A", ".."] {
        assert!(!is_extension_name(bad), "{bad}");
    }
    assert!(is_version("0.1.0"));
    assert!(is_version("1.2.3-rc.1"));
    assert!(is_version("10.0.0-0.alpha-1.01a"));
    for bad in [
        "1.2",
        "1.2.3+build",
        "1.2.x",
        "1.2.3-",
        "1.2.3-a..b",
        "01.2.3",
        "1.02.3",
        "1.2.3-rc.01",
        "v1.2.3",
    ] {
        assert!(!is_version(bad), "{bad}");
    }
}
