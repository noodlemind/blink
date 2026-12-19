use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WalState {
    Prepared,
    NewWritten,
    Committed,
    Aborted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WalMeta {
    pub op_id: String,
    pub old_rel: String,
    pub new_rel: String,
    pub old_expect_rev: String,
    pub new_content_rev: Option<String>,
    pub old_prev_rev: Option<String>,
    pub update_old: bool,
    pub reason: Option<String>,
    pub actor: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WalPhase {
    Prepared {
        new_stable_id: Option<String>,
    },
    NewWritten {
        new_rev: String,
        new_stable_id: Option<String>,
    },
    Committed {
        new_rev: String,
        old_new_rev: Option<String>,
        trail_path: String,
        new_stable_id: Option<String>,
    },
    Aborted {
        new_rev: Option<String>,
        new_stable_id: Option<String>,
        abort_reason: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WalEntry {
    pub meta: WalMeta,
    pub phase: WalPhase,
}

impl WalEntry {
    pub fn prepare(meta: WalMeta, new_stable_id: Option<String>) -> Self {
        Self {
            meta,
            phase: WalPhase::Prepared { new_stable_id },
        }
    }

    pub fn into_new_written(
        self,
        new_rev: String,
        new_stable_id: Option<String>,
    ) -> Result<Self, &'static str> {
        match self.phase {
            WalPhase::Prepared { .. } => Ok(Self {
                meta: self.meta,
                phase: WalPhase::NewWritten {
                    new_rev,
                    new_stable_id,
                },
            }),
            _ => Err("WAL transition into NewWritten requires Prepared state"),
        }
    }

    pub fn into_committed(
        self,
        old_new_rev: Option<String>,
        trail_path: String,
    ) -> Result<Self, &'static str> {
        match self.phase {
            WalPhase::NewWritten {
                new_rev,
                new_stable_id,
            } => Ok(Self {
                meta: self.meta,
                phase: WalPhase::Committed {
                    new_rev,
                    old_new_rev,
                    trail_path,
                    new_stable_id,
                },
            }),
            _ => Err("WAL transition into Committed requires NewWritten state"),
        }
    }

    pub fn into_aborted(self, abort_reason: Option<String>) -> Result<Self, &'static str> {
        match self.phase {
            WalPhase::Prepared { new_stable_id } => Ok(Self {
                meta: self.meta,
                phase: WalPhase::Aborted {
                    new_rev: None,
                    new_stable_id,
                    abort_reason,
                },
            }),
            WalPhase::NewWritten {
                new_rev,
                new_stable_id,
            } => Ok(Self {
                meta: self.meta,
                phase: WalPhase::Aborted {
                    new_rev: Some(new_rev),
                    new_stable_id,
                    abort_reason,
                },
            }),
            _ => Err("WAL transition into Aborted is only valid from non-terminal states"),
        }
    }

    pub fn op_id(&self) -> &str {
        &self.meta.op_id
    }

    pub fn is_terminal(&self) -> bool {
        matches!(
            self.phase,
            WalPhase::Committed { .. } | WalPhase::Aborted { .. }
        )
    }

    pub fn state(&self) -> WalState {
        match self.phase {
            WalPhase::Prepared { .. } => WalState::Prepared,
            WalPhase::NewWritten { .. } => WalState::NewWritten,
            WalPhase::Committed { .. } => WalState::Committed,
            WalPhase::Aborted { .. } => WalState::Aborted,
        }
    }

    pub fn state_name(&self) -> &'static str {
        match self.phase {
            WalPhase::Prepared { .. } => "prepared",
            WalPhase::NewWritten { .. } => "new_written",
            WalPhase::Committed { .. } => "committed",
            WalPhase::Aborted { .. } => "aborted",
        }
    }
}

#[derive(Serialize, Deserialize)]
struct WalEntryWire {
    op_id: String,
    state: WalState,
    old_rel: String,
    new_rel: String,
    old_expect_rev: String,
    #[serde(default)]
    new_content_rev: Option<String>,
    new_rev: Option<String>,
    old_prev_rev: Option<String>,
    old_new_rev: Option<String>,
    new_stable_id: Option<String>,
    trail_path: Option<String>,
    update_old: bool,
    reason: Option<String>,
    actor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    abort_reason: Option<String>,
}

impl Serialize for WalEntry {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (new_rev, old_new_rev, new_stable_id, trail_path, abort_reason) = match &self.phase {
            WalPhase::Prepared { new_stable_id } => (None, None, new_stable_id.clone(), None, None),
            WalPhase::NewWritten {
                new_rev,
                new_stable_id,
            } => (
                Some(new_rev.clone()),
                None,
                new_stable_id.clone(),
                None,
                None,
            ),
            WalPhase::Committed {
                new_rev,
                old_new_rev,
                trail_path,
                new_stable_id,
            } => (
                Some(new_rev.clone()),
                old_new_rev.clone(),
                new_stable_id.clone(),
                Some(trail_path.clone()),
                None,
            ),
            WalPhase::Aborted {
                new_rev,
                new_stable_id,
                abort_reason,
            } => (
                new_rev.clone(),
                None,
                new_stable_id.clone(),
                None,
                abort_reason.clone(),
            ),
        };

        WalEntryWire {
            op_id: self.meta.op_id.clone(),
            state: self.state(),
            old_rel: self.meta.old_rel.clone(),
            new_rel: self.meta.new_rel.clone(),
            old_expect_rev: self.meta.old_expect_rev.clone(),
            new_content_rev: self.meta.new_content_rev.clone(),
            new_rev,
            old_prev_rev: self.meta.old_prev_rev.clone(),
            old_new_rev,
            new_stable_id,
            trail_path,
            update_old: self.meta.update_old,
            reason: self.meta.reason.clone(),
            actor: self.meta.actor.clone(),
            abort_reason,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for WalEntry {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = WalEntryWire::deserialize(deserializer)?;
        let meta = WalMeta {
            op_id: wire.op_id,
            old_rel: wire.old_rel,
            new_rel: wire.new_rel,
            old_expect_rev: wire.old_expect_rev,
            new_content_rev: wire.new_content_rev,
            old_prev_rev: wire.old_prev_rev,
            update_old: wire.update_old,
            reason: wire.reason,
            actor: wire.actor,
        };
        let phase = match wire.state {
            WalState::Prepared => WalPhase::Prepared {
                new_stable_id: wire.new_stable_id,
            },
            WalState::NewWritten => {
                let new_rev = wire
                    .new_rev
                    .ok_or_else(|| serde::de::Error::missing_field("new_rev"))?;
                WalPhase::NewWritten {
                    new_rev,
                    new_stable_id: wire.new_stable_id,
                }
            }
            WalState::Committed => {
                let new_rev = wire
                    .new_rev
                    .ok_or_else(|| serde::de::Error::missing_field("new_rev"))?;
                let trail_path = wire
                    .trail_path
                    .ok_or_else(|| serde::de::Error::missing_field("trail_path"))?;
                WalPhase::Committed {
                    new_rev,
                    old_new_rev: wire.old_new_rev,
                    trail_path,
                    new_stable_id: wire.new_stable_id,
                }
            }
            WalState::Aborted => WalPhase::Aborted {
                new_rev: wire.new_rev,
                new_stable_id: wire.new_stable_id,
                abort_reason: wire.abort_reason,
            },
        };
        Ok(Self { meta, phase })
    }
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
    entries.iter().find(|e| e.op_id() == op_id)
}

pub fn upsert_wal_entry(cache_dir: &Path, entry: WalEntry) -> io::Result<()> {
    let creating = !cache_dir.exists();
    fs::create_dir_all(cache_dir)?;
    if creating {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(cache_dir, fs::Permissions::from_mode(0o700))?;
        }
    }
    let mut entries = load_wal(cache_dir)?;
    if let Some(existing) = entries.iter_mut().find(|e| e.op_id() == entry.op_id()) {
        *existing = entry;
    } else {
        entries.push(entry);
    }

    // Bound WAL growth for terminal states while preserving all Prepared / NewWritten entries.
    let terminal_count = entries.iter().filter(|e| e.is_terminal()).count();
    if terminal_count > 2000 {
        let excess = terminal_count - 2000;
        let mut removed = 0usize;
        entries.retain(|e| {
            if removed < excess && e.is_terminal() {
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
