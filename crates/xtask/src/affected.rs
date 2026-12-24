//! Select marketplace entries from changes to the crates that implement them.

use std::collections::BTreeSet;
use std::process::Command;

use serde_json::Value;

use crate::{git, root};

pub fn since(tag: &str) -> Result<BTreeSet<String>, String> {
    let diff = git(&[
        "diff",
        "--name-only",
        "--no-renames",
        "-z",
        tag,
        "HEAD",
        "--",
    ])?;
    let metadata = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
        .args([
            "metadata",
            "--no-deps",
            "--format-version",
            "1",
            "--offline",
        ])
        .current_dir(root())
        .output()
        .map_err(|error| format!("cargo metadata: {error}"))?;
    if !metadata.status.success() {
        return Err(format!(
            "cargo metadata: {}",
            String::from_utf8_lossy(&metadata.stderr)
        ));
    }
    let workspace: Value = serde_json::from_slice(&metadata.stdout)
        .map_err(|error| format!("cargo metadata: {error}"))?;
    let packages = workspace["packages"]
        .as_array()
        .ok_or("cargo metadata: missing packages")?;
    Ok(affected(diff.split_terminator('\0'), packages))
}

fn runtime_file(path: &str) -> bool {
    if matches!(path, "Cargo.toml" | "build.rs") {
        return true;
    }
    if path.starts_with("skills/") || path.starts_with("swift/") {
        return true;
    }
    path.starts_with("src/")
        && !path.split('/').any(|part| {
            matches!(part, "tests" | "tests.rs")
                || part.ends_with("_tests.rs")
                || part.starts_with("test_")
                || part.starts_with("tests_")
        })
}

fn runtime_crate(path: &str) -> Option<&str> {
    let (name, file) = if let Some(file) = path.strip_prefix("crates/pi-ext-sdk/") {
        ("sdk", file)
    } else {
        path.strip_prefix("extensions/")?.split_once('/')?
    };
    runtime_file(file).then_some(name)
}

fn affected<'a>(paths: impl Iterator<Item = &'a str>, packages: &[Value]) -> BTreeSet<String> {
    let mut changed: BTreeSet<_> = paths.filter_map(runtime_crate).map(str::to_owned).collect();
    loop {
        let before = changed.len();
        for package in packages {
            let Some(name) = package["name"]
                .as_str()
                .and_then(|s| s.strip_prefix("pi-ext-"))
            else {
                continue;
            };
            let deps = package["dependencies"]
                .as_array()
                .expect("Cargo dependencies");
            let affected = deps
                .iter()
                .filter(|dep| dep["kind"] != "dev")
                .filter_map(|dep| dep["name"].as_str()?.strip_prefix("pi-ext-"))
                .any(|dep| changed.contains(dep));
            if affected {
                changed.insert(name.to_string());
            }
        }
        if before == changed.len() {
            break;
        }
    }

    // The stock todo entry point also runs through pi-ext-todo-tree.
    if changed.contains("todo-tree") {
        changed.insert("todo".to_string());
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn follows_runtime_dependencies_but_not_dev_dependencies() {
        let packages = [
            json!({"name":"pi-ext-subagents","dependencies":[{"name":"pi-ext-todo-tree","kind":null}]}),
            json!({"name":"pi-ext-todo-tree","dependencies":[{"name":"pi-ext-todo","kind":null}]}),
            json!({"name":"pi-ext-todo","dependencies":[{"name":"pi-ext-sdk","kind":null}]}),
            json!({"name":"pi-ext-other","dependencies":[{"name":"pi-ext-todo","kind":"dev"}]}),
        ];
        for path in [
            "extensions/todo/src/lib.rs",
            "extensions/todo-tree/src/lib.rs",
            "crates/pi-ext-sdk/src/server.rs",
        ] {
            let names = affected([path].into_iter(), &packages);
            assert!(
                names.contains("todo")
                    && names.contains("todo-tree")
                    && names.contains("subagents")
            );
            assert!(!names.contains("other"));
        }
    }

    #[test]
    fn distinguishes_runtime_files_from_release_and_test_changes() {
        let paths = [
            "extensions/workflows/skills/format.md",
            "extensions/computer-use/swift/main.swift",
            "extensions/hooks/Cargo.toml",
            "extensions/chrome/src/snapshot.js",
            "extensions/goal/src/tests.rs",
            "extensions/goal/src/ui/tests/render.rs",
            "extensions/goal/tests/e2e.rs",
            "extensions/goal/README.md",
            "crates/pi-ext-sdk/src/test_util.rs",
            "crates/pi-rust-ext/src/extra.rs",
            "marketplace.json",
        ];
        assert_eq!(
            affected(paths.into_iter(), &[]),
            BTreeSet::from([
                "chrome".into(),
                "computer-use".into(),
                "hooks".into(),
                "workflows".into(),
            ])
        );
    }
}
