//! Syntactic discovery of static translation keys in JavaScript/TypeScript,
//! JSX/TSX, Vue and Svelte sources. This intentionally does not attempt to be
//! a JavaScript parser: it skips strings and comments, then only accepts a
//! small set of common call shapes.

use crate::locale::LineIndex;
use openidea_plugin::Range;
use openidea_plugin::text::unescape_json;

const MAX_REFERENCES: usize = 2_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceReference {
    pub key: String,
    /// Byte offsets of the key contents, excluding quotes.
    pub start: usize,
    pub end: usize,
    pub range: Range,
}

pub fn scan_references(text: &str) -> Vec<SourceReference> {
    let line_index = LineIndex::new(text);
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;

    while i < bytes.len() && out.len() < MAX_REFERENCES {
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'/') {
            i = skip_line_comment(text, i);
            continue;
        }
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i = skip_block_comment(text, i);
            continue;
        }
        if bytes[i] == b'<' && text[i..].starts_with("<!--") {
            i = text[i + 4..]
                .find("-->")
                .map_or(text.len(), |n| i + 4 + n + 3);
            continue;
        }

        if matches!(bytes[i], b'\'' | b'"' | b'`') {
            let quote_pos = i;
            let literal = scan_literal(text, i);
            let concatenated = literal.next > literal.content_end
                && text[literal.next..].trim_start().starts_with('+');
            if !literal.dynamic
                && !concatenated
                && (is_translation_call(text, quote_pos) || is_trans_key_attribute(text, quote_pos))
            {
                let raw = &text[literal.content_start..literal.content_end];
                out.push(SourceReference {
                    key: unescape_json(raw),
                    start: literal.content_start,
                    end: literal.content_end,
                    range: Range::new(
                        line_index.position(text, literal.content_start),
                        line_index.position(text, literal.content_end),
                    ),
                });
            }
            i = literal.next;
            continue;
        }

        i += 1;
    }

    out
}

pub fn reference_at(refs: &[SourceReference], cursor: usize) -> Option<&SourceReference> {
    refs.iter()
        .find(|reference| reference.start <= cursor && cursor <= reference.end)
}

/// Split `common:button.save` into namespace and key. A colon in an ordinary
/// dotted key is left alone.
pub fn split_namespace_for_edit(value: &str) -> (Option<&str>, &str) {
    if let Some((namespace, key)) = value.split_once(':')
        && !namespace.is_empty()
        && namespace
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
    {
        return (Some(namespace), key);
    }
    (None, value)
}

fn skip_line_comment(text: &str, start: usize) -> usize {
    text[start..]
        .find('\n')
        .map_or(text.len(), |offset| start + offset + 1)
}

fn skip_block_comment(text: &str, start: usize) -> usize {
    text[start + 2..]
        .find("*/")
        .map_or(text.len(), |offset| start + 2 + offset + 2)
}

struct Literal {
    content_start: usize,
    content_end: usize,
    next: usize,
    dynamic: bool,
}

fn scan_literal(text: &str, start: usize) -> Literal {
    let quote = text.as_bytes()[start];
    let mut i = start + 1;
    let content_start = i;
    let mut dynamic = false;

    while i < text.len() {
        let byte = text.as_bytes()[i];
        if byte == b'\\' {
            i = (i + 2).min(text.len());
            continue;
        }
        if byte == quote {
            return Literal {
                content_start,
                content_end: i,
                next: i + 1,
                dynamic,
            };
        }
        if quote != b'`' && (byte == b'\n' || byte == b'\r') {
            return Literal {
                content_start,
                content_end: i,
                next: i,
                dynamic,
            };
        }
        if quote == b'`' && byte == b'$' && text.as_bytes().get(i + 1) == Some(&b'{') {
            dynamic = true;
        }
        i += 1;
    }

    Literal {
        content_start,
        content_end: text.len(),
        next: text.len(),
        dynamic,
    }
}

fn is_translation_call(text: &str, quote_pos: usize) -> bool {
    let before = text[..quote_pos].trim_end();
    let Some(prefix) = before.strip_suffix('(') else {
        return false;
    };
    let chain = trailing_chain(prefix);
    if chain == ".t" {
        // `useTranslation().t(...)`; an arbitrary `object?.t(...)` is not
        // treated as an i18n call.
        let before_chain = &prefix[..prefix.len() - chain.len()];
        return before_chain.trim_end().ends_with(')');
    }
    is_t_chain(chain)
}

fn trailing_chain(prefix: &str) -> &str {
    let bytes = prefix.as_bytes();
    let mut start = bytes.len();
    while start > 0 {
        let byte = bytes[start - 1];
        if byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$' | b'.') {
            start -= 1;
        } else {
            break;
        }
    }
    &prefix[start..]
}

fn is_t_chain(chain: &str) -> bool {
    if chain == "$t" {
        return true;
    }
    let Some(method) = chain.rsplit('.').next() else {
        return false;
    };
    if method != "t" {
        return false;
    }
    if matches!(chain, "t" | ".t") {
        return true;
    }
    let base = chain.strip_suffix(".t").unwrap_or("");
    base.to_ascii_lowercase().contains("i18n")
}

/// `<Trans i18nKey="save" />` and `i18nKey={'save'}`.
fn is_trans_key_attribute(text: &str, quote_pos: usize) -> bool {
    let mut before = text[..quote_pos].trim_end();
    if before.ends_with('{') {
        before = before[..before.len() - 1].trim_end();
    }
    let Some(prefix) = before.strip_suffix('=') else {
        return false;
    };
    let prefix = prefix.trim_end();
    let Some(element_prefix) = prefix.strip_suffix("i18nKey") else {
        return false;
    };
    !element_prefix
        .chars()
        .next_back()
        .is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | ':'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use openidea_plugin::text;

    #[test]
    fn finds_common_translation_calls_and_trans_attribute() {
        let source = r#"
const a = t("common.save");
const b = $t('common.cancel');
const c = i18n.t("user.name");
const d = i18n.global.t("user.age");
const e = <Trans i18nKey="validation.required" />;
const f = <Trans i18nKey={'validation.email'} />;
"#;
        let refs = scan_references(source);
        assert_eq!(
            refs.iter().map(|r| r.key.as_str()).collect::<Vec<_>>(),
            [
                "common.save",
                "common.cancel",
                "user.name",
                "user.age",
                "validation.required",
                "validation.email"
            ]
        );
    }

    #[test]
    fn ignores_non_translation_calls_comments_and_dynamic_keys() {
        let source = r#"
foo.t("not.translation");
foo?.t("also.not.translation");
const x = other("also.not");
// t("commented.key")
/* $t("blocked.key") */
const y = t(`dynamic.${id}`);
const y2 = t("runtime." + suffix);
const z = t("static.key");
const html = "<!-- t('html.comment') -->";
"#;
        let refs = scan_references(source);
        assert_eq!(refs.len(), 1);
        assert_eq!(refs[0].key, "static.key");
    }

    #[test]
    fn supports_whitespace_and_unterminated_typing() {
        let source = "const x = t(\n  \"common.sa";
        let refs = scan_references(source);
        assert_eq!(refs.len(), 1);
        assert_eq!(refs[0].key, "common.sa");
    }

    #[test]
    fn ranges_use_utf16_columns() {
        let source = "const 😀 = 1; t(\"common.save\");";
        let refs = scan_references(source);
        let start = text::offset(source, refs[0].range.start).unwrap();
        let end = text::offset(source, refs[0].range.end).unwrap();
        assert_eq!(&source[start..end], "common.save");
    }
}
