//! Copies text to the system clipboard with whatever the machine already has.

use std::io::{self, Write};
use std::process::{Command, Stdio};

/// Terminals drop or truncate longer OSC 52 payloads.
const MAX_OSC52_BYTES: usize = 74_994;

/// Copies through the platform's clipboard tool and through the terminal (OSC 52), which
/// also reaches the local clipboard over SSH. Returns true if the platform tool accepted
/// it; terminals do not report whether they did.
pub fn copy(text: &str) -> bool {
    if text.len() <= MAX_OSC52_BYTES {
        let mut out = io::stdout();
        let _ = write!(out, "\x1b]52;c;{}\x07", base64(text.as_bytes()));
        let _ = out.flush();
    }
    copy_with_tool(text)
}

#[cfg(target_os = "macos")]
fn copy_with_tool(text: &str) -> bool {
    let mut cmd = Command::new("pbcopy");
    // Without a UTF-8 locale pbcopy garbles anything beyond ASCII.
    cmd.env("LC_CTYPE", "UTF-8");
    pipe_to(cmd, text.as_bytes())
}

#[cfg(windows)]
fn copy_with_tool(text: &str) -> bool {
    pipe_to(Command::new("clip.exe"), &utf16_with_bom(text))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn copy_with_tool(text: &str) -> bool {
    if std::env::var_os("WAYLAND_DISPLAY").is_some()
        && pipe_to(Command::new("wl-copy"), text.as_bytes())
    {
        return true;
    }
    if std::env::var_os("DISPLAY").is_none() {
        return false;
    }
    let mut xclip = Command::new("xclip");
    xclip.args(["-selection", "clipboard"]);
    pipe_to(xclip, text.as_bytes())
}

fn pipe_to(mut cmd: Command, bytes: &[u8]) -> bool {
    let child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else {
        return false;
    };
    let written = child
        .stdin
        .take()
        .is_some_and(|mut stdin| stdin.write_all(bytes).is_ok());
    child.wait().is_ok_and(|status| status.success()) && written
}

/// `clip.exe` reads the console code page unless the input is marked as UTF-16.
#[cfg(any(windows, test))]
fn utf16_with_bom(text: &str) -> Vec<u8> {
    std::iter::once(0xFEFF)
        .chain(text.encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect()
}

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let group = chunk
            .iter()
            .enumerate()
            .fold(0u32, |acc, (i, b)| acc | u32::from(*b) << (16 - 8 * i));
        for i in 0..4 {
            if i <= chunk.len() {
                let index = (group >> (18 - 6 * i)) & 63;
                out.push(char::from(ALPHABET[index as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_for_the_terminal_and_windows() {
        for (input, expected) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("caf\u{e9}?", "Y2Fmw6k/"),
        ] {
            assert_eq!(base64(input.as_bytes()), expected);
        }
        assert_eq!(utf16_with_bom("\u{e9}"), [0xFF, 0xFE, 0xE9, 0x00]);
    }
}
