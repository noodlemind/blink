use std::collections::HashMap;
use std::fmt::Write as _;

use yaml_rust2::parser::{Event, EventReceiver, Parser};
use yaml_rust2::scanner::TScalarStyle;

use crate::error::CoreError;
use crate::trace::push_json_escaped;

/// Dynamic YAML value tree preserving arbitrary Obsidian / agent-harness frontmatter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum YamlValue {
    Null,
    Bool(bool),
    Int(i64),
    Float(String),
    String(String),
    Seq(Vec<YamlValue>),
    Map(Vec<(String, YamlValue)>),
}

impl YamlValue {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) | Self::Float(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_scalar_string(&self) -> Option<String> {
        match self {
            Self::Null => None,
            Self::Bool(b) => Some(b.to_string()),
            Self::Int(n) => Some(n.to_string()),
            Self::Float(s) | Self::String(s) => Some(s.clone()),
            Self::Seq(_) | Self::Map(_) => None,
        }
    }

    /// Obsidian-compatible property type tag.
    pub fn value_type_str(&self) -> &'static str {
        match self {
            Self::Null => "null",
            Self::Bool(_) => "bool",
            Self::Int(_) | Self::Float(_) => "number",
            Self::String(s) => {
                if looks_like_iso_date(s) {
                    "date"
                } else {
                    "text"
                }
            }
            Self::Seq(_) => "list",
            Self::Map(_) => "map",
        }
    }

    /// Extract scalar strings (either a single scalar or flattened top-level list items).
    pub fn scalar_strings(&self) -> Vec<(String, &'static str)> {
        match self {
            Self::Null => Vec::new(),
            Self::Bool(b) => vec![(b.to_string(), "bool")],
            Self::Int(n) => vec![(n.to_string(), "number")],
            Self::Float(s) => vec![(s.clone(), "number")],
            Self::String(s) => vec![(s.clone(), self.value_type_str())],
            Self::Seq(items) => items
                .iter()
                .filter_map(|item| item.as_scalar_string().map(|s| (s, item.value_type_str())))
                .collect(),
            Self::Map(_) => Vec::new(),
        }
    }

    pub fn to_json_string(&self) -> String {
        let mut out = String::new();
        self.write_json(&mut out);
        out
    }

    fn write_json(&self, out: &mut String) {
        match self {
            Self::Null => out.push_str("null"),
            Self::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Self::Int(n) => {
                let _ = write!(out, "{n}");
            }
            Self::Float(s) => {
                if is_valid_json_number(s) && s.parse::<f64>().is_ok_and(|f| f.is_finite()) {
                    out.push_str(s);
                } else if let Ok(f) = s.parse::<f64>() {
                    if f.is_finite() {
                        let formatted = format!("{f}");
                        if formatted.contains('.')
                            || formatted.contains('e')
                            || formatted.contains('E')
                        {
                            out.push_str(&formatted);
                        } else {
                            let _ = write!(out, "{formatted}.0");
                        }
                    } else {
                        push_json_escaped(out, s);
                    }
                } else {
                    push_json_escaped(out, s);
                }
            }
            Self::String(s) => push_json_escaped(out, s),
            Self::Seq(items) => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    item.write_json(out);
                }
                out.push(']');
            }
            Self::Map(entries) => {
                out.push('{');
                for (i, (k, v)) in entries.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    push_json_escaped(out, k);
                    out.push(':');
                    v.write_json(out);
                }
                out.push('}');
            }
        }
    }
}

/// Parsed YAML frontmatter header from a Markdown file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedFrontmatter {
    pub raw: String,
    pub body_start_line: usize,
    pub entries: Vec<(String, YamlValue)>,
}

impl ParsedFrontmatter {
    pub fn get(&self, key: &str) -> Option<&YamlValue> {
        self.entries.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    pub fn id(&self) -> Option<String> {
        self.get("id")
            .and_then(|v| v.as_scalar_string())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }

    pub fn title(&self) -> Option<String> {
        self.get("title").and_then(|v| v.as_scalar_string())
    }

    pub fn created(&self) -> Option<String> {
        self.get("created").and_then(|v| v.as_scalar_string())
    }

    pub fn aliases(&self) -> Vec<String> {
        string_list_field(self.get("aliases"))
    }

    pub fn tags(&self) -> Vec<String> {
        string_list_field(self.get("tags"))
    }

    pub fn to_json_string(&self) -> String {
        YamlValue::Map(self.entries.clone()).to_json_string()
    }

    /// Flattened `key: value` lines for top-level scalars and list items (used by FTS5).
    pub fn to_fts_text(&self) -> String {
        let mut lines = Vec::new();
        for (key, val) in &self.entries {
            let items = val.scalar_strings();
            if !items.is_empty() {
                let joined: Vec<&str> = items.iter().map(|(s, _)| s.as_str()).collect();
                lines.push(format!("{key}: {}", joined.join(" ")));
            }
        }
        lines.join("\n")
    }
}

fn string_list_field(val: Option<&YamlValue>) -> Vec<String> {
    let Some(val) = val else {
        return Vec::new();
    };
    match val {
        YamlValue::Seq(items) => items
            .iter()
            .filter_map(|v| v.as_scalar_string())
            .filter(|s| !s.is_empty())
            .collect(),
        other => other
            .as_scalar_string()
            .filter(|s| !s.is_empty())
            .into_iter()
            .collect(),
    }
}

/// Property mutation operation for byte-preserving frontmatter edits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PropOp {
    Set { key: String, value: YamlValue },
    AddToList { key: String, values: Vec<YamlValue> },
    RemoveFromList { key: String, values: Vec<YamlValue> },
    Unset { key: String },
}

/// Split leading byte-0 frontmatter fences (`---`) from body.
/// Allows an optional leading UTF-8 BOM and trailing spaces/tabs on fence lines.
/// Returns `Some((raw_yaml, after_close_byte_offset, body_start_line_0_based))`.
pub fn split_frontmatter_span(content: &str) -> Option<(&str, usize, usize)> {
    let base = if content.starts_with('\u{FEFF}') {
        '\u{FEFF}'.len_utf8()
    } else {
        0
    };
    let rest = &content[base..];
    let first_line_end = rest.find('\n').map_or(rest.len(), |idx| idx + 1);
    let first_line = &rest[..first_line_end];
    if !is_yaml_fence_line(first_line) {
        return None;
    }
    let after_open = base + first_line_end;

    let mut pos = after_open;
    for (line_idx, raw_line) in (1usize..).zip(content[after_open..].split_inclusive('\n')) {
        if is_yaml_fence_line(raw_line) {
            let raw_yaml = &content[after_open..pos];
            let body_offset = pos + raw_line.len();
            return Some((raw_yaml, body_offset, line_idx + 1));
        }
        pos += raw_line.len();
    }

    None
}

fn is_yaml_fence_line(raw_line: &str) -> bool {
    let line_no_lf = raw_line.strip_suffix('\n').unwrap_or(raw_line);
    let line_clean = line_no_lf.strip_suffix('\r').unwrap_or(line_no_lf);
    if let Some(after) = line_clean.strip_prefix("---") {
        after.bytes().all(|b| matches!(b, b' ' | b'\t'))
    } else {
        false
    }
}

/// Parse leading YAML frontmatter into an arbitrary `ParsedFrontmatter` tree.
/// Malformed YAML degrades safely to an empty `entries` map while preserving `body_start_line`.
pub fn parse_yaml_frontmatter(content: &str) -> ParsedFrontmatter {
    let Some((raw, _, body_start_line)) = split_frontmatter_span(content) else {
        return ParsedFrontmatter::default();
    };
    let entries = parse_yaml_mapping(raw).unwrap_or_default();
    ParsedFrontmatter {
        raw: raw.to_string(),
        body_start_line,
        entries,
    }
}

/// Strict YAML frontmatter parse used for write/amend validation.
pub fn parse_yaml_frontmatter_strict(content: &str) -> Result<ParsedFrontmatter, CoreError> {
    let Some((raw, _, body_start_line)) = split_frontmatter_span(content) else {
        return Ok(ParsedFrontmatter::default());
    };
    let entries = parse_yaml_mapping(raw)?;
    Ok(ParsedFrontmatter {
        raw: raw.to_string(),
        body_start_line,
        entries,
    })
}

const MAX_YAML_NODES: usize = 16_384;

fn parse_yaml_mapping(raw: &str) -> Result<Vec<(String, YamlValue)>, CoreError> {
    if raw.trim().is_empty() {
        return Ok(Vec::new());
    }
    let mut builder = YamlTreeBuilder::default();
    let mut parser = Parser::new_from_str(raw);
    parser
        .load(&mut builder, true)
        .map_err(|err| CoreError::InvalidInput(format!("invalid YAML frontmatter: {err}")))?;

    if builder.multi_doc {
        return Err(CoreError::InvalidInput(
            "multi-document YAML frontmatter is not allowed".into(),
        ));
    }
    if builder.too_large {
        return Err(CoreError::InvalidInput(
            "YAML frontmatter exceeds maximum node limit".into(),
        ));
    }
    if builder.non_scalar_key {
        return Err(CoreError::InvalidInput(
            "YAML frontmatter keys must be scalars".into(),
        ));
    }

    match builder.root.unwrap_or(YamlValue::Null) {
        YamlValue::Null => Ok(Vec::new()),
        YamlValue::Map(entries) => Ok(entries),
        _ => Err(CoreError::InvalidInput(
            "YAML frontmatter root must be a mapping".into(),
        )),
    }
}

enum ContainerFrame {
    Seq {
        items: Vec<YamlValue>,
        anchor: usize,
    },
    Map {
        entries: Vec<(String, YamlValue)>,
        pending_key: Option<String>,
        anchor: usize,
    },
}

#[derive(Default)]
struct YamlTreeBuilder {
    stack: Vec<ContainerFrame>,
    anchors: HashMap<usize, YamlValue>,
    root: Option<YamlValue>,
    doc_count: usize,
    node_count: usize,
    multi_doc: bool,
    too_large: bool,
    non_scalar_key: bool,
}

impl YamlTreeBuilder {
    fn bump_nodes(&mut self, delta: usize) -> bool {
        self.node_count = self.node_count.saturating_add(delta);
        if self.node_count > MAX_YAML_NODES {
            self.too_large = true;
            false
        } else {
            true
        }
    }

    fn record_anchor(&mut self, anchor: usize, val: &YamlValue) {
        if anchor > 0 {
            self.anchors.insert(anchor, val.clone());
        }
    }

    fn attach_value(&mut self, val: YamlValue) {
        match self.stack.last_mut() {
            Some(ContainerFrame::Seq { items, .. }) => items.push(val),
            Some(ContainerFrame::Map {
                entries,
                pending_key,
                ..
            }) => {
                if let Some(key) = pending_key.take() {
                    if let Some(pos) = entries.iter().position(|(k, _)| k == &key) {
                        entries[pos].1 = val;
                    } else {
                        entries.push((key, val));
                    }
                } else {
                    self.non_scalar_key = true;
                }
            }
            None => {
                if self.root.is_none() {
                    self.root = Some(val);
                }
            }
        }
    }
}

impl EventReceiver for YamlTreeBuilder {
    fn on_event(&mut self, ev: Event) {
        if self.multi_doc || self.too_large || self.non_scalar_key {
            return;
        }
        match ev {
            Event::Nothing | Event::StreamStart | Event::StreamEnd | Event::DocumentEnd => {}
            Event::DocumentStart => {
                self.doc_count += 1;
                if self.doc_count > 1 {
                    self.multi_doc = true;
                }
            }
            Event::SequenceStart(anchor, _tag) => {
                if self.bump_nodes(1) {
                    self.stack.push(ContainerFrame::Seq {
                        items: Vec::new(),
                        anchor,
                    });
                }
            }
            Event::SequenceEnd => {
                if let Some(ContainerFrame::Seq { items, anchor }) = self.stack.pop() {
                    let val = YamlValue::Seq(items);
                    self.record_anchor(anchor, &val);
                    self.attach_value(val);
                }
            }
            Event::MappingStart(anchor, _tag) => {
                if self.bump_nodes(1) {
                    self.stack.push(ContainerFrame::Map {
                        entries: Vec::new(),
                        pending_key: None,
                        anchor,
                    });
                }
            }
            Event::MappingEnd => {
                if let Some(ContainerFrame::Map {
                    entries,
                    pending_key: _,
                    anchor,
                }) = self.stack.pop()
                {
                    let val = YamlValue::Map(entries);
                    self.record_anchor(anchor, &val);
                    self.attach_value(val);
                }
            }
            Event::Scalar(v, style, anchor, tag) => {
                if !self.bump_nodes(1) {
                    return;
                }
                if let Some(ContainerFrame::Map { pending_key, .. }) = self.stack.last_mut() {
                    if pending_key.is_none() {
                        if anchor > 0 {
                            self.anchors.insert(anchor, YamlValue::String(v.clone()));
                        }
                        *pending_key = Some(v);
                        return;
                    }
                }
                let val = classify_scalar(v, style, tag.as_ref());
                self.record_anchor(anchor, &val);
                self.attach_value(val);
            }
            Event::Alias(anchor) => {
                let val = self
                    .anchors
                    .get(&anchor)
                    .cloned()
                    .unwrap_or(YamlValue::Null);
                if matches!(
                    self.stack.last(),
                    Some(ContainerFrame::Map {
                        pending_key: None,
                        ..
                    })
                ) {
                    let key_opt = if let Some(key_str) = val.as_scalar_string() {
                        Some(key_str)
                    } else if matches!(val, YamlValue::Null) {
                        Some("null".to_string())
                    } else {
                        None
                    };
                    if let Some(key_str) = key_opt {
                        if self.bump_nodes(1) {
                            if let Some(ContainerFrame::Map { pending_key, .. }) =
                                self.stack.last_mut()
                            {
                                *pending_key = Some(key_str);
                            }
                        }
                    } else {
                        self.non_scalar_key = true;
                    }
                    return;
                }
                let cost = count_yaml_nodes(&val);
                if self.bump_nodes(cost) {
                    self.attach_value(val);
                }
            }
        }
    }
}

fn count_yaml_nodes(val: &YamlValue) -> usize {
    match val {
        YamlValue::Seq(items) => 1 + items.iter().map(count_yaml_nodes).sum::<usize>(),
        YamlValue::Map(entries) => {
            1 + entries
                .iter()
                .map(|(_, v)| count_yaml_nodes(v))
                .sum::<usize>()
        }
        _ => 1,
    }
}

fn classify_scalar(
    raw: String,
    style: TScalarStyle,
    tag: Option<&yaml_rust2::parser::Tag>,
) -> YamlValue {
    if style != TScalarStyle::Plain || tag.is_some_and(|t| t.suffix == "str") {
        return YamlValue::String(raw);
    }
    match raw.as_str() {
        "" | "~" | "null" | "Null" | "NULL" => YamlValue::Null,
        "true" | "True" | "TRUE" => YamlValue::Bool(true),
        "false" | "False" | "FALSE" => YamlValue::Bool(false),
        s => {
            if let Ok(n) = s.parse::<i64>() {
                // Only canonical base-10 integer spellings become Int so `0123`, `0x10`, `0o17`, `+123` preserve exact spelling.
                if n.to_string() == s {
                    return YamlValue::Int(n);
                }
                return YamlValue::String(raw);
            }
            if looks_like_canonical_float(s) && s.parse::<f64>().is_ok_and(f64::is_finite) {
                return YamlValue::Float(raw);
            }
            YamlValue::String(raw)
        }
    }
}

fn looks_like_canonical_float(s: &str) -> bool {
    let unsigned = s.strip_prefix(['+', '-']).unwrap_or(s);
    if unsigned.starts_with('0')
        && unsigned
            .as_bytes()
            .get(1)
            .is_some_and(|b| b.is_ascii_digit())
    {
        return false;
    }
    s.contains('.') || s.contains('e') || s.contains('E')
}

/// Encode a YAML scalar safely (double-quoting any ambiguous/special strings, wikilinks, keywords,
/// control characters, or numeric-looking strings).
pub fn encode_yaml_scalar(val: &YamlValue) -> String {
    match val {
        YamlValue::Null => "null".to_string(),
        YamlValue::Bool(b) => if *b { "true" } else { "false" }.to_string(),
        YamlValue::Int(n) => n.to_string(),
        YamlValue::Float(s) => {
            if s.parse::<f64>().is_ok_and(f64::is_finite) {
                s.clone()
            } else {
                encode_yaml_str(s)
            }
        }
        YamlValue::String(s) => encode_yaml_str(s),
        YamlValue::Seq(_) | YamlValue::Map(_) => encode_yaml_str(&val.to_json_string()),
    }
}

fn encode_yaml_str(s: &str) -> String {
    if !needs_yaml_quoting(s) {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len() + 4);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn needs_yaml_quoting(s: &str) -> bool {
    if s.is_empty() || s != s.trim() {
        return true;
    }
    if s == "---" || s == "..." || s == "~" || s == "<<" {
        return true;
    }
    let lower = s.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "true"
            | "false"
            | "yes"
            | "no"
            | "on"
            | "off"
            | "y"
            | "n"
            | "null"
            | "nan"
            | ".nan"
            | "inf"
            | "+inf"
            | "-inf"
            | ".inf"
            | "+.inf"
            | "-.inf"
    ) {
        return true;
    }
    let unsigned = lower.strip_prefix(['+', '-']).unwrap_or(&lower);
    if unsigned.starts_with("0x")
        || unsigned.starts_with("0o")
        || unsigned.starts_with("0b")
        || (unsigned.len() > 1
            && unsigned.starts_with('0')
            && unsigned.bytes().all(|b| b.is_ascii_digit()))
    {
        return true;
    }
    if s.parse::<i64>().is_ok() || s.parse::<f64>().is_ok() {
        return true;
    }
    if let Some(first) = s.chars().next() {
        if matches!(
            first,
            '-' | '?'
                | ':'
                | '['
                | ']'
                | '{'
                | '}'
                | '#'
                | '&'
                | '*'
                | '!'
                | '|'
                | '>'
                | '\''
                | '"'
                | '%'
                | '@'
                | '`'
                | ','
        ) {
            return true;
        }
    }
    s.chars().any(|c| {
        c.is_control()
            || matches!(
                c,
                ':' | '#' | '[' | ']' | '{' | '}' | ',' | '"' | '\'' | '\\' | '\n' | '\r' | '\t'
            )
    })
}

/// Format `key: <value>` lines (supports scalars, lists, and maps).
pub fn format_yaml_property_lines(key: &str, val: &YamlValue) -> Vec<String> {
    let encoded_key = encode_yaml_key(key);
    match val {
        YamlValue::Seq(items) => {
            if items.is_empty() {
                return vec![format!("{encoded_key}: []")];
            }
            let mut lines = vec![format!("{encoded_key}:")];
            for item in items {
                append_yaml_seq_item(item, 2, &mut lines);
            }
            lines
        }
        YamlValue::Map(entries) => {
            if entries.is_empty() {
                return vec![format!("{encoded_key}: {{}}")];
            }
            let mut lines = vec![format!("{encoded_key}:")];
            for (k, v) in entries {
                append_yaml_map_entry(k, v, 2, &mut lines);
            }
            lines
        }
        scalar => vec![format!("{encoded_key}: {}", encode_yaml_scalar(scalar))],
    }
}

fn append_yaml_seq_item(val: &YamlValue, indent: usize, out: &mut Vec<String>) {
    let pad = " ".repeat(indent);
    match val {
        YamlValue::Seq(items) => {
            if items.is_empty() {
                out.push(format!("{pad}- []"));
            } else {
                out.push(format!("{pad}-"));
                for item in items {
                    append_yaml_seq_item(item, indent + 2, out);
                }
            }
        }
        YamlValue::Map(entries) => {
            if entries.is_empty() {
                out.push(format!("{pad}- {{}}"));
            } else {
                let (first_k, first_v) = &entries[0];
                match first_v {
                    YamlValue::Seq(sub) if sub.is_empty() => {
                        out.push(format!("{pad}- {}: []", encode_yaml_key(first_k)));
                    }
                    YamlValue::Map(sub) if sub.is_empty() => {
                        out.push(format!("{pad}- {}: {{}}", encode_yaml_key(first_k)));
                    }
                    YamlValue::Seq(_) | YamlValue::Map(_) => {
                        out.push(format!("{pad}- {}:", encode_yaml_key(first_k)));
                        append_nested_value(first_v, indent + 4, out);
                    }
                    scalar => {
                        out.push(format!(
                            "{pad}- {}: {}",
                            encode_yaml_key(first_k),
                            encode_yaml_scalar(scalar)
                        ));
                    }
                }
                for (k, v) in &entries[1..] {
                    append_yaml_map_entry(k, v, indent + 2, out);
                }
            }
        }
        scalar => out.push(format!("{pad}- {}", encode_yaml_scalar(scalar))),
    }
}

fn append_yaml_map_entry(key: &str, val: &YamlValue, indent: usize, out: &mut Vec<String>) {
    let pad = " ".repeat(indent);
    let encoded_key = encode_yaml_key(key);
    match val {
        YamlValue::Seq(items) => {
            if items.is_empty() {
                out.push(format!("{pad}{encoded_key}: []"));
            } else {
                out.push(format!("{pad}{encoded_key}:"));
                for item in items {
                    append_yaml_seq_item(item, indent + 2, out);
                }
            }
        }
        YamlValue::Map(entries) => {
            if entries.is_empty() {
                out.push(format!("{pad}{encoded_key}: {{}}"));
            } else {
                out.push(format!("{pad}{encoded_key}:"));
                for (k, v) in entries {
                    append_yaml_map_entry(k, v, indent + 2, out);
                }
            }
        }
        scalar => out.push(format!(
            "{pad}{encoded_key}: {}",
            encode_yaml_scalar(scalar)
        )),
    }
}

fn append_nested_value(val: &YamlValue, indent: usize, out: &mut Vec<String>) {
    match val {
        YamlValue::Seq(items) => {
            for item in items {
                append_yaml_seq_item(item, indent, out);
            }
        }
        YamlValue::Map(entries) => {
            for (k, v) in entries {
                append_yaml_map_entry(k, v, indent, out);
            }
        }
        _ => {}
    }
}

fn encode_yaml_key(key: &str) -> String {
    if !needs_yaml_quoting(key) {
        key.to_string()
    } else {
        encode_yaml_str(key)
    }
}

fn validate_prop_key(key: &str) -> Result<(), CoreError> {
    if key.is_empty()
        || key != key.trim()
        || key.contains(['\n', '\r', '\t', ':', '#', ' '])
        || key.chars().any(char::is_control)
        || key == "---"
        || key == "..."
    {
        return Err(CoreError::InvalidInput(format!(
            "invalid frontmatter property key: {key:?}"
        )));
    }
    Ok(())
}

/// Apply property operations to a Markdown document while preserving untouched keys,
/// nested structures, comments, line endings, and exact body bytes.
pub fn patch_frontmatter(content: &str, ops: &[PropOp]) -> Result<String, CoreError> {
    if ops.is_empty() {
        return Ok(content.to_string());
    }
    for op in ops {
        let key = match op {
            PropOp::Set { key, .. }
            | PropOp::AddToList { key, .. }
            | PropOp::RemoveFromList { key, .. }
            | PropOp::Unset { key } => key,
        };
        validate_prop_key(key)?;
    }

    let has_bom = content.starts_with('\u{FEFF}');
    let Some((raw_yaml, body_offset, _)) = split_frontmatter_span(content) else {
        let nl = if content.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        let mut parsed = ParsedFrontmatter::default();
        let mut lines: Vec<String> = Vec::new();
        for op in ops {
            apply_op_to_lines(&mut lines, &mut parsed, op)?;
        }
        if lines.is_empty() {
            return Ok(content.to_string());
        }
        let body_no_bom = content.strip_prefix('\u{FEFF}').unwrap_or(content);
        let mut out = String::new();
        if has_bom {
            out.push('\u{FEFF}');
        }
        out.push_str("---");
        out.push_str(nl);
        out.push_str(&lines.join(nl));
        out.push_str(nl);
        out.push_str("---");
        out.push_str(nl);
        if !body_no_bom.is_empty()
            && !body_no_bom.starts_with('\n')
            && !body_no_bom.starts_with("\r\n")
        {
            out.push_str(nl);
        }
        out.push_str(body_no_bom);
        return Ok(out);
    };

    let header_slice = &content[..body_offset];
    let nl = if header_slice.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };

    let mut parsed = parse_yaml_frontmatter_strict(content)?;
    let body = &content[body_offset..];

    let mut lines: Vec<String> = if raw_yaml.is_empty() {
        Vec::new()
    } else {
        let trimmed_yaml = raw_yaml
            .strip_suffix("\r\n")
            .or_else(|| raw_yaml.strip_suffix('\n'))
            .unwrap_or(raw_yaml);
        if trimmed_yaml.is_empty() {
            Vec::new()
        } else {
            trimmed_yaml
                .split('\n')
                .map(|l| l.strip_suffix('\r').unwrap_or(l).to_string())
                .collect()
        }
    };

    for op in ops {
        apply_op_to_lines(&mut lines, &mut parsed, op)?;
    }

    let mut out = String::with_capacity(content.len() + 64);
    if has_bom {
        out.push('\u{FEFF}');
    }
    out.push_str("---");
    out.push_str(nl);
    if !lines.is_empty() {
        out.push_str(&lines.join(nl));
        out.push_str(nl);
    }
    out.push_str("---");
    out.push_str(nl);
    out.push_str(body);
    Ok(out)
}

fn apply_op_to_lines(
    lines: &mut Vec<String>,
    parsed: &mut ParsedFrontmatter,
    op: &PropOp,
) -> Result<(), CoreError> {
    match op {
        PropOp::Set { key, value } => {
            let new_lines = format_yaml_property_lines(key, value);
            replace_or_insert_key_span(lines, key, new_lines);
            set_parsed_entry(parsed, key, value.clone());
        }
        PropOp::AddToList { key, values } => {
            let existing = parsed.get(key).cloned();
            let merged = match existing {
                None | Some(YamlValue::Null) => {
                    let mut out = Vec::new();
                    for v in values {
                        if !out.contains(v) {
                            out.push(v.clone());
                        }
                    }
                    YamlValue::Seq(out)
                }
                Some(YamlValue::Seq(mut items)) => {
                    for v in values {
                        if !items.contains(v) {
                            items.push(v.clone());
                        }
                    }
                    YamlValue::Seq(items)
                }
                Some(YamlValue::Map(_)) => {
                    return Err(CoreError::InvalidInput(format!(
                        "cannot append list items to map property `{key}`"
                    )));
                }
                Some(scalar) => {
                    let mut items = vec![scalar];
                    for v in values {
                        if !items.contains(v) {
                            items.push(v.clone());
                        }
                    }
                    YamlValue::Seq(items)
                }
            };
            let new_lines = format_yaml_property_lines(key, &merged);
            replace_or_insert_key_span(lines, key, new_lines);
            set_parsed_entry(parsed, key, merged);
        }
        PropOp::RemoveFromList { key, values } => {
            let existing = parsed.get(key).cloned();
            match existing {
                None | Some(YamlValue::Null) => {}
                Some(YamlValue::Seq(items)) => {
                    let filtered: Vec<YamlValue> = items
                        .into_iter()
                        .filter(|item| !values.contains(item))
                        .collect();
                    let next = YamlValue::Seq(filtered);
                    let new_lines = format_yaml_property_lines(key, &next);
                    replace_or_insert_key_span(lines, key, new_lines);
                    set_parsed_entry(parsed, key, next);
                }
                Some(YamlValue::Map(_)) => {
                    return Err(CoreError::InvalidInput(format!(
                        "cannot remove list items from map property `{key}`"
                    )));
                }
                Some(scalar) => {
                    if values.contains(&scalar) {
                        let next = YamlValue::Seq(Vec::new());
                        let new_lines = format_yaml_property_lines(key, &next);
                        replace_or_insert_key_span(lines, key, new_lines);
                        set_parsed_entry(parsed, key, next);
                    }
                }
            }
        }
        PropOp::Unset { key } => {
            let spans = find_all_key_spans(lines, key);
            for (start, end) in spans.into_iter().rev() {
                lines.drain(start..end);
            }
            parsed.entries.retain(|(k, _)| k != key);
        }
    }
    Ok(())
}

fn set_parsed_entry(parsed: &mut ParsedFrontmatter, key: &str, val: YamlValue) {
    if let Some((_, existing)) = parsed.entries.iter_mut().find(|(k, _)| k == key) {
        *existing = val;
    } else {
        parsed.entries.push((key.to_string(), val));
    }
}

fn replace_or_insert_key_span(lines: &mut Vec<String>, key: &str, new_lines: Vec<String>) {
    let spans = find_all_key_spans(lines, key);
    if spans.is_empty() {
        lines.extend(new_lines);
    } else {
        for &(start, end) in spans[1..].iter().rev() {
            lines.drain(start..end);
        }
        let (first_start, first_end) = spans[0];
        lines.splice(first_start..first_end, new_lines);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum ScalarMode {
    #[default]
    None,
    DoubleQuote,
    SingleQuote,
    BlockScalar {
        min_indent: usize,
    },
}

#[derive(Debug, Default, Clone, Copy)]
struct YamlSpanScanner {
    mode: ScalarMode,
    flow_depth: usize,
}

impl YamlSpanScanner {
    fn scan_value_start(&mut self, rest: &str, line_indent: usize) {
        let s = skip_yaml_properties(rest);
        if s.is_empty() || s.starts_with('#') {
            return;
        }
        if let Some(min_offset) = parse_block_scalar_header(s) {
            self.mode = ScalarMode::BlockScalar {
                min_indent: line_indent + min_offset,
            };
            return;
        }
        if let Some(after_quote) = s.strip_prefix('"') {
            self.mode = ScalarMode::DoubleQuote;
            self.advance_flow_and_quotes(after_quote, false);
        } else if let Some(after_quote) = s.strip_prefix('\'') {
            self.mode = ScalarMode::SingleQuote;
            self.advance_flow_and_quotes(after_quote, false);
        } else if s.starts_with('[') || s.starts_with('{') {
            self.advance_flow_and_quotes(s, true);
        }
    }

    fn scan_indented_or_seq_line(&mut self, line: &str) {
        let line_indent = line.bytes().take_while(|&b| b == b' ').count();
        let trimmed = line.trim_start_matches([' ', '\t']);
        if trimmed.is_empty() || trimmed.starts_with('#') {
            return;
        }
        if trimmed == "-" || trimmed.starts_with("- ") || trimmed.starts_with("-\t") {
            let after_dash = trimmed[1..].trim_start_matches([' ', '\t']);
            if let Some((_, rest)) = parse_mapping_key(after_dash, false) {
                self.scan_value_start(rest, line_indent);
            } else {
                self.scan_value_start(after_dash, line_indent);
            }
            return;
        }
        if line_indent > 0 {
            if let Some((_, rest)) = parse_mapping_key(trimmed, false) {
                self.scan_value_start(rest, line_indent);
            }
        }
    }

    fn advance_in_quote(&mut self, text: &str) {
        self.advance_flow_and_quotes(text, false);
    }

    fn advance_in_flow(&mut self, text: &str) {
        self.advance_flow_and_quotes(text, true);
    }

    fn advance_flow_and_quotes(&mut self, text: &str, start_at_token: bool) {
        let mut rest = text;
        let mut at_token_start = start_at_token;
        loop {
            match self.mode {
                ScalarMode::DoubleQuote => {
                    let mut chars = rest.char_indices();
                    let mut closed_at = None;
                    while let Some((idx, ch)) = chars.next() {
                        if ch == '\\' {
                            let _ = chars.next();
                        } else if ch == '"' {
                            closed_at = Some(idx + 1);
                            break;
                        }
                    }
                    let Some(next_pos) = closed_at else {
                        return;
                    };
                    self.mode = ScalarMode::None;
                    if self.flow_depth == 0 {
                        return;
                    }
                    rest = &rest[next_pos..];
                    at_token_start = false;
                }
                ScalarMode::SingleQuote => {
                    let mut chars = rest.char_indices().peekable();
                    let mut closed_at = None;
                    while let Some((idx, ch)) = chars.next() {
                        if ch == '\'' {
                            if chars.peek().is_some_and(|&(_, next_ch)| next_ch == '\'') {
                                let _ = chars.next();
                            } else {
                                closed_at = Some(idx + 1);
                                break;
                            }
                        }
                    }
                    let Some(next_pos) = closed_at else {
                        return;
                    };
                    self.mode = ScalarMode::None;
                    if self.flow_depth == 0 {
                        return;
                    }
                    rest = &rest[next_pos..];
                    at_token_start = false;
                }
                ScalarMode::None | ScalarMode::BlockScalar { .. } => {}
            }

            let bytes = rest.as_bytes();
            let mut idx = 0usize;
            let mut entered_quote = false;
            while idx < bytes.len() {
                match bytes[idx] {
                    b' ' | b'\t' => {
                        idx += 1;
                    }
                    b'#' => {
                        let prev_ws = idx == 0 || matches!(bytes[idx - 1], b' ' | b'\t');
                        if prev_ws {
                            return;
                        }
                        at_token_start = false;
                        idx += 1;
                    }
                    b'[' | b'{' => {
                        self.flow_depth += 1;
                        at_token_start = true;
                        idx += 1;
                    }
                    b']' | b'}' => {
                        self.flow_depth = self.flow_depth.saturating_sub(1);
                        at_token_start = false;
                        idx += 1;
                        if self.flow_depth == 0 {
                            return;
                        }
                    }
                    b',' => {
                        at_token_start = true;
                        idx += 1;
                    }
                    b':' => {
                        let next_is_sep = bytes.get(idx + 1).is_none_or(|&nb| {
                            matches!(
                                nb,
                                b' ' | b'\t' | b',' | b']' | b'}' | b'"' | b'\'' | b'[' | b'{'
                            )
                        });
                        if next_is_sep {
                            at_token_start = true;
                        }
                        idx += 1;
                    }
                    b'&' | b'!' if at_token_start => {
                        idx += 1;
                        while idx < bytes.len()
                            && !matches!(
                                bytes[idx],
                                b' ' | b'\t' | b'[' | b']' | b'{' | b'}' | b','
                            )
                        {
                            idx += 1;
                        }
                    }
                    b'"' if at_token_start => {
                        self.mode = ScalarMode::DoubleQuote;
                        rest = &rest[idx + 1..];
                        entered_quote = true;
                        break;
                    }
                    b'\'' if at_token_start => {
                        self.mode = ScalarMode::SingleQuote;
                        rest = &rest[idx + 1..];
                        entered_quote = true;
                        break;
                    }
                    _ => {
                        at_token_start = false;
                        let ch_len = rest[idx..].chars().next().map_or(1, char::len_utf8);
                        idx += ch_len;
                    }
                }
            }
            if !entered_quote {
                return;
            }
        }
    }
}

fn skip_yaml_properties(mut s: &str) -> &str {
    loop {
        s = s.trim_start_matches([' ', '\t']);
        if s.starts_with('&') || s.starts_with('!') {
            let len = s[1..]
                .find(|c: char| c.is_whitespace() || matches!(c, '[' | ']' | '{' | '}' | ','))
                .map_or(s.len(), |i| 1 + i);
            s = &s[len..];
        } else {
            return s;
        }
    }
}

fn parse_block_scalar_header(s: &str) -> Option<usize> {
    let mut chars = s.chars();
    let first = chars.next()?;
    if !matches!(first, '|' | '>') {
        return None;
    }
    let mut seen_chomp = false;
    let mut explicit_indent: Option<usize> = None;
    let mut consumed = 1usize;

    for ch in chars {
        if matches!(ch, '+' | '-') && !seen_chomp {
            seen_chomp = true;
            consumed += ch.len_utf8();
        } else if ('1'..='9').contains(&ch) && explicit_indent.is_none() {
            explicit_indent = Some((ch as u8 - b'0') as usize);
            consumed += ch.len_utf8();
        } else {
            break;
        }
    }

    let rest = &s[consumed..];
    if rest.is_empty() {
        return Some(explicit_indent.unwrap_or(1));
    }
    if !rest.starts_with([' ', '\t']) {
        return None;
    }
    let after_ws = rest.trim_start_matches([' ', '\t']);
    if after_ws.is_empty() || after_ws.starts_with('#') {
        Some(explicit_indent.unwrap_or(1))
    } else {
        None
    }
}

fn trim_trailing_blank_lines(lines: &[String], start: usize, mut end: usize) -> usize {
    while end > start + 1 && lines[end - 1].trim().is_empty() {
        end -= 1;
    }
    end
}

fn find_all_key_spans(lines: &[String], target_key: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut active_span_start: Option<usize> = None;
    let mut scanner = YamlSpanScanner::default();

    for (idx, line) in lines.iter().enumerate() {
        if let ScalarMode::BlockScalar { min_indent } = scanner.mode {
            if line.trim().is_empty() {
                continue;
            }
            let indent = line.bytes().take_while(|&b| b == b' ').count();
            if indent >= min_indent {
                continue;
            }
            scanner.mode = ScalarMode::None;
        }

        if matches!(
            scanner.mode,
            ScalarMode::DoubleQuote | ScalarMode::SingleQuote
        ) {
            scanner.advance_in_quote(line);
            continue;
        }

        if scanner.flow_depth > 0 {
            scanner.advance_in_flow(line);
            continue;
        }

        if let Some((key, rest)) = parse_top_level_key(line) {
            if let Some(start) = active_span_start.take() {
                spans.push((start, trim_trailing_blank_lines(lines, start, idx)));
            }
            if key == target_key {
                active_span_start = Some(idx);
            }
            scanner.scan_value_start(rest, 0);
        } else if active_span_start.is_some() && line.starts_with('#') {
            let next_content = lines[idx + 1..]
                .iter()
                .find(|l| !l.trim().is_empty() && !l.starts_with('#'));
            let continues_block =
                next_content.is_some_and(|next| parse_top_level_key(next).is_none());
            if !continues_block {
                if let Some(start) = active_span_start.take() {
                    spans.push((start, trim_trailing_blank_lines(lines, start, idx)));
                }
            }
        } else {
            scanner.scan_indented_or_seq_line(line);
        }
    }

    if let Some(start) = active_span_start {
        spans.push((start, trim_trailing_blank_lines(lines, start, lines.len())));
    }

    spans
}

fn parse_top_level_key(line: &str) -> Option<(String, &str)> {
    parse_mapping_key(line, true)
}

fn parse_mapping_key(line: &str, require_col0: bool) -> Option<(String, &str)> {
    if require_col0 && (line.starts_with(' ') || line.starts_with('\t')) {
        return None;
    }
    if line.starts_with('#')
        || line == "-"
        || line.starts_with("- ")
        || line.starts_with("-\t")
        || line == "?"
        || line.starts_with("? ")
        || line.starts_with("?\t")
        || line.trim().is_empty()
    {
        return None;
    }
    let bytes = line.as_bytes();
    if bytes[0] == b'"' {
        let (unescaped, end_idx) = parse_double_quoted_key(line)?;
        let after = line[end_idx..].trim_start_matches([' ', '\t']);
        let rest = after.strip_prefix(':')?;
        if !rest.is_empty() && !rest.starts_with([' ', '\t']) {
            return None;
        }
        return Some((unescaped, rest));
    }
    if bytes[0] == b'\'' {
        let (unescaped, end_idx) = parse_single_quoted_key(line)?;
        let after = line[end_idx..].trim_start_matches([' ', '\t']);
        let rest = after.strip_prefix(':')?;
        if !rest.is_empty() && !rest.starts_with([' ', '\t']) {
            return None;
        }
        return Some((unescaped, rest));
    }

    // YAML 1.2 plain mapping key: `:` must be followed by `' '`, `'\t'`, or EOL,
    // and any `#` preceded by whitespace before `:` begins a comment instead.
    let mut colon_idx = None;
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'#' && i > 0 && matches!(bytes[i - 1], b' ' | b'\t') {
            break;
        }
        if b == b':'
            && bytes
                .get(i + 1)
                .is_none_or(|&next| matches!(next, b' ' | b'\t'))
        {
            colon_idx = Some(i);
            break;
        }
    }
    let idx = colon_idx?;
    let trimmed = line[..idx].trim_end_matches([' ', '\t']);
    if trimmed.is_empty() {
        return None;
    }
    Some((trimmed.to_string(), &line[idx + 1..]))
}

fn parse_double_quoted_key(line: &str) -> Option<(String, usize)> {
    let mut unescaped = String::new();
    let mut chars = line[1..].char_indices();
    while let Some((idx, ch)) = chars.next() {
        if ch == '\\' {
            let (_, esc) = chars.next()?;
            match esc {
                'n' => unescaped.push('\n'),
                'r' => unescaped.push('\r'),
                't' => unescaped.push('\t'),
                '0' => unescaped.push('\0'),
                'b' => unescaped.push('\u{0008}'),
                'f' => unescaped.push('\u{000C}'),
                'a' => unescaped.push('\u{0007}'),
                'e' => unescaped.push('\u{001B}'),
                'v' => unescaped.push('\u{000B}'),
                ' ' => unescaped.push(' '),
                '_' => unescaped.push('\u{00A0}'),
                'N' => unescaped.push('\u{0085}'),
                'L' => unescaped.push('\u{2028}'),
                'P' => unescaped.push('\u{2029}'),
                'x' => unescaped.push(parse_hex_escape(&mut chars, 2)?),
                'u' => unescaped.push(parse_hex_escape(&mut chars, 4)?),
                'U' => unescaped.push(parse_hex_escape(&mut chars, 8)?),
                other => unescaped.push(other),
            }
        } else if ch == '"' {
            return Some((unescaped, 1 + idx + 1));
        } else {
            unescaped.push(ch);
        }
    }
    None
}

fn parse_hex_escape(chars: &mut std::str::CharIndices<'_>, digits: usize) -> Option<char> {
    let mut hex = String::with_capacity(digits);
    for _ in 0..digits {
        let (_, ch) = chars.next()?;
        hex.push(ch);
    }
    let code = u32::from_str_radix(&hex, 16).ok()?;
    char::from_u32(code)
}

fn parse_single_quoted_key(line: &str) -> Option<(String, usize)> {
    let mut unescaped = String::new();
    let mut chars = line[1..].char_indices().peekable();
    while let Some((idx, ch)) = chars.next() {
        if ch == '\'' {
            if chars.peek().is_some_and(|&(_, next_ch)| next_ch == '\'') {
                let _ = chars.next()?;
                unescaped.push('\'');
            } else {
                return Some((unescaped, 1 + idx + 1));
            }
        } else {
            unescaped.push(ch);
        }
    }
    None
}

fn looks_like_iso_date(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() < 10 {
        return false;
    }
    b[0..4].iter().all(u8::is_ascii_digit)
        && b[4] == b'-'
        && b[5..7].iter().all(u8::is_ascii_digit)
        && b[7] == b'-'
        && b[8..10].iter().all(u8::is_ascii_digit)
        && (b.len() == 10 || b[10] == b'T' || b[10] == b' ')
}

fn is_valid_json_number(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.is_empty() {
        return false;
    }
    let mut i = 0;
    if bytes[i] == b'-' {
        i += 1;
        if i == bytes.len() {
            return false;
        }
    }
    if bytes[i] == b'0' {
        i += 1;
        if i < bytes.len() && bytes[i].is_ascii_digit() {
            return false;
        }
    } else if bytes[i].is_ascii_digit() {
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
    } else {
        return false;
    }
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        if i == bytes.len() || !bytes[i].is_ascii_digit() {
            return false;
        }
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
    }
    if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
        i += 1;
        if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
            i += 1;
        }
        if i == bytes.len() || !bytes[i].is_ascii_digit() {
            return false;
        }
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
    }
    i == bytes.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_top_level_key_enforces_yaml_1_2_colon_rule() {
        assert_eq!(parse_top_level_key("https://example.com"), None);
        assert_eq!(parse_top_level_key("foo:bar"), None);
        assert_eq!(parse_top_level_key("\"a\":b"), None);
        assert_eq!(parse_top_level_key("'a':b"), None);
        assert_eq!(
            parse_top_level_key("http://example.com: value"),
            Some(("http://example.com".to_string(), " value"))
        );
        assert_eq!(
            parse_top_level_key("empty_val:"),
            Some(("empty_val".to_string(), ""))
        );
    }

    #[test]
    fn find_all_key_spans_handles_flow_col0_items_and_block_scalars() {
        let lines: Vec<String> = [
            "links: [",
            "https://example.com,",
            "foo:bar,",
            "]",
            "body: |2",
            "    # inside block",
            "    \"unclosed quote",
            "status: active",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();

        assert_eq!(find_all_key_spans(&lines, "links"), vec![(0, 4)]);
        assert_eq!(find_all_key_spans(&lines, "body"), vec![(4, 7)]);
        assert_eq!(find_all_key_spans(&lines, "status"), vec![(7, 8)]);
        assert_eq!(find_all_key_spans(&lines, "https"), vec![]);
    }

    #[test]
    fn yaml_parser_allows_scalar_aliases_as_keys_and_rejects_non_scalar_alias_keys() {
        let ok_doc = "---\nk: &k my_key\n*k : 42\n---\n";
        let parsed = parse_yaml_frontmatter_strict(ok_doc).unwrap();
        assert_eq!(parsed.get("my_key"), Some(&YamlValue::Int(42)));

        let bad_doc = "---\ns: &s [1, 2]\n? *s\n: 42\n---\n";
        let err = parse_yaml_frontmatter_strict(bad_doc).unwrap_err();
        assert!(matches!(err, CoreError::InvalidInput(_)));
    }

    #[test]
    fn patch_frontmatter_preserves_json_flow_colons_and_15k_quoted_flow_items_without_overflow() {
        let doc = "---\nkeep: {\"k\":\"[\"}\nstatus: active\nowner: alice\n---\n\nBody\n";
        let patched = patch_frontmatter(
            doc,
            &[PropOp::Set {
                key: "keep".into(),
                value: YamlValue::String("updated".into()),
            }],
        )
        .unwrap();
        assert!(patched.contains("status: active"), "{patched}");
        assert!(patched.contains("owner: alice"), "{patched}");

        let items = (0..15_000)
            .map(|i| format!("\"item{i}\""))
            .collect::<Vec<_>>()
            .join(", ");
        let big_doc = format!("---\nitems: [{items}]\nstatus: draft\n---\n\nBody\n");
        let big_patched = patch_frontmatter(
            &big_doc,
            &[PropOp::Set {
                key: "status".into(),
                value: YamlValue::String("active".into()),
            }],
        )
        .unwrap();
        assert!(big_patched.contains("status: active"));
        assert!(big_patched.contains("item14999"));
    }
}
