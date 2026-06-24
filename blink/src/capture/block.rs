use std::fs;
use std::io::{self, Read};
use std::process::Command;

use super::append::{append_entry, NoteRef};
use crate::storage::paths::Paths;

pub fn capture_from_stdin(paths: &Paths) -> io::Result<Option<NoteRef>> {
    let mut buf = String::new();
    io::stdin().read_to_string(&mut buf)?;
    capture_body(paths, &buf)
}

pub fn capture_from_editor(paths: &Paths) -> io::Result<Option<NoteRef>> {
    let editor = std::env::var("EDITOR").unwrap_or_else(|_| {
        if cfg!(windows) {
            "notepad".into()
        } else {
            "nano".into()
        }
    });

    let dir = tempfile::tempdir()?;
    let tmp = dir.path().join("note.txt");
    fs::write(&tmp, "")?;

    let status = Command::new(&editor).arg(&tmp).status()?;
    if !status.success() {
        return Err(io::Error::other("editor exited with error"));
    }

    let body = fs::read_to_string(&tmp)?;
    capture_body(paths, &body)
}

pub fn capture_body(paths: &Paths, body: &str) -> io::Result<Option<NoteRef>> {
    let normalized = body.replace("\r\n", "\n").trim().to_string();
    if normalized.is_empty() {
        return Ok(None);
    }
    let note = append_entry(paths, &normalized)?;
    Ok(Some(note))
}

pub fn is_stdin_tty() -> bool {
    atty::is(atty::Stream::Stdin)
}

// minimal atty check without extra dep
mod atty {
    pub enum Stream {
        Stdin,
    }

    pub fn is(_: Stream) -> bool {
        std::io::IsTerminal::is_terminal(&std::io::stdin())
    }
}
