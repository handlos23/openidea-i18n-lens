//! Heuristic discovery of hardcoded UI strings for extraction code actions.
//!
//! This deliberately errs on the side of offering fewer extractions: imports,
//! object keys, translation-call arguments, URLs, class names and common test
//! or logging calls are excluded.

use openidea_plugin::Range;

use crate::locale::LineIndex;
use crate::source::SourceReference;

const MAX_STRING_CHARS: usize = 500;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CandidateContext {
    Literal,
    JsxAttribute,
    JsxText,
}

impl CandidateContext {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Literal => "literal",
            Self::JsxAttribute => "jsx-attribute",
            Self::JsxText => "jsx-text",
        }
    }

    pub fn parse(value: Option<&str>) -> Self {
        match value {
            Some("jsx-attribute") => Self::JsxAttribute,
            Some("jsx-text") => Self::JsxText,
            _ => Self::Literal,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HardcodedCandidate {
    pub value: String,
    /// Whole literal or trimmed JSX text range.
    pub token_start: usize,
    pub token_end: usize,
    pub range: Range,
    pub context: CandidateContext,
}

pub fn candidate_at(
    text: &str,
    language: &str,
    cursor: usize,
    translation_references: &[SourceReference],
) -> Option<HardcodedCandidate> {
    let bytes = text.as_bytes();
    let mut index = 0;
    let mut found = None;

    while index < bytes.len() {
        if bytes[index] == b'/' && bytes.get(index + 1) == Some(&b'/') {
            index = text[index..]
                .find('\n')
                .map_or(text.len(), |offset| index + offset + 1);
            continue;
        }
        if bytes[index] == b'/' && bytes.get(index + 1) == Some(&b'*') {
            index = text[index + 2..]
                .find("*/")
                .map_or(text.len(), |offset| index + 2 + offset + 2);
            continue;
        }
        if bytes[index] == b'<' && text[index..].starts_with("<!--") {
            index = text[index + 4..]
                .find("-->")
                .map_or(text.len(), |offset| index + 4 + offset + 3);
            continue;
        }

        if matches!(bytes[index], b'\'' | b'"' | b'`') {
            let quote = index;
            let literal = scan_literal(text, index);
            let in_translation_key = translation_references.iter().any(|reference| {
                reference.start < literal.content_end && reference.end > literal.content_start
            });
            if !literal.dynamic
                && !in_translation_key
                && quote <= cursor
                && cursor <= literal.next
                && is_extractable(text, language, quote, &literal)
            {
                let context = literal_context(text, quote);
                let raw = &text[literal.content_start..literal.content_end];
                let value = openidea_plugin::text::unescape_json(raw);
                let line_index = LineIndex::new(text);
                found = Some(HardcodedCandidate {
                    value,
                    token_start: quote,
                    token_end: literal.next,
                    range: Range::new(
                        line_index.position(text, quote),
                        line_index.position(text, literal.next),
                    ),
                    context,
                });
            }
            index = literal.next.max(quote + 1);
            continue;
        }
        index += 1;
    }
    found.or_else(|| jsx_text_candidate_at(text, language, cursor))
}

fn jsx_text_candidate_at(text: &str, language: &str, cursor: usize) -> Option<HardcodedCandidate> {
    if !matches!(
        language,
        "javascriptreact" | "typescriptreact" | "vue" | "svelte"
    ) {
        return None;
    }
    let open_start = text[..cursor].rfind('<')?;
    let opening = &text[open_start..];
    if opening.starts_with("</") || opening.starts_with("<!--") {
        return None;
    }
    let open_end = tag_end(text, open_start)?;
    if open_end >= cursor || text.as_bytes().get(open_end.wrapping_sub(1)) == Some(&b'/') {
        return None;
    }
    let tag_name = text[open_start + 1..open_end]
        .split(|char: char| char.is_whitespace() || char == '>' || char == '/')
        .next()
        .unwrap_or("");
    if matches!(tag_name, "script" | "style" | "pre" | "code") {
        return None;
    }

    let relative_close = text[cursor..].find('<')?;
    let close_start = cursor + relative_close;
    if !text[close_start..].starts_with("</") {
        return None;
    }
    let content = &text[open_end + 1..close_start];
    if content.contains(['{', '}']) {
        return None;
    }
    let trimmed = content.trim();
    if !acceptable_value(trimmed) {
        return None;
    }
    let leading = content.len() - content.trim_start().len();
    let trailing = content.len() - content.trim_end().len();
    let start = open_end + 1 + leading;
    let end = close_start - trailing;
    if cursor < start || cursor > end {
        return None;
    }
    let line_index = LineIndex::new(text);
    Some(HardcodedCandidate {
        value: trimmed.split_whitespace().collect::<Vec<_>>().join(" "),
        token_start: start,
        token_end: end,
        range: Range::new(
            line_index.position(text, start),
            line_index.position(text, end),
        ),
        context: CandidateContext::JsxText,
    })
}

fn tag_end(text: &str, start: usize) -> Option<usize> {
    let mut quote = None;
    let mut escaped = false;
    let mut index = start + 1;
    while index < text.len() {
        let byte = text.as_bytes()[index];
        if escaped {
            escaped = false;
        } else if byte == b'\\' && quote == Some(b'"') {
            escaped = true;
        } else if let Some(current) = quote {
            if byte == current {
                quote = None;
            }
        } else if byte == b'"' || byte == b'\'' {
            quote = Some(byte);
        } else if byte == b'>' {
            return Some(index);
        }
        index += 1;
    }
    None
}

struct Literal {
    content_start: usize,
    content_end: usize,
    next: usize,
    dynamic: bool,
}

fn scan_literal(text: &str, start: usize) -> Literal {
    let quote = text.as_bytes()[start];
    let mut index = start + 1;
    let content_start = index;
    let mut dynamic = false;
    while index < text.len() {
        let byte = text.as_bytes()[index];
        if byte == b'\\' {
            index = (index + 2).min(text.len());
            continue;
        }
        if byte == quote {
            return Literal {
                content_start,
                content_end: index,
                next: index + 1,
                dynamic,
            };
        }
        if quote != b'`' && matches!(byte, b'\n' | b'\r') {
            return Literal {
                content_start,
                content_end: index,
                next: index,
                dynamic,
            };
        }
        if quote == b'`' && byte == b'$' && text.as_bytes().get(index + 1) == Some(&b'{') {
            dynamic = true;
        }
        index += 1;
    }
    Literal {
        content_start,
        content_end: text.len(),
        next: text.len(),
        dynamic,
    }
}

fn is_extractable(text: &str, language: &str, quote: usize, literal: &Literal) -> bool {
    let value =
        openidea_plugin::text::unescape_json(&text[literal.content_start..literal.content_end]);
    if !acceptable_value(&value) {
        return false;
    }

    let before = text[..quote].trim_end();
    if before.ends_with("from")
        || before.ends_with("import")
        || before.ends_with("require(")
        || before.ends_with("import(")
    {
        return false;
    }

    if before.ends_with('(') {
        let call_prefix = before.strip_suffix('(').unwrap_or(before);
        let chain = trailing_identifier(call_prefix);
        let base = chain.rsplit('.').next().unwrap_or("");
        if matches!(
            base,
            "require"
                | "fetch"
                | "describe"
                | "it"
                | "test"
                | "expect"
                | "console"
                | "log"
                | "debug"
                | "warn"
                | "error"
                | "setAttribute"
                | "querySelector"
                | "getElementById"
        ) || chain.contains("console.")
            || chain.contains("expect(")
        {
            return false;
        }
    }

    let after = text[literal.content_end..]
        .trim_start_matches(['"', '\'', '`'])
        .trim_start();
    if after.starts_with(':') && (before.ends_with(['{', ','])) {
        return false;
    }

    if inside_markup_tag(text, quote)
        && let Some(attribute) = jsx_attribute(before)
    {
        if is_technical_attribute(&attribute) {
            return false;
        }
        // JSX attributes need an expression container. Vue/Svelte need a
        // different binding form (and possibly an attribute-name rewrite), so
        // v0.2 declines those instead of producing invalid template syntax.
        if !matches!(language, "javascriptreact" | "typescriptreact") {
            return false;
        }
    }
    true
}

fn literal_context(text: &str, quote: usize) -> CandidateContext {
    if inside_markup_tag(text, quote) && jsx_attribute(text[..quote].trim_end()).is_some() {
        CandidateContext::JsxAttribute
    } else {
        CandidateContext::Literal
    }
}

fn inside_markup_tag(text: &str, offset: usize) -> bool {
    let Some(last_open) = text[..offset].rfind('<') else {
        return false;
    };
    let last_close = text[..offset].rfind('>');
    if last_close.is_some_and(|close| close > last_open) {
        return false;
    }
    let opening = &text[last_open..];
    !opening.starts_with("</") && !opening.starts_with("<!--")
}

fn acceptable_value(value: &str) -> bool {
    let char_count = value.chars().count();
    if !(2..=MAX_STRING_CHARS).contains(&char_count)
        || value.contains(['\n', '\r'])
        || !value.chars().any(char::is_alphabetic)
    {
        return false;
    }
    if value.contains("://")
        || value.starts_with(['/', '\\', '.', '#', '@', '<', '>'])
        || value.contains("${")
        || looks_like_technical_token(value)
    {
        return false;
    }
    true
}

fn looks_like_technical_token(value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.contains(char::is_whitespace) {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "get" | "post" | "put" | "patch" | "delete" | "true" | "false" | "null" | "undefined"
    ) || lower.starts_with("data:")
        || lower.starts_with("application/")
        || lower.starts_with("text/")
        || lower.starts_with("image/")
    {
        return true;
    }
    if trimmed.contains('/') || trimmed.contains('\\') || trimmed.contains('=') {
        return true;
    }
    if trimmed.contains('.')
        && trimmed
            .rsplit('.')
            .next()
            .is_some_and(|extension| extension.len() <= 5)
    {
        return true;
    }
    if trimmed
        .chars()
        .all(|char| char.is_ascii_uppercase() || matches!(char, '_' | '-' | '0'..='9'))
        && trimmed.contains('_')
    {
        return true;
    }
    false
}

fn trailing_identifier(prefix: &str) -> &str {
    let start = prefix
        .char_indices()
        .rev()
        .find_map(|(index, char)| {
            if char.is_ascii_alphanumeric() || matches!(char, '_' | '$' | '.') {
                None
            } else {
                Some(index + char.len_utf8())
            }
        })
        .unwrap_or(0);
    &prefix[start..]
}

fn jsx_attribute(before: &str) -> Option<String> {
    let prefix = before.strip_suffix('=')?.trim_end();
    let start = prefix
        .char_indices()
        .rev()
        .find_map(|(index, char)| {
            if char.is_ascii_alphanumeric() || matches!(char, '_' | '-' | ':' | '$') {
                None
            } else {
                Some(index + char.len_utf8())
            }
        })
        .unwrap_or(0);
    let name = &prefix[start..];
    (!name.is_empty()).then(|| name.to_ascii_lowercase())
}

fn is_technical_attribute(name: &str) -> bool {
    matches!(
        name,
        "id" | "key"
            | "ref"
            | "type"
            | "name"
            | "value"
            | "href"
            | "src"
            | "role"
            | "lang"
            | "dir"
            | "target"
            | "rel"
            | "method"
            | "action"
            | "enctype"
            | "htmlfor"
            | "class"
            | "classname"
            | "style"
            | "slot"
            | "part"
            | "testid"
            | "data-testid"
    ) || name.starts_with("data-")
        || name.starts_with("aria-") && name != "aria-label" && name != "aria-description"
}

pub fn default_key(value: &str) -> String {
    let mut words = Vec::new();
    let mut current = String::new();
    for char in value.chars() {
        if char.is_alphanumeric() {
            current.push(char);
        } else if !current.is_empty() {
            words.push(std::mem::take(&mut current));
        }
        if words.len() >= 6 {
            break;
        }
    }
    if !current.is_empty() && words.len() < 6 {
        words.push(current);
    }
    if words.is_empty() {
        return "extracted.text".to_owned();
    }

    let mut slug = String::new();
    for (index, word) in words.iter().enumerate() {
        if index == 0 {
            slug.push_str(&word.to_lowercase());
        } else {
            let mut chars = word.chars();
            if let Some(first) = chars.next() {
                slug.push_str(&first.to_uppercase().to_string());
                slug.push_str(&chars.as_str().to_lowercase());
            }
        }
    }
    if slug.is_empty() {
        slug = "text".to_owned();
    }
    format!("extracted.{slug}")
}

pub fn replacement(
    language: &str,
    context: CandidateContext,
    expression: &str,
    quoted_key: &str,
) -> String {
    let call = format!("{expression}({quoted_key})");
    match context {
        CandidateContext::Literal => call,
        CandidateContext::JsxAttribute => format!("{{{call}}}"),
        CandidateContext::JsxText if language == "vue" => {
            format!("{{{{ {call} }}}}")
        }
        CandidateContext::JsxText => format!("{{{call}}}"),
    }
}

pub fn call_expression(language: &str, text: &str, offset: usize) -> &'static str {
    if matches!(language, "vue" | "svelte") && !inside_script(text, offset) {
        return "$t";
    }
    if text.contains("$t(") {
        "$t"
    } else if text.contains("i18n.global.t(") {
        "i18n.global.t"
    } else if text.contains("i18n.t(") {
        "i18n.t"
    } else {
        "t"
    }
}

fn inside_script(text: &str, offset: usize) -> bool {
    let open = text[..offset].rfind("<script");
    let close = text[..offset].rfind("</script>");
    open.is_some_and(|start| close.is_none_or(|end| start > end))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_ui_strings_but_skips_technical_literals() {
        let source = r#"
import x from "./x";
const a = "Save changes";
const b = "https://example.com";
const c = "application/json";
const d = foo("hello");
const e = <button className="primary">Save</button>;
const f = <input placeholder="Enter your name" />;
const g = <div data-testid="submit" />;
// t("commented.key")
"#;
        let refs = crate::source::scan_references(source);
        for needle in ["Save changes", "hello", "Enter your name"] {
            let offset = source.find(needle).unwrap();
            assert!(
                candidate_at(source, "typescriptreact", offset, &refs).is_some(),
                "expected candidate {needle}"
            );
        }
        for needle in [
            "./x",
            "https://example.com",
            "application/json",
            "primary",
            "submit",
        ] {
            let offset = source.find(needle).unwrap();
            assert!(
                candidate_at(source, "typescriptreact", offset, &refs).is_none(),
                "unexpected candidate {needle}"
            );
        }
    }

    #[test]
    fn skips_existing_translation_keys_and_comments() {
        let source = "const x = t('common.save');\n// const y = 'Commented text';";
        let refs = crate::source::scan_references(source);
        let offset = source.find("common.save").unwrap();
        assert!(candidate_at(source, "typescriptreact", offset, &refs).is_none());
        let offset = source.find("Commented text").unwrap();
        assert!(candidate_at(source, "typescriptreact", offset, &refs).is_none());
    }

    #[test]
    fn finds_raw_jsx_and_vue_text() {
        let source = "const view = <button>Save changes</button>;";
        let offset = source.find("Save changes").unwrap();
        let candidate = candidate_at(source, "typescriptreact", offset, &[]).unwrap();
        assert_eq!(candidate.context, CandidateContext::JsxText);
        assert_eq!(candidate.value, "Save changes");

        let source = "<template><span>用户名称</span></template>";
        let offset = source.find("用户名称").unwrap();
        let candidate = candidate_at(source, "vue", offset, &[]).unwrap();
        assert_eq!(candidate.context, CandidateContext::JsxText);
        assert_eq!(candidate.value, "用户名称");
    }

    #[test]
    fn marks_jsx_attributes_and_declines_vue_attributes() {
        let source = r#"const C = () => <input placeholder="Enter your name" />;"#;
        let offset = source.find("Enter your name").unwrap();
        let candidate = candidate_at(source, "typescriptreact", offset, &[]).unwrap();
        assert_eq!(candidate.context, CandidateContext::JsxAttribute);
        assert_eq!(
            replacement(
                "typescriptreact",
                candidate.context,
                "t",
                r#""extracted.name""#
            ),
            r#"{t("extracted.name")}"#
        );
        assert!(candidate_at(source, "vue", offset, &[]).is_none());
    }

    #[test]
    fn derives_a_stable_default_key() {
        assert_eq!(default_key("Save changes now"), "extracted.saveChangesNow");
        assert_eq!(default_key("你好，世界"), "extracted.你好世界");
    }
}
