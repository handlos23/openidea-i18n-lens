//! i18n Lens: completion, hover, navigation and missing-key diagnostics for
//! i18next/vue-i18n projects with JSON locale files.
//!
//! The index is intentionally conventional and read-only. It uses the project
//! file index and unsaved editor contents through `project.read`, requires no
//! network or process permission, and caches results for a few seconds.

mod locale;
mod source;

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use openidea_plugin::hover::{Hover, HoverProvider};
use openidea_plugin::providers::{CompletionItem, CompletionKind, Document, Providers};
use openidea_plugin::{
    Diagnostic, Error, Invocation, Location, NotificationLevel, Plugin, Position, Project,
    Severity, register_plugin,
};

use crate::locale::{KeyTarget, is_locale_path, parse_locale_file};
use crate::source::{SourceReference, reference_at, scan_references};

const INDEX_TTL: Duration = Duration::from_secs(5);
const MAX_JSON_FILES: u32 = 2_000;
const MAX_LOCALE_FILES: usize = 64;
const MAX_TOTAL_TARGETS: usize = 20_000;
const MAX_COMPLETIONS: usize = 200;
const MAX_DEFINITIONS: usize = 32;
const MAX_HOVER_LOCALES: usize = 8;
const MAX_DIAGNOSTICS: usize = 200;

#[derive(Default)]
struct TranslationIndex {
    files: usize,
    by_key: BTreeMap<String, Vec<KeyTarget>>,
}

impl TranslationIndex {
    fn is_empty(&self) -> bool {
        self.by_key.is_empty()
    }

    fn matches(&self, key: &str, namespace: Option<&str>) -> Vec<&KeyTarget> {
        self.by_key
            .get(key)
            .into_iter()
            .flatten()
            .filter(|target| namespace.is_none_or(|ns| target.namespace == ns))
            .collect()
    }
}

struct CachedIndex {
    built_at: Instant,
    index: TranslationIndex,
}

#[derive(Default)]
pub struct I18nLens {
    projects: BTreeMap<String, CachedIndex>,
}

impl I18nLens {
    fn ensure_index(&mut self, doc_path: &str) -> Option<&TranslationIndex> {
        let project = project_of(doc_path)?;
        let root = project.root().ok()?;
        let stale = self
            .projects
            .get(&root)
            .is_none_or(|cached| cached.built_at.elapsed() >= INDEX_TTL);
        if stale {
            let index = build_index(&project);
            self.projects.insert(
                root.clone(),
                CachedIndex {
                    built_at: Instant::now(),
                    index,
                },
            );
        }
        self.projects.get(&root).map(|cached| &cached.index)
    }
}

fn project_of(path: &str) -> Option<Project> {
    host_projects()?
        .into_iter()
        .filter(|project| project.root().is_ok_and(|root| is_under(path, &root)))
        .max_by_key(|project| project.root().map(|root| root.len()).unwrap_or(0))
}

fn host_projects() -> Option<Vec<Project>> {
    openidea_plugin::host::projects().ok()
}

fn is_under(path: &str, root: &str) -> bool {
    path.strip_prefix(root).is_some_and(|rest| {
        rest.is_empty() || root.ends_with(['/', '\\']) || rest.starts_with(['/', '\\'])
    })
}

fn build_index(project: &Project) -> TranslationIndex {
    let paths = project
        .find_files("**/*.json", MAX_JSON_FILES)
        .unwrap_or_default();
    let mut index = TranslationIndex::default();
    let mut total_targets = 0usize;

    for path in paths
        .into_iter()
        .filter(|path| is_locale_path(path))
        .take(MAX_LOCALE_FILES)
    {
        if total_targets >= MAX_TOTAL_TARGETS {
            break;
        }
        let Ok(text) = project.read_file(&path) else {
            continue;
        };
        let targets = parse_locale_file(&path, &text);
        if targets.is_empty() {
            continue;
        }
        index.files += 1;
        total_targets += targets.len();
        for target in targets {
            index
                .by_key
                .entry(target.key.clone())
                .or_default()
                .push(target);
        }
    }
    index
}

/// Split `common:button.save` into namespace `common` and key `button.save`.
/// A colon in an ordinary dotted key is left alone.
fn split_namespace(value: &str) -> (Option<&str>, &str) {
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

fn is_default_namespace(namespace: &str) -> bool {
    matches!(namespace, "translation" | "default")
}

fn prefix_matches(key: &str, prefix: &str) -> bool {
    if prefix.is_empty() {
        return true;
    }
    key.to_ascii_lowercase()
        .starts_with(&prefix.to_ascii_lowercase())
}

fn code_text(value: &str) -> String {
    value.replace('`', "'")
}

fn cursor_offset(doc: &Document, at: Position) -> Option<usize> {
    openidea_plugin::text::offset(&doc.text, at)
}

fn reference_at_cursor(doc: &Document, at: Position) -> Option<SourceReference> {
    let cursor = cursor_offset(doc, at)?;
    let references = scan_references(&doc.text);
    reference_at(&references, cursor).cloned()
}

impl Providers for I18nLens {
    fn completion(
        &mut self,
        doc: &Document,
        at: Position,
        _trigger: Option<&str>,
    ) -> Vec<CompletionItem> {
        let Some(cursor) = cursor_offset(doc, at) else {
            return Vec::new();
        };
        let references = scan_references(&doc.text);
        let Some(reference) = reference_at(&references, cursor) else {
            return Vec::new();
        };
        let typed = &doc.text[reference.start..cursor];
        let (namespace_filter, key_prefix) = split_namespace(typed);
        let Some(index) = self.ensure_index(&doc.path) else {
            return Vec::new();
        };

        let mut seen = BTreeSet::new();
        let mut items = Vec::new();
        for (key, targets) in &index.by_key {
            if !prefix_matches(key, key_prefix) {
                continue;
            }
            for target in targets {
                if namespace_filter.is_some_and(|ns| target.namespace != ns) {
                    continue;
                }
                if !seen.insert((target.namespace.clone(), key.clone())) {
                    continue;
                }

                let qualified = format!("{}:{key}", target.namespace);
                let insert_text =
                    if namespace_filter.is_some() || !is_default_namespace(&target.namespace) {
                        qualified.clone()
                    } else {
                        key.clone()
                    };
                let label = if namespace_filter.is_some() {
                    qualified.clone()
                } else {
                    key.clone()
                };
                let mut item = CompletionItem::new(&label, CompletionKind::Property);
                item.insert_text = insert_text;
                item.filter_text = Some(label.clone());
                item.replace = Some(reference.range);
                item.sort_text = Some(format!("{}:{key}", target.namespace));
                item.detail = Some(format!(
                    "{} · {} · {}",
                    target.namespace,
                    target.locale,
                    code_text(&target.value)
                ));
                items.push(item);
                break;
            }
            if items.len() >= MAX_COMPLETIONS {
                break;
            }
        }
        items
    }

    fn definition(&mut self, doc: &Document, at: Position) -> Vec<Location> {
        let Some(reference) = reference_at_cursor(doc, at) else {
            return Vec::new();
        };
        let (namespace, key) = split_namespace(&reference.key);
        if key.is_empty() {
            return Vec::new();
        }
        let Some(index) = self.ensure_index(&doc.path) else {
            return Vec::new();
        };

        let mut seen = BTreeSet::new();
        index
            .matches(key, namespace)
            .into_iter()
            .filter_map(|target| {
                let location = Location {
                    path: target.path.clone(),
                    range: target.range,
                };
                seen.insert((target.path.clone(), target.range.start))
                    .then_some(location)
            })
            .take(MAX_DEFINITIONS)
            .collect()
    }
}

impl HoverProvider for I18nLens {
    fn hover(&mut self, doc: &Document, at: Position) -> Option<Hover> {
        let reference = reference_at_cursor(doc, at)?;
        let (namespace, key) = split_namespace(&reference.key);
        if key.is_empty() {
            return None;
        }
        let index = self.ensure_index(&doc.path)?;
        let targets = index.matches(key, namespace);
        if targets.is_empty() {
            return None;
        }

        let title = match namespace {
            Some(namespace) => format!("{namespace}:{key}"),
            None => key.to_owned(),
        };
        let mut markdown = format!("**i18n Lens** · `{}`\n\n", code_text(&title));
        for target in targets.iter().take(MAX_HOVER_LOCALES) {
            markdown.push_str(&format!(
                "- `{}` · `{}`: `{}`\n",
                code_text(&target.locale),
                code_text(&target.namespace),
                code_text(&target.value)
            ));
        }
        if targets.len() > MAX_HOVER_LOCALES {
            markdown.push_str(&format!(
                "\n… and {} more",
                targets.len() - MAX_HOVER_LOCALES
            ));
        }
        Some(Hover::new(markdown).range(reference.range))
    }
}

impl openidea_plugin::diagnostics::DiagnosticsProvider for I18nLens {
    fn diagnostics(&mut self, doc: &Document) -> Vec<Diagnostic> {
        let references = scan_references(&doc.text);
        if references.is_empty() {
            return Vec::new();
        }
        let Some(index) = self.ensure_index(&doc.path) else {
            return Vec::new();
        };
        if index.is_empty() {
            return Vec::new();
        }

        let chinese = host_locale_is_chinese();
        let mut diagnostics = Vec::new();
        for reference in references.iter().take(MAX_DIAGNOSTICS) {
            let (namespace, key) = split_namespace(&reference.key);
            if key.is_empty() || !index.matches(key, namespace).is_empty() {
                continue;
            }
            let message = if chinese {
                format!("未找到 i18n 翻译键：{}", reference.key)
            } else {
                format!("i18n key not found: {}", reference.key)
            };
            let mut diagnostic = Diagnostic::new(reference.range, Severity::Warning, message);
            diagnostic.code = Some("missing-i18n-key".into());
            diagnostic.source = Some("i18n Lens".into());
            diagnostics.push(diagnostic);
        }
        diagnostics
    }
}

impl Plugin for I18nLens {
    fn run_command(
        &mut self,
        id: &str,
        ctx: &Invocation,
        _arg: Option<&str>,
    ) -> Result<Option<String>, Error> {
        if id != "refresh" {
            return Err(Error::NotFound(format!("command {id}")));
        }

        let mut files = 0;
        let mut keys = 0;
        if let Some(project) = ctx.project() {
            if let Ok(root) = project.root() {
                let index = build_index(&project);
                files = index.files;
                keys = index.by_key.len();
                self.projects.insert(
                    root,
                    CachedIndex {
                        built_at: Instant::now(),
                        index,
                    },
                );
            } else {
                self.projects.clear();
            }
        } else {
            self.projects.clear();
        }

        let body = if host_locale_is_chinese() {
            format!("已索引 {files} 个语言包、{keys} 个翻译键。")
        } else {
            format!("Indexed {files} locale files and {keys} translation keys.")
        };
        host_notify(NotificationLevel::Info, "i18n Lens", &body);
        Ok(None)
    }
}

fn host_locale_is_chinese() -> bool {
    openidea_plugin::host::locale()
        .to_ascii_lowercase()
        .starts_with("zh")
}

fn host_notify(level: NotificationLevel, title: &str, body: &str) {
    openidea_plugin::host::notify(level, title, body);
}

register_plugin!(I18nLens, providers, hover, diagnostics);

#[cfg(test)]
mod tests {
    use super::*;
    use openidea_plugin::diagnostics::DiagnosticsProvider;
    use openidea_plugin::mock::MockHost;
    use openidea_plugin::text;

    const EN: &str = r#"{
  "common": {
    "save": "Save",
    "cancel": "Cancel"
  },
  "user": { "name": "Name" }
}"#;
    const ZH: &str = r#"{
  "common": {
    "save": "保存",
    "cancel": "取消"
  },
  "user": { "name": "姓名" }
}"#;
    const COMMON: &str = r#"{"save": "Save from common", "delete": "Delete"}"#;

    fn document(path: &str, language: &str, text: &str) -> Document {
        Document {
            path: path.into(),
            language: language.into(),
            version: 1,
            text: text.into(),
        }
    }

    fn position_of(text: &str, needle: &str) -> Position {
        let offset = text.find(needle).unwrap() + needle.len();
        text::position(text, offset)
    }

    fn setup() -> MockHost {
        let host = MockHost::install().with_capabilities(&["project.read"]);
        host.add_file("package.json", r#"{"name":"demo"}"#);
        host.add_file("locales/en/translation.json", EN);
        host.add_file("locales/zh-CN/translation.json", ZH);
        host
    }

    #[test]
    fn completion_hover_definition_and_diagnostics_work_together() {
        let _host = setup();
        let mut plugin = I18nLens::default();
        let source = "const x = t(\"common.save\");\nconst y = t(\"missing.key\");";
        let doc = document("/project/src/app.ts", "typescript", source);

        let at = position_of(source, "common.sa");
        let completions = plugin.completion(&doc, at, None);
        assert!(
            completions.iter().any(|item| item.label == "common.save"),
            "{completions:?}"
        );

        let at = position_of(source, "common.save");
        let definitions = plugin.definition(&doc, at);
        assert_eq!(
            definitions.len(),
            2,
            "en and zh-CN targets: {definitions:?}"
        );
        assert!(
            definitions
                .iter()
                .all(|location| location.path.contains("locales/"))
        );

        let hover = plugin.hover(&doc, at).expect("hover");
        assert!(hover.markdown.contains("Save"));
        assert!(hover.markdown.contains("保存"));

        let diagnostics = plugin.diagnostics(&doc);
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].code.as_deref(), Some("missing-i18n-key"));
        assert!(diagnostics[0].message.contains("missing.key"));
    }

    #[test]
    fn namespace_prefix_completion_inserts_qualified_key() {
        let _host = MockHost::install().with_capabilities(&["project.read"]);
        _host.add_file("locales/en/common.json", COMMON);
        let mut plugin = I18nLens::default();
        let source = "t(\"common:del\")";
        let doc = document("/project/src/app.ts", "typescript", source);
        let at = position_of(source, "common:del");

        let items = plugin.completion(&doc, at, None);
        let delete = items
            .iter()
            .find(|item| item.label == "common:delete")
            .unwrap();
        assert_eq!(delete.insert_text, "common:delete");

        let source = "t(\"common:delete\")";
        let doc = document("/project/src/app.ts", "typescript", source);
        let at = position_of(source, "common:delete");
        let definitions = plugin.definition(&doc, at);
        assert_eq!(definitions.len(), 1);
        assert!(definitions[0].path.ends_with("common.json"));
    }

    #[test]
    fn no_locale_index_means_no_missing_key_noise() {
        let _host = MockHost::install().with_capabilities(&["project.read"]);
        _host.add_file("package.json", "{}");
        let mut plugin = I18nLens::default();
        let source = "t(\"anything.at.all\")";
        let doc = document("/project/src/app.ts", "typescript", source);
        assert!(plugin.diagnostics(&doc).is_empty());
    }

    #[test]
    fn refresh_rebuilds_after_locale_changes() {
        let host = setup();
        let mut plugin = I18nLens::default();
        let source = "t(\"common.save\")";
        let doc = document("/project/src/app.ts", "typescript", source);
        assert_eq!(plugin.diagnostics(&doc).len(), 0);

        host.add_file("locales/en/translation.json", "{}");
        host.add_file("locales/zh-CN/translation.json", "{}");
        plugin
            .run_command("refresh", &host.invocation(), None)
            .unwrap();
        assert!(
            plugin.diagnostics(&doc).is_empty(),
            "empty locale index stays quiet"
        );
        assert_eq!(host.notifications().len(), 1);
    }
}
