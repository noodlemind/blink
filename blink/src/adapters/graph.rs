use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use blink_core::markdown::{
    extract_links, extract_title, file_date, leading_spaces, normalize_node_key,
    note_stem_title, parse_blocks, parse_entries, parse_frontmatter, strip_bullet_prefix,
    strip_inline_code,
};
#[cfg(not(feature = "sqlite-index"))]
use blink_core::markdown::{is_zettel_content, unwrap_node_target};
use blink_core::{CoreError, LinkKind, MutatePort, Mutation, ReadPort, ReadRequest};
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
        let line_map: HashMap<u32, &str> = blocks.iter().map(|b| (b.line, b.text.as_str())).collect();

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
    if title.trim().chars().count() >= 3 {
        terms.push(title.trim().to_string());
    }
    for a in aliases {
        if a.trim().chars().count() >= 3 {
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
        let blocks = parse_blocks(&content, &file);
        let mut in_fence = false;
        for (idx, line) in content.lines().enumerate() {
            if line.trim_start().starts_with("```") {
                in_fence = !in_fence;
                continue;
            }
            if in_fence || line.trim_start().starts_with('#') {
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
fn line_is_unlinked_match(line: &str, term: &str, canonical: &str, aliases: &[String]) -> bool {
    let cleaned = strip_inline_code(line);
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

/// Add `alias` to a Zettel Markdown note's YAML frontmatter atomically, avoiding duplicates.
pub fn add_alias_to_note_file(path: &Path, alias: &str) -> io::Result<Vec<String>> {
    let clean = alias.trim();
    if clean.is_empty() || clean.contains('\n') || clean.contains('\r') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "alias cannot be empty or multiline",
        ));
    }
    let raw = fs::read_to_string(path)?;
    let (mut fm, body_start_idx) = parse_frontmatter(&raw);
    let canonical_title = fm.title.clone().unwrap_or_else(|| note_stem_title(path));
    let clean_norm = normalize_node_key(clean);
    if normalize_node_key(&canonical_title) == clean_norm
        || fm
            .aliases
            .iter()
            .any(|existing| normalize_node_key(existing) == clean_norm)
    {
        return Ok(fm.aliases);
    }
    fm.aliases.push(clean.to_string());

    let newline = if raw.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out = String::new();
    out.push_str("---");
    out.push_str(newline);
    if let Some(id) = fm.id {
        out.push_str(&format!("id: {id}{newline}"));
    }
    out.push_str(&format!(
        "title: {}{newline}",
        yaml_scalar(&canonical_title)
    ));
    if let Some(created) = fm.created {
        out.push_str(&format!("created: {created}{newline}"));
    }
    if !fm.aliases.is_empty() {
        let items: Vec<String> = fm.aliases.iter().map(|a| yaml_scalar(a)).collect();
        out.push_str(&format!("aliases: [{}]{newline}", items.join(", ")));
    }
    if !fm.tags.is_empty() {
        let items: Vec<String> = fm.tags.iter().map(|t| yaml_scalar(t)).collect();
        out.push_str(&format!("tags: [{}]{newline}", items.join(", ")));
    }
    out.push_str("---");
    out.push_str(newline);

    let body_lines: Vec<&str> = raw.lines().skip(body_start_idx).collect();
    if !body_lines.is_empty() {
        out.push_str(&body_lines.join(newline));
        if raw.ends_with('\n') {
            out.push_str(newline);
        }
    }

    let parent = path.parent().ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "note path has no parent directory")
    })?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    tmp.write_all(out.as_bytes())?;
    tmp.as_file().sync_all()?;
    tmp.persist(path).map_err(|e| e.error)?;

    Ok(fm.aliases)
}

fn yaml_scalar(raw: &str) -> String {
    let needs_quotes = raw.is_empty()
        || raw.contains(':')
        || raw.contains('#')
        || raw.contains('"')
        || raw.contains('\'')
        || raw.contains('[')
        || raw.contains(']')
        || raw.contains(',')
        || raw.starts_with(' ')
        || raw.ends_with(' ');
    if needs_quotes {
        format!("\"{}\"", raw.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        raw.to_string()
    }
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

/// Extract `[label](https?://...)` and bare `https?://...` URLs from a line of text.
pub fn extract_urls(text: &str) -> Vec<(String, Option<String>)> {
    let mut out = Vec::new();
    let mut masked = text.to_string();

    // Pass 1: Markdown links `[label](https?://...)`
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
        let Some(rel_close) = masked[url_start..].find(')') else {
            break;
        };
        let close = url_start + rel_close;
        let label = text[open + 1..mid].trim();
        let url = text[url_start..close].trim();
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

    // Pass 2: bare `https://` / `http://` URLs in remaining text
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
        let trimmed = raw.trim_end_matches(['.', ',', ';', ')', ']', '!']);
        if !trimmed.is_empty() && !out.iter().any(|(u, _)| u == trimmed) {
            out.push((trimmed.to_string(), None));
        }
        idx = abs_end;
    }

    out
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
        let entries = parse_entries(&read.body, &file);
        let blocks = parse_blocks(&read.body, &file);
        let line_map: HashMap<u32, &str> =
            blocks.iter().map(|b| (b.line, b.text.as_str())).collect();

        for block in &blocks {
            let urls = extract_urls(&block.text);
            if urls.is_empty() {
                continue;
            }
            let parent_text = block
                .parent_line
                .and_then(|pl| line_map.get(&pl).copied())
                .map(extract_title)
                .unwrap_or_default();
            let entry_title = entries
                .iter()
                .find(|e| e.docid == block.docid)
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

/// Atomically convert an unlinked reference into an explicit `[[wikilink]]` via CAS `ReplaceLine`.
pub fn link_unlinked_reference(
    reader: &dyn ReadPort,
    mutator: &dyn MutatePort,
    hit: &UnlinkedHit,
    canonical_title: &str,
) -> Result<PathBuf, CoreError> {
    let line_res = reader.read(&ReadRequest::line_range(&hit.path, hit.line, hit.line, 0))?;
    let original = line_res.body;
    let masked = strip_inline_code(&original);
    let Some((start, end)) = find_whole_word_range(&masked, &hit.matched_term) else {
        return Err(CoreError::Conflict(
            "matched phrase no longer present on line".into(),
        ));
    };

    let matched_slice = &original[start..end];
    let replacement_link = if normalize_node_key(matched_slice) == normalize_node_key(canonical_title) {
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
    let cleaned_root = extract_title(first_line);

    let title = title_override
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

    // Preserve any leading HH:MM timestamp on the daily bullet when linking back.
    let no_bullet = strip_bullet_prefix(first_line.trim_start()).unwrap_or(first_line.trim());
    let daily_replacement = if let Some(hhmm) = extract_hhmm_prefix(no_bullet) {
        format!("- {hhmm} [[{title}]]")
    } else {
        format!("- [[{title}]]")
    };

    mutator.mutate(&Mutation::ReplaceEntry {
        docid: resolved_id,
        expected_body: res.body,
        new_body: daily_replacement,
    })?;

    Ok(PromoteReceipt {
        title,
        note_path: created.path,
        source_path: res.path,
        note_docid: created.new_docid,
    })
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
    let h_lower = haystack.to_ascii_lowercase();
    let n_lower = needle.trim().to_ascii_lowercase();
    if n_lower.is_empty() || h_lower.len() != haystack.len() {
        return None;
    }
    let bytes = h_lower.as_bytes();
    let mut start = 0usize;
    while let Some(rel) = h_lower[start..].find(&n_lower) {
        let abs = start + rel;
        let end = abs + n_lower.len();
        let left_ok = abs == 0 || !(bytes[abs - 1].is_ascii_alphanumeric() || bytes[abs - 1] == b'_');
        let right_ok = end == bytes.len() || !(bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_');
        if left_ok && right_ok {
            return Some((abs, end));
        }
        start = abs + 1;
    }
    None
}

// Re-export helpers so dead-code warnings don't fire across feature splits.
#[allow(dead_code)]
fn _keep_imports_used() {
    let _ = (file_date, leading_spaces, parse_blocks, parse_frontmatter, note_stem_title);
}
