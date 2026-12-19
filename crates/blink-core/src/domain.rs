use std::fmt;

use sha2::{Digest, Sha256};

use crate::error::CoreError;
use crate::fs_safe::has_windows_reserved_device_name;

/// Canonical SHA-256 content revision digest (64 lowercase hex characters).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ContentRev(String);

impl ContentRev {
    /// Parse a content revision string (accepts raw 64 lowercase hex or `sha256:<hex>`).
    pub fn parse(raw: &str) -> Result<Self, CoreError> {
        let trimmed = raw.trim();
        let hex = trimmed.strip_prefix("sha256:").unwrap_or(trimmed);
        if hex.len() != 64 || !hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            return Err(CoreError::InvalidInput(format!(
                "invalid content rev `{raw}`: expected 64 lowercase hex characters"
            )));
        }
        Ok(Self(hex.to_string()))
    }

    pub fn from_bytes(bytes: &[u8]) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(bytes);
        Self(format!("{:x}", hasher.finalize()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn into_string(self) -> String {
        self.0
    }
}

impl fmt::Display for ContentRev {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<str> for ContentRev {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

/// Validated hierarchical notebook name (1..=4 safe segments separated by `/`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NotebookName(String);

impl NotebookName {
    pub fn parse(raw: &str) -> Result<Self, CoreError> {
        let trimmed = raw.trim();
        if trimmed.is_empty()
            || trimmed == "~"
            || trimmed.starts_with("~/")
            || trimmed.starts_with('/')
            || trimmed.ends_with('/')
            || trimmed.contains('\\')
            || trimmed.contains(':')
            || trimmed.contains('\0')
            || trimmed.chars().any(char::is_control)
        {
            return Err(CoreError::InvalidInput(format!(
                "invalid notebook name: {raw:?}"
            )));
        }

        let segments: Vec<&str> = trimmed.split('/').collect();
        if segments.len() > 4 {
            return Err(CoreError::InvalidInput(format!(
                "notebook name exceeds max depth (4 segments): {raw:?}"
            )));
        }
        for seg in &segments {
            if seg.is_empty()
                || *seg != seg.trim()
                || *seg == "."
                || *seg == ".."
                || seg.starts_with('.')
                || seg.starts_with('-')
                || seg.ends_with([' ', '.'])
            {
                return Err(CoreError::InvalidInput(format!(
                    "unsafe notebook segment in {raw:?}"
                )));
            }
            if has_windows_reserved_device_name(seg) {
                return Err(CoreError::InvalidInput(format!(
                    "reserved device name in notebook name: {raw:?}"
                )));
            }
        }
        Ok(Self(segments.join("/")))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn segments(&self) -> impl Iterator<Item = &str> {
        self.0.split('/')
    }

    pub fn into_string(self) -> String {
        self.0
    }
}

impl fmt::Display for NotebookName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<str> for NotebookName {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

/// Normalized notebook-relative POSIX path (`notes/foo.md`), guaranteed non-empty,
/// non-escaping, free of NUL/control characters, trailing dots/spaces, and Windows reserved names.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NotebookRelPath(String);

impl NotebookRelPath {
    pub fn parse(raw: &str) -> Result<Self, CoreError> {
        if raw.is_empty() || raw.contains('\0') || raw.chars().any(char::is_control) {
            return Err(CoreError::InvalidInput(format!(
                "invalid notebook relative path: {raw:?}"
            )));
        }
        let posix = raw.replace('\\', "/");
        if posix.starts_with('/') || posix.starts_with('~') {
            return Err(CoreError::InvalidInput(format!(
                "notebook relative path must be relative: {raw:?}"
            )));
        }
        // Reject Windows drive-letter prefixes such as `C:foo` or `C:/foo`.
        let bytes = posix.as_bytes();
        if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            return Err(CoreError::InvalidInput(format!(
                "notebook relative path cannot include drive prefix: {raw:?}"
            )));
        }

        let mut clean_parts: Vec<&str> = Vec::new();
        for part in posix.split('/') {
            if part.is_empty() || part == "." {
                continue;
            }
            if part == ".."
                || part.ends_with([' ', '.'])
                || part.contains(':')
                || (clean_parts.is_empty() && part.starts_with('~'))
            {
                return Err(CoreError::InvalidInput(format!(
                    "unsafe path component in notebook path: {raw:?}"
                )));
            }
            if has_windows_reserved_device_name(part) {
                return Err(CoreError::InvalidInput(format!(
                    "reserved device name in notebook path: {raw:?}"
                )));
            }
            clean_parts.push(part);
        }

        if clean_parts.is_empty() {
            return Err(CoreError::InvalidInput(format!(
                "notebook relative path cannot be empty: {raw:?}"
            )));
        }
        Ok(Self(clean_parts.join("/")))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn into_string(self) -> String {
        self.0
    }
}

impl fmt::Display for NotebookRelPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<str> for NotebookRelPath {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

/// Validated non-empty frontmatter `id` string free of control characters and NUL bytes.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct StableId(String);

impl StableId {
    pub fn parse(raw: &str) -> Result<Self, CoreError> {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.contains('\0') || trimmed.chars().any(char::is_control) {
            return Err(CoreError::InvalidInput(format!(
                "invalid stable id: {raw:?}"
            )));
        }
        Ok(Self(trimmed.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn into_string(self) -> String {
        self.0
    }
}

impl fmt::Display for StableId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<str> for StableId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

/// Canonical 6-lowercase-hex `docid` (with optional leading `#` accepted on parse).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DocId(String);

impl DocId {
    pub fn parse(raw: &str) -> Result<Self, CoreError> {
        let trimmed = raw.trim().strip_prefix('#').unwrap_or(raw.trim());
        let lower = trimmed.to_ascii_lowercase();
        if lower.len() != 6
            || !lower
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        {
            return Err(CoreError::InvalidInput(format!(
                "invalid docid `{raw}`: expected 6 hex characters"
            )));
        }
        Ok(Self(lower))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn into_string(self) -> String {
        self.0
    }
}

impl fmt::Display for DocId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<str> for DocId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

/// Shared matcher for graph edge kinds with wildcard suffix support (e.g. `fm:*`).
pub fn edge_kind_matches(edge_kind: &str, filter_kinds: &[String]) -> bool {
    if filter_kinds.is_empty() {
        return true;
    }
    let ek = edge_kind.trim().to_ascii_lowercase();
    filter_kinds.iter().any(|raw| {
        let f = raw.trim().to_ascii_lowercase();
        if f.is_empty() {
            false
        } else if let Some(prefix) = f.strip_suffix('*') {
            ek.starts_with(prefix)
        } else {
            ek == f
        }
    })
}
