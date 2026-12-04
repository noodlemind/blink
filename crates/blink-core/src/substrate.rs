use std::cmp::Ordering;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use chrono::Local;

use crate::error::CoreError;
use crate::markdown::{
    compute_docid, file_date, file_within_days, parse_entries, read_line_count_and_len,
    write_line_count_and_len,
};
use crate::paths::NotebookPaths;
use crate::ports::{CapturePort, FindPort, MutatePort, ReadPort};
use crate::types::{
    CaptureMode, CaptureRecord, CaptureRequest, Entry, FindHit, FindQuery, FindScope, Mutation,
    MutationReceipt, ReadRequest, ReadResult, ReadTarget,
};
use crate::ENTRY_DELIMITER;

/// Markdown-backed implementation of the four Blink kernel primitives.
///
/// All state lives in plain-text `.md` files inside `paths.notebook_dir`.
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
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                Err(CoreError::NotFound(format!("file not found: {}", path.display())))
            }
            Err(err) => Err(CoreError::Io(err)),
        }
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
        if trimmed.lines().any(|line| line.trim() == ENTRY_DELIMITER) {
            return Err(CoreError::InvalidInput(format!(
                "capture text cannot contain delimiter line `{ENTRY_DELIMITER}`"
            )));
        }

        let now = Local::now();
        let note_text = match req.mode {
            CaptureMode::Timestamped => format!("{} {}", now.format("%H:%M"), trimmed),
            CaptureMode::Raw => trimmed.to_string(),
        };
        let timestamp = now.to_rfc3339();
        let today = now.date_naive();
        let filepath = self.paths.daily_file_for(today);
        let lock_path = self.paths.lock_file();

        let record = with_notebook_lock(&lock_path, || -> Result<CaptureRecord, CoreError> {
            let (existing_lines, mut byte_len, sidecar_matched) = if filepath.exists() {
                read_line_count_and_len(&filepath)?
            } else {
                let header = format!("# {}\n", today.format("%Y-%m-%d"));
                fs::write(&filepath, header.as_bytes())?;
                (1, header.len() as u64, true)
            };

            let mut needs_leading_newline = false;
            if !sidecar_matched && byte_len > 0 {
                let mut f = fs::File::open(&filepath)?;
                use std::io::{Read, Seek, SeekFrom};
                f.seek(SeekFrom::End(-1))?;
                let mut last = [0u8; 1];
                f.read_exact(&mut last)?;
                if last[0] != b'\n' {
                    needs_leading_newline = true;
                }
            }

            let entry_body = if needs_leading_newline {
                format!("\n{ENTRY_DELIMITER}\n{note_text}\n")
            } else {
                format!("{ENTRY_DELIMITER}\n{note_text}\n")
            };

            let line_start = existing_lines + 1;
            let body_lines = note_text.lines().count().max(1) as u32;
            // `line_start` is the ENTRY_DELIMITER line, followed by `body_lines` lines.
            let line_end = line_start + body_lines;

            let mut file = OpenOptions::new().create(true).append(true).open(&filepath)?;
            file.write_all(entry_body.as_bytes())?;

            byte_len += entry_body.len() as u64;
            write_line_count_and_len(&filepath, byte_len, line_end)?;

            let docid = compute_docid(&filepath, line_start, &note_text);
            let id = format!("{}-{}", timestamp.replace([':', '.'], ""), line_start);

            Ok(CaptureRecord {
                id,
                docid,
                timestamp,
                filepath: filepath.clone(),
                line_start,
                line_end,
                note_text,
            })
        })?;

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

        let mut files: Vec<PathBuf> = fs::read_dir(dir)?
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.is_file() && p.extension().is_some_and(|ext| ext == "md"))
            .filter(|p| match days {
                Some(d) => file_within_days(p, d),
                None => true,
            })
            .collect();

        files.sort_by(|a, b| match (file_date(a), file_date(b)) {
            (Some(da), Some(db)) => db.cmp(&da),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => a.cmp(b),
        });

        Ok(files)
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
                        if let Some(score) = matcher.score(&entry.body) {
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

                    let newline = if content.contains("\r\n") { "\r\n" } else { "\n" };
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
                    let _ = write_line_count_and_len(&validated, out.len() as u64, lines.len() as u32);
                    receipt_opt = Some(MutationReceipt {
                        path: validated.clone(),
                        line_start: *line,
                        line_end: *line,
                        new_docid: None,
                    });
                    Ok(())
                })
                .map_err(map_lock_or_core_error)?;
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
                    return Err(CoreError::InvalidInput(
                        "new_body cannot be empty".into(),
                    ));
                }
                if trimmed_new.lines().any(|l| l.trim() == ENTRY_DELIMITER) {
                    return Err(CoreError::InvalidInput(format!(
                        "new_body cannot contain `{ENTRY_DELIMITER}`"
                    )));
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

                    let newline = if content.contains("\r\n") { "\r\n" } else { "\n" };
                    let had_trailing_newline = content.ends_with('\n');
                    let lines: Vec<&str> = content.lines().collect();
                    let start_idx = (current.line_start as usize) - 1;
                    let end_idx = current.line_end as usize;

                    let new_body_lines: Vec<&str> = trimmed_new.lines().collect();
                    let mut updated: Vec<&str> = Vec::with_capacity(lines.len() + new_body_lines.len());
                    updated.extend_from_slice(&lines[..start_idx]);
                    updated.push(ENTRY_DELIMITER);
                    updated.extend_from_slice(&new_body_lines);
                    updated.extend_from_slice(&lines[end_idx..]);

                    let mut out = updated.join(newline);
                    if had_trailing_newline {
                        out.push_str(newline);
                    }
                    atomic_write_file(&target.path, out.as_bytes())?;
                    let _ =
                        write_line_count_and_len(&target.path, out.len() as u64, updated.len() as u32);

                    let new_line_end = current.line_start + (new_body_lines.len() as u32);
                    let new_docid = compute_docid(&target.path, current.line_start, trimmed_new);

                    receipt_opt = Some(MutationReceipt {
                        path: target.path.clone(),
                        line_start: current.line_start,
                        line_end: new_line_end,
                        new_docid: Some(new_docid),
                    });
                    Ok(())
                })
                .map_err(map_lock_or_core_error)?;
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

                    let newline = if content.contains("\r\n") { "\r\n" } else { "\n" };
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
                    let _ =
                        write_line_count_and_len(&target.path, out.len() as u64, updated.len() as u32);

                    receipt_opt = Some(MutationReceipt {
                        path: target.path.clone(),
                        line_start: current.line_start,
                        line_end: current.line_end,
                        new_docid: None,
                    });
                    Ok(())
                })
                .map_err(map_lock_or_core_error)?;
                Ok(receipt_opt.expect("receipt populated on Ok"))
            }
        }
    }
}

// Lock helper preserving CoreError variants (Conflict/NotFound/InvalidInput).
fn with_notebook_lock<F, T>(lock_path: &Path, f: F) -> Result<T, CoreError>
where
    F: FnOnce() -> Result<T, CoreError>,
{
    let _guard = crate::lock::FileLock::acquire(lock_path)?;
    f()
}

fn map_lock_or_core_error(err: CoreError) -> CoreError {
    err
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

    fn score(&self, body: &str) -> Option<f64> {
        let lower = body.to_lowercase();
        match self {
            Self::Or(terms) => {
                let matched = terms.iter().filter(|t| lower.contains(t.as_str())).count();
                if matched > 0 {
                    Some(-(matched as f64))
                } else {
                    None
                }
            }
            Self::AndNot { required, excluded } => {
                if excluded.iter().any(|t| lower.contains(t.as_str())) {
                    return None;
                }
                if required.iter().all(|t| lower.contains(t.as_str())) {
                    Some(-(required.len().max(1) as f64))
                } else {
                    None
                }
            }
            Self::Phrase(phrase) => {
                if lower.contains(phrase.as_str()) {
                    Some(-1.0)
                } else {
                    None
                }
            }
        }
    }
}
