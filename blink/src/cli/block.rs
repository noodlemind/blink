use std::fs;
use std::io::{self, Read};
use std::process::Command;

use crate::engine::{Blink, NoteRef};

use super::open::{resolve_editor_command, split_editor_command};

pub fn capture_from_stdin(engine: &Blink) -> io::Result<Option<NoteRef>> {
    let mut buf = String::new();
    io::stdin().read_to_string(&mut buf)?;
    capture_body(engine, &buf)
}

pub fn capture_from_editor(engine: &Blink) -> io::Result<Option<NoteRef>> {
    let editor = resolve_editor_command("nano");
    let mut parts = split_editor_command(&editor);
    if parts.is_empty() || parts[0].is_empty() {
        return Err(io::Error::other("editor command is empty"));
    }
    let program = parts.remove(0);

    let dir = tempfile::tempdir()?;
    let tmp = dir.path().join("note.txt");
    #[allow(clippy::disallowed_methods)] // Scratch file in private tempdir for editor capture.
    fs::write(&tmp, "")?;

    let status = Command::new(program).args(&parts).arg(&tmp).status()?;
    if !status.success() {
        return Err(io::Error::other("editor exited with error"));
    }

    let body = fs::read_to_string(&tmp)?;
    capture_body(engine, &body)
}

pub fn capture_body(engine: &Blink, body: &str) -> io::Result<Option<NoteRef>> {
    engine.capture_body(body)
}
