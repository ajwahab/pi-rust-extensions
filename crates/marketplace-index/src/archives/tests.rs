use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::archives::{self, CHECKSUMS, DEFAULT_BINARY, TARGETS};

const DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("marketplace-index-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn parses_checksum_lines() {
    let text = format!("{DIGEST}  a.tar.gz\n{DIGEST} *b.zip\n\n");
    let sums = archives::parse_checksums(&text).unwrap();
    assert_eq!(sums["a.tar.gz"], DIGEST);
    assert_eq!(sums["b.zip"], DIGEST);
}

#[test]
fn rejects_bad_checksum_lines() {
    let upper = DIGEST.to_uppercase();
    let cases = [
        format!("{upper}  a.tar.gz"),
        format!("{}  a.tar.gz", &DIGEST[1..]),
        format!("{DIGEST}  ../a.tar.gz"),
        format!("{DIGEST}  dir/a.tar.gz"),
        format!("{DIGEST}  a\\b"),
        format!("{DIGEST}a.tar.gz"),
        format!("{DIGEST}  a.zip\n{DIGEST}  a.zip"),
    ];
    for text in cases {
        assert!(archives::parse_checksums(&text).is_err(), "{text}");
    }
}

#[test]
fn collects_archives_from_directory() {
    let dir = TempDir::new();
    let mut sums = String::new();
    for (i, (binary, target)) in archives::archive_keys().enumerate() {
        let name = archives::archive_name(binary, target);
        std::fs::write(dir.0.join(&name), vec![0u8; i + 1]).unwrap();
        sums.push_str(&format!("{DIGEST}  {name}\n"));
    }
    std::fs::write(dir.0.join(CHECKSUMS), &sums).unwrap();
    let found = archives::collect(&dir.0).unwrap();
    assert_eq!(found.len(), 10);
    assert_eq!(found[4].file_name, "pi-rust-ext-x86_64-pc-windows-msvc.zip");
    assert_eq!(found[4].size, 5);

    let extra = "pi-rust-ext-extra-x86_64-apple-darwin.tar.gz";
    std::fs::remove_file(dir.0.join(extra)).unwrap();
    assert!(archives::collect(&dir.0).unwrap_err().contains(extra));
}

#[test]
fn rejects_target_missing_from_checksums() {
    let dir = TempDir::new();
    let name = archives::archive_name(DEFAULT_BINARY, TARGETS[0]);
    std::fs::write(dir.0.join(&name), b"x").unwrap();
    std::fs::write(dir.0.join(CHECKSUMS), format!("{DIGEST}  {name}\n")).unwrap();
    let error = archives::collect(&dir.0).unwrap_err();
    assert!(
        error.contains("no entry for pi-rust-ext-x86_64-apple-darwin.tar.gz"),
        "{error}"
    );
}
