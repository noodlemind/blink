use std::fmt::Write as _;

use yaml_rust2::{Yaml, YamlLoader};

use crate::error::CoreError;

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

    /// Scalar type tag for an individual indexed item.
    pub fn scalar_type_str(&self) -> &'static str {
        self.value_type_str()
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
                .filter_map(|item| {
                    item.as_scalar_string()
                        .map(|s| (s, item.scalar_type_str()))
                })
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
                if s.parse::<f64>().is_ok_and(|f| f.is_finite()) {
                    out.push_str(s);
                } else {
                    write_json_string(s, out);
                }
            }
            Self::String(s) => write_json_string(s, out),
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
                    write_json_string(k, out);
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
        self.entries
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v)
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

fn parse_yaml_mapping(raw: &str) -> Result<Vec<(String, YamlValue)>, CoreError> {
    if raw.trim().is_empty() {
        return Ok(Vec::new());
    }
    let docs = YamlLoader::load_from_str(raw)
        .map_err(|err| CoreError::InvalidInput(format!("invalid YAML frontmatter: {err}")))?;
    if docs.len() > 1 {
        return Err(CoreError::InvalidInput(
            "multi-document YAML frontmatter is not allowed".into(),
        ));
    }
    let Some(first) = docs.into_iter().next() else {
        return Ok(Vec::new());
    };
    match first {
        Yaml::Null => Ok(Vec::new()),
        Yaml::Hash(map) => {
            let mut entries = Vec::with_capacity(map.len());
            for (k, v) in map {
                let key = yaml_key_to_string(&k)?;
                entries.push((key, convert_yaml(v)));
            }
            Ok(entries)
        }
        _ => Err(CoreError::InvalidInput(
            "YAML frontmatter root must be a mapping".into(),
        )),
    }
}

fn yaml_key_to_string(k: &Yaml) -> Result<String, CoreError> {
    match k {
        Yaml::String(s) => Ok(s.clone()),
        Yaml::Integer(i) => Ok(i.to_string()),
        Yaml::Real(r) => Ok(r.clone()),
        Yaml::Boolean(b) => Ok(b.to_string()),
        _ => Err(CoreError::InvalidInput(
            "YAML frontmatter keys must be scalars".into(),
        )),
    }
}

fn convert_yaml(y: Yaml) -> YamlValue {
    match y {
        Yaml::Null | Yaml::BadValue | Yaml::Alias(_) => YamlValue::Null,
        Yaml::Boolean(b) => YamlValue::Bool(b),
        Yaml::Integer(i) => YamlValue::Int(i),
        Yaml::Real(s) => YamlValue::Float(s),
        Yaml::String(s) => YamlValue::String(s),
        Yaml::Array(arr) => YamlValue::Seq(arr.into_iter().map(convert_yaml).collect()),
        Yaml::Hash(map) => {
            let mut out = Vec::with_capacity(map.len());
            for (k, v) in map {
                if let Ok(ks) = yaml_key_to_string(&k) {
                    out.push((ks, convert_yaml(v)));
                }
            }
            YamlValue::Map(out)
        }
    }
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
            '-' | '?' | ':' | '[' | ']' | '{' | '}' | '#' | '&' | '*' | '!' | '|' | '>' | '\'' | '"' | '%' | '@' | '`' | ','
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
pub fn format_yaml_property_lines(key: &str, val: &YamlValue, nl: &str) -> Vec<String> {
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
            let _ = nl;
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
            apply_op_to_lines(&mut lines, &mut parsed, op, nl)?;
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
        apply_op_to_lines(&mut lines, &mut parsed, op, nl)?;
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
    nl: &str,
) -> Result<(), CoreError> {
    match op {
        PropOp::Set { key, value } => {
            let new_lines = format_yaml_property_lines(key, value, nl);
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
            let new_lines = format_yaml_property_lines(key, &merged, nl);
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
                    let new_lines = format_yaml_property_lines(key, &next, nl);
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
                        let new_lines = format_yaml_property_lines(key, &next, nl);
                        replace_or_insert_key_span(lines, key, new_lines);
                        set_parsed_entry(parsed, key, next);
                    }
                }
            }
        }
        PropOp::Unset { key } => {
            if let Some((start, end)) = find_key_span(lines, key) {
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
    if let Some((start, end)) = find_key_span(lines, key) {
        lines.splice(start..end, new_lines);
    } else {
        lines.extend(new_lines);
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct QuoteScanState {
    in_double: bool,
    in_single: bool,
}

impl QuoteScanState {
    fn is_open(self) -> bool {
        self.in_double || self.in_single
    }

    fn advance(&mut self, text: &str) {
        let mut chars = text.chars().peekable();
        while let Some(ch) = chars.next() {
            if self.in_double {
                if ch == '\\' {
                    let _ = chars.next();
                } else if ch == '"' {
                    self.in_double = false;
                }
            } else if self.in_single {
                if ch == '\'' {
                    if chars.peek() == Some(&'\'') {
                        let _ = chars.next();
                    } else {
                        self.in_single = false;
                    }
                }
            } else {
                match ch {
                    '#' => break,
                    '"' => self.in_double = true,
                    '\'' => self.in_single = true,
                    _ => {}
                }
            }
        }
    }
}

fn find_key_span(lines: &[String], target_key: &str) -> Option<(usize, usize)> {
    let mut start = None;
    let mut quote_state = QuoteScanState::default();
    let mut idx = 0;

    while idx < lines.len() {
        let line = &lines[idx];
        if !quote_state.is_open() {
            if let Some(key) = parse_top_level_key(line) {
                if key == target_key {
                    start = Some(idx);
                    if let Some((_, rest)) = line.split_once(':') {
                        quote_state.advance(rest);
                    }
                    idx += 1;
                    break;
                }
            }
            if !line.trim_start().starts_with('#') {
                if let Some((_, rest)) = line.split_once(':') {
                    quote_state.advance(rest);
                } else {
                    quote_state.advance(line);
                }
            }
        } else {
            quote_state.advance(line);
        }
        idx += 1;
    }

    let start_idx = start?;
    let mut end_idx = lines.len();
    while idx < lines.len() {
        let line = &lines[idx];
        if !quote_state.is_open() && (parse_top_level_key(line).is_some() || line.starts_with('#')) {
            end_idx = idx;
            break;
        }
        if !quote_state.is_open() {
            if !line.trim_start().starts_with('#') {
                if let Some((_, rest)) = line.split_once(':') {
                    quote_state.advance(rest);
                } else {
                    quote_state.advance(line);
                }
            }
        } else {
            quote_state.advance(line);
        }
        idx += 1;
    }
    // Preserve trailing blank lines that separate sections inside frontmatter.
    while end_idx > start_idx + 1 && lines[end_idx - 1].trim().is_empty() {
        end_idx -= 1;
    }
    Some((start_idx, end_idx))
}

fn parse_top_level_key(line: &str) -> Option<&str> {
    if line.starts_with(' ') || line.starts_with('\t') || line.starts_with('#') || line.trim().is_empty() {
        return None;
    }
    let (raw_key, _) = line.split_once(':')?;
    let trimmed = raw_key.trim();
    if trimmed.is_empty() {
        return None;
    }
    let unquoted = trimmed
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .or_else(|| trimmed.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
        .unwrap_or(trimmed);
    Some(unquoted)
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

fn write_json_string(s: &str, out: &mut String) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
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
}
