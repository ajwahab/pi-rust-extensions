use std::fs::{self, File, OpenOptions};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use pi_ext_sdk::{Error, Result, bail};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use crate::board::{Board, Scope};

pub fn read<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

// Only the parent may recover a damaged snapshot, while holding the board lock.
pub fn open_board(path: &Path) -> Result<Option<Board>> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    match serde_json::from_slice(&bytes) {
        Ok(board) => Ok(Some(board)),
        Err(error) => {
            let backup = path.with_extension(format!("{}.invalid", Board::new_epoch()));
            fs::rename(path, &backup)?;
            pi_ext_sdk::warn!(
                "Saved malformed Todo Tree board to {}: {error}",
                backup.display()
            );
            Ok(None)
        }
    }
}

pub fn save(path: &Path, data: &impl Serialize) -> Result<()> {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let tmp = path.with_extension(format!(
        "{}.{}.tmp",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let bytes = serde_json::to_vec(data)?;
    fs::create_dir_all(path.parent().unwrap())?;
    let mut file = File::create_new(&tmp)?;
    if let Err(e) =
        std::io::Write::write_all(&mut file, &bytes).and_then(|_| fs::rename(&tmp, path))
    {
        let _ = fs::remove_file(&tmp);
        return Err(e.into());
    }
    Ok(())
}

pub fn board_path(dir: &Path, session: &str) -> Result<PathBuf> {
    if session.is_empty()
        || !session
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        bail!("Invalid Todo Tree session ID");
    }
    Ok(dir
        .join("ext/todo-tree/sessions")
        .join(session)
        .join("board.json"))
}

// Lock the stable sibling, not board.json: rename replaces the latter under readers.
pub fn lock(path: &Path) -> Result<File> {
    fs::create_dir_all(path.parent().unwrap())?;
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path.with_extension("lock"))?;
    file.lock()?;
    Ok(file)
}

pub fn user(dir: &Path, session: &str, args: Value) -> Result<Value> {
    if !matches!(
        args["action"].as_str(),
        Some("create" | "update" | "comment")
    ) {
        bail!("Expected create, update or comment");
    }
    let path = board_path(dir, session)?;
    if !path.is_file() {
        bail!("This session has no Todo Tree");
    }
    let _guard = lock(&path)?;
    let mut board: Board = read(&path)?.ok_or_else(|| Error::msg("Missing Todo Tree"))?;
    if args["epoch"] != board.epoch {
        bail!("The board changed. Refresh and try again.");
    }
    let change = board.apply(&Scope::default(), &args, "user")?;
    if change.changed {
        save(&path, &board)?;
    }
    Ok(json!({"message":change.message}))
}
