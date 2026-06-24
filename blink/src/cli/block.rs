use std::fs;
use std::io::{self, Read};
use std::process::Command;

use crate::engine::Blink;

pub fn capture_from_stdin(engine: &Blink) -> io::Result<bool> {
    let mut buf = String::new();
    io::stdin().read_to_string(&mut buf)?;
    capture_body(engine, &buf)
}

pub fn capture_from_editor(engine: &Blink) -> io::Result<bool> {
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
    capture_body(engine, &body)
}

pub fn capture_body(engine: &Blink, body: &str) -> io::Result<bool> {
    Ok(engine.capture_body(body)?.is_some())
}
