//! What a declared file path may look like, and when two paths of one download collide.
//!
//! The rules mirror the path rules the server checks, so a bad path fails before any byte moves:
//! relative, `/` between folders, no backslash or control character, no empty, `.` or `..`
//! segment, at most 1024 UTF-16 code units. Two paths of one
//! download collide when their NFC, lowercase forms are equal: on a case-insensitive disk the second
//! would overwrite the first. The stored path stays exactly as found.

use std::collections::HashMap;

use unicode_normalization::UnicodeNormalization;

/// The longest path the server stores, in UTF-16 code units.
pub const MAX_PATH_UNITS: usize = 1024;

/// Checks one path; the error names the rule it breaks.
pub fn validate(path: &str) -> Result<(), String> {
    if path.is_empty() {
        return Err("the path is empty".to_owned());
    }
    if path.encode_utf16().count() > MAX_PATH_UNITS {
        return Err(format!("'{path}' is longer than {MAX_PATH_UNITS} characters"));
    }
    if path.starts_with('/') {
        return Err(format!("'{path}' starts with '/'"));
    }
    if path.chars().any(|character| character == '\\' || character.is_control()) {
        return Err(format!("'{path}' holds a backslash or a control character"));
    }
    if path.split('/').any(|segment| matches!(segment, "" | "." | "..")) {
        return Err(format!("'{path}' holds an empty, '.' or '..' folder step"));
    }
    Ok(())
}

/// The case-insensitive form the server compares: the path folded with NFC, then lowercase.
pub fn fold(path: &str) -> String {
    path.nfc().collect::<String>().to_lowercase()
}

/// The first pair of paths that collide after folding, in the order given.
pub fn first_collision<'a>(paths: impl IntoIterator<Item = &'a str>) -> Option<(&'a str, &'a str)> {
    let mut seen: HashMap<String, &'a str> = HashMap::new();
    for path in paths {
        if let Some(first) = seen.insert(fold(path), path) {
            return Some((first, path));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_relative_slash_paths() {
        assert!(validate("Game.exe").is_ok());
        assert!(validate("data/levels/01.pak").is_ok());
        assert!(validate("data/.hidden").is_ok());
    }

    #[test]
    fn refuses_what_the_server_refuses() {
        for path in [
            "",
            "/abs",
            "a\\b",
            "a//b",
            "a/",
            "./a",
            "a/../b",
            "..",
            "tab\there",
            "nul\u{0}",
            "c1\u{85}",
        ] {
            assert!(validate(path).is_err(), "{path:?} should be refused");
        }
    }

    #[test]
    fn counts_the_length_in_utf16_units() {
        let ascii = "a".repeat(MAX_PATH_UNITS);
        assert!(validate(&ascii).is_ok());
        // One astral character is two UTF-16 units, as the server counts it.
        let astral = format!("{}{}", "a".repeat(MAX_PATH_UNITS - 1), '\u{1F600}');
        assert!(validate(&astral).is_err());
    }

    #[test]
    fn finds_paths_that_differ_only_in_case() {
        let paths = ["Data/Level.pak", "readme.txt", "data/level.PAK"];
        assert_eq!(first_collision(paths), Some(("Data/Level.pak", "data/level.PAK")));
        assert_eq!(first_collision(["a", "b"]), None);
    }

    #[test]
    fn finds_paths_that_differ_only_in_normalization() {
        // "é" precomposed (NFC) and as "e" plus a combining acute accent (NFD).
        let composed = "caf\u{e9}.txt";
        let decomposed = "cafe\u{301}.txt";
        assert_eq!(first_collision([composed, decomposed]), Some((composed, decomposed)));
    }
}
