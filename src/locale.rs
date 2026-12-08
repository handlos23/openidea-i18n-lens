//! JSON locale-file discovery metadata and lightweight key/value parsing.
//!
//! The parser deliberately keeps the entries found before a syntax error:
//! while a locale file is being edited it is often temporarily incomplete,
//! and losing every completion because of one missing comma would be noisy.

use openidea_plugin::{Position, Range};

pub const MAX_LOCALE_BYTES: usize = 2 * 1024 * 1024;
const MAX_KEYS_PER_FILE: usize = 5_000;
const MAX_DEPTH: usize = 32;
const MAX_VALUE_CHARS: usize = 300;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyTarget {
    pub key: String,
    pub namespace: String,
    pub locale: String,
    pub value: String,
    pub path: String,
    pub range: Range,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct RawEntry {
    key: String,
    value: String,
    key_start: usize,
    key_end: usize,
}

/// Guess the locale and namespace from common layouts:
///
/// * `locales/en/common.json` -> locale `en`, namespace `common`
/// * `locales/zh-CN.json` -> locale `zh-CN`, namespace `translation`
/// * `public/locales/pt_BR/translation.json` -> locale `pt_BR`, namespace `translation`
pub fn locale_identity(path: &str) -> (String, String) {
    let normalized = path.replace('\\', "/");
    let mut parts = normalized.rsplit('/');
    let file = parts.next().unwrap_or(path);
    let parent = parts.next().unwrap_or("");
    let stem = file.strip_suffix(".json").unwrap_or(file);

    if is_locale_code(stem) {
        (stem.to_owned(), "translation".to_owned())
    } else if is_locale_code(parent) {
        (parent.to_owned(), stem.to_owned())
    } else {
        ("default".to_owned(), stem.to_owned())
    }
}

fn is_locale_code(value: &str) -> bool {
    let bytes = value.as_bytes();
    if !(2..=10).contains(&bytes.len())
        || !bytes[0].is_ascii_alphabetic()
        || !bytes[1].is_ascii_alphabetic()
    {
        return false;
    }
    if bytes.len() == 2 || bytes.len() == 3 {
        return bytes.iter().all(u8::is_ascii_alphabetic);
    }
    if let Some(separator) = value.find(['-', '_']) {
        let language = &value[..separator];
        let region = &value[separator + 1..];
        return (2..=3).contains(&language.len())
            && language.bytes().all(|b| b.is_ascii_alphabetic())
            && (2..=8).contains(&region.len())
            && region.bytes().all(|b| b.is_ascii_alphanumeric());
    }
    false
}

/// Keep package.json, tsconfig.json and unrelated JSON out of the index.
pub fn is_locale_path(path: &str) -> bool {
    let normalized = path.to_ascii_lowercase().replace('\\', "/");
    if normalized.split('/').any(|part| {
        matches!(
            part,
            "node_modules" | ".git" | "target" | "dist" | "build" | ".next" | ".nuxt" | "coverage"
        )
    }) {
        return false;
    }

    if normalized.split('/').any(|part| {
        matches!(
            part,
            "locales"
                | "locale"
                | "i18n"
                | "l10n"
                | "lang"
                | "langs"
                | "language"
                | "translations"
                | "messages"
        )
    }) {
        return true;
    }

    let file = normalized.rsplit('/').next().unwrap_or("");
    file.strip_suffix(".json").is_some_and(is_locale_code)
}

pub fn parse_locale_file(path: &str, text: &str) -> Vec<KeyTarget> {
    if text.len() > MAX_LOCALE_BYTES {
        return Vec::new();
    }

    let (locale, namespace) = locale_identity(path);
    let line_index = LineIndex::new(text);
    let mut parser = JsonParser {
        text,
        pos: 0,
        entries: Vec::new(),
    };
    parser.skip_ws();
    if parser.peek() == Some(b'{') {
        parser.parse_object("", 0);
    }

    parser
        .entries
        .into_iter()
        .map(|entry| KeyTarget {
            key: entry.key,
            namespace: namespace.clone(),
            locale: locale.clone(),
            value: entry.value,
            path: path.to_owned(),
            range: Range::new(
                line_index.position(text, entry.key_start),
                line_index.position(text, entry.key_end),
            ),
        })
        .collect()
}

struct JsonParser<'a> {
    text: &'a str,
    pos: usize,
    entries: Vec<RawEntry>,
}

impl<'a> JsonParser<'a> {
    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.pos).copied()
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.pos += 1;
        }
    }

    fn parse_object(&mut self, prefix: &str, depth: usize) -> bool {
        if depth > MAX_DEPTH || self.peek() != Some(b'{') {
            return false;
        }
        self.pos += 1;
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return true;
        }

        loop {
            self.skip_ws();
            let Some((key_start, key_end, key)) = self.parse_string() else {
                return false;
            };
            self.skip_ws();
            if self.peek() != Some(b':') {
                return false;
            }
            self.pos += 1;
            self.skip_ws();

            let full_key = if prefix.is_empty() {
                key
            } else {
                format!("{prefix}.{key}")
            };

            match self.peek() {
                Some(b'{') => {
                    if !self.parse_object(&full_key, depth + 1) {
                        return false;
                    }
                }
                Some(b'[') => {
                    let value_start = self.pos;
                    if !self.skip_array() {
                        return false;
                    }
                    self.push_entry(
                        full_key,
                        &self.text[value_start..self.pos],
                        key_start,
                        key_end,
                    );
                }
                Some(b'"') => {
                    let Some((_, _, value)) = self.parse_string() else {
                        return false;
                    };
                    self.push_entry(full_key, &value, key_start, key_end);
                }
                Some(_) => {
                    let value_start = self.pos;
                    if !self.skip_scalar() {
                        return false;
                    }
                    self.push_entry(
                        full_key,
                        self.text[value_start..self.pos].trim(),
                        key_start,
                        key_end,
                    );
                }
                None => return false,
            }

            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                    self.skip_ws();
                    // Tolerate a trailing comma while a file is being edited.
                    if self.peek() == Some(b'}') {
                        self.pos += 1;
                        return true;
                    }
                }
                Some(b'}') => {
                    self.pos += 1;
                    return true;
                }
                _ => return false,
            }
        }
    }

    fn push_entry(&mut self, key: String, value: &str, key_start: usize, key_end: usize) {
        if self.entries.len() >= MAX_KEYS_PER_FILE || key.is_empty() {
            return;
        }
        self.entries.push(RawEntry {
            key,
            value: preview(value),
            key_start,
            key_end,
        });
    }

    fn parse_string(&mut self) -> Option<(usize, usize, String)> {
        if self.peek() != Some(b'"') {
            return None;
        }
        let quote_start = self.pos;
        self.pos += 1;
        let content_start = self.pos;
        while self.pos < self.text.len() {
            match self.peek()? {
                b'\\' => self.pos = (self.pos + 2).min(self.text.len()),
                b'"' => {
                    let content_end = self.pos;
                    self.pos += 1;
                    let literal = &self.text[quote_start..self.pos];
                    let decoded = serde_json::from_str::<String>(literal).unwrap_or_else(|_| {
                        openidea_plugin::text::unescape_json(&self.text[content_start..content_end])
                    });
                    return Some((content_start, content_end, decoded));
                }
                b'\n' | b'\r' => return None,
                _ => self.pos += 1,
            }
        }
        None
    }

    fn skip_scalar(&mut self) -> bool {
        let start = self.pos;
        while let Some(byte) = self.peek() {
            if matches!(byte, b',' | b'}' | b']') {
                break;
            }
            self.pos += 1;
        }
        self.pos > start
    }

    fn skip_array(&mut self) -> bool {
        if self.peek() != Some(b'[') {
            return false;
        }
        let mut closing = vec![b']'];
        self.pos += 1;
        while self.pos < self.text.len() {
            let Some(byte) = self.peek() else {
                return false;
            };
            match byte {
                b'"' => {
                    if self.parse_string().is_none() {
                        return false;
                    }
                }
                b'[' => {
                    closing.push(b']');
                    self.pos += 1;
                }
                b'{' => {
                    closing.push(b'}');
                    self.pos += 1;
                }
                byte @ (b']' | b'}') => {
                    if closing.last() != Some(&byte) {
                        return false;
                    }
                    closing.pop();
                    self.pos += 1;
                    if closing.is_empty() {
                        return true;
                    }
                }
                _ => self.pos += 1,
            }
        }
        false
    }
}

fn preview(value: &str) -> String {
    let bounded: String = value.chars().take(MAX_VALUE_CHARS * 4).collect();
    let collapsed = bounded.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= MAX_VALUE_CHARS {
        collapsed
    } else {
        let mut out: String = collapsed.chars().take(MAX_VALUE_CHARS - 1).collect();
        out.push('…');
        out
    }
}

pub struct LineIndex {
    starts: Vec<usize>,
}

impl LineIndex {
    pub fn new(text: &str) -> Self {
        let mut starts = vec![0];
        for (offset, byte) in text.bytes().enumerate() {
            if byte == b'\n' {
                starts.push(offset + 1);
            }
        }
        Self { starts }
    }

    pub fn position(&self, text: &str, offset: usize) -> Position {
        let offset = offset.min(text.len());
        let line = self
            .starts
            .partition_point(|start| *start <= offset)
            .saturating_sub(1);
        let line_start = self.starts[line];
        let character = text[line_start..offset]
            .chars()
            .map(|c| c.len_utf16() as u32)
            .sum();
        Position::new(line as u32, character)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openidea_plugin::text;

    const JSON: &str = r#"{
  "common": {
    "save": "Save",
    "cancel": "Cancel"
  },
  "user.name": "Name",
  "emoji": "😀",
  "count": 2
}"#;

    #[test]
    fn parses_nested_keys_and_utf16_ranges() {
        let targets = parse_locale_file("/project/locales/en/translation.json", JSON);
        assert_eq!(targets.len(), 5);
        assert_eq!(targets[0].key, "common.save");
        assert_eq!(targets[0].value, "Save");
        assert_eq!(targets[0].locale, "en");
        assert_eq!(targets[0].namespace, "translation");

        for target in &targets {
            let start = text::offset(JSON, target.range.start).unwrap();
            let end = text::offset(JSON, target.range.end).unwrap();
            let expected = if target.key.starts_with("common.") {
                target.key.rsplit('.').next().unwrap()
            } else {
                target.key.as_str()
            };
            assert_eq!(&JSON[start..end], expected);
        }
    }

    #[test]
    fn parses_flat_keys_and_scalar_values() {
        let targets = parse_locale_file("/project/src/i18n/zh-CN.json", JSON);
        assert!(
            targets
                .iter()
                .any(|t| t.key == "user.name" && t.value == "Name")
        );
        assert!(targets.iter().any(|t| t.key == "count" && t.value == "2"));
        assert_eq!(targets[0].locale, "zh-CN");
        assert_eq!(targets[0].namespace, "translation");
    }

    #[test]
    fn keeps_entries_before_an_incomplete_tail() {
        let text = "{\n  \"save\": \"Save\",\n  \"cancel\": \"Can";
        let targets = parse_locale_file("/project/locales/en/common.json", text);
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].key, "save");
        assert_eq!(targets[0].namespace, "common");
    }

    #[test]
    fn recognizes_common_locale_layouts() {
        assert_eq!(
            locale_identity("/p/public/locales/pt_BR/translation.json"),
            ("pt_BR".into(), "translation".into())
        );
        assert_eq!(
            locale_identity("/p/src/i18n/zh-CN.json"),
            ("zh-CN".into(), "translation".into())
        );
        assert_eq!(
            locale_identity("/p/locales/en/common.json"),
            ("en".into(), "common".into())
        );
        assert!(is_locale_path("/p/src/locales/en.json"));
        assert!(is_locale_path("/p/assets/i18n/messages.json"));
        assert!(!is_locale_path("/p/package.json"));
        assert!(!is_locale_path("/p/node_modules/pkg/locales/en.json"));
    }

    #[test]
    fn long_values_are_bounded() {
        let value = "x".repeat(2_000);
        let text = format!("{{\"key\":\"{value}\"}}");
        let targets = parse_locale_file("/p/locales/en.json", &text);
        assert!(targets[0].value.chars().count() <= MAX_VALUE_CHARS);
    }
}
