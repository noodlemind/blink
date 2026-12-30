use std::cmp::Ordering;
use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use chrono::Local;

use crate::error::CoreError;
use crate::frontmatter::{
    encode_yaml_scalar, parse_yaml_frontmatter, parse_yaml_frontmatter_strict, patch_frontmatter,
    split_frontmatter_span, PropOp, YamlValue,
};
use crate::fs_safe::{
    compute_rev, open_append_contained_capped, read_file_contained, read_to_string_contained,
    write_file_atomic_contained, MAX_NOTE_BYTES,
};
use crate::lock::FileLock;
use crate::markdown::{
    compute_docid, file_date, file_within_days, is_atx_heading, is_bullet_line, is_markdown_path,
    is_zettel_content, leading_indent, parse_entries, parse_sidecar_payload, slugify,
    strip_bullet_prefix, write_line_count_and_len_and_nl_to_sidecar,
};
use crate::paths::NotebookPaths;
use crate::ports::{CapturePort, FindPort, MutatePort, ReadPort};
use crate::types::{
    CaptureMode, CaptureRecord, CaptureRequest, CaptureTarget, Entry, FindHit, FindQuery,
    FindScope, Mutation, MutationReceipt, ReadRequest, ReadResult, ReadTarget,
};

/// Markdown-backed implementation of the four Blink kernel primitives.
///
/// Daily notes live at `<notebook_dir>/YYYY-MM-DD.md` as pure outliner bullet trees,
/// and permanent Zettels live at `<notebook_dir>/notes/YYYYMMDDHHMM-<slug>.md`.
/// No SQLite or derived index is ever required or opened here.
#[derive(Debug, Clone)]
pub struct MarkdownSubstrate {
    paths: NotebookPaths,
}

impl MarkdownSubstrate {
    pub fn new(paths: NotebookPaths) -> Self {
        Self { paths }
    }

    pub fn from_notebook_dir(notebook_dir: PathBuf) -> Self {
        Self::new(NotebookPaths::new(notebook_dir))
    }

    pub fn paths(&self) -> &NotebookPaths {
        &self.paths
    }

    /// Capture text and return `(pre_snapshot, record)`, reading the existing file inside the same `FileLock`.
    pub fn capture_with_pre_snapshot(
        &self,
        req: &CaptureRequest,
    ) -> Result<(Option<String>, CaptureRecord), CoreError> {
        self.capture_inner(req, true)
    }

    fn find_entry_by_docid(&self, docid: &str) -> Result<Option<Entry>, CoreError> {
        let id = docid.trim().trim_start_matches('#');
        if id.is_empty() {
            return Err(CoreError::InvalidInput("docid cannot be empty".into()));
        }
        let files = self.list_files(None)?;
        for file in files {
            let content = match read_to_string_contained(&self.paths.notebook_dir, &file) {
                Ok(c) => c,
                Err(CoreError::NotFound(_)) | Err(CoreError::InvalidInput(_)) => continue,
                Err(err) => return Err(err),
            };
            for entry in parse_entries(&content, &file) {
                if entry.docid.eq_ignore_ascii_case(id) {
                    return Ok(Some(entry));
                }
            }
        }
        Ok(None)
    }

    fn read_file_lines(&self, path: &Path) -> Result<(String, Vec<String>), CoreError> {
        let content = read_to_string_contained(&self.paths.notebook_dir, path)?;
        let lines = content.lines().map(str::to_string).collect();
        Ok((content, lines))
    }

    fn ensure_unique_stable_id(
        &self,
        stable_id: &str,
        self_rel_path: &str,
    ) -> Result<(), CoreError> {
        let trimmed = stable_id.trim();
        if trimmed.is_empty() {
            return Err(CoreError::InvalidInput(
                "frontmatter id cannot be empty".into(),
            ));
        }
        let mut all_docs = Vec::new();
        collect_non_trail_markdown_files(&self.paths.notebook_dir, true, &mut all_docs)?;
        for file in all_docs {
            let rel = self.paths.rel_path(&file)?;
            if rel_path_matches(&rel, self_rel_path) {
                continue;
            }
            let content = match read_to_string_contained(&self.paths.notebook_dir, &file) {
                Ok(c) => c,
                Err(CoreError::NotFound(_)) => continue,
                Err(err) => return Err(err),
            };
            if doc_claims_stable_id(&content, trimmed) {
                return Err(CoreError::Conflict(format!(
                    "duplicate frontmatter id `{trimmed}` already exists at {rel}"
                )));
            }
        }
        Ok(())
    }

    pub fn put_file_with_lock(
        &self,
        _lock: &FileLock,
        path: &Path,
        content: &str,
        expect_rev: Option<&str>,
        create_only: bool,
    ) -> Result<MutationReceipt, CoreError> {
        if content.len() as u64 > MAX_NOTE_BYTES {
            return Err(CoreError::InvalidInput(format!(
                "content exceeds maximum size ({} bytes > {})",
                content.len(),
                MAX_NOTE_BYTES
            )));
        }
        let validated = self.paths.validate_notebook_path(path)?;
        let rel_path = self.paths.rel_path(&validated)?;
        if !is_markdown_path(Path::new(&rel_path))
            || rel_path.split('/').any(|seg| seg.starts_with('.'))
        {
            return Err(CoreError::InvalidInput(format!(
                "notebook documents must use a `.md` extension without dotfiles: {rel_path}"
            )));
        }
        let parsed_fm = parse_yaml_frontmatter_strict(content)?;
        let stable_id = parsed_fm.id();
        let norm_expect = expect_rev.map(normalize_expect_rev);

        let prev_rev = match fs::symlink_metadata(&validated) {
            Ok(_) => {
                if create_only {
                    return Err(CoreError::Conflict(format!(
                        "file already exists: {rel_path}"
                    )));
                }
                let existing_bytes = read_file_contained(&self.paths.notebook_dir, &validated)?;
                let actual = compute_rev(&existing_bytes);
                if let Some(exp) = norm_expect {
                    if actual != exp {
                        return Err(CoreError::Conflict(format!(
                            "rev mismatch on {rel_path}: expected {exp}, actual {actual}"
                        )));
                    }
                }
                Some(actual)
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                if let Some(exp) = norm_expect {
                    return Err(CoreError::NotFound(format!(
                        "file not found for expect_rev {exp}: {rel_path}"
                    )));
                }
                None
            }
            Err(err) => return Err(CoreError::Io(err)),
        };

        if let Some(ref sid) = stable_id {
            self.ensure_unique_stable_id(sid, &rel_path)?;
            match (&prev_rev, fs::symlink_metadata(&validated)) {
                (Some(expected), Ok(_)) => {
                    let latest_bytes = read_file_contained(&self.paths.notebook_dir, &validated)?;
                    let latest_rev = compute_rev(&latest_bytes);
                    if latest_rev != *expected {
                        return Err(CoreError::Conflict(format!(
                            "rev mismatch on {rel_path} after uniqueness scan: expected {expected}, actual {latest_rev}"
                        )));
                    }
                }
                (Some(_), Err(err)) if err.kind() == std::io::ErrorKind::NotFound => {
                    return Err(CoreError::Conflict(format!(
                        "file removed concurrently during uniqueness scan: {rel_path}"
                    )));
                }
                (None, Ok(_)) => {
                    return Err(CoreError::Conflict(format!(
                        "file created concurrently during uniqueness scan: {rel_path}"
                    )));
                }
                (None, Err(err)) if err.kind() == std::io::ErrorKind::NotFound => {}
                (_, Err(err)) => return Err(CoreError::Io(err)),
            }
        }

        write_file_atomic_contained(
            &self.paths.notebook_dir,
            &validated,
            content.as_bytes(),
            create_only,
        )?;
        let new_rev = compute_rev(content.as_bytes());
        let line_count = content.lines().count() as u32;
        update_sidecar_best_effort(
            &self.paths.sidecar_path(&validated),
            content.len() as u64,
            line_count,
            content.is_empty() || content.ends_with('\n'),
        );
        let docid = parse_entries(content, &validated)
            .into_iter()
            .next()
            .map(|e| e.docid);

        Ok(MutationReceipt {
            path: validated,
            line_start: if line_count == 0 { 0 } else { 1 },
            line_end: line_count,
            new_docid: docid,
            prev_rev,
            new_rev: Some(new_rev),
            stable_id,
        })
    }

    pub fn amend_file_with_lock(
        &self,
        _lock: &FileLock,
        path: &Path,
        expect_rev: &str,
        prop_ops: &[PropOp],
        replace_body: Option<&str>,
    ) -> Result<MutationReceipt, CoreError> {
        let validated = self.paths.validate_notebook_path(path)?;
        let rel_path = self.paths.rel_path(&validated)?;
        let prev_bytes = read_file_contained(&self.paths.notebook_dir, &validated)?;
        let prev_rev = compute_rev(&prev_bytes);
        let norm_expect = normalize_expect_rev(expect_rev);
        if prev_rev != norm_expect {
            return Err(CoreError::Conflict(format!(
                "rev mismatch on {rel_path}: expected {norm_expect}, actual {prev_rev}"
            )));
        }
        let original = String::from_utf8(prev_bytes)
            .map_err(|err| CoreError::InvalidInput(format!("file is not valid UTF-8: {err}")))?;

        let after_props = if prop_ops.is_empty() {
            original
        } else {
            patch_frontmatter(&original, prop_ops)?
        };

        let final_text = if let Some(new_body) = replace_body {
            if let Some((_, body_offset, _)) = split_frontmatter_span(&after_props) {
                let prefix = &after_props[..body_offset];
                if new_body.is_empty() {
                    prefix.to_string()
                } else if new_body.starts_with(['\n', '\r']) {
                    format!("{prefix}{new_body}")
                } else {
                    let nl = if prefix.contains("\r\n") {
                        "\r\n"
                    } else {
                        "\n"
                    };
                    format!("{prefix}{nl}{new_body}")
                }
            } else {
                new_body.to_string()
            }
        } else {
            after_props
        };

        if final_text.len() as u64 > MAX_NOTE_BYTES {
            return Err(CoreError::InvalidInput(format!(
                "amended content exceeds maximum size ({} bytes > {})",
                final_text.len(),
                MAX_NOTE_BYTES
            )));
        }

        let parsed_fm = parse_yaml_frontmatter_strict(&final_text)?;
        let stable_id = parsed_fm.id();
        if let Some(ref sid) = stable_id {
            self.ensure_unique_stable_id(sid, &rel_path)?;
            let latest_bytes = read_file_contained(&self.paths.notebook_dir, &validated)?;
            let latest_rev = compute_rev(&latest_bytes);
            if latest_rev != prev_rev {
                return Err(CoreError::Conflict(format!(
                    "rev mismatch on {rel_path} after uniqueness scan: expected {prev_rev}, actual {latest_rev}"
                )));
            }
        }

        write_file_atomic_contained(
            &self.paths.notebook_dir,
            &validated,
            final_text.as_bytes(),
            false,
        )?;
        let new_rev = compute_rev(final_text.as_bytes());
        let line_count = final_text.lines().count() as u32;
        update_sidecar_best_effort(
            &self.paths.sidecar_path(&validated),
            final_text.len() as u64,
            line_count,
            final_text.is_empty() || final_text.ends_with('\n'),
        );
        let docid = parse_entries(&final_text, &validated)
            .into_iter()
            .next()
            .map(|e| e.docid);

        Ok(MutationReceipt {
            path: validated,
            line_start: if line_count == 0 { 0 } else { 1 },
            line_end: line_count,
            new_docid: docid,
            prev_rev: Some(prev_rev),
            new_rev: Some(new_rev),
            stable_id,
        })
    }

    fn append_to_daily_file(
        &self,
        date: chrono::NaiveDate,
        trimmed: &str,
        mode: CaptureMode,
        hhmm: &str,
        timestamp: &str,
        capture_pre: bool,
    ) -> Result<(Option<String>, CaptureRecord), CoreError> {
        let note_text = format_daily_block(trimmed, mode, hhmm);
        let daily_target = self.paths.daily_file_for(date);
        let lock_path = self.paths.lock_file();

        with_notebook_lock(
            &lock_path,
            || -> Result<(Option<String>, CaptureRecord), CoreError> {
                let filepath = self.paths.validate_notebook_path(&daily_target)?;
                let sidecar = self.paths.sidecar_path(&filepath);

                match fs::symlink_metadata(&filepath) {
                    Ok(meta) => {
                        if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                            return Err(CoreError::InvalidInput(format!(
                                "refusing to append to symlink or non-regular file: {}",
                                filepath.display()
                            )));
                        }
                        if meta.len() > MAX_NOTE_BYTES {
                            return Err(CoreError::InvalidInput(format!(
                                "file exceeds maximum size ({} bytes > {MAX_NOTE_BYTES}): {}",
                                meta.len(),
                                filepath.display()
                            )));
                        }

                        let mut fast_lines = None;
                        if !capture_pre {
                            if let Ok(raw) = fs::read_to_string(&sidecar) {
                                if let Some((saved_len, saved_lines, Some(true))) =
                                    parse_sidecar_payload(&raw)
                                {
                                    if saved_len == meta.len() {
                                        fast_lines = Some(saved_lines);
                                    }
                                }
                            }
                        }

                        let (existing_lines, byte_len, needs_leading_newline, pre_snapshot) =
                            if let Some(lines) = fast_lines {
                                (lines, meta.len(), false, None)
                            } else {
                                let content =
                                    read_to_string_contained(&self.paths.notebook_dir, &filepath)?;
                                let lines = content.lines().count() as u32;
                                let len = content.len() as u64;
                                let needs_nl = !content.is_empty() && !content.ends_with('\n');
                                let pre = if capture_pre { Some(content) } else { None };
                                (lines, len, needs_nl, pre)
                            };

                        let payload = if needs_leading_newline {
                            format!("\n{note_text}\n")
                        } else {
                            format!("{note_text}\n")
                        };

                        let new_len = byte_len.saturating_add(payload.len() as u64);
                        if new_len > MAX_NOTE_BYTES {
                            return Err(CoreError::InvalidInput(format!(
                            "append would exceed maximum file size ({new_len} bytes > {MAX_NOTE_BYTES}): {}",
                            filepath.display()
                        )));
                        }

                        let line_start = existing_lines
                            .checked_add(1)
                            .ok_or_else(|| CoreError::InvalidInput("line count overflow".into()))?;
                        let body_lines = u32::try_from(note_text.lines().count().max(1))
                            .map_err(|_| CoreError::InvalidInput("line count overflow".into()))?;
                        let line_end = existing_lines
                            .checked_add(body_lines)
                            .ok_or_else(|| CoreError::InvalidInput("line count overflow".into()))?;

                        let mut file = open_append_contained_capped(
                            &self.paths.notebook_dir,
                            &filepath,
                            payload.len() as u64,
                        )?;
                        file.write_all(payload.as_bytes())?;
                        file.sync_data()?;

                        update_sidecar_best_effort(&sidecar, new_len, line_end, true);
                        let post_bytes = read_file_contained(&self.paths.notebook_dir, &filepath)?;
                        let rev = compute_rev(&post_bytes);

                        let docid = compute_docid(&filepath, line_start, &note_text);
                        let id = format!("{}-{}", timestamp.replace([':', '.'], ""), line_start);

                        Ok((
                            pre_snapshot,
                            CaptureRecord {
                                id,
                                docid,
                                timestamp: timestamp.to_string(),
                                filepath,
                                line_start,
                                line_end,
                                note_text,
                                rev,
                            },
                        ))
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                        let initial = format!("# {}\n\n{note_text}\n", date.format("%Y-%m-%d"));
                        if initial.len() as u64 > MAX_NOTE_BYTES {
                            return Err(CoreError::InvalidInput(format!(
                            "initial file would exceed maximum size ({} bytes > {MAX_NOTE_BYTES}): {}",
                            initial.len(),
                            filepath.display()
                        )));
                        }
                        let line_start: u32 = 3;
                        let body_lines = u32::try_from(note_text.lines().count().max(1))
                            .map_err(|_| CoreError::InvalidInput("line count overflow".into()))?;
                        let line_end = 2u32
                            .checked_add(body_lines)
                            .ok_or_else(|| CoreError::InvalidInput("line count overflow".into()))?;

                        write_file_atomic_contained(
                            &self.paths.notebook_dir,
                            &filepath,
                            initial.as_bytes(),
                            true,
                        )?;
                        let rev = compute_rev(initial.as_bytes());
                        update_sidecar_best_effort(&sidecar, initial.len() as u64, line_end, true);

                        let docid = compute_docid(&filepath, line_start, &note_text);
                        let id = format!("{}-{}", timestamp.replace([':', '.'], ""), line_start);

                        Ok((
                            None,
                            CaptureRecord {
                                id,
                                docid,
                                timestamp: timestamp.to_string(),
                                filepath,
                                line_start,
                                line_end,
                                note_text,
                                rev,
                            },
                        ))
                    }
                    Err(err) => Err(CoreError::Io(err)),
                }
            },
        )
    }

    fn capture_inner(
        &self,
        req: &CaptureRequest,
        capture_pre: bool,
    ) -> Result<(Option<String>, CaptureRecord), CoreError> {
        let normalized = req.text.replace("\r\n", "\n");
        let trimmed = normalized.trim();
        if trimmed.is_empty() {
            return Err(CoreError::InvalidInput(
                "capture text cannot be empty".into(),
            ));
        }

        let now = Local::now();
        let timestamp = now.to_rfc3339();
        let lock_path = self.paths.lock_file();

        match &req.target {
            CaptureTarget::Today => self.append_to_daily_file(
                now.date_naive(),
                trimmed,
                req.mode,
                &now.format("%H:%M").to_string(),
                &timestamp,
                capture_pre,
            ),
            CaptureTarget::Date(target_date) => self.append_to_daily_file(
                *target_date,
                trimmed,
                req.mode,
                &now.format("%H:%M").to_string(),
                &timestamp,
                capture_pre,
            ),
            CaptureTarget::UnderBlock { path, parent_line } => {
                let validated = self.paths.validate_notebook_path(path)?;
                if *parent_line == 0 {
                    return Err(CoreError::InvalidInput(
                        "parent_line must be 1-based".into(),
                    ));
                }
                let hhmm = now.format("%H:%M").to_string();

                with_notebook_lock(
                    &lock_path,
                    || -> Result<(Option<String>, CaptureRecord), CoreError> {
                        let (content, existing_lines) = self.read_file_lines(&validated)?;
                        let parent_idx = (*parent_line as usize) - 1;
                        if parent_idx >= existing_lines.len() {
                            return Err(CoreError::InvalidInput(format!(
                                "parent_line {parent_line} out of range (file has {} lines)",
                                existing_lines.len()
                            )));
                        }

                        let parent_indent = leading_indent(&existing_lines[parent_idx]);
                        let child_indent = " ".repeat(parent_indent + 2);

                        let mut insert_idx = parent_idx + 1;
                        while insert_idx < existing_lines.len() {
                            let line = &existing_lines[insert_idx];
                            if line.trim().is_empty() {
                                break;
                            }
                            if leading_indent(line) > parent_indent {
                                insert_idx += 1;
                            } else {
                                break;
                            }
                        }

                        let child_lines =
                            format_nested_block(trimmed, req.mode, &hhmm, &child_indent);
                        let line_start = (insert_idx + 1) as u32;
                        let line_end = line_start + (child_lines.len() as u32) - 1;
                        let note_text = child_lines.join("\n");

                        let newline = if content.contains("\r\n") {
                            "\r\n"
                        } else {
                            "\n"
                        };
                        let mut updated =
                            Vec::with_capacity(existing_lines.len() + child_lines.len());
                        updated.extend(existing_lines[..insert_idx].iter().cloned());
                        updated.extend(child_lines.iter().cloned());
                        updated.extend(existing_lines[insert_idx..].iter().cloned());

                        let mut out = updated.join(newline);
                        out.push_str(newline);
                        write_file_atomic_contained(
                            &self.paths.notebook_dir,
                            &validated,
                            out.as_bytes(),
                            false,
                        )?;
                        let rev = compute_rev(out.as_bytes());
                        update_sidecar_best_effort(
                            &self.paths.sidecar_path(&validated),
                            out.len() as u64,
                            updated.len() as u32,
                            true,
                        );

                        let docid = compute_docid(&validated, line_start, &note_text);
                        let id = format!("{}-{}", timestamp.replace([':', '.'], ""), line_start);
                        let pre_snapshot = if capture_pre { Some(content) } else { None };

                        Ok((
                            pre_snapshot,
                            CaptureRecord {
                                id,
                                docid,
                                timestamp,
                                filepath: validated,
                                line_start,
                                line_end,
                                note_text,
                                rev,
                            },
                        ))
                    },
                )
            }
            CaptureTarget::Note(path) => {
                let validated = self.paths.validate_notebook_path(path)?;
                let note_text = match req.mode {
                    CaptureMode::Timestamped => {
                        let first_prefix = format!("{} ", now.format("%H:%M"));
                        let mut lines = trimmed.lines();
                        let first = lines.next().unwrap_or("");
                        let mut out = format!("{first_prefix}{first}");
                        for rest in lines {
                            out.push('\n');
                            out.push_str(rest);
                        }
                        out
                    }
                    CaptureMode::Raw => trimmed.to_string(),
                };

                with_notebook_lock(
                    &lock_path,
                    || -> Result<(Option<String>, CaptureRecord), CoreError> {
                        if !validated.exists() {
                            return Err(CoreError::NotFound(format!(
                                "note not found: {}",
                                validated.display()
                            )));
                        }
                        let content =
                            read_to_string_contained(&self.paths.notebook_dir, &validated)?;
                        let existing_lines = content.lines().count() as u32;
                        let needs_leading_newline = !content.is_empty() && !content.ends_with('\n');
                        let needs_spacer = !content.trim_end().is_empty();
                        let payload = match (needs_leading_newline, needs_spacer) {
                            (true, true) => format!("\n\n{note_text}\n"),
                            (true, false) => format!("\n{note_text}\n"),
                            (false, true) => format!("\n{note_text}\n"),
                            (false, false) => format!("{note_text}\n"),
                        };

                        let new_len = (content.len() as u64).saturating_add(payload.len() as u64);
                        if new_len > MAX_NOTE_BYTES {
                            return Err(CoreError::InvalidInput(format!(
                            "append would exceed maximum file size ({new_len} bytes > {MAX_NOTE_BYTES}): {}",
                            validated.display()
                        )));
                        }

                        let mut file = open_append_contained_capped(
                            &self.paths.notebook_dir,
                            &validated,
                            payload.len() as u64,
                        )?;
                        file.write_all(payload.as_bytes())?;
                        file.sync_data()?;

                        let new_bytes = read_file_contained(&self.paths.notebook_dir, &validated)?;
                        let rev = compute_rev(&new_bytes);
                        let new_content = String::from_utf8(new_bytes).map_err(|err| {
                            CoreError::InvalidInput(format!("file is not valid UTF-8: {err}"))
                        })?;
                        let entries = parse_entries(&new_content, &validated);
                        let (line_start, line_end, docid) = entries
                            .last()
                            .map(|e| (e.line_start, e.line_end, e.docid.clone()))
                            .unwrap_or_else(|| {
                                let ls = existing_lines.saturating_add(1);
                                (ls, ls, compute_docid(&validated, ls, &note_text))
                            });
                        update_sidecar_best_effort(
                            &self.paths.sidecar_path(&validated),
                            new_content.len() as u64,
                            new_content.lines().count() as u32,
                            new_content.is_empty() || new_content.ends_with('\n'),
                        );
                        let pre_snapshot = if capture_pre { Some(content) } else { None };

                        Ok((
                            pre_snapshot,
                            CaptureRecord {
                                id: format!("{}-{}", timestamp.replace([':', '.'], ""), line_start),
                                docid,
                                timestamp,
                                filepath: validated,
                                line_start,
                                line_end,
                                note_text,
                                rev,
                            },
                        ))
                    },
                )
            }
        }
    }
}

impl CapturePort for MarkdownSubstrate {
    fn capture(&self, req: &CaptureRequest) -> Result<CaptureRecord, CoreError> {
        let (_, record) = self.capture_inner(req, false)?;
        Ok(record)
    }
}

impl ReadPort for MarkdownSubstrate {
    fn read(&self, req: &ReadRequest) -> Result<ReadResult, CoreError> {
        match &req.target {
            ReadTarget::DocId(raw_id) => {
                let entry = self
                    .find_entry_by_docid(raw_id)?
                    .ok_or_else(|| CoreError::NotFound(format!("no entry for #{raw_id}")))?;

                let file_bytes = read_file_contained(&self.paths.notebook_dir, &entry.path)?;
                let rev = compute_rev(&file_bytes);
                let rel_path = self.paths.rel_path(&entry.path)?;
                let content = String::from_utf8(file_bytes).map_err(|err| {
                    CoreError::InvalidInput(format!("file is not valid UTF-8: {err}"))
                })?;
                let stable_id = parse_yaml_frontmatter(&content).id();

                if req.context == 0 {
                    return Ok(ReadResult {
                        docid: Some(entry.docid),
                        path: entry.path,
                        rel_path,
                        stable_id,
                        rev,
                        line_start: entry.line_start,
                        line_end: entry.line_end,
                        body: entry.body,
                    });
                }

                let lines: Vec<String> = content.lines().map(str::to_string).collect();
                let start_idx = (entry.line_start as usize).saturating_sub(1);
                let end_idx = (entry.line_end as usize).min(lines.len());
                let ctx_start = start_idx.saturating_sub(req.context as usize);
                let ctx_end = end_idx
                    .saturating_add(req.context as usize)
                    .min(lines.len());
                Ok(ReadResult {
                    docid: Some(entry.docid),
                    path: entry.path,
                    rel_path,
                    stable_id,
                    rev,
                    line_start: (ctx_start + 1) as u32,
                    line_end: ctx_end as u32,
                    body: lines[ctx_start..ctx_end].join("\n"),
                })
            }
            ReadTarget::StableId(raw_id) => {
                let target_id = raw_id.trim();
                if target_id.is_empty() {
                    return Err(CoreError::InvalidInput("stable id cannot be empty".into()));
                }
                for file in self.list_files(None)? {
                    let bytes = match read_file_contained(&self.paths.notebook_dir, &file) {
                        Ok(b) => b,
                        Err(CoreError::NotFound(_)) | Err(CoreError::InvalidInput(_)) => continue,
                        Err(err) => return Err(err),
                    };
                    let rev = compute_rev(&bytes);
                    let Ok(content) = String::from_utf8(bytes) else {
                        continue;
                    };
                    let fm = parse_yaml_frontmatter(&content);
                    if fm.id().as_deref() == Some(target_id) {
                        let line_count = content.lines().count() as u32;
                        let rel_path = self.paths.rel_path(&file)?;
                        return Ok(ReadResult {
                            docid: None,
                            path: file,
                            rel_path,
                            stable_id: Some(target_id.to_string()),
                            rev,
                            line_start: if line_count == 0 { 0 } else { 1 },
                            line_end: line_count,
                            body: content,
                        });
                    }
                }
                Err(CoreError::NotFound(format!(
                    "no note found with frontmatter id `{target_id}`"
                )))
            }
            ReadTarget::LineRange {
                path,
                line_start,
                line_end,
            } => {
                let validated = self.paths.validate_notebook_path(path)?;
                if *line_start == 0 || *line_end < *line_start {
                    return Err(CoreError::InvalidInput(
                        "line_start and line_end must satisfy 1 <= line_start <= line_end".into(),
                    ));
                }
                let bytes = read_file_contained(&self.paths.notebook_dir, &validated)?;
                let rev = compute_rev(&bytes);
                let rel_path = self.paths.rel_path(&validated)?;
                let content = String::from_utf8(bytes).map_err(|err| {
                    CoreError::InvalidInput(format!("file is not valid UTF-8: {err}"))
                })?;
                let stable_id = parse_yaml_frontmatter(&content).id();
                let lines: Vec<&str> = content.lines().collect();
                if (*line_end as usize) > lines.len() {
                    return Err(CoreError::InvalidInput(format!(
                        "line {line_end} out of range (file has {} lines)",
                        lines.len()
                    )));
                }
                let start_idx = (*line_start as usize) - 1;
                let end_idx = *line_end as usize;
                let ctx_start = start_idx.saturating_sub(req.context as usize);
                let ctx_end = end_idx
                    .saturating_add(req.context as usize)
                    .min(lines.len());
                Ok(ReadResult {
                    docid: None,
                    path: validated,
                    rel_path,
                    stable_id,
                    rev,
                    line_start: (ctx_start + 1) as u32,
                    line_end: ctx_end as u32,
                    body: lines[ctx_start..ctx_end].join("\n"),
                })
            }
            ReadTarget::File(path) => {
                let validated = self.paths.validate_notebook_path(path)?;
                let bytes = read_file_contained(&self.paths.notebook_dir, &validated)?;
                let rev = compute_rev(&bytes);
                let rel_path = self.paths.rel_path(&validated)?;
                let content = String::from_utf8(bytes).map_err(|err| {
                    CoreError::InvalidInput(format!("file is not valid UTF-8: {err}"))
                })?;
                let stable_id = parse_yaml_frontmatter(&content).id();
                let line_count = content.lines().count() as u32;
                Ok(ReadResult {
                    docid: None,
                    path: validated,
                    rel_path,
                    stable_id,
                    rev,
                    line_start: if line_count == 0 { 0 } else { 1 },
                    line_end: line_count,
                    body: content,
                })
            }
        }
    }

    fn list_files(&self, days: Option<u32>) -> Result<Vec<PathBuf>, CoreError> {
        let dir = &self.paths.notebook_dir;
        if !dir.exists() {
            return Ok(Vec::new());
        }

        let mut root_files: Vec<PathBuf> = fs::read_dir(dir)?
            .filter_map(|e| e.ok())
            .filter(|e| {
                let name = e.file_name();
                let name_s = name.to_string_lossy();
                if NotebookPaths::is_ignored_entry_name(&name_s) {
                    return false;
                }
                fs::symlink_metadata(e.path())
                    .is_ok_and(|m| !m.file_type().is_symlink() && m.file_type().is_file())
            })
            .map(|e| e.path())
            .filter(|p| is_markdown_path(p))
            .filter(|p| match days {
                Some(d) => file_within_days(p, d),
                None => true,
            })
            .collect();

        root_files.sort_by(|a, b| match (file_date(a), file_date(b)) {
            (Some(da), Some(db)) => db.cmp(&da),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => a.cmp(b),
        });

        if days.is_none() {
            let notes_dir = self.paths.notes_dir();
            if notes_dir.exists()
                && fs::symlink_metadata(&notes_dir)
                    .is_ok_and(|m| !m.file_type().is_symlink() && m.file_type().is_dir())
            {
                let mut note_files = Vec::new();
                collect_markdown_recursive(&notes_dir, &mut note_files)?;
                note_files.sort_by(|a, b| b.file_name().cmp(&a.file_name()).then_with(|| a.cmp(b)));
                root_files.extend(note_files);
            }

            let mut extra_files = Vec::new();
            for entry in fs::read_dir(dir)?.filter_map(|e| e.ok()) {
                let name = entry.file_name();
                let name_s = name.to_string_lossy();
                if NotebookPaths::is_ignored_entry_name(&name_s) || is_reserved_subdir(&name_s) {
                    continue;
                }
                let p = entry.path();
                if fs::symlink_metadata(&p)
                    .is_ok_and(|m| !m.file_type().is_symlink() && m.file_type().is_dir())
                {
                    collect_markdown_recursive(&p, &mut extra_files)?;
                }
            }
            extra_files.sort();
            root_files.extend(extra_files);

            let mut seen_rel = HashSet::with_capacity(root_files.len());
            root_files.retain(|p| {
                let Ok(rel) = self.paths.rel_path(p) else {
                    return false;
                };
                let key = if cfg!(any(target_os = "macos", target_os = "windows")) {
                    rel.to_ascii_lowercase()
                } else {
                    rel
                };
                seen_rel.insert(key)
            });
        }

        Ok(root_files)
    }
}

impl FindPort for MarkdownSubstrate {
    fn find(&self, query: &FindQuery) -> Result<Vec<FindHit>, CoreError> {
        if query.limit == 0 {
            return Ok(Vec::new());
        }

        match &query.scope {
            FindScope::Text(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    return Ok(Vec::new());
                }
                let matcher = TextMatcher::parse(trimmed);
                let files = self.list_files(None)?;
                let mut hits = Vec::new();

                for file in files {
                    let content = match read_to_string_contained(&self.paths.notebook_dir, &file) {
                        Ok(c) => c,
                        Err(CoreError::NotFound(_)) | Err(CoreError::InvalidInput(_)) => continue,
                        Err(err) => return Err(err),
                    };
                    let entries = parse_entries(&content, &file);
                    for entry in entries.into_iter().rev() {
                        if let Some(score) = matcher.score(&entry.title, &entry.body) {
                            hits.push(FindHit {
                                docid: entry.docid,
                                title: entry.title,
                                body: entry.body,
                                path: entry.path,
                                line_start: entry.line_start,
                                line_end: entry.line_end,
                                created_at: entry.created_at,
                                score,
                            });
                            if !matcher.ranks() && hits.len() >= query.limit as usize {
                                return Ok(hits);
                            }
                        }
                    }
                }
                // Lower is better. The sort is stable, so equal scores stay newest first.
                hits.sort_by(|a, b| a.score.total_cmp(&b.score));
                hits.truncate(query.limit as usize);
                Ok(hits)
            }
            FindScope::Recent { days } => {
                let files = self.list_files(Some(*days))?;
                let mut hits = Vec::new();

                for file in files {
                    let content = match read_to_string_contained(&self.paths.notebook_dir, &file) {
                        Ok(c) => c,
                        Err(CoreError::NotFound(_)) | Err(CoreError::InvalidInput(_)) => continue,
                        Err(err) => return Err(err),
                    };
                    let entries = parse_entries(&content, &file);
                    for entry in entries.into_iter().rev() {
                        hits.push(FindHit {
                            docid: entry.docid,
                            title: entry.title,
                            body: entry.body,
                            path: entry.path,
                            line_start: entry.line_start,
                            line_end: entry.line_end,
                            created_at: entry.created_at,
                            score: 0.0,
                        });
                        if hits.len() >= query.limit as usize {
                            return Ok(hits);
                        }
                    }
                }
                Ok(hits)
            }
        }
    }
}

impl MutatePort for MarkdownSubstrate {
    fn mutate(&self, mutation: &Mutation) -> Result<MutationReceipt, CoreError> {
        match mutation {
            Mutation::ReplaceLine {
                path,
                line,
                expected,
                replacement,
            } => {
                let validated = self.paths.validate_notebook_path(path)?;
                if *line == 0 {
                    return Err(CoreError::InvalidInput("line numbers are 1-based".into()));
                }
                if replacement.contains(['\n', '\r']) {
                    return Err(CoreError::InvalidInput(
                        "replacement must be a single line".into(),
                    ));
                }

                let lock_path = self.paths.lock_file();
                with_notebook_lock(&lock_path, || -> Result<MutationReceipt, CoreError> {
                    let prev_bytes = read_file_contained(&self.paths.notebook_dir, &validated)?;
                    let prev_rev = compute_rev(&prev_bytes);
                    let content = String::from_utf8(prev_bytes).map_err(|err| {
                        CoreError::InvalidInput(format!("file is not valid UTF-8: {err}"))
                    })?;
                    let prev_stable_id = parse_yaml_frontmatter(&content).id();

                    let newline = if content.contains("\r\n") {
                        "\r\n"
                    } else {
                        "\n"
                    };
                    let had_trailing_newline = content.ends_with('\n');
                    let mut lines: Vec<&str> = content.lines().collect();
                    let idx = (*line as usize) - 1;
                    if idx >= lines.len() {
                        return Err(CoreError::InvalidInput(format!(
                            "line {line} out of range (file has {} lines)",
                            lines.len()
                        )));
                    }
                    if lines[idx] != expected {
                        return Err(CoreError::Conflict(format!(
                            "line {line} changed since it was read"
                        )));
                    }
                    lines[idx] = replacement;
                    let mut out = lines.join(newline);
                    if had_trailing_newline {
                        out.push_str(newline);
                    }
                    let parsed_fm = parse_yaml_frontmatter_strict(&out)?;
                    let new_stable_id = parsed_fm.id();
                    if let Some(ref sid) = new_stable_id {
                        if new_stable_id != prev_stable_id {
                            let rel_path = self.paths.rel_path(&validated)?;
                            self.ensure_unique_stable_id(sid, &rel_path)?;
                        }
                    }

                    write_file_atomic_contained(
                        &self.paths.notebook_dir,
                        &validated,
                        out.as_bytes(),
                        false,
                    )?;
                    let new_rev = compute_rev(out.as_bytes());
                    update_sidecar_best_effort(
                        &self.paths.sidecar_path(&validated),
                        out.len() as u64,
                        lines.len() as u32,
                        out.is_empty() || out.ends_with('\n'),
                    );
                    Ok(MutationReceipt {
                        path: validated,
                        line_start: *line,
                        line_end: *line,
                        new_docid: None,
                        prev_rev: Some(prev_rev),
                        new_rev: Some(new_rev),
                        stable_id: new_stable_id,
                    })
                })
            }
            Mutation::ReplaceLineRange {
                path,
                line_start,
                line_end,
                expected,
                replacement,
            } => {
                let validated = self.paths.validate_notebook_path(path)?;
                if *line_start == 0 || *line_end < *line_start {
                    return Err(CoreError::InvalidInput(
                        "line_start must be 1-based and <= line_end".into(),
                    ));
                }
                let normalized_repl = replacement.replace("\r\n", "\n");
                let trimmed_repl = normalized_repl.trim_end_matches('\n');
                if trimmed_repl.trim().is_empty() {
                    return Err(CoreError::InvalidInput(
                        "replacement cannot be empty".into(),
                    ));
                }
                let expected_norm = expected.replace("\r\n", "\n");

                let lock_path = self.paths.lock_file();
                with_notebook_lock(&lock_path, || -> Result<MutationReceipt, CoreError> {
                    let prev_bytes = read_file_contained(&self.paths.notebook_dir, &validated)?;
                    let prev_rev = compute_rev(&prev_bytes);
                    let content = String::from_utf8(prev_bytes).map_err(|err| {
                        CoreError::InvalidInput(format!("file is not valid UTF-8: {err}"))
                    })?;
                    let prev_stable_id = parse_yaml_frontmatter(&content).id();

                    let newline = if content.contains("\r\n") {
                        "\r\n"
                    } else {
                        "\n"
                    };
                    let had_trailing_newline = content.ends_with('\n');
                    let lines: Vec<&str> = content.lines().collect();
                    let start_idx = (*line_start as usize) - 1;
                    let end_idx = *line_end as usize;
                    if end_idx > lines.len() {
                        return Err(CoreError::InvalidInput(format!(
                            "line range {line_start}..={line_end} out of range (file has {} lines)",
                            lines.len()
                        )));
                    }
                    let actual = lines[start_idx..end_idx].join("\n");
                    if actual != expected_norm {
                        return Err(CoreError::Conflict(format!(
                            "lines {line_start}..={line_end} changed since read"
                        )));
                    }

                    let repl_lines: Vec<&str> = trimmed_repl.split('\n').collect();
                    let mut updated: Vec<&str> = Vec::with_capacity(lines.len() + repl_lines.len());
                    updated.extend_from_slice(&lines[..start_idx]);
                    updated.extend_from_slice(&repl_lines);
                    updated.extend_from_slice(&lines[end_idx..]);

                    let mut out = updated.join(newline);
                    if had_trailing_newline {
                        out.push_str(newline);
                    }
                    let parsed_fm = parse_yaml_frontmatter_strict(&out)?;
                    let new_stable_id = parsed_fm.id();
                    if let Some(ref sid) = new_stable_id {
                        if new_stable_id != prev_stable_id {
                            let rel_path = self.paths.rel_path(&validated)?;
                            self.ensure_unique_stable_id(sid, &rel_path)?;
                        }
                    }

                    write_file_atomic_contained(
                        &self.paths.notebook_dir,
                        &validated,
                        out.as_bytes(),
                        false,
                    )?;
                    let new_rev = compute_rev(out.as_bytes());
                    update_sidecar_best_effort(
                        &self.paths.sidecar_path(&validated),
                        out.len() as u64,
                        updated.len() as u32,
                        out.is_empty() || out.ends_with('\n'),
                    );
                    let new_line_end = *line_start + (repl_lines.len().saturating_sub(1) as u32);
                    Ok(MutationReceipt {
                        path: validated,
                        line_start: *line_start,
                        line_end: new_line_end,
                        new_docid: None,
                        prev_rev: Some(prev_rev),
                        new_rev: Some(new_rev),
                        stable_id: new_stable_id,
                    })
                })
            }
            Mutation::ReplaceEntry {
                docid,
                expected_body,
                new_body,
            } => {
                let normalized_new = new_body.replace("\r\n", "\n");
                let trimmed_new = normalized_new.trim();
                if trimmed_new.is_empty() {
                    return Err(CoreError::InvalidInput("new_body cannot be empty".into()));
                }

                let target = self
                    .find_entry_by_docid(docid)?
                    .ok_or_else(|| CoreError::NotFound(format!("no entry for #{docid}")))?;
                let lock_path = self.paths.lock_file();

                with_notebook_lock(&lock_path, || -> Result<MutationReceipt, CoreError> {
                    let prev_bytes = read_file_contained(&self.paths.notebook_dir, &target.path)?;
                    let prev_rev = compute_rev(&prev_bytes);
                    let content = String::from_utf8(prev_bytes).map_err(|err| {
                        CoreError::InvalidInput(format!("file is not valid UTF-8: {err}"))
                    })?;
                    let stable_id = parse_yaml_frontmatter(&content).id();
                    let current = parse_entries(&content, &target.path)
                        .into_iter()
                        .find(|e| e.docid == target.docid)
                        .ok_or_else(|| {
                            CoreError::Conflict("entry moved or deleted concurrently".into())
                        })?;

                    if current.body != expected_body.replace("\r\n", "\n") {
                        return Err(CoreError::Conflict(
                            "entry body changed since it was read".into(),
                        ));
                    }

                    let replacement_text = if self.paths.is_note_file(&target.path)
                        || is_zettel_content(&content, &target.path)
                    {
                        trimmed_new.to_string()
                    } else {
                        format_daily_replacement(trimmed_new)
                    };

                    let newline = if content.contains("\r\n") {
                        "\r\n"
                    } else {
                        "\n"
                    };
                    let had_trailing_newline = content.ends_with('\n');
                    let lines: Vec<&str> = content.lines().collect();
                    let start_idx = (current.line_start as usize) - 1;
                    let end_idx = current.line_end as usize;

                    let new_body_lines: Vec<&str> = replacement_text.lines().collect();
                    let mut updated: Vec<&str> =
                        Vec::with_capacity(lines.len() + new_body_lines.len());
                    updated.extend_from_slice(&lines[..start_idx]);
                    updated.extend_from_slice(&new_body_lines);
                    updated.extend_from_slice(&lines[end_idx..]);

                    let mut out = updated.join(newline);
                    if had_trailing_newline {
                        out.push_str(newline);
                    }
                    write_file_atomic_contained(
                        &self.paths.notebook_dir,
                        &target.path,
                        out.as_bytes(),
                        false,
                    )?;
                    let new_rev = compute_rev(out.as_bytes());
                    update_sidecar_best_effort(
                        &self.paths.sidecar_path(&target.path),
                        out.len() as u64,
                        updated.len() as u32,
                        out.is_empty() || out.ends_with('\n'),
                    );

                    let new_line_end =
                        current.line_start + (new_body_lines.len().saturating_sub(1) as u32);
                    let new_docid =
                        compute_docid(&target.path, current.line_start, &replacement_text);

                    Ok(MutationReceipt {
                        path: target.path,
                        line_start: current.line_start,
                        line_end: new_line_end,
                        new_docid: Some(new_docid),
                        prev_rev: Some(prev_rev),
                        new_rev: Some(new_rev),
                        stable_id,
                    })
                })
            }
            Mutation::DeleteEntry {
                docid,
                expected_body,
            } => {
                let target = self
                    .find_entry_by_docid(docid)?
                    .ok_or_else(|| CoreError::NotFound(format!("no entry for #{docid}")))?;
                let lock_path = self.paths.lock_file();

                with_notebook_lock(&lock_path, || -> Result<MutationReceipt, CoreError> {
                    let prev_bytes = read_file_contained(&self.paths.notebook_dir, &target.path)?;
                    let prev_rev = compute_rev(&prev_bytes);
                    let content = String::from_utf8(prev_bytes).map_err(|err| {
                        CoreError::InvalidInput(format!("file is not valid UTF-8: {err}"))
                    })?;
                    let stable_id = parse_yaml_frontmatter(&content).id();
                    let current = parse_entries(&content, &target.path)
                        .into_iter()
                        .find(|e| e.docid == target.docid)
                        .ok_or_else(|| {
                            CoreError::Conflict("entry moved or deleted concurrently".into())
                        })?;

                    if current.body != expected_body.replace("\r\n", "\n") {
                        return Err(CoreError::Conflict(
                            "entry body changed since it was read".into(),
                        ));
                    }

                    let newline = if content.contains("\r\n") {
                        "\r\n"
                    } else {
                        "\n"
                    };
                    let had_trailing_newline = content.ends_with('\n');
                    let lines: Vec<&str> = content.lines().collect();
                    let start_idx = (current.line_start as usize) - 1;
                    let end_idx = current.line_end as usize;

                    let mut updated: Vec<&str> = Vec::with_capacity(lines.len());
                    updated.extend_from_slice(&lines[..start_idx]);
                    updated.extend_from_slice(&lines[end_idx..]);

                    let mut out = updated.join(newline);
                    if had_trailing_newline && !out.is_empty() {
                        out.push_str(newline);
                    }
                    write_file_atomic_contained(
                        &self.paths.notebook_dir,
                        &target.path,
                        out.as_bytes(),
                        false,
                    )?;
                    let new_rev = compute_rev(out.as_bytes());
                    update_sidecar_best_effort(
                        &self.paths.sidecar_path(&target.path),
                        out.len() as u64,
                        updated.len() as u32,
                        out.is_empty() || out.ends_with('\n'),
                    );

                    Ok(MutationReceipt {
                        path: target.path,
                        line_start: current.line_start,
                        line_end: current.line_end,
                        new_docid: None,
                        prev_rev: Some(prev_rev),
                        new_rev: Some(new_rev),
                        stable_id,
                    })
                })
            }
            Mutation::CreateNote {
                title,
                body,
                tags,
                aliases,
            } => {
                let clean_title = title.trim();
                if clean_title.is_empty() {
                    return Err(CoreError::InvalidInput("note title cannot be empty".into()));
                }

                let now = Local::now();
                let base_id = now.format("%Y%m%d%H%M").to_string();
                let slug = slugify(clean_title);
                let created = now.to_rfc3339();
                let notes_dir = self.paths.validate_notebook_path(&self.paths.notes_dir())?;
                let lock_path = self.paths.lock_file();

                with_notebook_lock(&lock_path, || -> Result<MutationReceipt, CoreError> {
                    if let Ok(meta) = fs::symlink_metadata(&notes_dir) {
                        if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                            return Err(CoreError::InvalidInput(format!(
                                "unsafe notes directory inside notebook: {}",
                                notes_dir.display()
                            )));
                        }
                    } else {
                        fs::create_dir_all(&notes_dir)?;
                    }
                    let (zettel_id, validated_note) =
                        self.allocate_unique_note(&notes_dir, &base_id, &slug)?;

                    let mut content = String::new();
                    content.push_str("---\n");
                    content.push_str(&format!("id: {zettel_id}\n"));
                    content.push_str(&format!(
                        "title: {}\n",
                        encode_yaml_scalar(&YamlValue::String(clean_title.to_string()))
                    ));
                    content.push_str(&format!("created: {created}\n"));
                    if !aliases.is_empty() {
                        let list: Vec<String> = aliases
                            .iter()
                            .map(|a| encode_yaml_scalar(&YamlValue::String(a.trim().to_string())))
                            .collect();
                        content.push_str(&format!("aliases: [{}]\n", list.join(", ")));
                    }
                    if !tags.is_empty() {
                        let list: Vec<String> = tags
                            .iter()
                            .map(|t| {
                                encode_yaml_scalar(&YamlValue::String(
                                    t.trim().trim_start_matches('#').to_string(),
                                ))
                            })
                            .collect();
                        content.push_str(&format!("tags: [{}]\n", list.join(", ")));
                    }
                    content.push_str("---\n\n");
                    content.push_str(&format!("# {clean_title}\n"));
                    let trimmed_body = body.replace("\r\n", "\n");
                    let trimmed_body = trimmed_body.trim();
                    if !trimmed_body.is_empty() {
                        content.push('\n');
                        content.push_str(trimmed_body);
                        content.push('\n');
                    }

                    write_file_atomic_contained(
                        &self.paths.notebook_dir,
                        &validated_note,
                        content.as_bytes(),
                        true,
                    )?;
                    let new_rev = compute_rev(content.as_bytes());
                    update_sidecar_best_effort(
                        &self.paths.sidecar_path(&validated_note),
                        content.len() as u64,
                        content.lines().count() as u32,
                        true,
                    );

                    let parsed = parse_entries(&content, &validated_note);
                    let entry = parsed.into_iter().next();
                    let (line_start, line_end, docid) = match entry {
                        Some(e) => (e.line_start, e.line_end, Some(e.docid)),
                        None => (1, 1, None),
                    };

                    Ok(MutationReceipt {
                        path: validated_note,
                        line_start,
                        line_end,
                        new_docid: docid,
                        prev_rev: None,
                        new_rev: Some(new_rev),
                        stable_id: Some(zettel_id),
                    })
                })
            }
            Mutation::PutFile {
                path,
                content,
                expect_rev,
                create_only,
            } => {
                let lock_path = self.paths.lock_file();
                let _lock = FileLock::acquire(&lock_path)?;
                self.put_file_with_lock(&_lock, path, content, expect_rev.as_deref(), *create_only)
            }
            Mutation::AmendFile {
                path,
                expect_rev,
                prop_ops,
                replace_body,
            } => {
                let lock_path = self.paths.lock_file();
                let _lock = FileLock::acquire(&lock_path)?;
                self.amend_file_with_lock(
                    &_lock,
                    path,
                    expect_rev,
                    prop_ops,
                    replace_body.as_deref(),
                )
            }
        }
    }
}

fn format_daily_block(trimmed: &str, mode: CaptureMode, hhmm: &str) -> String {
    let lines: Vec<&str> = trimmed.lines().collect();
    let first = lines[0];
    match mode {
        CaptureMode::Timestamped => {
            let clean_first = strip_bullet_prefix(first.trim_start()).unwrap_or(first);
            let mut out = format!("- {hhmm} {clean_first}");
            for line in &lines[1..] {
                if line.trim().is_empty() {
                    continue;
                }
                out.push('\n');
                let indent = leading_indent(line);
                if indent >= 2 {
                    out.push_str(line);
                } else if indent == 1 && is_bullet_line(line) {
                    out.push(' ');
                    out.push_str(line);
                } else if is_bullet_line(line) {
                    out.push_str("  ");
                    out.push_str(line);
                } else {
                    out.push_str("  - ");
                    out.push_str(line.trim_start());
                }
            }
            out
        }
        CaptureMode::Raw => {
            let mut out = if is_bullet_line(first) || is_atx_heading(first.trim_start()) {
                first.to_string()
            } else {
                format!("- {first}")
            };
            for line in &lines[1..] {
                if line.trim().is_empty() {
                    continue;
                }
                out.push('\n');
                let indent = leading_indent(line);
                if indent >= 2 {
                    out.push_str(line);
                } else if is_bullet_line(line) {
                    out.push_str("  ");
                    out.push_str(line.trim_start());
                } else {
                    out.push_str("  - ");
                    out.push_str(line.trim_start());
                }
            }
            out
        }
    }
}

fn format_daily_replacement(trimmed: &str) -> String {
    let lines: Vec<&str> = trimmed.lines().collect();
    let first = lines[0];
    let mut out = if is_bullet_line(first) || is_atx_heading(first.trim_start()) {
        first.to_string()
    } else {
        format!("- {first}")
    };
    for line in &lines[1..] {
        if line.trim().is_empty() {
            continue;
        }
        out.push('\n');
        if leading_indent(line) >= 2 || is_bullet_line(line) {
            out.push_str(line);
        } else {
            out.push_str("  ");
            out.push_str(line);
        }
    }
    out
}

fn format_nested_block(
    trimmed: &str,
    mode: CaptureMode,
    hhmm: &str,
    child_indent: &str,
) -> Vec<String> {
    let lines: Vec<&str> = trimmed.lines().collect();
    let first_raw = strip_bullet_prefix(lines[0].trim_start()).unwrap_or(lines[0].trim_start());
    let first_line = match mode {
        CaptureMode::Timestamped => format!("{child_indent}- {hhmm} {first_raw}"),
        CaptureMode::Raw => format!("{child_indent}- {first_raw}"),
    };
    let mut out = vec![first_line];
    for line in &lines[1..] {
        if line.trim().is_empty() {
            continue;
        }
        let extra = leading_indent(line);
        if extra >= 2 {
            out.push(format!("{child_indent}{line}"));
        } else {
            out.push(format!("{child_indent}  {}", line.trim_start()));
        }
    }
    out
}

impl MarkdownSubstrate {
    fn allocate_unique_note(
        &self,
        notes_dir: &Path,
        base_id: &str,
        slug: &str,
    ) -> Result<(String, PathBuf), CoreError> {
        let mut all_docs = Vec::new();
        collect_non_trail_markdown_files(&self.paths.notebook_dir, true, &mut all_docs)?;
        let mut used_ids = HashSet::new();
        for file in all_docs {
            if let Ok(content) = read_to_string_contained(&self.paths.notebook_dir, &file) {
                if let Some(id) = parse_yaml_frontmatter(&content).id() {
                    used_ids.insert(id);
                }
            }
        }

        let candidate = notes_dir.join(format!("{base_id}-{slug}.md"));
        if !candidate.exists() && !used_ids.contains(base_id) {
            let validated = self.paths.validate_notebook_path(&candidate)?;
            return Ok((base_id.to_string(), validated));
        }
        for n in 2..1000u32 {
            let id_n = format!("{base_id}-{n}");
            let p = notes_dir.join(format!("{id_n}-{slug}.md"));
            if !p.exists() && !used_ids.contains(&id_n) {
                let validated = self.paths.validate_notebook_path(&p)?;
                return Ok((id_n, validated));
            }
        }
        let millis = Local::now().timestamp_millis();
        let id_m = format!("{base_id}-{millis}");
        let p = notes_dir.join(format!("{id_m}-{slug}.md"));
        let validated = self.paths.validate_notebook_path(&p)?;
        Ok((id_m, validated))
    }
}

fn is_reserved_subdir(name: &str) -> bool {
    if cfg!(any(target_os = "macos", target_os = "windows")) {
        name.eq_ignore_ascii_case("notes")
            || name.eq_ignore_ascii_case("archive")
            || name.eq_ignore_ascii_case("trails")
    } else {
        matches!(name, "notes" | "archive" | "trails")
    }
}

fn rel_path_matches(a: &str, b: &str) -> bool {
    if cfg!(any(target_os = "macos", target_os = "windows")) {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

fn normalize_expect_rev(raw: &str) -> &str {
    let trimmed = raw.trim();
    trimmed.strip_prefix("sha256:").unwrap_or(trimmed)
}

fn update_sidecar_best_effort(
    sidecar: &Path,
    byte_len: u64,
    line_count: u32,
    ends_with_newline: bool,
) {
    let _ = write_line_count_and_len_and_nl_to_sidecar(
        sidecar,
        byte_len,
        line_count,
        ends_with_newline,
    );
}

fn doc_claims_stable_id(content: &str, target_id: &str) -> bool {
    if let Ok(strict) = parse_yaml_frontmatter_strict(content) {
        return strict.id().as_deref() == Some(target_id);
    }
    let Some((raw_yaml, _, _)) = split_frontmatter_span(content) else {
        return false;
    };
    for line in raw_yaml.lines() {
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        if k.trim().trim_matches(['"', '\'']) == "id" {
            let val = v.trim().trim_matches(['"', '\'']).trim();
            if val == target_id {
                return true;
            }
        }
    }
    false
}

fn collect_non_trail_markdown_files(
    dir: &Path,
    is_root: bool,
    out: &mut Vec<PathBuf>,
) -> Result<(), CoreError> {
    if fs::symlink_metadata(dir)
        .map(|m| m.file_type().is_symlink() || !m.file_type().is_dir())
        .unwrap_or(true)
    {
        return Ok(());
    }
    for entry in fs::read_dir(dir)? {
        let Ok(entry) = entry else {
            continue;
        };
        let name = entry.file_name();
        let name_s = name.to_string_lossy();
        if NotebookPaths::is_ignored_entry_name(&name_s) {
            continue;
        }
        if is_root
            && ((cfg!(any(target_os = "macos", target_os = "windows"))
                && name_s.eq_ignore_ascii_case("trails"))
                || (!cfg!(any(target_os = "macos", target_os = "windows"))
                    && name_s.as_ref() == "trails"))
        {
            continue;
        }
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.file_type().is_dir() {
            collect_non_trail_markdown_files(&path, false, out)?;
        } else if meta.file_type().is_file() && is_markdown_path(&path) {
            out.push(path);
        }
    }
    Ok(())
}

fn collect_markdown_recursive(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), CoreError> {
    if fs::symlink_metadata(dir)
        .map(|m| m.file_type().is_symlink() || !m.file_type().is_dir())
        .unwrap_or(true)
    {
        return Ok(());
    }
    for entry in fs::read_dir(dir)? {
        let Ok(entry) = entry else {
            continue;
        };
        let name = entry.file_name();
        let name_s = name.to_string_lossy();
        if NotebookPaths::is_ignored_entry_name(&name_s) {
            continue;
        }
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.file_type().is_dir() {
            collect_markdown_recursive(&path, out)?;
        } else if meta.file_type().is_file() && is_markdown_path(&path) {
            out.push(path);
        }
    }
    Ok(())
}

fn with_notebook_lock<F, T>(lock_path: &Path, f: F) -> Result<T, CoreError>
where
    F: FnOnce() -> Result<T, CoreError>,
{
    let _guard = crate::lock::FileLock::acquire(lock_path)?;
    f()
}

enum TextMatcher {
    Or {
        terms: Vec<String>,
        excluded: Vec<String>,
    },
    AndNot {
        required: Vec<String>,
        excluded: Vec<String>,
        /// The words as typed, which rank higher when they appear side by side.
        phrase: Option<String>,
    },
    /// Text anywhere, including inside a word.
    Literal(String),
    /// A quoted phrase: whole words only.
    Exact(String),
}

/// The text of a query that is one double-quoted phrase. `"a" OR "b"` is not one.
pub fn quoted_phrase(query: &str) -> Option<&str> {
    let inner = query.trim().strip_prefix('"')?.strip_suffix('"')?;
    (!inner.is_empty() && !inner.contains('"')).then_some(inner)
}

/// Whether `phrase` appears in `text` without starting or ending inside a word.
fn contains_whole_words(text: &str, phrase: &str) -> bool {
    let is_word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    !phrase.is_empty()
        && text.match_indices(phrase).any(|(start, found)| {
            let before = text[..start].chars().next_back();
            let after = text[start + found.len()..].chars().next();
            let starts_inside = is_word(before) && is_word(found.chars().next());
            let ends_inside = is_word(after) && is_word(found.chars().next_back());
            !starts_inside && !ends_inside
        })
}

impl TextMatcher {
    fn parse(query: &str) -> Self {
        if let Some(phrase) = quoted_phrase(query) {
            return Self::Exact(phrase.trim().to_lowercase());
        }
        let mut positive: Vec<&str> = Vec::new();
        let mut excluded: Vec<String> = Vec::new();
        for tok in query.split_whitespace() {
            if let Some(neg) = tok.strip_prefix('-') {
                if !neg.is_empty() && !neg.starts_with('-') {
                    excluded.push(neg.trim_matches('"').to_lowercase());
                    continue;
                }
            }
            positive.push(tok.trim_matches('"'));
        }

        let has_or = positive.iter().any(|t| t.eq_ignore_ascii_case("OR"));
        let or_terms: Vec<String> = positive
            .iter()
            .filter(|t| !t.eq_ignore_ascii_case("OR"))
            .map(|t| t.to_lowercase())
            .collect();

        if has_or && !or_terms.is_empty() {
            return Self::Or {
                terms: or_terms,
                excluded,
            };
        }

        if !positive.is_empty() && (!excluded.is_empty() || positive.len() > 1) {
            let words: Vec<String> = positive
                .iter()
                .filter(|t| t.chars().any(char::is_alphanumeric))
                .map(|t| t.to_lowercase())
                .collect();
            if !words.is_empty() {
                let phrase = excluded.is_empty().then(|| query.to_lowercase());
                return Self::AndNot {
                    required: words,
                    excluded,
                    phrase,
                };
            }
        }

        Self::Literal(query.to_lowercase())
    }

    /// Whether some matches score better than others.
    fn ranks(&self) -> bool {
        matches!(self, Self::Or { .. } | Self::AndNot { .. })
    }

    fn score(&self, title: &str, body: &str) -> Option<f64> {
        let lower_title = title.to_lowercase();
        let lower_body = body.to_lowercase();
        let hay = format!("{lower_title}\n{lower_body}");
        match self {
            Self::Or { terms, excluded } => {
                if excluded.iter().any(|t| hay.contains(t.as_str())) {
                    return None;
                }
                let matched = terms.iter().filter(|t| hay.contains(t.as_str())).count();
                if matched > 0 {
                    Some(-(matched as f64))
                } else {
                    None
                }
            }
            Self::AndNot {
                required,
                excluded,
                phrase,
            } => {
                if excluded.iter().any(|t| hay.contains(t.as_str())) {
                    return None;
                }
                if required.iter().all(|t| hay.contains(t.as_str())) {
                    let adjacent = phrase.as_ref().is_some_and(|p| hay.contains(p.as_str()));
                    Some(-(required.len().max(1) as f64) - f64::from(u8::from(adjacent)))
                } else {
                    None
                }
            }
            Self::Literal(text) => hay.contains(text.as_str()).then_some(-1.0),
            Self::Exact(phrase) => contains_whole_words(&hay, phrase).then_some(-1.0),
        }
    }
}

#[cfg(test)]
#[allow(clippy::disallowed_methods)]
mod tests {
    use super::*;
    use crate::NotebookPaths;

    #[test]
    fn replace_line_range_supports_expand_shrink_and_cas_conflict() {
        let tmp = tempfile::tempdir().unwrap();
        let sub = MarkdownSubstrate::new(NotebookPaths::new(tmp.path().to_path_buf()));
        let file = sub.paths().notebook_dir.join("2026-12-05.md");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "# 2026-12-05\n- alpha\n- keep\n").unwrap();

        // 1 -> 1 replacement
        let r1 = sub
            .mutate(&Mutation::ReplaceLineRange {
                path: file.clone(),
                line_start: 2,
                line_end: 2,
                expected: "- alpha".into(),
                replacement: "- beta".into(),
            })
            .unwrap();
        assert_eq!((r1.line_start, r1.line_end), (2, 2));
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            "# 2026-12-05\n- beta\n- keep\n"
        );

        // 1 -> N expansion
        let r2 = sub
            .mutate(&Mutation::ReplaceLineRange {
                path: file.clone(),
                line_start: 2,
                line_end: 2,
                expected: "- beta".into(),
                replacement: "- beta\n  - child one\n  - child two".into(),
            })
            .unwrap();
        assert_eq!((r2.line_start, r2.line_end), (2, 4));
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            "# 2026-12-05\n- beta\n  - child one\n  - child two\n- keep\n"
        );

        // N -> 1 shrink
        let r3 = sub
            .mutate(&Mutation::ReplaceLineRange {
                path: file.clone(),
                line_start: 2,
                line_end: 4,
                expected: "- beta\n  - child one\n  - child two".into(),
                replacement: "- collapsed".into(),
            })
            .unwrap();
        assert_eq!((r3.line_start, r3.line_end), (2, 2));
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            "# 2026-12-05\n- collapsed\n- keep\n"
        );

        // CAS conflict rejection
        let err = sub
            .mutate(&Mutation::ReplaceLineRange {
                path: file.clone(),
                line_start: 2,
                line_end: 2,
                expected: "- stale".into(),
                replacement: "- overwritten".into(),
            })
            .unwrap_err();
        assert!(matches!(err, CoreError::Conflict(_)));
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            "# 2026-12-05\n- collapsed\n- keep\n"
        );
    }

    #[test]
    fn text_matcher_handles_leading_negation_or_with_negation_and_tabs() {
        let lead_neg = TextMatcher::parse("-sports rust");
        assert!(lead_neg.score("t", "rust compiler").is_some());
        assert!(lead_neg.score("t", "rust sports").is_none());

        let only_neg = TextMatcher::parse("-flag");
        assert!(only_neg.score("t", "check -flag here").is_some());
        assert!(only_neg.score("t", "rust compiler").is_none());

        let or_neg = TextMatcher::parse("kubernetes\tOR\tcompiler\t-legacy");
        assert!(or_neg.score("t", "kubernetes guide").is_some());
        assert!(or_neg.score("t", "compiler guide").is_some());
        assert!(or_neg.score("t", "kubernetes legacy").is_none());

        let tab_neg = TextMatcher::parse("rust\t-sports");
        assert!(tab_neg.score("t", "rust guide").is_some());
        assert!(tab_neg.score("t", "rust sports").is_none());
    }
}
