use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WalState {
    Prepared,
    NewWritten,
    Committed,
    Aborted,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WalEntry {
    pub op_id: String,
    pub state: WalState,
    pub old_rel: String,
    pub new_rel: String,
    pub old_expect_rev: String,
    #[serde(default)]
    pub new_content_rev: Option<String>,
    pub new_rev: Option<String>,
    pub old_prev_rev: Option<String>,
    pub old_new_rev: Option<String>,
    pub new_stable_id: Option<String>,
    pub trail_path: Option<String>,
    pub update_old: bool,
    pub reason: Option<String>,
    pub actor: Option<String>,
}

pub fn wal_path(cache_dir: &Path) -> PathBuf {
    cache_dir.join("ops_wal.json")
}

pub fn load_wal(cache_dir: &Path) -> io::Result<Vec<WalEntry>> {
    let path = wal_path(cache_dir);
    let raw = match fs::read_to_string(&path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err),
    };
    if raw.trim().is_empty() {
        return Ok(Vec::new());
    }
    serde_json::from_str(&raw).map_err(|err| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("corrupt WAL at {}: {err}", path.display()),
        )
    })
}

pub fn find_wal_entry<'a>(entries: &'a [WalEntry], op_id: &str) -> Option<&'a WalEntry> {
    entries.iter().find(|e| e.op_id == op_id)
}

pub fn upsert_wal_entry(cache_dir: &Path, entry: WalEntry) -> io::Result<()> {
    fs::create_dir_all(cache_dir)?;
    let mut entries = load_wal(cache_dir)?;
    if let Some(existing) = entries.iter_mut().find(|e| e.op_id == entry.op_id) {
        *existing = entry;
    } else {
        entries.push(entry);
    }

    // Bound WAL growth for terminal states while preserving all Prepared / NewWritten entries.
    let terminal_count = entries
        .iter()
        .filter(|e| matches!(e.state, WalState::Committed | WalState::Aborted))
        .count();
    if terminal_count > 2000 {
        let excess = terminal_count - 2000;
        let mut removed = 0usize;
        entries.retain(|e| {
            if removed < excess && matches!(e.state, WalState::Committed | WalState::Aborted) {
                removed += 1;
                false
            } else {
                true
            }
        });
    }

    let path = wal_path(cache_dir);
    let mut tmp = tempfile::Builder::new()
        .prefix(".blink-wal-")
        .tempfile_in(cache_dir)?;
    serde_json::to_writer_pretty(&mut tmp, &entries)?;
    tmp.write_all(b"\n")?;
    tmp.as_file_mut().sync_all()?;
    tmp.persist(path).map_err(|e| e.error)?;
    Ok(())
}
