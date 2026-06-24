//! Optional semantic tier — never loaded on capture or default recall paths.

use crate::storage::config::EmbedProvider;
use crate::storage::paths::Paths;

pub mod provider;

pub fn run_embed(paths: &Paths) -> Result<(), Box<dyn std::error::Error>> {
    let config = paths.config();
    match config.embed_provider {
        EmbedProvider::None => {
            eprintln!(
                "embed: optional semantic tier not configured (BM25 search works offline)\n  \
                 set embed_provider in ~/blink/config.json to \"local\" or \"cloud\""
            );
            Ok(())
        }
        EmbedProvider::Local => {
            eprintln!("embed: local ONNX provider not yet bundled — use BM25 search");
            Ok(())
        }
        EmbedProvider::Cloud => {
            eprintln!("embed: cloud provider not configured — set API keys in config");
            Ok(())
        }
    }
}

pub fn chunk_text(body: &str, max_chars: usize) -> Vec<String> {
    if body.len() <= max_chars {
        return vec![body.to_string()];
    }
    body.lines()
        .collect::<Vec<_>>()
        .chunks(8)
        .map(|chunk| chunk.join("\n"))
        .filter(|c| !c.trim().is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunks_long_meeting_notes() {
        let body = (0..20)
            .map(|i| format!("line {i} of meeting notes"))
            .collect::<Vec<_>>()
            .join("\n");
        let chunks = chunk_text(&body, 80);
        assert!(chunks.len() > 1);
    }
}
