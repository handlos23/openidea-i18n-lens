//! Locale-file discovery, key/value parsing and format-preserving edits.
//!
//! The parsers intentionally keep entries found before a syntax error while a
//! file is being edited. They are not full YAML/Properties implementations;
//! common block-mapping and Java resource-bundle syntax is supported, and edits
//! are textual so comments and unrelated formatting are retained.

use openidea_plugin::{Position, Range};

pub const MAX_LOCALE_BYTES: usize = 2 * 1024 * 1024;
const MAX_KEYS_PER_FILE: usize = 5_000;
const MAX_DEPTH: usize = 32;
const MAX_VALUE_CHARS: usize = 300;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocaleFormat {
    Json,
    Arb,
    Yaml,
    Properties,
}

impl LocaleFormat {
    pub fn from_path(path: &str) -> Option<Self> {
        let lower = path.to_ascii_lowercase();
        if lower.ends_with(".json") {
            Some(Self::Json)
        } else if lower.ends_with(".arb") {
            Some(Self::Arb)
        } else if lower.ends_with(".yaml") || lower.ends_with(".yml") {
            Some(Self::Yaml)
        } else if lower.ends_with(".properties") {
            Some(Self::Properties)
        } else {
            None
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyTarget {
    pub key: String,
    pub namespace: String,
    pub locale: String,
    pub value: String,
    pub path: String,
    pub range: Range,
}

#[derive(Clone, Debug)]
pub struct LocaleEntry {
    pub key: String,
    pub value: String,
    /// Byte range of the decoded key contents, excluding quotes when present.
    pub key_start: usize,
    pub key_end: usize,
    /// Byte range of the complete key token, including quotes.
    key_token_start: usize,
    key_token_end: usize,
    /// Byte range of the complete value expression, including quotes/block markers.
    value_start: usize,
    value_end: usize,
}

#[derive(Clone, Debug)]
struct ObjectSpan {
    path: String,
    open: usize,
    close: Option<usize>,
    line_indent: String,
    child_indent: Option<String>,
    empty: bool,
}

#[derive(Clone, Debug)]
struct YamlNode {
    path: String,
    indent: usize,
    line_index: usize,
}

#[derive(Clone, Debug)]
pub struct LocaleDocument {
    pub format: LocaleFormat,
    pub locale: String,
    pub namespace: String,
    pub entries: Vec<LocaleEntry>,
    objects: Vec<ObjectSpan>,
    yaml_nodes: Vec<YamlNode>,
}

impl LocaleDocument {
    fn new(path: &str, format: LocaleFormat) -> Self {
        let (locale, namespace) = identity_for(path, format);
        Self {
            format,
            locale,
            namespace,
            entries: Vec::new(),
            objects: Vec::new(),
            yaml_nodes: Vec::new(),
        }
    }

    fn has_object(&self, path: &str) -> bool {
        match self.format {
            LocaleFormat::Json | LocaleFormat::Arb => self
                .objects
                .iter()
                .any(|object| object.path == path && object.close.is_some()),
            LocaleFormat::Yaml => {
                path.is_empty() || self.yaml_nodes.iter().any(|node| node.path == path)
            }
            LocaleFormat::Properties => path.is_empty(),
        }
    }

    fn object(&self, path: &str) -> Option<&ObjectSpan> {
        self.objects
            .iter()
            .find(|object| object.path == path && object.close.is_some())
    }
}

/// Guess locale and namespace from common i18next, Flutter and Java layouts.
#[cfg(test)]
pub fn locale_identity(path: &str) -> (String, String) {
    identity_for(path, LocaleFormat::Json)
}

pub fn identity_for(path: &str, format: LocaleFormat) -> (String, String) {
    let normalized = path.replace('\\', "/");
    let mut parts = normalized.rsplit('/');
    let file = parts.next().unwrap_or(path);
    let parent = parts.next().unwrap_or("");
    let stem = file_stem(file);
    let parent_locale = if is_locale_code(parent) {
        Some(parent)
    } else {
        None
    };
    let suffix_locale = split_locale_suffix(stem);

    match format {
        LocaleFormat::Arb => {
            let locale = suffix_locale
                .map(|(_, locale)| locale.to_owned())
                .or_else(|| parent_locale.map(str::to_owned))
                .unwrap_or_else(|| "default".to_owned());
            (locale, "translation".to_owned())
        }
        LocaleFormat::Properties => {
            if let Some((base, locale)) = suffix_locale {
                (locale.to_owned(), base.to_owned())
            } else if let Some(locale) = parent_locale {
                (locale.to_owned(), stem.to_owned())
            } else {
                ("default".to_owned(), stem.to_owned())
            }
        }
        LocaleFormat::Json | LocaleFormat::Yaml => {
            if is_locale_code(stem) {
                (stem.to_owned(), "translation".to_owned())
            } else if let Some(locale) = parent_locale {
                (locale.to_owned(), stem.to_owned())
            } else {
                ("default".to_owned(), stem.to_owned())
            }
        }
    }
}

fn file_stem(file: &str) -> &str {
    file.rsplit_once('.').map_or(file, |(stem, _)| stem)
}

fn split_locale_suffix(stem: &str) -> Option<(&str, &str)> {
    if is_locale_code(stem) {
        return None;
    }
    for separator in ['_', '-'] {
        if let Some((base, suffix)) = stem.rsplit_once(separator)
            && !base.is_empty()
            && is_locale_code(suffix)
        {
            return Some((base, suffix));
        }
        if let Some((base, suffix)) = stem.split_once(separator)
            && !base.is_empty()
            && is_locale_code(suffix)
        {
            return Some((base, suffix));
        }
    }
    None
}

pub fn is_locale_code(value: &str) -> bool {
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

/// Keep package.json, pubspec.yaml, application.properties and unrelated files out.
pub fn is_locale_path(path: &str) -> bool {
    let Some(format) = LocaleFormat::from_path(path) else {
        return false;
    };
    let normalized = path.to_ascii_lowercase().replace('\\', "/");
    if normalized.split('/').any(|part| {
        matches!(
            part,
            "node_modules" | ".git" | "target" | "dist" | "build" | ".next" | ".nuxt" | "coverage"
        )
    }) {
        return false;
    }

    let in_locale_dir = normalized.split('/').any(|part| {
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
    });
    if in_locale_dir {
        return true;
    }

    let file = normalized.rsplit('/').next().unwrap_or("");
    let stem = file_stem(file);
    match format {
        LocaleFormat::Json | LocaleFormat::Yaml => is_locale_code(stem),
        LocaleFormat::Arb => split_locale_suffix(stem).is_some(),
        LocaleFormat::Properties => {
            split_locale_suffix(stem).is_some()
                || matches!(stem, "messages" | "strings" | "translations" | "i18n")
        }
    }
}

pub fn parse_locale_file(path: &str, text: &str) -> Vec<KeyTarget> {
    let Some(format) = LocaleFormat::from_path(path) else {
        return Vec::new();
    };
    parse_document(path, text, format)
        .entries
        .into_iter()
        .map(|entry| {
            let line_index = LineIndex::new(text);
            KeyTarget {
                key: entry.key,
                namespace: String::new(),
                locale: String::new(),
                value: preview(&entry.value),
                path: path.to_owned(),
                range: Range::new(
                    line_index.position(text, entry.key_start),
                    line_index.position(text, entry.key_end),
                ),
            }
        })
        .map(|mut target| {
            let (locale, namespace) = identity_for(path, format);
            target.locale = locale;
            target.namespace = namespace;
            target
        })
        .collect()
}

pub fn parse_locale_document(path: &str, text: &str) -> Option<LocaleDocument> {
    let format = LocaleFormat::from_path(path)?;
    Some(parse_document(path, text, format))
}

fn parse_document(path: &str, text: &str, format: LocaleFormat) -> LocaleDocument {
    let mut document = LocaleDocument::new(path, format);
    if text.len() > MAX_LOCALE_BYTES {
        return document;
    }

    match format {
        LocaleFormat::Json | LocaleFormat::Arb => parse_json(text, &mut document),
        LocaleFormat::Yaml => parse_yaml(text, &mut document),
        LocaleFormat::Properties => parse_properties(text, &mut document),
    }

    if format == LocaleFormat::Arb {
        if let Some(locale) = document
            .entries
            .iter()
            .find(|entry| entry.key == "@@locale")
            .map(|entry| entry.value.clone())
            && !locale.is_empty()
        {
            document.locale = locale;
        }
        document.entries.retain(|entry| !entry.key.starts_with('@'));
    }
    document
}

fn join_key(parent: &str, leaf: &str) -> String {
    if parent.is_empty() {
        leaf.to_owned()
    } else {
        format!("{parent}.{leaf}")
    }
}

#[allow(clippy::too_many_arguments)]
fn push_entry(
    document: &mut LocaleDocument,
    parent: &str,
    leaf: String,
    value: &str,
    key_start: usize,
    key_end: usize,
    key_token_start: usize,
    key_token_end: usize,
    value_start: usize,
    value_end: usize,
) {
    if document.entries.len() >= MAX_KEYS_PER_FILE || leaf.is_empty() {
        return;
    }
    document.entries.push(LocaleEntry {
        key: join_key(parent, &leaf),
        value: value.to_owned(),
        key_start,
        key_end,
        key_token_start,
        key_token_end,
        value_start,
        value_end,
    });
}

// ---------------------------------------------------------------------------
// JSON and ARB

#[derive(Debug)]
struct JsonString {
    content_start: usize,
    content_end: usize,
    value: String,
}

fn parse_json(text: &str, document: &mut LocaleDocument) {
    let mut parser = JsonParser {
        text,
        pos: 0,
        document,
    };
    parser.skip_ws();
    if parser.peek() == Some(b'{') {
        parser.parse_object("", 0);
    }
}

struct JsonParser<'a, 'd> {
    text: &'a str,
    pos: usize,
    document: &'d mut LocaleDocument,
}

impl<'a> JsonParser<'a, '_> {
    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.pos).copied()
    }

    fn skip_ws(&mut self) {
        loop {
            while matches!(self.peek(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
                self.pos += 1;
            }
            if self.text[self.pos..].starts_with("//") {
                self.pos = self.text[self.pos..]
                    .find('\n')
                    .map_or(self.text.len(), |offset| self.pos + offset + 1);
                continue;
            }
            if self.text[self.pos..].starts_with("/*") {
                self.pos = self.text[self.pos + 2..]
                    .find("*/")
                    .map_or(self.text.len(), |offset| self.pos + 2 + offset + 2);
                continue;
            }
            break;
        }
    }

    fn parse_object(&mut self, prefix: &str, depth: usize) -> bool {
        if depth > MAX_DEPTH || self.peek() != Some(b'{') {
            return false;
        }
        let open = self.pos;
        let object_index = self.document.objects.len();
        self.document.objects.push(ObjectSpan {
            path: prefix.to_owned(),
            open,
            close: None,
            line_indent: line_indent(self.text, open),
            child_indent: None,
            empty: false,
        });
        self.pos += 1;
        self.skip_ws();
        if self.peek() == Some(b'}') {
            let close = self.pos;
            self.finish_object(object_index, close, true);
            self.pos += 1;
            return true;
        }

        loop {
            self.skip_ws();
            let key_token_start = self.pos;
            let Some(key) = self.parse_string() else {
                return false;
            };
            let key_token_end = self.pos;
            self.skip_ws();
            if self.peek() != Some(b':') {
                return false;
            }
            self.pos += 1;
            self.skip_ws();

            let full_key = join_key(prefix, &key.value);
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
                    let value_end = self.pos;
                    push_entry(
                        self.document,
                        prefix,
                        key.value,
                        &self.text[value_start..value_end],
                        key.content_start,
                        key.content_end,
                        key_token_start,
                        key_token_end,
                        value_start,
                        value_end,
                    );
                }
                Some(b'"') => {
                    let value_start = self.pos;
                    let Some(value) = self.parse_string() else {
                        return false;
                    };
                    let value_end = self.pos;
                    push_entry(
                        self.document,
                        prefix,
                        key.value,
                        &value.value,
                        key.content_start,
                        key.content_end,
                        key_token_start,
                        key_token_end,
                        value_start,
                        value_end,
                    );
                }
                Some(_) => {
                    let value_start = self.pos;
                    if !self.skip_scalar() {
                        return false;
                    }
                    let mut value_end = self.pos;
                    while value_end > value_start
                        && self
                            .text
                            .as_bytes()
                            .get(value_end - 1)
                            .is_some_and(u8::is_ascii_whitespace)
                    {
                        value_end -= 1;
                    }
                    push_entry(
                        self.document,
                        prefix,
                        key.value,
                        self.text[value_start..value_end].trim(),
                        key.content_start,
                        key.content_end,
                        key_token_start,
                        key_token_end,
                        value_start,
                        value_end,
                    );
                }
                None => return false,
            }

            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                    self.skip_ws();
                    if self.peek() == Some(b'}') {
                        let close = self.pos;
                        self.finish_object(object_index, close, false);
                        self.pos += 1;
                        return true;
                    }
                }
                Some(b'}') => {
                    let close = self.pos;
                    self.finish_object(object_index, close, false);
                    self.pos += 1;
                    return true;
                }
                _ => return false,
            }
        }
    }

    fn finish_object(&mut self, index: usize, close: usize, empty: bool) {
        let parent_indent = self.document.objects[index].line_indent.clone();
        let child_indent = if empty {
            Some(format!("{parent_indent}  "))
        } else {
            detect_json_child_indent(self.text, self.document.objects[index].open, close)
                .or_else(|| Some(format!("{parent_indent}  ")))
        };
        let object = &mut self.document.objects[index];
        object.close = Some(close);
        object.empty = empty;
        object.child_indent = child_indent;
    }

    fn parse_string(&mut self) -> Option<JsonString> {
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
                    let value = serde_json::from_str::<String>(literal).unwrap_or_else(|_| {
                        openidea_plugin::text::unescape_json(&self.text[content_start..content_end])
                    });
                    return Some(JsonString {
                        content_start,
                        content_end,
                        value,
                    });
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

fn detect_json_child_indent(text: &str, open: usize, close: usize) -> Option<String> {
    let mut offset = open + 1;
    while offset < close {
        let line_end = text[offset..]
            .find('\n')
            .map_or(close, |newline| (offset + newline).min(close));
        let line = &text[offset..line_end];
        if !line.trim().is_empty() {
            let indent = line_indent(text, offset);
            if indent.len() > line_indent(text, open).len() {
                return Some(indent);
            }
        }
        if line_end >= close {
            break;
        }
        offset = line_end + 1;
    }
    None
}

// ---------------------------------------------------------------------------
// YAML

#[derive(Debug)]
struct SourceLine {
    start: usize,
    content_end: usize,
    indent: usize,
    content_start: usize,
}

impl SourceLine {
    fn text<'a>(&self, source: &'a str) -> &'a str {
        source[self.start..self.content_end].trim_end_matches('\r')
    }

    fn trimmed<'a>(&self, source: &'a str) -> &'a str {
        self.text(source).trim()
    }

    fn is_blank(&self, source: &str) -> bool {
        self.trimmed(source).is_empty()
    }

    fn is_comment(&self, source: &str) -> bool {
        self.trimmed(source).starts_with('#')
    }
}

fn source_lines(text: &str) -> Vec<SourceLine> {
    let mut lines = Vec::new();
    let mut start = 0;
    while start <= text.len() {
        let line_end = text[start..]
            .find('\n')
            .map_or(text.len(), |offset| start + offset);
        let mut content_end = line_end;
        if content_end > start && text.as_bytes()[content_end - 1] == b'\r' {
            content_end -= 1;
        }
        let line = &text[start..content_end];
        let indent = line
            .bytes()
            .take_while(|byte| *byte == b' ' || *byte == b'\t')
            .count();
        lines.push(SourceLine {
            start,
            content_end,
            indent,
            content_start: start + indent,
        });
        if line_end >= text.len() {
            break;
        }
        start = line_end + 1;
    }
    lines
}

fn parse_yaml(text: &str, document: &mut LocaleDocument) {
    let lines = source_lines(text);
    let mut ancestors: Vec<YamlNode> = Vec::new();
    let mut index = 0;

    while index < lines.len() {
        let line = &lines[index];
        if line.is_blank(text) || line.is_comment(text) {
            index += 1;
            continue;
        }
        let Some(colon) = yaml_colon(text, line) else {
            index += 1;
            continue;
        };

        while ancestors
            .last()
            .is_some_and(|node| node.indent >= line.indent)
        {
            ancestors.pop();
        }
        let parent = ancestors
            .last()
            .map(|node| node.path.clone())
            .unwrap_or_default();

        let raw_key = text[line.content_start..colon].trim_end();
        let Some((leaf, key_start, key_end, token_start, token_end)) =
            parse_yaml_key(line.content_start, raw_key)
        else {
            index += 1;
            continue;
        };
        let full_key = join_key(&parent, &leaf);
        let after_colon = colon + 1;
        let value_start = skip_horizontal_ws(text, after_colon, line.content_end);
        let has_value = value_start < line.content_end;
        let next_content = next_yaml_content(&lines, index + 1, text);
        let has_child = next_content.is_some_and(|next| next.indent > line.indent);

        if !has_value && has_child {
            let node = YamlNode {
                path: full_key,
                indent: line.indent,
                line_index: index,
            };
            ancestors.push(node.clone());
            document.yaml_nodes.push(node);
            index += 1;
            continue;
        }

        if !has_value {
            // Keep an empty mapping as a possible insertion parent. A later
            // indented key turns it into a real map; `common:` is valid YAML
            // for both null and a mapping once children are added.
            let node = YamlNode {
                path: full_key.clone(),
                indent: line.indent,
                line_index: index,
            };
            ancestors.push(node.clone());
            document.yaml_nodes.push(node);
            push_entry(
                document,
                &parent,
                leaf,
                "",
                key_start,
                key_end,
                token_start,
                token_end,
                line.content_end,
                line.content_end,
            );
            index += 1;
            continue;
        }

        let value_text = &text[value_start..line.content_end];
        if value_text.starts_with(['|', '>']) {
            let mut block_end_line = index;
            let mut block_end = line.content_end;
            let mut preview = String::new();
            let mut j = index + 1;
            while j < lines.len() {
                let candidate = &lines[j];
                if !candidate.is_blank(text) && candidate.indent <= line.indent {
                    break;
                }
                if !candidate.is_blank(text) {
                    if !preview.is_empty() {
                        preview.push(' ');
                    }
                    preview.push_str(candidate.trimmed(text));
                }
                block_end_line = j;
                block_end = candidate.content_end;
                j += 1;
            }
            push_entry(
                document,
                &parent,
                leaf,
                &preview,
                key_start,
                key_end,
                token_start,
                token_end,
                value_start,
                block_end,
            );
            index = block_end_line + 1;
            continue;
        }

        let (value_end, decoded) = parse_yaml_value(text, value_start, line.content_end);
        push_entry(
            document,
            &parent,
            leaf,
            &decoded,
            key_start,
            key_end,
            token_start,
            token_end,
            value_start,
            value_end,
        );
        index += 1;
    }
}

fn next_yaml_content<'a>(
    lines: &'a [SourceLine],
    mut index: usize,
    text: &str,
) -> Option<&'a SourceLine> {
    while index < lines.len() {
        if !lines[index].is_blank(text) && !lines[index].is_comment(text) {
            return Some(&lines[index]);
        }
        index += 1;
    }
    None
}

fn yaml_colon(text: &str, line: &SourceLine) -> Option<usize> {
    let start = line.content_start;
    if text[start..line.content_end].trim_start().starts_with('{') {
        return None;
    }
    let mut quote = None;
    let mut escaped = false;
    let mut index = start;
    while index < line.content_end {
        let char = text[index..].chars().next()?;
        if escaped {
            escaped = false;
            index += char.len_utf8();
            continue;
        }
        if char == '\\' && quote == Some('"') {
            escaped = true;
            index += 1;
            continue;
        }
        if let Some(current) = quote {
            if char == current {
                if current == '\'' && text[index..].chars().nth(1) == Some('\'') {
                    index += 2;
                    continue;
                }
                quote = None;
            }
        } else if char == '"' || char == '\'' {
            quote = Some(char);
        } else if char == ':'
            && text[index + 1..line.content_end]
                .chars()
                .next()
                .is_none_or(|next| next.is_whitespace())
        {
            return Some(index);
        }
        index += char.len_utf8();
    }
    None
}

fn parse_yaml_key(line_start: usize, raw: &str) -> Option<(String, usize, usize, usize, usize)> {
    let token_start = line_start;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let leading = raw.find(trimmed).unwrap_or(0);
    let start = token_start + leading;
    let end = start + trimmed.len();
    if trimmed.starts_with('"') && trimmed.ends_with('"') && trimmed.len() >= 2 {
        let value = serde_json::from_str::<String>(trimmed).ok()?;
        Some((value, start + 1, end - 1, start, end))
    } else if trimmed.starts_with('\'') && trimmed.ends_with('\'') && trimmed.len() >= 2 {
        Some((
            trimmed[1..trimmed.len() - 1].replace("''", "'"),
            start + 1,
            end - 1,
            start,
            end,
        ))
    } else {
        Some((trimmed.to_owned(), start, end, start, end))
    }
}

fn parse_yaml_value(text: &str, start: usize, end: usize) -> (usize, String) {
    let raw = &text[start..end];
    if raw.starts_with('"') {
        let mut escaped = false;
        let mut index = start + 1;
        while index < end {
            let byte = text.as_bytes()[index];
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                let value = serde_json::from_str::<String>(&text[start..=index])
                    .unwrap_or_else(|_| text[start + 1..index].to_owned());
                return (index + 1, value);
            }
            index += 1;
        }
    }
    if raw.starts_with('\'') {
        let mut index = start + 1;
        while index < end {
            if text.as_bytes()[index] == b'\'' {
                if text.as_bytes().get(index + 1) == Some(&b'\'') {
                    index += 2;
                    continue;
                }
                return (index + 1, text[start + 1..index].replace("''", "'"));
            }
            index += 1;
        }
    }

    let mut value_end = end;
    let mut previous_whitespace = false;
    let mut index = start;
    while index < end {
        let byte = text.as_bytes()[index];
        if byte == b'#' && previous_whitespace {
            value_end = index;
            break;
        }
        previous_whitespace = byte.is_ascii_whitespace();
        index += 1;
    }
    while value_end > start && text.as_bytes()[value_end - 1].is_ascii_whitespace() {
        value_end -= 1;
    }
    (value_end, text[start..value_end].trim().to_owned())
}

// ---------------------------------------------------------------------------
// Java properties

fn parse_properties(text: &str, document: &mut LocaleDocument) {
    let lines = source_lines(text);
    let mut index = 0;
    while index < lines.len() {
        let line = &lines[index];
        let raw = line.text(text);
        let trimmed = raw.trim_start();
        if trimmed.is_empty() || trimmed.starts_with(['#', '!']) {
            index += 1;
            continue;
        }

        let key_start = line.content_start;
        let mut cursor = key_start;
        let mut escaped = false;
        let mut separator = None;
        let mut whitespace_separator = false;
        while cursor < line.content_end {
            let byte = text.as_bytes()[cursor];
            if escaped {
                escaped = false;
                cursor += 1;
                continue;
            }
            if byte == b'\\' {
                escaped = true;
                cursor += 1;
                continue;
            }
            if byte == b'=' || byte == b':' {
                separator = Some(cursor);
                break;
            }
            if byte.is_ascii_whitespace() {
                whitespace_separator = true;
                break;
            }
            cursor += 1;
        }

        let key_end = cursor;
        let value_start;
        if let Some(position) = separator {
            value_start = skip_horizontal_ws(text, position + 1, line.content_end);
        } else if whitespace_separator {
            let after_key = skip_horizontal_ws(text, cursor, line.content_end);
            value_start = if text.as_bytes().get(after_key) == Some(&b'=')
                || text.as_bytes().get(after_key) == Some(&b':')
            {
                skip_horizontal_ws(text, after_key + 1, line.content_end)
            } else {
                after_key
            };
        } else {
            value_start = line.content_end;
        }

        let mut value_end = line.content_end;
        let mut end_line = index;
        while odd_trailing_backslashes(&text[value_start..value_end]) && end_line + 1 < lines.len()
        {
            end_line += 1;
            value_end = lines[end_line].content_end;
        }

        let key_raw = &text[key_start..key_end];
        let key = properties_unescape(key_raw);
        if !key.is_empty() {
            let parent = String::new();
            let leaf = key.clone();
            push_entry(
                document,
                &parent,
                leaf,
                &properties_unescape(&text[value_start..value_end]),
                key_start,
                key_end,
                key_start,
                key_end,
                value_start,
                value_end,
            );
        }
        index = end_line + 1;
    }
}

fn odd_trailing_backslashes(value: &str) -> bool {
    let mut count = 0;
    for byte in value.bytes().rev() {
        if byte != b'\\' {
            break;
        }
        count += 1;
    }
    count % 2 == 1
}

fn properties_unescape(raw: &str) -> String {
    let mut out = String::new();
    let mut chars = raw.chars();
    while let Some(char) = chars.next() {
        if char != '\\' {
            out.push(char);
            continue;
        }
        let Some(escaped) = chars.next() else {
            out.push('\\');
            break;
        };
        match escaped {
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            't' => out.push('\t'),
            'f' => out.push('\u{000c}'),
            '\n' => {
                while matches!(chars.clone().next(), Some(' ' | '\t' | '\r' | '\n')) {
                    chars.next();
                }
            }
            'u' => {
                let digits: String = chars.by_ref().take(4).collect();
                if digits.len() == 4
                    && let Ok(code) = u32::from_str_radix(&digits, 16)
                    && let Some(char) = char::from_u32(code)
                {
                    out.push(char);
                    continue;
                }
                out.push('u');
                out.push_str(&digits);
            }
            other => out.push(other),
        }
    }
    out
}

fn properties_escape(value: &str, key: bool) -> String {
    let mut out = String::new();
    for char in value.chars() {
        match char {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{000c}' => out.push_str("\\f"),
            '=' | ':' if key => {
                out.push('\\');
                out.push(char);
            }
            ' ' if key => {
                out.push('\\');
                out.push(' ');
            }
            _ => out.push(char),
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Editing

/// Update an existing key or insert it in every necessary nested object.
pub fn upsert_value(path: &str, text: &str, key: &str, value: &str) -> Result<String, String> {
    if key.trim().is_empty() {
        return Err("translation key must not be empty".into());
    }
    let document = parse_document_for_edit(path, text)?;
    if let Some(edits) = value_edits(&document, key, value) {
        return Ok(apply_edits(text, edits));
    }

    match document.format {
        LocaleFormat::Json | LocaleFormat::Arb => insert_json_value(&document, text, key, value),
        LocaleFormat::Yaml => insert_yaml_value(&document, text, key, value),
        LocaleFormat::Properties => append_properties_value(text, key, value),
    }
}

/// Rename a key in one locale document. JSON/YAML renames stay in the same
/// parent object; Properties keys are flat and may change arbitrarily.
pub fn rename_key(path: &str, text: &str, old_key: &str, new_key: &str) -> Result<String, String> {
    let document = parse_document_for_edit(path, text)?;
    let entries: Vec<&LocaleEntry> = document
        .entries
        .iter()
        .filter(|entry| entry.key == old_key)
        .collect();
    if entries.is_empty() {
        return Err(format!("key not found: {old_key}"));
    }

    let destination_exists = document.entries.iter().any(|entry| entry.key == new_key)
        || match document.format {
            LocaleFormat::Json | LocaleFormat::Arb | LocaleFormat::Yaml => {
                document.has_object(new_key)
                    || document.entries.iter().any(|entry| {
                        entry
                            .key
                            .strip_prefix(new_key)
                            .is_some_and(|rest| rest.starts_with('.'))
                    })
            }
            LocaleFormat::Properties => false,
        };
    if destination_exists {
        return Err(format!("destination key already exists: {new_key}"));
    }

    let replacement = match document.format {
        LocaleFormat::Properties => properties_escape(new_key, true),
        LocaleFormat::Json | LocaleFormat::Arb => {
            if parent_of(old_key) != parent_of(new_key) {
                return Err("moving a key between nested objects is not supported; rename its last segment instead".into());
            }
            json_quote(&leaf_of(new_key))
        }
        LocaleFormat::Yaml => {
            if parent_of(old_key) != parent_of(new_key) {
                return Err("moving a key between nested objects is not supported; rename its last segment instead".into());
            }
            yaml_key(&leaf_of(new_key))
        }
    };

    let edits = entries
        .into_iter()
        .map(|entry| {
            (
                entry.key_token_start,
                entry.key_token_end,
                replacement.clone(),
            )
        })
        .collect();
    Ok(apply_edits(text, edits))
}

fn parse_document_for_edit(path: &str, text: &str) -> Result<LocaleDocument, String> {
    let format = LocaleFormat::from_path(path)
        .ok_or_else(|| format!("unsupported locale extension: {path}"))?;
    if text.len() > MAX_LOCALE_BYTES {
        return Err("locale file exceeds the 2 MiB edit limit".into());
    }
    Ok(parse_document(path, text, format))
}

fn value_edits(
    document: &LocaleDocument,
    key: &str,
    value: &str,
) -> Option<Vec<(usize, usize, String)>> {
    let entries: Vec<&LocaleEntry> = document
        .entries
        .iter()
        .filter(|entry| entry.key == key)
        .collect();
    if entries.is_empty() {
        return None;
    }
    let encoded = match document.format {
        LocaleFormat::Json | LocaleFormat::Arb => json_quote(value),
        LocaleFormat::Yaml => json_quote(value),
        LocaleFormat::Properties => properties_escape(value, false),
    };
    Some(
        entries
            .into_iter()
            .map(|entry| (entry.value_start, entry.value_end, encoded.clone()))
            .collect(),
    )
}

fn insert_json_value(
    document: &LocaleDocument,
    text: &str,
    key: &str,
    value: &str,
) -> Result<String, String> {
    let segments: Vec<&str> = key
        .split('.')
        .filter(|segment| !segment.is_empty())
        .collect();
    if segments.is_empty() {
        return Err("translation key must contain a non-empty segment".into());
    }

    let mut parent_length = segments.len() - 1;
    while parent_length > 0 {
        let parent = segments[..parent_length].join(".");
        if document.has_object(&parent) {
            break;
        }
        if document.entries.iter().any(|entry| entry.key == parent) {
            return Err(format!(
                "{parent:?} is a scalar and cannot contain child keys"
            ));
        }
        parent_length -= 1;
    }
    let parent_path = segments[..parent_length].join(".");
    let object = document
        .object(&parent_path)
        .or_else(|| {
            if parent_path.is_empty() {
                document.object("")
            } else {
                None
            }
        })
        .ok_or_else(|| "cannot insert into an incomplete JSON object".to_owned())?;
    let close = object
        .close
        .ok_or_else(|| "parent JSON object is incomplete".to_owned())?;
    let child_indent = object
        .child_indent
        .clone()
        .unwrap_or_else(|| format!("{}  ", object.line_indent));
    let unit = child_indent
        .strip_prefix(&object.line_indent)
        .filter(|unit| !unit.is_empty())
        .unwrap_or("  ")
        .to_owned();
    let remaining = &segments[parent_length..];
    let member = render_json_chain(remaining, value, &child_indent, &unit);

    let (offset, insertion) = if object.empty || text[object.open + 1..close].trim().is_empty() {
        (
            object.open + 1,
            format!("\n{member}\n{}", object.line_indent),
        )
    } else {
        (object.open + 1, format!("\n{member},"))
    };
    Ok(apply_edits(text, vec![(offset, offset, insertion)]))
}

fn render_json_chain(segments: &[&str], value: &str, indent: &str, unit: &str) -> String {
    let first = json_quote(segments[0]);
    if segments.len() == 1 {
        return format!("{indent}{first}: {}", json_quote(value));
    }
    let child_indent = format!("{indent}{unit}");
    format!(
        "{indent}{first}: {{\n{}\n{indent}}}",
        render_json_chain(&segments[1..], value, &child_indent, unit)
    )
}

fn insert_yaml_value(
    document: &LocaleDocument,
    text: &str,
    key: &str,
    value: &str,
) -> Result<String, String> {
    let segments: Vec<&str> = key
        .split('.')
        .filter(|segment| !segment.is_empty())
        .collect();
    if segments.is_empty() {
        return Err("translation key must contain a non-empty segment".into());
    }

    let mut parent_length = segments.len() - 1;
    let mut parent_node = None;
    while parent_length > 0 {
        let parent = segments[..parent_length].join(".");
        if let Some(node) = document.yaml_nodes.iter().find(|node| node.path == parent) {
            parent_node = Some(node);
            break;
        }
        if document.entries.iter().any(|entry| entry.key == parent) {
            return Err(format!(
                "{parent:?} is a scalar and cannot contain child keys"
            ));
        }
        parent_length -= 1;
    }
    let parent_path = segments[..parent_length].join(".");
    if parent_length > 0 && parent_node.is_none() {
        return Err(format!("parent mapping not found: {parent_path}"));
    }

    let lines = source_lines(text);
    let (offset, indent, unit) = if let Some(node) = parent_node {
        let offset = yaml_node_insert_offset(text, &lines, node);
        let child_indent =
            yaml_child_indent(text, &lines, node).unwrap_or_else(|| " ".repeat(node.indent + 2));
        let unit = child_indent[node.indent..].to_owned();
        (offset, child_indent, unit)
    } else {
        (text.len(), String::new(), "  ".to_owned())
    };

    let remaining = &segments[parent_length..];
    let member = render_yaml_chain(remaining, value, &indent, &unit);
    let mut prefix = String::new();
    if offset == text.len() && !text.is_empty() && !text.ends_with(['\n', '\r']) {
        prefix.push('\n');
    }
    let insertion = format!("{prefix}{member}");
    Ok(apply_edits(text, vec![(offset, offset, insertion)]))
}

fn yaml_node_insert_offset(text: &str, lines: &[SourceLine], node: &YamlNode) -> usize {
    for line in &lines[node.line_index + 1..] {
        if line.is_blank(text) {
            continue;
        }
        if line.indent <= node.indent {
            return line.start;
        }
    }
    text.len()
}

fn yaml_child_indent(text: &str, lines: &[SourceLine], node: &YamlNode) -> Option<String> {
    for line in &lines[node.line_index + 1..] {
        if line.is_blank(text) || line.is_comment(text) {
            continue;
        }
        if line.indent <= node.indent {
            break;
        }
        return Some(text[line.start..line.content_start].to_owned());
    }
    None
}

fn render_yaml_chain(segments: &[&str], value: &str, indent: &str, unit: &str) -> String {
    let first = yaml_key(segments[0]);
    if segments.len() == 1 {
        return format!("{indent}{first}: {}\n", json_quote(value));
    }
    let child_indent = format!("{indent}{unit}");
    format!(
        "{indent}{first}:\n{}",
        render_yaml_chain(&segments[1..], value, &child_indent, unit)
    )
}

fn append_properties_value(text: &str, key: &str, value: &str) -> Result<String, String> {
    let mut insertion = String::new();
    if !text.is_empty() && !text.ends_with(['\n', '\r']) {
        insertion.push('\n');
    }
    insertion.push_str(&properties_escape(key, true));
    insertion.push('=');
    insertion.push_str(&properties_escape(value, false));
    insertion.push('\n');
    Ok(apply_edits(text, vec![(text.len(), text.len(), insertion)]))
}

pub fn apply_byte_edits(text: &str, edits: Vec<(usize, usize, String)>) -> String {
    apply_edits(text, edits)
}

fn apply_edits(text: &str, mut edits: Vec<(usize, usize, String)>) -> String {
    edits.sort_by_key(|(start, end, _)| (*start, *end));
    let mut output = String::with_capacity(text.len() + 64);
    let mut cursor = 0;
    for (start, end, replacement) in edits {
        if start < cursor || end < start || end > text.len() {
            continue;
        }
        output.push_str(&text[cursor..start]);
        output.push_str(&replacement);
        cursor = end;
    }
    output.push_str(&text[cursor..]);
    output
}

fn parent_of(key: &str) -> &str {
    key.rsplit_once('.').map_or("", |(parent, _)| parent)
}

fn leaf_of(key: &str) -> String {
    key.rsplit('.').next().unwrap_or(key).to_owned()
}

fn json_quote(value: &str) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "\"\"".to_owned())
}

fn yaml_key(value: &str) -> String {
    if !value.is_empty()
        && value
            .chars()
            .all(|char| char.is_ascii_alphanumeric() || matches!(char, '_' | '-' | '.'))
    {
        value.to_owned()
    } else {
        json_quote(value)
    }
}

fn skip_horizontal_ws(text: &str, mut offset: usize, end: usize) -> usize {
    while offset < end && matches!(text.as_bytes()[offset], b' ' | b'\t') {
        offset += 1;
    }
    offset
}

fn line_indent(text: &str, offset: usize) -> String {
    let line_start = text[..offset].rfind('\n').map_or(0, |newline| newline + 1);
    text[line_start..offset]
        .bytes()
        .take_while(|byte| *byte == b' ' || *byte == b'\t')
        .map(char::from)
        .collect()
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
            .map(|char| char.len_utf16() as u32)
            .sum();
        Position::new(line as u32, character)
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
                .any(|target| target.key == "user.name" && target.value == "Name")
        );
        assert!(
            targets
                .iter()
                .any(|target| target.key == "count" && target.value == "2")
        );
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
        assert!(is_locale_path("/p/lib/l10n/app_en.arb"));
        assert!(is_locale_path(
            "/p/src/main/resources/i18n/messages.properties"
        ));
        assert!(is_locale_path(
            "/p/src/main/resources/messages_en.properties"
        ));
        assert!(!is_locale_path(
            "/p/src/main/resources/application.properties"
        ));
        assert!(!is_locale_path("/p/pubspec.yaml"));
    }

    #[test]
    fn long_values_are_bounded() {
        let value = "x".repeat(2_000);
        let text = format!("{{\"key\":\"{value}\"}}");
        let targets = parse_locale_file("/p/locales/en.json", &text);
        assert!(targets[0].value.chars().count() <= MAX_VALUE_CHARS);
    }

    #[test]
    fn parses_yaml_nested_maps_comments_and_values() {
        let text = r#"
# comment
common:
  save: Save
  cancel: 'Cancel now'
  multiline: |
    Hello
    world
count: 2
"#;
        let document = parse_locale_document("/p/locales/en/common.yaml", text).unwrap();
        assert_eq!(document.locale, "en");
        assert_eq!(document.namespace, "common");
        assert_eq!(document.entries.len(), 4);
        let save = document
            .entries
            .iter()
            .find(|entry| entry.key == "common.save")
            .unwrap();
        assert_eq!(save.value, "Save");
        let cancel = document
            .entries
            .iter()
            .find(|entry| entry.key == "common.cancel")
            .unwrap();
        assert_eq!(cancel.value, "Cancel now");
        let multiline = document
            .entries
            .iter()
            .find(|entry| entry.key == "common.multiline")
            .unwrap();
        assert_eq!(multiline.value, "Hello world");
    }

    #[test]
    fn parses_properties_and_arb_metadata() {
        let properties = "common.save=Save\ncommon.cancel: Cancel\\ now\nunicode=\\u4FDD\\u5B58\n";
        let document = parse_locale_document("/p/i18n/messages_en.properties", properties).unwrap();
        assert_eq!(document.locale, "en");
        assert_eq!(document.namespace, "messages");
        assert_eq!(
            document
                .entries
                .iter()
                .find(|entry| entry.key == "unicode")
                .unwrap()
                .value,
            "保存"
        );

        let arb = r#"{"@@locale":"zh","save":"保存","@save":{"description":"button"}}"#;
        let document = parse_locale_document("/p/l10n/app_en.arb", arb).unwrap();
        assert_eq!(document.locale, "zh");
        assert_eq!(document.entries.len(), 1);
        assert_eq!(document.entries[0].key, "save");
    }

    #[test]
    fn json_upsert_preserves_formatting_and_adds_nested_parents() {
        let text = "{\n  \"common\": {\n    \"save\": \"Save\"\n  }\n}\n";
        let updated = upsert_value(
            "/p/locales/en/translation.json",
            text,
            "common.delete",
            "Delete",
        )
        .unwrap();
        assert!(updated.contains("\"delete\": \"Delete\""));
        assert!(updated.contains("\"save\": \"Save\""));
        let reparsed = parse_locale_file("/p/locales/en/translation.json", &updated);
        assert!(reparsed.iter().any(|target| target.key == "common.delete"));

        let updated = upsert_value(
            "/p/locales/en/translation.json",
            &updated,
            "user.profile.name",
            "Name",
        )
        .unwrap();
        let reparsed = parse_locale_file("/p/locales/en/translation.json", &updated);
        assert!(
            reparsed
                .iter()
                .any(|target| target.key == "user.profile.name")
        );
    }

    #[test]
    fn json_value_update_and_leaf_rename_do_not_disturb_other_lines() {
        let text = "{\n  // not valid JSON, ignored by parser\n  \"save\": \"Old\"\n}";
        let updated = upsert_value("/p/locales/en.json", text, "save", "New").unwrap();
        assert!(updated.contains("// not valid JSON"));
        assert!(updated.contains("\"save\": \"New\""));

        let text =
            "{\n  \"common\": {\n    \"save\": \"Save\",\n    \"cancel\": \"Cancel\"\n  }\n}";
        let renamed = rename_key(
            "/p/locales/en/common.json",
            text,
            "common.save",
            "common.submit",
        )
        .unwrap();
        assert!(renamed.contains("\"submit\": \"Save\""));
        assert!(!renamed.contains("\"save\""));
        assert!(renamed.contains("\"cancel\": \"Cancel\""));
        assert!(
            rename_key(
                "/p/locales/en/common.json",
                text,
                "common.save",
                "other.save"
            )
            .is_err()
        );
    }

    #[test]
    fn yaml_upsert_updates_existing_and_inserts_under_existing_parent() {
        let text = "common:\n  save: Save\n  # keep me\nother: value\n";
        let updated =
            upsert_value("/p/locales/en/common.yaml", text, "common.save", "Submit").unwrap();
        assert!(updated.contains("save: \"Submit\""));
        assert!(updated.contains("# keep me"));

        let updated = upsert_value(
            "/p/locales/en/common.yaml",
            &updated,
            "common.delete",
            "Delete",
        )
        .unwrap();
        let reparsed = parse_locale_file("/p/locales/en/common.yaml", &updated);
        assert!(reparsed.iter().any(|target| target.key == "common.delete"));
        assert!(updated.contains("other: value"));

        let updated = upsert_value(
            "/p/locales/en/common.yaml",
            &updated,
            "new.parent.key",
            "New",
        )
        .unwrap();
        let reparsed = parse_locale_file("/p/locales/en/common.yaml", &updated);
        assert!(reparsed.iter().any(|target| target.key == "new.parent.key"));
    }

    #[test]
    fn yaml_can_add_first_child_to_empty_parent() {
        let text = "common:\nother: value\n";
        let updated =
            upsert_value("/p/locales/en/common.yaml", text, "common.save", "Save").unwrap();
        let reparsed = parse_locale_file("/p/locales/en/common.yaml", &updated);
        assert!(reparsed.iter().any(|target| target.key == "common.save"));
        assert!(updated.contains("other: value"));
    }

    #[test]
    fn properties_upsert_and_rename_are_flat() {
        let text = "common.save=Save\n";
        let updated = upsert_value(
            "/p/i18n/messages_en.properties",
            text,
            "common.save",
            "Submit",
        )
        .unwrap();
        assert!(updated.contains("common.save=Submit"));
        let updated = upsert_value(
            "/p/i18n/messages_en.properties",
            &updated,
            "common.delete",
            "Delete now",
        )
        .unwrap();
        assert!(updated.contains("common.delete=Delete now\n"));
        let renamed = rename_key(
            "/p/i18n/messages_en.properties",
            &updated,
            "common.save",
            "common.submit",
        )
        .unwrap();
        assert!(renamed.contains("common.submit=Submit"));
    }
}
