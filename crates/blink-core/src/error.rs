use std::fmt;
use std::io;

/// Errors returned by the core Markdown substrate ports.
#[derive(Debug)]
pub enum CoreError {
    /// Caller supplied invalid input (e.g. empty capture, invalid line number,
    /// malformed YAML frontmatter, or path escaping the notebook directory).
    InvalidInput(String),
    /// Requested entry, file, or target does not exist.
    NotFound(String),
    /// Compare-and-swap mutation failed because disk contents changed since read.
    Conflict(String),
    /// Underlying filesystem or lock I/O error.
    Io(io::Error),
}

impl fmt::Display for CoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInput(msg) => write!(f, "invalid input: {msg}"),
            Self::NotFound(msg) => write!(f, "not found: {msg}"),
            Self::Conflict(msg) => write!(f, "conflict: {msg}"),
            Self::Io(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for CoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(err) => Some(err),
            _ => None,
        }
    }
}

impl From<io::Error> for CoreError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}
