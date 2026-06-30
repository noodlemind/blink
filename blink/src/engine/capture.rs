use std::io;

use crate::capture::append::{append_entry as append, append_raw as append_raw_internal};
use crate::capture::fallback::{
    enqueue_fallback, enqueue_fallback_raw, flush_fallback as flush_fallback_internal,
};
use crate::storage::paths::Paths;

use super::types::{CaptureOutcome, NoteRef};

pub fn capture(paths: &Paths, text: &str) -> io::Result<NoteRef> {
    let note = append(paths, text)?;
    Ok(map_note(note))
}

pub fn capture_raw(paths: &Paths, text: &str) -> io::Result<NoteRef> {
    let note = append_raw_internal(paths, text)?;
    Ok(map_note(note))
}

pub fn capture_body(paths: &Paths, body: &str) -> io::Result<Option<NoteRef>> {
    let normalized = body.replace("\r\n", "\n").trim().to_string();
    if normalized.is_empty() {
        return Ok(None);
    }
    capture(paths, &normalized).map(Some)
}

pub fn capture_with_fallback(paths: &Paths, text: &str) -> CaptureOutcome {
    match capture(paths, text) {
        Ok(note) => CaptureOutcome::Saved(note),
        Err(error) => {
            let _ = enqueue_fallback(paths, text);
            CaptureOutcome::Spooled { error }
        }
    }
}

/// Like [`capture_with_fallback`] but writes the text verbatim (no timestamp
/// prefix) and spools verbatim on failure, so markdown checkboxes keep the same
/// never-lose-a-capture guarantee as plain notes.
pub fn capture_raw_with_fallback(paths: &Paths, text: &str) -> CaptureOutcome {
    match capture_raw(paths, text) {
        Ok(note) => CaptureOutcome::Saved(note),
        Err(error) => {
            let _ = enqueue_fallback_raw(paths, text);
            CaptureOutcome::Spooled { error }
        }
    }
}

pub fn flush_fallback(paths: &Paths) -> io::Result<u32> {
    flush_fallback_internal(paths)
}

fn map_note(note: crate::capture::append::NoteRef) -> NoteRef {
    NoteRef {
        id: note.id,
        timestamp: note.timestamp,
        filepath: note.filepath,
        line_start: note.line_start,
        line_end: note.line_end,
        note_text: note.note_text,
    }
}
