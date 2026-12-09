use std::cmp::Ordering;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use chrono::Local;

use crate::error::CoreError;
use crate::markdown::{
    compute_docid, file_date, file_within_days, is_bullet_line, leading_spaces, parse_entries,
    read_line_count_and_len, slugify, strip_bullet_prefix, write_line_count_and_len,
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

    fn find_entry_by_docid(&self, docid: &str) -> Result<Option<Entry>, CoreError> {
        let id = docid.trim().trim_start_matches('#');
        if id.is_empty() {
            return Err(CoreError::InvalidInput("docid cannot be empty".into()));
        }
        let files = self.list_files(None)?;
        for file in files {
            let content = fs::read_to_string(&file)?;
            for entry in parse_entries(&content, &file) {
                if entry.docid.eq_ignore_ascii_case(id) {
                    return Ok(Some(entry));
                }
            }
        }
        Ok(None)
    }

    fn read_file_lines(&self, path: &Path) -> Result<(String, Vec<String>), CoreError> {
        match fs::read_to_string(path) {
            Ok(content) => {
                let lines = content.lines().map(str::to_string).collect();
                Ok((content, lines))
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => Err(CoreError::NotFound(format!(
                "file not found: {}",
                path.display()
            ))),
            Err(err) => Err(CoreError::Io(err)),
        }
    }

    fn append_to_daily_file(
        &self,
        date: chrono::NaiveDate,
        trimmed: &str,
        mode: CaptureMode,
        hhmm: &str,
        timestamp: &str,
    ) -> Result<CaptureRecord, CoreError> {
        let note_text = format_daily_block(trimmed, mode, hhmm);
        let filepath = self.paths.daily_file_for(date);
        let lock_path = self.paths.lock_file();

        with_notebook_lock(&lock_path, || -> Result<CaptureRecord, CoreError> {
            let (existing_lines, mut byte_len, sidecar_matched) = if filepath.exists() {
                read_line_count_and_len(&filepath)?
            } else {
                let header = format!("# {}\n\n", date.format("%Y-%m-%d"));
                fs::write(&filepath, header.as_bytes())?;
                (2, header.len() as u64, true)
            };

            let mut needs_leading_newline = false;
            if !sidecar_matched && byte_len > 0 {
                let mut f = fs::File::open(&filepath)?;
                f.seek(SeekFrom::End(-1))?;
                let mut last = [0u8; 1];
                f.read_exact(&mut last)?;
                if last[0] != b'\n' {
                    needs_leading_newline = true;
                }
            }

            let payload = if needs_leading_newline {
                format!("\n{note_text}\n")
            } else {
                format!("{note_text}\n")
            };

            let line_start = existing_lines + 1;
            let body_lines = note_text.lines().count().max(1) as u32;
            let line_end = existing_lines + body_lines;

            let mut file = OpenOptions::new()
                .create(true)
                .append(true)
                .open(&filepath)?;
            file.write_all(payload.as_bytes())?;

            byte_len += payload.len() as u64;
            let _ = write_line_count_and_len(&filepath, byte_len, line_end);

            let docid = compute_docid(&filepath, line_start, &note_text);
            let id = format!("{}-{}", timestamp.replace([':', '.'], ""), line_start);

            Ok(CaptureRecord {
                id,
                docid,
                timestamp: timestamp.to_string(),
                filepath,
                line_start,
                line_end,
                note_text,
            })
        })
    }
}

impl CapturePort for MarkdownSubstrate {
    fn capture(&self, req: &CaptureRequest) -> Result<CaptureRecord, CoreError> {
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
            ),
            CaptureTarget::Date(target_date) => self.append_to_daily_file(
                *target_date,
                trimmed,
                req.mode,
                &now.format("%H:%M").to_string(),
                &timestamp,
            ),
            CaptureTarget::UnderBlock { path, parent_line } => {
                let validated = self.paths.validate_notebook_path(path)?;
                if *parent_line == 0 {
                    return Err(CoreError::InvalidInput(
                        "parent_line must be 1-based".into(),
                    ));
                }
                let hhmm = now.format("%H:%M").to_string();

                with_notebook_lock(&lock_path, || -> Result<CaptureRecord, CoreError> {
                    let (content, existing_lines) = self.read_file_lines(&validated)?;
                    let parent_idx = (*parent_line as usize) - 1;
                    if parent_idx >= existing_lines.len() {
                        return Err(CoreError::InvalidInput(format!(
                            "parent_line {parent_line} out of range (file has {} lines)",
                            existing_lines.len()
                        )));
                    }

                    let parent_indent = leading_spaces(&existing_lines[parent_idx]);
                    let child_indent = " ".repeat(parent_indent + 2);

                    let mut insert_idx = parent_idx + 1;
                    while insert_idx < existing_lines.len() {
                        let line = &existing_lines[insert_idx];
                        if line.trim().is_empty() {
                            break;
                        }
                        if leading_spaces(line) > parent_indent {
                            insert_idx += 1;
                        } else {
                            break;
                        }
                    }

                    let child_lines = format_nested_block(trimmed, req.mode, &hhmm, &child_indent);
                    let line_start = (insert_idx + 1) as u32;
                    let line_end = line_start + (child_lines.len() as u32) - 1;
                    let note_text = child_lines.join("\n");

                    let newline = if content.contains("\r\n") {
                        "\r\n"
                    } else {
                        "\n"
                    };
                    let mut updated = Vec::with_capacity(existing_lines.len() + child_lines.len());
                    updated.extend(existing_lines[..insert_idx].iter().cloned());
                    updated.extend(child_lines.iter().cloned());
                    updated.extend(existing_lines[insert_idx..].iter().cloned());

                    let mut out = updated.join(newline);
                    out.push_str(newline);
                    atomic_write_file(&validated, out.as_bytes())?;
                    let _ = write_line_count_and_len(
                        &validated,
                        out.len() as u64,
                        updated.len() as u32,
                    );

                    let docid = compute_docid(&validated, line_start, &note_text);
                    let id = format!("{}-{}", timestamp.replace([':', '.'], ""), line_start);

                    Ok(CaptureRecord {
                        id,
                        docid,
                        timestamp,
                        filepath: validated,
                        line_start,
                        line_end,
                        note_text,
                    })
                })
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

                with_notebook_lock(&lock_path, || -> Result<CaptureRecord, CoreError> {
                    if !validated.exists() {
                        return Err(CoreError::NotFound(format!(
                            "note not found: {}",
                            validated.display()
                        )));
                    }
                    let content = fs::read_to_string(&validated)?;
                    let existing_lines = content.lines().count() as u32;
                    let needs_leading_newline = !content.is_empty() && !content.ends_with('\n');
                    let needs_spacer = !content.trim_end().is_empty();
                    let payload = match (needs_leading_newline, needs_spacer) {
                        (true, true) => format!("\n\n{note_text}\n"),
                        (true, false) => format!("\n{note_text}\n"),
                        (false, true) => format!("\n{note_text}\n"),
                        (false, false) => format!("{note_text}\n"),
                    };

                    let mut file = OpenOptions::new().append(true).open(&validated)?;
                    file.write_all(payload.as_bytes())?;

                    let new_content = fs::read_to_string(&validated)?;
                    let entries = parse_entries(&new_content, &validated);
                    let (line_start, line_end, docid) = entries
                        .first()
                        .map(|e| (e.line_start, e.line_end, e.docid.clone()))
                        .unwrap_or_else(|| {
                            let ls = existing_lines + 1;
                            (ls, ls, compute_docid(&validated, ls, &note_text))
                        });
                    let _ = write_line_count_and_len(
                        &validated,
                        new_content.len() as u64,
                        new_content.lines().count() as u32,
                    );

                    Ok(CaptureRecord {
                        id: format!("{}-{}", timestamp.replace([':', '.'], ""), line_start),
                        docid,
                        timestamp,
                        filepath: validated,
                        line_start,
                        line_end,
                        note_text,
                    })
                })
            }
        }
    }
}

impl ReadPort for MarkdownSubstrate {
    fn read(&self, req: &ReadRequest) -> Result<ReadResult, CoreError> {
        match &req.target {
            ReadTarget::DocId(raw_id) => {
                let entry = self
                    .find_entry_by_docid(raw_id)?
                    .ok_or_else(|| CoreError::NotFound(format!("no entry for #{raw_id}")))?;

                if req.context == 0 {
                    return Ok(ReadResult {
                        docid: Some(entry.docid),
                        path: entry.path,
                        line_start: entry.line_start,
                        line_end: entry.line_end,
                        body: entry.body,
                    });
                }

                let (_, lines) = self.read_file_lines(&entry.path)?;
                let start_idx = (entry.line_start as usize).saturating_sub(1);
                let end_idx = (entry.line_end as usize).min(lines.len());
                let ctx_start = start_idx.saturating_sub(req.context as usize);
                let ctx_end = (end_idx + req.context as usize).min(lines.len());
                Ok(ReadResult {
                    docid: Some(entry.docid),
                    path: entry.path,
                    line_start: (ctx_start + 1) as u32,
                    line_end: ctx_end as u32,
                    body: lines[ctx_start..ctx_end].join("\n"),
                })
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
                let (_, lines) = self.read_file_lines(&validated)?;
                if (*line_end as usize) > lines.len() {
                    return Err(CoreError::InvalidInput(format!(
                        "line {line_end} out of range (file has {} lines)",
                        lines.len()
                    )));
                }
                let start_idx = (*line_start as usize) - 1;
                let end_idx = *line_end as usize;
                let ctx_start = start_idx.saturating_sub(req.context as usize);
                let ctx_end = (end_idx + req.context as usize).min(lines.len());
                Ok(ReadResult {
                    docid: None,
                    path: validated,
                    line_start: (ctx_start + 1) as u32,
                    line_end: ctx_end as u32,
                    body: lines[ctx_start..ctx_end].join("\n"),
                })
            }
            ReadTarget::File(path) => {
                let validated = self.paths.validate_notebook_path(path)?;
                let (content, lines) = self.read_file_lines(&validated)?;
                Ok(ReadResult {
                    docid: None,
                    path: validated,
                    line_start: if lines.is_empty() { 0 } else { 1 },
                    line_end: lines.len() as u32,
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
            .map(|e| e.path())
            .filter(|p| p.is_file() && p.extension().is_some_and(|ext| ext == "md"))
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
            if notes_dir.exists() {
                let mut note_files: Vec<PathBuf> = fs::read_dir(notes_dir)?
                    .filter_map(|e| e.ok())
                    .map(|e| e.path())
                    .filter(|p| p.is_file() && p.extension().is_some_and(|ext| ext == "md"))
                    .collect();
                note_files.sort_by(|a, b| b.file_name().cmp(&a.file_name()));
                root_files.extend(note_files);
            }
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
                    let content = fs::read_to_string(&file)?;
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
                            if hits.len() >= query.limit as usize {
                                return Ok(hits);
                            }
                        }
                    }
                }
                Ok(hits)
            }
            FindScope::Recent { days } => {
                let files = self.list_files(Some(*days))?;
                let mut hits = Vec::new();

                for file in files {
                    let content = fs::read_to_string(&file)?;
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
                let mut receipt_opt = None;
                with_notebook_lock(&lock_path, || -> Result<(), CoreError> {
                    let content = match fs::read_to_string(&validated) {
                        Ok(c) => c,
                        Err(e) if e.kind() == io::ErrorKind::NotFound => {
                            return Err(CoreError::NotFound(format!(
                                "file not found: {}",
                                validated.display()
                            )));
                        }
                        Err(e) => return Err(CoreError::Io(e)),
                    };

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
                    atomic_write_file(&validated, out.as_bytes())?;
                    let _ =
                        write_line_count_and_len(&validated, out.len() as u64, lines.len() as u32);
                    receipt_opt = Some(MutationReceipt {
                        path: validated.clone(),
                        line_start: *line,
                        line_end: *line,
                        new_docid: None,
                    });
                    Ok(())
                })?;
                Ok(receipt_opt.expect("receipt populated on Ok"))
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
                let mut receipt_opt = None;
                with_notebook_lock(&lock_path, || -> Result<(), CoreError> {
                    let content = match fs::read_to_string(&validated) {
                        Ok(c) => c,
                        Err(e) if e.kind() == io::ErrorKind::NotFound => {
                            return Err(CoreError::NotFound(format!(
                                "file not found: {}",
                                validated.display()
                            )));
                        }
                        Err(e) => return Err(CoreError::Io(e)),
                    };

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
                    atomic_write_file(&validated, out.as_bytes())?;
                    let _ = write_line_count_and_len(
                        &validated,
                        out.len() as u64,
                        updated.len() as u32,
                    );
                    let new_line_end = *line_start + (repl_lines.len().saturating_sub(1) as u32);
                    receipt_opt = Some(MutationReceipt {
                        path: validated.clone(),
                        line_start: *line_start,
                        line_end: new_line_end,
                        new_docid: None,
                    });
                    Ok(())
                })?;
                Ok(receipt_opt.expect("receipt populated on Ok"))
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

                let mut receipt_opt = None;
                with_notebook_lock(&lock_path, || -> Result<(), CoreError> {
                    let content = fs::read_to_string(&target.path)?;
                    let current = parse_entries(&content, &target.path)
                        .into_iter()
                        .find(|e| e.docid == target.docid)
                        .ok_or_else(|| {
                            CoreError::Conflict("entry moved or deleted concurrently".into())
                        })?;

                    if current.body != expected_body.replace("\r\n", "\n").trim() {
                        return Err(CoreError::Conflict(
                            "entry body changed since it was read".into(),
                        ));
                    }

                    let replacement_text = if self.paths.is_note_file(&target.path) {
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
                    atomic_write_file(&target.path, out.as_bytes())?;
                    let _ = write_line_count_and_len(
                        &target.path,
                        out.len() as u64,
                        updated.len() as u32,
                    );

                    let new_line_end =
                        current.line_start + (new_body_lines.len().saturating_sub(1) as u32);
                    let new_docid =
                        compute_docid(&target.path, current.line_start, &replacement_text);

                    receipt_opt = Some(MutationReceipt {
                        path: target.path.clone(),
                        line_start: current.line_start,
                        line_end: new_line_end,
                        new_docid: Some(new_docid),
                    });
                    Ok(())
                })?;
                Ok(receipt_opt.expect("receipt populated on Ok"))
            }
            Mutation::DeleteEntry {
                docid,
                expected_body,
            } => {
                let target = self
                    .find_entry_by_docid(docid)?
                    .ok_or_else(|| CoreError::NotFound(format!("no entry for #{docid}")))?;
                let lock_path = self.paths.lock_file();

                let mut receipt_opt = None;
                with_notebook_lock(&lock_path, || -> Result<(), CoreError> {
                    let content = fs::read_to_string(&target.path)?;
                    let current = parse_entries(&content, &target.path)
                        .into_iter()
                        .find(|e| e.docid == target.docid)
                        .ok_or_else(|| {
                            CoreError::Conflict("entry moved or deleted concurrently".into())
                        })?;

                    if current.body != expected_body.replace("\r\n", "\n").trim() {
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
                    atomic_write_file(&target.path, out.as_bytes())?;
                    let _ = write_line_count_and_len(
                        &target.path,
                        out.len() as u64,
                        updated.len() as u32,
                    );

                    receipt_opt = Some(MutationReceipt {
                        path: target.path.clone(),
                        line_start: current.line_start,
                        line_end: current.line_end,
                        new_docid: None,
                    });
                    Ok(())
                })?;
                Ok(receipt_opt.expect("receipt populated on Ok"))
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
                let notes_dir = self.paths.notes_dir();
                let lock_path = self.paths.lock_file();

                let mut receipt_opt = None;
                with_notebook_lock(&lock_path, || -> Result<(), CoreError> {
                    fs::create_dir_all(&notes_dir)?;
                    let (zettel_id, note_path) = unique_note_path(&notes_dir, &base_id, &slug);

                    let mut content = String::new();
                    content.push_str("---\n");
                    content.push_str(&format!("id: {zettel_id}\n"));
                    content.push_str(&format!("title: {}\n", yaml_scalar(clean_title)));
                    content.push_str(&format!("created: {created}\n"));
                    if !aliases.is_empty() {
                        let list: Vec<String> = aliases.iter().map(|a| yaml_scalar(a)).collect();
                        content.push_str(&format!("aliases: [{}]\n", list.join(", ")));
                    }
                    if !tags.is_empty() {
                        let list: Vec<String> = tags
                            .iter()
                            .map(|t| yaml_scalar(t.trim_start_matches('#')))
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

                    write_new_file_atomic(&note_path, content.as_bytes())?;
                    let _ = write_line_count_and_len(
                        &note_path,
                        content.len() as u64,
                        content.lines().count() as u32,
                    );

                    let parsed = parse_entries(&content, &note_path);
                    let entry = parsed.into_iter().next();
                    let (line_start, line_end, docid) = match entry {
                        Some(e) => (e.line_start, e.line_end, Some(e.docid)),
                        None => (1, 1, None),
                    };

                    receipt_opt = Some(MutationReceipt {
                        path: note_path,
                        line_start,
                        line_end,
                        new_docid: docid,
                    });
                    Ok(())
                })?;
                Ok(receipt_opt.expect("receipt populated on Ok"))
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
                let spaces = leading_spaces(line);
                if spaces >= 2 {
                    out.push_str(line);
                } else if spaces == 1 && is_bullet_line(line) {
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
            let mut out = if is_bullet_line(first) || first.trim_start().starts_with('#') {
                first.to_string()
            } else {
                format!("- {first}")
            };
            for line in &lines[1..] {
                if line.trim().is_empty() {
                    continue;
                }
                out.push('\n');
                let spaces = leading_spaces(line);
                if spaces >= 2 {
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
    let mut out = if is_bullet_line(first) || first.trim_start().starts_with('#') {
        first.to_string()
    } else {
        format!("- {first}")
    };
    for line in &lines[1..] {
        out.push('\n');
        if leading_spaces(line) >= 2 || is_bullet_line(line) {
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
        let extra = leading_spaces(line);
        if extra >= 2 {
            out.push(format!("{child_indent}{line}"));
        } else {
            out.push(format!("{child_indent}  {}", line.trim_start()));
        }
    }
    out
}

fn unique_note_path(notes_dir: &Path, base_id: &str, slug: &str) -> (String, PathBuf) {
    let candidate = notes_dir.join(format!("{base_id}-{slug}.md"));
    if !candidate.exists() {
        return (base_id.to_string(), candidate);
    }
    for n in 2..1000u32 {
        let id_n = format!("{base_id}-{n}");
        let p = notes_dir.join(format!("{id_n}-{slug}.md"));
        if !p.exists() {
            return (id_n, p);
        }
    }
    let millis = Local::now().timestamp_millis();
    let id_m = format!("{base_id}-{millis}");
    let p = notes_dir.join(format!("{id_m}-{slug}.md"));
    (id_m, p)
}

fn yaml_scalar(s: &str) -> String {
    let trimmed = s.trim();
    if trimmed.contains(':')
        || trimmed.contains('#')
        || trimmed.contains('[')
        || trimmed.contains(']')
        || trimmed.contains('"')
    {
        let escaped = trimmed.replace('"', "\\\"");
        format!("\"{escaped}\"")
    } else {
        trimmed.to_string()
    }
}

fn with_notebook_lock<F, T>(lock_path: &Path, f: F) -> Result<T, CoreError>
where
    F: FnOnce() -> Result<T, CoreError>,
{
    let _guard = crate::lock::FileLock::acquire(lock_path)?;
    f()
}

fn atomic_write_file(filepath: &Path, bytes: &[u8]) -> Result<(), CoreError> {
    let parent = filepath
        .parent()
        .ok_or_else(|| CoreError::InvalidInput("file has no parent directory".into()))?;
    let permissions = fs::metadata(filepath)?.permissions();
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    tmp.write_all(bytes)?;
    tmp.as_file().set_permissions(permissions)?;
    tmp.as_file_mut().sync_all()?;
    tmp.persist(filepath).map_err(|e| CoreError::Io(e.error))?;
    Ok(())
}

fn write_new_file_atomic(filepath: &Path, bytes: &[u8]) -> Result<(), CoreError> {
    let parent = filepath
        .parent()
        .ok_or_else(|| CoreError::InvalidInput("file has no parent directory".into()))?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    tmp.write_all(bytes)?;
    tmp.as_file_mut().sync_all()?;
    tmp.persist(filepath).map_err(|e| CoreError::Io(e.error))?;
    Ok(())
}

enum TextMatcher {
    Or(Vec<String>),
    AndNot {
        required: Vec<String>,
        excluded: Vec<String>,
    },
    Phrase(String),
}

impl TextMatcher {
    fn parse(query: &str) -> Self {
        if query.to_uppercase().contains(" OR ") {
            let parts = query
                .split_whitespace()
                .filter(|p| !p.eq_ignore_ascii_case("OR"))
                .map(|p| p.to_lowercase())
                .collect();
            return Self::Or(parts);
        }

        if query.contains(" -") {
            let mut required = Vec::new();
            let mut excluded = Vec::new();
            for tok in query.split_whitespace() {
                if let Some(neg) = tok.strip_prefix('-') {
                    if !neg.is_empty() {
                        excluded.push(neg.to_lowercase());
                        continue;
                    }
                }
                required.push(tok.to_lowercase());
            }
            return Self::AndNot { required, excluded };
        }

        Self::Phrase(query.to_lowercase())
    }

    fn score(&self, title: &str, body: &str) -> Option<f64> {
        let lower_title = title.to_lowercase();
        let lower_body = body.to_lowercase();
        let hay = format!("{lower_title}\n{lower_body}");
        match self {
            Self::Or(terms) => {
                let matched = terms.iter().filter(|t| hay.contains(t.as_str())).count();
                if matched > 0 {
                    Some(-(matched as f64))
                } else {
                    None
                }
            }
            Self::AndNot { required, excluded } => {
                if excluded.iter().any(|t| hay.contains(t.as_str())) {
                    return None;
                }
                if required.iter().all(|t| hay.contains(t.as_str())) {
                    Some(-(required.len().max(1) as f64))
                } else {
                    None
                }
            }
            Self::Phrase(phrase) => {
                if hay.contains(phrase.as_str()) {
                    Some(-1.0)
                } else {
                    None
                }
            }
        }
    }
}

#[cfg(test)]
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
}
