use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use blink_core::frontmatter::{
    encode_yaml_scalar, parse_yaml_frontmatter_strict, ParsedFrontmatter, YamlValue,
};
use blink_core::fs_safe::{read_to_string_contained, write_file_atomic_contained};
use blink_core::lock::FileLock;
use blink_core::markdown::{
    extract_links, extract_title, file_date, normalize_node_key, note_stem_title, parse_blocks,
    parse_entries, strip_bullet_prefix,
};
#[cfg(not(feature = "sqlite-index"))]
use blink_core::markdown::{
    is_zettel_content, leading_spaces, parse_frontmatter, unwrap_node_target,
};
use blink_core::{CoreError, LinkKind, MutatePort, Mutation, NotebookPaths, ReadPort, ReadRequest};
use chrono::NaiveDate;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeKind {
    Zettel,
    Daily,
    Virtual,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeSummary {
    pub norm_key: String,
    pub zettel_id: Option<String>,
    pub title: String,
    pub kind: NodeKind,
    pub path: Option<PathBuf>,
    pub aliases: Vec<String>,
    pub backlink_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BacklinkHit {
    pub source_docid: String,
    pub source_path: PathBuf,
    pub source_label: String,
    pub source_line: u32,
    pub parent_text: String,
    pub line_text: String,
    pub child_lines: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnlinkedHit {
    pub docid: String,
    pub path: PathBuf,
    pub source_label: String,
    pub line: u32,
    pub line_text: String,
    pub matched_term: String,
}

#[derive(Debug, Clone)]
pub struct NodeView {
    pub node: NodeSummary,
    pub body: Option<String>,
    pub linked: Vec<BacklinkHit>,
    pub unlinked: Vec<UnlinkedHit>,
}

#[derive(Debug, Clone)]
pub struct PromoteReceipt {
    pub title: String,
    pub note_path: PathBuf,
    pub source_path: PathBuf,
    pub note_docid: Option<String>,
}

#[derive(Debug, Clone)]
pub struct DayView {
    pub date: NaiveDate,
    pub date_str: String,
    pub path: PathBuf,
    pub entries: Vec<crate::engine::SearchResult>,
    pub scheduled: Vec<BacklinkHit>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedLink {
    pub docid: String,
    pub source_label: String,
    pub path: PathBuf,
    pub line: u32,
    pub url: String,
    pub label: Option<String>,
    pub context: String,
}

#[cfg(feature = "sqlite-index")]
impl From<blink_index_sqlite::NodeKind> for NodeKind {
    fn from(k: blink_index_sqlite::NodeKind) -> Self {
        match k {
            blink_index_sqlite::NodeKind::Zettel => Self::Zettel,
            blink_index_sqlite::NodeKind::Daily => Self::Daily,
            blink_index_sqlite::NodeKind::Virtual => Self::Virtual,
        }
    }
}

#[cfg(feature = "sqlite-index")]
impl From<blink_index_sqlite::NodeSummary> for NodeSummary {
    fn from(n: blink_index_sqlite::NodeSummary) -> Self {
        Self {
            norm_key: n.norm_key,
            zettel_id: n.zettel_id,
            title: n.title,
            kind: n.kind.into(),
            path: n.path,
            aliases: n.aliases,
            backlink_count: n.backlink_count,
        }
    }
}

#[cfg(feature = "sqlite-index")]
impl From<blink_index_sqlite::BacklinkHit> for BacklinkHit {
    fn from(b: blink_index_sqlite::BacklinkHit) -> Self {
        Self {
            source_docid: b.source_docid,
            source_path: b.source_path,
            source_label: b.source_label,
            source_line: b.source_line,
            parent_text: b.parent_text,
            line_text: b.line_text,
            child_lines: b.child_lines,
        }
    }
}

#[cfg(feature = "sqlite-index")]
impl From<blink_index_sqlite::UnlinkedHit> for UnlinkedHit {
    fn from(u: blink_index_sqlite::UnlinkedHit) -> Self {
        Self {
            docid: u.docid,
            path: u.path,
            source_label: u.source_label,
            line: u.line,
            line_text: u.line_text,
            matched_term: u.matched_term,
        }
    }
}

#[cfg(not(feature = "sqlite-index"))]
pub fn list_nodes_markdown(
    reader: &dyn ReadPort,
    query: &str,
    limit: u32,
) -> Result<Vec<NodeSummary>, CoreError> {
    if limit == 0 {
        return Ok(Vec::new());
    }
    let files = reader.list_files(None)?;
    let mut nodes: HashMap<String, NodeSummary> = HashMap::new();
    let mut counts: HashMap<String, u32> = HashMap::new();
    let mut linked_as_page = std::collections::HashSet::new();

    for file in &files {
        let content = reader.read(&ReadRequest::file(file))?.body;
        if is_zettel_content(&content, file) {
            let (fm, _) = parse_frontmatter(&content);
            let title = fm.title.unwrap_or_else(|| {
                content
                    .lines()
                    .find_map(|l| l.trim().strip_prefix("# ").map(|t| t.trim().to_string()))
                    .unwrap_or_else(|| note_stem_title(file))
            });
            let norm = normalize_node_key(&title);
            nodes.insert(
                norm.clone(),
                NodeSummary {
                    norm_key: norm,
                    zettel_id: fm.id,
                    title,
                    kind: NodeKind::Zettel,
                    path: Some(file.clone()),
                    aliases: fm.aliases,
                    backlink_count: 0,
                },
            );
            for raw_tag in &fm.tags {
                let tag_title = raw_tag.trim().trim_start_matches('#').trim();
                let tag_norm = normalize_node_key(tag_title);
                if tag_norm.is_empty() {
                    continue;
                }
                *counts.entry(tag_norm.clone()).or_insert(0) += 1;
                nodes.entry(tag_norm.clone()).or_insert(NodeSummary {
                    norm_key: tag_norm,
                    zettel_id: None,
                    title: tag_title.to_string(),
                    kind: NodeKind::Virtual,
                    path: None,
                    aliases: Vec::new(),
                    backlink_count: 0,
                });
            }
        }

        for block in parse_blocks(&content, file) {
            for link in extract_links(&block.text) {
                let norm = normalize_node_key(&link.target);
                if norm.is_empty() {
                    continue;
                }
                if link.kind != blink_core::markdown::LinkKind::Tag {
                    linked_as_page.insert(norm.clone());
                }
                *counts.entry(norm.clone()).or_insert(0) += 1;
                nodes.entry(norm.clone()).or_insert(NodeSummary {
                    norm_key: norm,
                    zettel_id: None,
                    title: link.target,
                    kind: NodeKind::Virtual,
                    path: None,
                    aliases: Vec::new(),
                    backlink_count: 0,
                });
            }
        }
    }

    let q_norm = normalize_node_key(query);
    let mut result: Vec<NodeSummary> = nodes
        .into_values()
        .filter(|n| {
            n.kind != NodeKind::Virtual
                || !matches!(n.norm_key.as_str(), "p1" | "p2" | "p3")
                || linked_as_page.contains(&n.norm_key)
        })
        .map(|mut n| {
            let mut c = counts.get(&n.norm_key).copied().unwrap_or(0);
            for a in &n.aliases {
                c += counts.get(&normalize_node_key(a)).copied().unwrap_or(0);
            }
            n.backlink_count = c;
            n
        })
        .filter(|n| {
            q_norm.is_empty()
                || n.norm_key.contains(&q_norm)
                || n.zettel_id
                    .as_deref()
                    .is_some_and(|id| id.contains(&q_norm))
                || n.aliases
                    .iter()
                    .any(|a| normalize_node_key(a).contains(&q_norm))
        })
        .collect();

    result.sort_by(|a, b| {
        b.backlink_count
            .cmp(&a.backlink_count)
            .then_with(|| match (a.kind, b.kind) {
                (NodeKind::Zettel, NodeKind::Virtual) => std::cmp::Ordering::Less,
                (NodeKind::Virtual, NodeKind::Zettel) => std::cmp::Ordering::Greater,
                _ => a.title.cmp(&b.title),
            })
    });
    result.truncate(limit as usize);
    Ok(result)
}

#[cfg(not(feature = "sqlite-index"))]
pub fn resolve_node_markdown(
    reader: &dyn ReadPort,
    target: &str,
) -> Result<Option<NodeSummary>, CoreError> {
    let needle = normalize_node_key(unwrap_node_target(target));
    if needle.is_empty() {
        return Ok(None);
    }
    let nodes = list_nodes_markdown(reader, "", 10_000)?;
    if let Some(n) = nodes
        .iter()
        .find(|n| n.kind != NodeKind::Virtual && n.norm_key == needle)
    {
        return Ok(Some(n.clone()));
    }
    if let Some(n) = nodes
        .iter()
        .find(|n| n.aliases.iter().any(|a| normalize_node_key(a) == needle))
    {
        return Ok(Some(n.clone()));
    }
    if let Some(n) = nodes.iter().find(|n| n.norm_key == needle) {
        return Ok(Some(n.clone()));
    }
    if let Some(n) = nodes
        .iter()
        .find(|n| n.zettel_id.as_deref().is_some_and(|id| id == needle))
    {
        return Ok(Some(n.clone()));
    }
    Ok(None)
}

#[cfg(not(feature = "sqlite-index"))]
pub fn linked_references_markdown(
    reader: &dyn ReadPort,
    title: &str,
    aliases: &[String],
) -> Result<Vec<BacklinkHit>, CoreError> {
    let mut keys: HashSet<String> = HashSet::new();
    keys.insert(normalize_node_key(title));
    for alias in aliases {
        let k = normalize_node_key(alias);
        if !k.is_empty() {
            keys.insert(k);
        }
    }

    let mut out = Vec::new();
    for file in reader.list_files(None)? {
        let content = reader.read(&ReadRequest::file(&file))?.body;
        let lines: Vec<&str> = content.lines().collect();
        if is_zettel_content(&content, &file) {
            let (fm, _) = parse_frontmatter(&content);
            let fm_matches = fm.tags.iter().any(|raw_tag| {
                let clean = raw_tag.trim().trim_start_matches('#').trim();
                keys.contains(&normalize_node_key(clean))
            });
            if fm_matches {
                let zettel_title = fm.title.unwrap_or_else(|| {
                    lines
                        .iter()
                        .find_map(|l| l.trim().strip_prefix("# ").map(|t| t.trim().to_string()))
                        .unwrap_or_else(|| note_stem_title(&file))
                });
                let source_docid = parse_entries(&content, &file)
                    .first()
                    .map(|e| e.docid.clone())
                    .unwrap_or_default();
                out.push(BacklinkHit {
                    source_docid,
                    source_path: file.clone(),
                    source_label: file_display_label(&file),
                    source_line: 1,
                    parent_text: String::new(),
                    line_text: zettel_title,
                    child_lines: Vec::new(),
                });
            }
        }
        let blocks = parse_blocks(&content, &file);
        let line_map: HashMap<u32, &str> =
            blocks.iter().map(|b| (b.line, b.text.as_str())).collect();

        for block in &blocks {
            let matches = extract_links(&block.text)
                .into_iter()
                .any(|l| keys.contains(&normalize_node_key(&l.target)));
            if !matches {
                continue;
            }
            let parent_text = block
                .parent_line
                .and_then(|pl| line_map.get(&pl).copied())
                .unwrap_or("")
                .to_string();
            let child_lines = collect_immediate_children_str(&lines, block.line);
            out.push(BacklinkHit {
                source_docid: block.docid.clone(),
                source_path: file.clone(),
                source_label: file_display_label(&file),
                source_line: block.line,
                parent_text,
                line_text: block.text.clone(),
                child_lines,
            });
        }
    }
    Ok(out)
}

#[cfg(not(feature = "sqlite-index"))]
pub fn unlinked_references_markdown(
    reader: &dyn ReadPort,
    title: &str,
    aliases: &[String],
    exclude_path: Option<&std::path::Path>,
    limit: u32,
) -> Result<Vec<UnlinkedHit>, CoreError> {
    if limit == 0 {
        return Ok(Vec::new());
    }
    let mut terms = Vec::new();
    if is_eligible_unlinked_term(title) {
        terms.push(title.trim().to_string());
    }
    for a in aliases {
        if is_eligible_unlinked_term(a) {
            terms.push(a.trim().to_string());
        }
    }
    if terms.is_empty() {
        return Ok(Vec::new());
    }

    let mut hits = Vec::new();
    for file in reader.list_files(None)? {
        if exclude_path.is_some_and(|ex| ex == file.as_path()) {
            continue;
        }
        let content = reader.read(&ReadRequest::file(&file))?.body;
        let body_start = if is_zettel_content(&content, &file) {
            parse_frontmatter(&content).1
        } else {
            0
        };
        let blocks = parse_blocks(&content, &file);
        let mut in_fence = false;
        for (idx, line) in content.lines().enumerate().skip(body_start) {
            let trimmed = line.trim_start();
            let after_bullet = strip_bullet_prefix(trimmed).map_or(trimmed, str::trim_start);
            if after_bullet.starts_with("```") {
                in_fence = !in_fence;
                continue;
            }
            if in_fence || is_markdown_heading(line) {
                continue;
            }
            let line_no = (idx + 1) as u32;
            for term in &terms {
                if line_is_unlinked_match(line, term, title, aliases) {
                    let docid = blocks
                        .iter()
                        .find(|b| b.line == line_no)
                        .map(|b| b.docid.clone())
                        .unwrap_or_default();
                    hits.push(UnlinkedHit {
                        docid,
                        path: file.clone(),
                        source_label: file_display_label(&file),
                        line: line_no,
                        line_text: line.trim().to_string(),
                        matched_term: term.clone(),
                    });
                    if hits.len() >= limit as usize {
                        return Ok(hits);
                    }
                    break;
                }
            }
        }
    }
    Ok(hits)
}

#[cfg(not(feature = "sqlite-index"))]
fn is_markdown_heading(line: &str) -> bool {
    let trimmed = line.trim_start();
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if hashes == 0 {
        return false;
    }
    matches!(trimmed.as_bytes().get(hashes), None | Some(b' ' | b'\t'))
}

#[cfg(not(feature = "sqlite-index"))]
fn collect_immediate_children_str(lines: &[&str], source_line: u32) -> Vec<String> {
    let idx = source_line.saturating_sub(1) as usize;
    if idx >= lines.len() {
        return Vec::new();
    }
    let base_indent = leading_spaces(lines[idx]);
    let mut children = Vec::new();
    for line in lines.iter().skip(idx + 1) {
        if line.trim().is_empty() {
            break;
        }
        let indent = leading_spaces(line);
        if indent <= base_indent {
            break;
        }
        if indent <= base_indent + 2 {
            children.push(line.trim().to_string());
            if children.len() >= 3 {
                break;
            }
        }
    }
    children
}

#[cfg(not(feature = "sqlite-index"))]
fn is_eligible_unlinked_term(raw: &str) -> bool {
    let t = raw.trim();
    let count = t.chars().count();
    count >= 3 || (count == 2 && t.chars().all(|c| c.is_ascii_uppercase()))
}

#[cfg(not(feature = "sqlite-index"))]
fn line_is_unlinked_match(line: &str, term: &str, canonical: &str, aliases: &[String]) -> bool {
    let cleaned = strip_inline_code_byte_preserving(line);
    let mut linked = HashSet::new();
    for l in extract_links(&cleaned) {
        linked.insert(normalize_node_key(&l.target));
    }
    if linked.contains(&normalize_node_key(canonical)) {
        return false;
    }
    for a in aliases {
        if linked.contains(&normalize_node_key(a)) {
            return false;
        }
    }
    find_whole_word_range(&cleaned, term).is_some()
}

/// Add `alias` to a Zettel Markdown note's YAML frontmatter atomically, avoiding duplicates
/// while preserving all existing frontmatter keys, ordering, comments, and `---`/`...` fences.
pub fn add_alias_to_note_file(
    paths: &NotebookPaths,
    path: &Path,
    alias: &str,
) -> Result<Vec<String>, CoreError> {
    let clean = alias.trim();
    if clean.is_empty() || clean.contains('\n') || clean.contains('\r') {
        return Err(CoreError::InvalidInput(
            "alias cannot be empty or multiline".into(),
        ));
    }

    let _lock = FileLock::acquire(&paths.lock_file())?;
    let validated = paths.validate_notebook_path(path)?;
    let rel_path = paths.rel_path(&validated)?;
    let raw = read_to_string_contained(&paths.notebook_dir, &validated)?;

    let has_bom = raw.starts_with('\u{FEFF}');
    let raw_no_bom = raw.strip_prefix('\u{FEFF}').unwrap_or(&raw);
    let newline = if raw_no_bom.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let lines: Vec<&str> = raw_no_bom.lines().collect();

    let end_idx = if lines.first().map(|l| l.trim()) == Some("---") {
        lines
            .iter()
            .enumerate()
            .skip(1)
            .find_map(|(idx, l)| matches!(l.trim(), "---" | "...").then_some(idx))
    } else {
        None
    };

    let yaml_fm: ParsedFrontmatter = if let Some(end) = end_idx {
        let mut normalized_fm = String::from("---\n");
        for l in &lines[1..end] {
            normalized_fm.push_str(l);
            normalized_fm.push('\n');
        }
        normalized_fm.push_str("---\n");
        parse_yaml_frontmatter_strict(&normalized_fm)?
    } else {
        ParsedFrontmatter::default()
    };

    if crate::engine::doc::is_sealed_frontmatter(&yaml_fm) {
        return Err(CoreError::Conflict(format!(
            "document {rel_path} is sealed and cannot be modified in place"
        )));
    }

    let mut aliases = yaml_fm.aliases();
    let canonical_title = yaml_fm
        .title()
        .unwrap_or_else(|| note_stem_title(&validated));
    let clean_norm = normalize_node_key(clean);
    if normalize_node_key(&canonical_title) == clean_norm
        || aliases
            .iter()
            .any(|existing| normalize_node_key(existing) == clean_norm)
    {
        return Ok(aliases);
    }
    aliases.push(clean.to_string());

    let items: Vec<String> = aliases
        .iter()
        .map(|a| encode_yaml_scalar(&YamlValue::String(a.clone())))
        .collect();
    let aliases_line = format!("aliases: [{}]", items.join(", "));

    let mut out_lines: Vec<String> = Vec::with_capacity(lines.len() + 4);
    if let Some(end) = end_idx {
        let mut i = 0usize;
        let mut replaced_aliases = false;
        while i < end {
            if i > 0 && !replaced_aliases {
                let trimmed = lines[i].trim_start();
                if let Some((k, v)) = trimmed.split_once(':') {
                    if k.trim() == "aliases" {
                        let indent_len = lines[i].len() - trimmed.len();
                        let indent = &lines[i][..indent_len];
                        out_lines.push(format!("{indent}{aliases_line}"));
                        i += 1;
                        if v.trim().is_empty() {
                            while i < end {
                                let next_trimmed = lines[i].trim_start();
                                let is_item = next_trimmed.starts_with("- ") || next_trimmed == "-";
                                let is_blank_before_item = next_trimmed.is_empty()
                                    && lines
                                        .get(i + 1)
                                        .is_some_and(|n| n.trim_start().starts_with("- "));
                                if is_item || is_blank_before_item {
                                    i += 1;
                                } else {
                                    break;
                                }
                            }
                        }
                        replaced_aliases = true;
                        continue;
                    }
                }
            }
            out_lines.push(lines[i].to_string());
            i += 1;
        }
        if !replaced_aliases {
            out_lines.push(aliases_line);
        }
        for line in &lines[end..] {
            out_lines.push((*line).to_string());
        }
    } else {
        out_lines.push("---".to_string());
        out_lines.push(format!(
            "title: {}",
            encode_yaml_scalar(&YamlValue::String(canonical_title))
        ));
        out_lines.push(aliases_line);
        out_lines.push("---".to_string());
        for line in lines {
            out_lines.push(line.to_string());
        }
    }

    let mut out = String::with_capacity(raw.len() + 64);
    if has_bom {
        out.push('\u{FEFF}');
    }
    out.push_str(&out_lines.join(newline));
    if raw_no_bom.ends_with('\n') || out_lines.is_empty() {
        out.push_str(newline);
    }

    write_file_atomic_contained(&paths.notebook_dir, &validated, out.as_bytes(), false)?;

    Ok(aliases)
}

fn file_display_label(path: &std::path::Path) -> String {
    if let Some(date) = file_date(path) {
        return date.format("%Y-%m-%d").to_string();
    }
    path.file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("note")
        .to_string()
}

fn strip_inline_code_byte_preserving(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut in_code = false;
    for ch in line.chars() {
        if ch == '`' {
            in_code = !in_code;
            out.push(' ');
        } else if in_code {
            for _ in 0..ch.len_utf8() {
                out.push(' ');
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn strip_code_blocks_for_urls(text: &str) -> String {
    let mut out_lines = Vec::new();
    let mut in_fence = false;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        out_lines.push(strip_inline_code_byte_preserving(line));
    }
    out_lines.join("\n")
}

/// Extract `[label](https?://...)` and bare `https?://...` URLs from text,
/// skipping fenced/inline code and balancing parentheses inside URLs.
pub fn extract_urls(text: &str) -> Vec<(String, Option<String>)> {
    let mut out = Vec::new();
    let clean_text = strip_code_blocks_for_urls(text);
    let mut masked = clean_text.clone();

    let mut search_from = 0usize;
    while let Some(rel_open) = masked[search_from..].find('[') {
        let open = search_from + rel_open;
        let Some(rel_mid) = masked[open + 1..].find("](") else {
            break;
        };
        let mid = open + 1 + rel_mid;
        let url_start = mid + 2;
        if !(masked[url_start..].starts_with("http://")
            || masked[url_start..].starts_with("https://"))
        {
            search_from = open + 1;
            continue;
        }
        let mut depth = 1usize;
        let mut close_opt = None;
        for (off, ch) in masked[url_start..].char_indices() {
            if ch.is_whitespace() {
                break;
            }
            if ch == '(' {
                depth += 1;
            } else if ch == ')' {
                depth -= 1;
                if depth == 0 {
                    close_opt = Some(url_start + off);
                    break;
                }
            }
        }
        let Some(close) = close_opt else {
            search_from = open + 1;
            continue;
        };
        let label = clean_text[open + 1..mid].trim();
        let url = clean_text[url_start..close].trim();
        if !url.is_empty() && !url.chars().any(char::is_whitespace) {
            out.push((
                url.to_string(),
                if label.is_empty() {
                    None
                } else {
                    Some(label.to_string())
                },
            ));
            let spaces = " ".repeat(close + 1 - open);
            masked.replace_range(open..=close, &spaces);
            search_from = close + 1;
        } else {
            search_from = open + 1;
        }
    }

    let mut idx = 0usize;
    while idx < masked.len() {
        let rest = &masked[idx..];
        let next_https = rest.find("https://");
        let next_http = rest.find("http://");
        let rel = match (next_https, next_http) {
            (Some(a), Some(b)) => a.min(b),
            (Some(a), None) => a,
            (None, Some(b)) => b,
            (None, None) => break,
        };
        let abs_start = idx + rel;
        let mut abs_end = masked.len();
        for (off, ch) in masked[abs_start..].char_indices() {
            if ch.is_whitespace() || matches!(ch, '<' | '>' | '"' | '\'' | '`') {
                abs_end = abs_start + off;
                break;
            }
        }
        let raw = &masked[abs_start..abs_end];
        let trimmed = trim_bare_url_trailing(raw);
        if !trimmed.is_empty() && !out.iter().any(|(u, _)| u == trimmed) {
            out.push((trimmed.to_string(), None));
        }
        idx = abs_end;
    }

    out
}

fn trim_bare_url_trailing(raw: &str) -> &str {
    let mut end = raw.len();
    loop {
        let cur = &raw[..end];
        let Some(last) = cur.chars().next_back() else {
            break;
        };
        if matches!(last, '.' | ',' | ';' | ']' | '!' | '?') {
            end -= last.len_utf8();
            continue;
        }
        if last == ')' {
            let opens = cur.bytes().filter(|&b| b == b'(').count();
            let closes = cur.bytes().filter(|&b| b == b')').count();
            if closes > opens {
                end -= 1;
                continue;
            }
        }
        break;
    }
    &raw[..end]
}

/// Scan notebook Markdown files for saved web links (newest files first), optionally filtered by `query`.
pub fn list_saved_links(
    reader: &dyn ReadPort,
    query: &str,
    limit: u32,
) -> Result<Vec<SavedLink>, CoreError> {
    if limit == 0 {
        return Ok(Vec::new());
    }
    let tokens: Vec<String> = query
        .split_whitespace()
        .map(|s| s.to_ascii_lowercase())
        .collect();
    let files = reader.list_files(None)?;
    let mut results = Vec::new();
    let mut seen: HashSet<(String, String)> = HashSet::new();

    for file in files {
        let Ok(read) = reader.read(&ReadRequest::file(&file)) else {
            continue;
        };
        let source_label = file_display_label(&file);
        let fenced_lines = collect_fenced_lines(&read.body);
        let entries = parse_entries(&read.body, &file);
        let entry_map: HashMap<&str, &blink_core::Entry> =
            entries.iter().map(|e| (e.docid.as_str(), e)).collect();
        let blocks = parse_blocks(&read.body, &file);
        let line_map: HashMap<u32, &str> =
            blocks.iter().map(|b| (b.line, b.text.as_str())).collect();

        for block in &blocks {
            if fenced_lines.contains(&block.line) {
                continue;
            }
            let urls = extract_urls(&block.text);
            if urls.is_empty() {
                continue;
            }
            let parent_text = block
                .parent_line
                .and_then(|pl| line_map.get(&pl).copied())
                .map(extract_title)
                .unwrap_or_default();
            let entry_title = entry_map
                .get(block.docid.as_str())
                .map(|e| e.title.as_str())
                .unwrap_or("");
            let block_clean = strip_urls_for_context(&block.text);
            let context = if !block_clean.is_empty() {
                block_clean
            } else if !parent_text.is_empty() {
                parent_text
            } else {
                entry_title.to_string()
            };

            for (url, label) in urls {
                if !seen.insert((block.docid.clone(), url.clone())) {
                    continue;
                }
                if !tokens.is_empty() {
                    let haystack = format!(
                        "{} {} {} {}",
                        url.to_ascii_lowercase(),
                        label.as_deref().unwrap_or("").to_ascii_lowercase(),
                        context.to_ascii_lowercase(),
                        source_label.to_ascii_lowercase()
                    );
                    if !tokens.iter().all(|t| haystack.contains(t)) {
                        continue;
                    }
                }
                results.push(SavedLink {
                    docid: block.docid.clone(),
                    source_label: source_label.clone(),
                    path: file.clone(),
                    line: block.line,
                    url,
                    label,
                    context: context.clone(),
                });
                if results.len() >= limit as usize {
                    return Ok(results);
                }
            }
        }
    }

    Ok(results)
}

fn strip_urls_for_context(text: &str) -> String {
    let mut cleaned = extract_title(text);
    for (url, label) in extract_urls(&cleaned) {
        if let Some(lbl) = label {
            let md = format!("[{lbl}]({url})");
            cleaned = cleaned.replace(&md, &lbl);
        }
        cleaned = cleaned.replace(&url, "");
    }
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn collect_fenced_lines(text: &str) -> HashSet<u32> {
    let mut fenced = HashSet::new();
    let mut in_fence = false;
    for (idx, line) in text.lines().enumerate() {
        let trimmed = line.trim_start();
        let after_bullet = strip_bullet_prefix(trimmed).map_or(trimmed, str::trim_start);
        if after_bullet.starts_with("```") {
            fenced.insert((idx + 1) as u32);
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            fenced.insert((idx + 1) as u32);
        }
    }
    fenced
}

/// Atomically convert an unlinked reference into an explicit `[[wikilink]]` via CAS `ReplaceLine`.
pub fn link_unlinked_reference(
    reader: &dyn ReadPort,
    mutator: &dyn MutatePort,
    hit: &UnlinkedHit,
    canonical_title: &str,
) -> Result<PathBuf, CoreError> {
    let line_res = reader.read(&ReadRequest::line_range(&hit.path, hit.line, hit.line, 0))?;
    let original = line_res.body;
    let masked = strip_inline_code_byte_preserving(&original);
    let Some((start, end)) = find_whole_word_range(&masked, &hit.matched_term) else {
        return Err(CoreError::Conflict(
            "matched phrase no longer present on line".into(),
        ));
    };

    let matched_slice = &original[start..end];
    let replacement_link =
        if normalize_node_key(matched_slice) == normalize_node_key(canonical_title) {
            format!("[[{canonical_title}]]")
        } else {
            format!("[[{canonical_title}|{matched_slice}]]")
        };

    let mut updated = String::with_capacity(original.len() + canonical_title.len() + 4);
    updated.push_str(&original[..start]);
    updated.push_str(&replacement_link);
    updated.push_str(&original[end..]);

    let receipt = mutator.mutate(&Mutation::ReplaceLine {
        path: hit.path.clone(),
        line: hit.line,
        expected: original,
        replacement: updated,
    })?;
    Ok(receipt.path)
}

/// Distill a fleeting daily block (+ nested children) into a permanent Zettel in `notes/`,
/// replacing the original daily block with a clean `[[Title]]` link.
pub fn promote_block(
    reader: &dyn ReadPort,
    mutator: &dyn MutatePort,
    docid: &str,
    title_override: Option<&str>,
) -> Result<PromoteReceipt, CoreError> {
    let res = reader.read(&ReadRequest::docid(docid, 0))?;
    let resolved_id = res
        .docid
        .clone()
        .unwrap_or_else(|| docid.trim_start_matches('#').to_string());

    let lines: Vec<&str> = res.body.lines().collect();
    let first_line = lines.first().copied().unwrap_or("");
    let existing_cb_ref = crate::adapters::checkbox::extract_checkbox_ref(first_line);
    let first_without_ref = crate::adapters::checkbox::hide_checkbox_ref(first_line);
    let root_no_bullet =
        strip_bullet_prefix(first_without_ref.trim_start()).unwrap_or(first_without_ref.trim());
    let cb_marker = ["[ ] ", "[x] ", "[X] "]
        .into_iter()
        .find(|m| root_no_bullet.starts_with(m));
    let cleaned_root = {
        let t = extract_title(&first_without_ref);
        t.strip_prefix("[ ] ")
            .or_else(|| t.strip_prefix("[x] "))
            .or_else(|| t.strip_prefix("[X] "))
            .unwrap_or(&t)
            .trim()
            .to_string()
    };

    let raw_title = title_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            if cleaned_root.is_empty() {
                "Untitled Note".into()
            } else {
                cleaned_root.clone()
            }
        });
    let title = sanitize_promote_title(&raw_title);

    let mut body_parts = Vec::new();
    if title_override.is_some() && !cleaned_root.is_empty() {
        body_parts.push(cleaned_root);
    }
    for child in lines.iter().skip(1) {
        let stripped = child.strip_prefix("  ").unwrap_or(child);
        body_parts.push(stripped.to_string());
    }
    let body = body_parts.join("\n");

    let mut tags = Vec::new();
    let mut seen_tags = HashSet::new();
    for link in extract_links(&res.body) {
        if link.kind == LinkKind::Tag && seen_tags.insert(link.target.to_ascii_lowercase()) {
            tags.push(link.target);
        }
    }

    let created = mutator.mutate(&Mutation::CreateNote {
        title: title.clone(),
        body,
        tags,
        aliases: Vec::new(),
    })?;

    // Preserve any leading HH:MM timestamp or checkbox marker/+ref on the daily bullet when linking back.
    let no_bullet = strip_bullet_prefix(first_line.trim_start()).unwrap_or(first_line.trim());
    let daily_replacement = if let Some(marker) = cb_marker {
        match existing_cb_ref {
            Some(ref_id) => format!("- {marker}[[{title}]] ^{ref_id}"),
            None => format!("- {marker}[[{title}]]"),
        }
    } else if let Some(hhmm) = extract_hhmm_prefix(no_bullet) {
        format!("- {hhmm} [[{title}]]")
    } else {
        format!("- [[{title}]]")
    };

    if let Err(err) = mutator.mutate(&Mutation::ReplaceEntry {
        docid: resolved_id,
        expected_body: res.body,
        new_body: daily_replacement,
    }) {
        let _ = fs::remove_file(&created.path);
        let _ = fs::remove_file(blink_core::paths::sidecar_path(&created.path));
        return Err(err);
    }

    Ok(PromoteReceipt {
        title,
        note_path: created.path,
        source_path: res.path,
        note_docid: created.new_docid,
    })
}

fn sanitize_promote_title(raw: &str) -> String {
    let cleaned = raw
        .replace("[[", "")
        .replace("]]", "")
        .replace('|', "-")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if cleaned.is_empty() {
        "Untitled Note".to_string()
    } else {
        cleaned
    }
}

fn extract_hhmm_prefix(s: &str) -> Option<&str> {
    let b = s.as_bytes();
    if b.len() >= 6
        && b[0].is_ascii_digit()
        && b[1].is_ascii_digit()
        && b[2] == b':'
        && b[3].is_ascii_digit()
        && b[4].is_ascii_digit()
        && b[5] == b' '
    {
        return Some(&s[..5]);
    }
    None
}

fn find_whole_word_range(haystack: &str, needle: &str) -> Option<(usize, usize)> {
    let trimmed_needle = needle.trim();
    let h_lower = haystack.to_ascii_lowercase();
    let n_lower = trimmed_needle.to_ascii_lowercase();
    if n_lower.is_empty() || h_lower.len() != haystack.len() {
        return None;
    }
    let exact_case_acronym = trimmed_needle.chars().count() == 2
        && trimmed_needle.chars().all(|c| c.is_ascii_uppercase());
    let mut start = 0usize;
    while let Some(rel) = h_lower[start..].find(&n_lower) {
        let abs = start + rel;
        let end = abs + n_lower.len();
        if haystack.is_char_boundary(abs) && haystack.is_char_boundary(end) {
            let left_ok = haystack[..abs]
                .chars()
                .next_back()
                .is_none_or(|c| !c.is_alphanumeric() && c != '_');
            let right_ok = haystack[end..]
                .chars()
                .next()
                .is_none_or(|c| !c.is_alphanumeric() && c != '_');
            let case_ok = !exact_case_acronym || &haystack[abs..end] == trimmed_needle;
            if left_ok && right_ok && case_ok {
                return Some((abs, end));
            }
        }
        let step = h_lower[abs..].chars().next().map_or(1, char::len_utf8);
        start = abs + step;
    }
    None
}

#[cfg(test)]
#[allow(clippy::disallowed_methods)]
mod tests {
    use super::*;
    use blink_core::paths::NotebookPaths;
    use blink_core::{CapturePort, CaptureRequest, MarkdownSubstrate};

    #[test]
    fn add_alias_preserves_custom_frontmatter_and_comments() {
        let dir = tempfile::tempdir().unwrap();
        let paths = NotebookPaths::new(dir.path().to_path_buf());
        fs::create_dir_all(dir.path()).unwrap();
        let path = dir.path().join("note.md");
        fs::write(
            &path,
            "---\n# custom header comment\nid: 202612081000\ntitle: Auth Flow\nauthor: Alice\naliases:\n  - OAuth\ntags: [security]\n---\n\nBody text.\n",
        )
        .unwrap();

        let aliases = add_alias_to_note_file(&paths, &path, "SSO").unwrap();
        assert_eq!(aliases, vec!["OAuth", "SSO"]);
        let updated = fs::read_to_string(&path).unwrap();
        assert!(updated.contains("# custom header comment"));
        assert!(updated.contains("author: Alice"));
        assert!(updated.contains("aliases: [OAuth, SSO]"));
        assert!(updated.contains("tags: [security]"));
        assert!(updated.ends_with("Body text.\n"));
    }

    #[test]
    fn add_alias_rejects_sealed_and_preserves_dotdotdot_fence() {
        let dir = tempfile::tempdir().unwrap();
        let paths = NotebookPaths::new(dir.path().to_path_buf());
        fs::create_dir_all(dir.path()).unwrap();
        let dot_path = dir.path().join("dot.md");
        {
            use std::io::Write;
            fs::File::create(&dot_path)
                .unwrap()
                .write_all(b"---\ntitle: Dot Note\n...\n\nBody.\n")
                .unwrap();
        }
        let aliases = add_alias_to_note_file(&paths, &dot_path, "yes").unwrap();
        assert_eq!(aliases, vec!["yes"]);
        let updated = fs::read_to_string(&dot_path).unwrap();
        assert!(updated.contains("aliases: [\"yes\"]"));
        assert!(updated.contains("\n...\n"));

        let sealed_path = dir.path().join("sealed.md");
        {
            use std::io::Write;
            fs::File::create(&sealed_path)
                .unwrap()
                .write_all(b"---\ntitle: Sealed\nsealed: true\n...\n\nBody.\n")
                .unwrap();
        }
        let err = add_alias_to_note_file(&paths, &sealed_path, "Alias").unwrap_err();
        assert!(matches!(err, CoreError::Conflict(_)));
    }

    #[test]
    fn link_unlinked_handles_utf8_inline_code_and_unicode_boundaries() {
        let dir = tempfile::tempdir().unwrap();
        let sub = MarkdownSubstrate::new(NotebookPaths::new(dir.path().to_path_buf()));
        let rec = sub
            .capture(&CaptureRequest::raw(
                "- Check `café 🚀` and “Rust” plus AI notes",
            ))
            .unwrap();

        let hit = UnlinkedHit {
            docid: rec.docid.clone(),
            path: rec.filepath.clone(),
            source_label: "today".into(),
            line: rec.line_start,
            line_text: rec.note_text.clone(),
            matched_term: "Rust".into(),
        };
        link_unlinked_reference(&sub, &sub, &hit, "Rust").unwrap();
        let content = fs::read_to_string(&rec.filepath).unwrap();
        assert!(content.contains("`café 🚀` and “[[Rust]]” plus AI notes"));

        assert!(find_whole_word_range("éRust", "Rust").is_none());
        assert_eq!(find_whole_word_range("AI tools", "AI"), Some((0, 2)));
        assert_eq!(find_whole_word_range("ai tools", "AI"), None);
    }

    #[test]
    fn extract_urls_skips_code_and_balances_parens() {
        let text = "See `https://ignored.example` and https://en.wikipedia.org/wiki/Rust_(programming_language) and (https://example.com/a(b)).\n```\nhttps://fenced.example\n```\n[Wiki](https://en.wikipedia.org/wiki/C_(programming_language))";
        let urls = extract_urls(text);
        assert_eq!(
            urls,
            vec![
                (
                    "https://en.wikipedia.org/wiki/C_(programming_language)".to_string(),
                    Some("Wiki".to_string())
                ),
                (
                    "https://en.wikipedia.org/wiki/Rust_(programming_language)".to_string(),
                    None
                ),
                ("https://example.com/a(b)".to_string(), None),
            ]
        );
    }

    #[test]
    fn promote_block_sanitizes_title_preserves_checkbox_and_rolls_back_on_conflict() {
        let dir = tempfile::tempdir().unwrap();
        let sub = MarkdownSubstrate::new(NotebookPaths::new(dir.path().to_path_buf()));
        let rec = sub
            .capture(&CaptureRequest::raw(
                "- [ ] Design | Auth ]] flow ^a1b2c3d4e5f60718\n  - detail line",
            ))
            .unwrap();

        let receipt = promote_block(&sub, &sub, &rec.docid, None).unwrap();
        assert!(!receipt.title.contains('|'));
        assert!(!receipt.title.contains("]]"));
        assert!(!receipt.title.contains("[ ]"));
        assert!(!receipt.title.contains('^'));
        let daily = fs::read_to_string(&rec.filepath).unwrap();
        assert!(daily.contains(&format!("- [ ] [[{}]] ^a1b2c3d4e5f60718", receipt.title)));

        // CAS conflict on ReplaceEntry removes the newly created note file.
        struct StaleReader(PathBuf, String);
        impl ReadPort for StaleReader {
            fn read(&self, _req: &ReadRequest) -> Result<blink_core::ReadResult, CoreError> {
                Ok(blink_core::ReadResult {
                    docid: Some(self.1.clone()),
                    path: self.0.clone(),
                    rel_path: "2026-12-05.md".into(),
                    stable_id: None,
                    rev: "0".repeat(64),
                    line_start: 1,
                    line_end: 1,
                    body: "- stale content that does not match disk".into(),
                })
            }
            fn list_files(&self, _days: Option<u32>) -> Result<Vec<PathBuf>, CoreError> {
                Ok(vec![])
            }
        }

        let rec2 = sub
            .capture(&CaptureRequest::raw("- Live entry on disk"))
            .unwrap();
        let notes_dir = sub.paths().notes_dir();
        let count_before = fs::read_dir(&notes_dir).unwrap().count();
        let stale = StaleReader(rec2.filepath.clone(), rec2.docid.clone());
        let err = promote_block(&stale, &sub, &rec2.docid, Some("Orphan Cleanup")).unwrap_err();
        assert!(matches!(err, CoreError::Conflict(_)));
        let count_after = fs::read_dir(&notes_dir).unwrap().count();
        assert_eq!(count_before, count_after);
    }

    #[cfg(not(feature = "sqlite-index"))]
    #[test]
    fn unlinked_references_allows_uppercase_acronyms() {
        let dir = tempfile::tempdir().unwrap();
        let sub = MarkdownSubstrate::new(NotebookPaths::new(dir.path().to_path_buf()));
        sub.capture(&CaptureRequest::raw("- Using AI tools in IT today"))
            .unwrap();
        sub.capture(&CaptureRequest::raw("- Lowercase it should not match"))
            .unwrap();

        let ai_hits = unlinked_references_markdown(&sub, "AI", &[], None, 10).unwrap();
        assert_eq!(ai_hits.len(), 1);
        let it_hits = unlinked_references_markdown(&sub, "IT", &[], None, 10).unwrap();
        assert_eq!(it_hits.len(), 1);
    }
}
