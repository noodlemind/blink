use std::fs;
use std::io::{self, Read};
use std::process::Command;

use crate::engine::{Blink, NoteRef};

use super::open::{prepare_blocking_editor_command, resolve_editor_command};

pub fn capture_from_stdin(engine: &Blink) -> io::Result<Option<NoteRef>> {
    let mut buf = String::new();
    io::stdin().read_to_string(&mut buf)?;
    capture_body(engine, &buf)
}

pub fn capture_from_editor(engine: &Blink) -> io::Result<Option<NoteRef>> {
    let editor = resolve_editor_command("nano");
    let tmp = tempfile::Builder::new().suffix(".txt").tempfile()?;
    let (program, args) =
        prepare_blocking_editor_command(&editor, tmp.path(), 1).map_err(io::Error::other)?;

    let status = Command::new(&program).args(&args).status()?;
    if !status.success() {
        return Err(io::Error::other("editor exited with error"));
    }

    let body = fs::read_to_string(tmp.path())?;
    capture_body(engine, &body)
}

pub fn capture_body(engine: &Blink, body: &str) -> io::Result<Option<NoteRef>> {
    engine.capture_body(body)
}
