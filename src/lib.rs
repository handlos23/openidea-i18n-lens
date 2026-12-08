//! i18n Lens: completion, hover, navigation, diagnostics, quick fixes,
//! project-wide renaming, extraction and a native translation table.

mod extract;
mod locale;
mod source;
mod table;
mod translate;
mod workspace;

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use openidea_plugin::hover::{Hover, HoverProvider};
use openidea_plugin::providers::{CodeAction, CompletionItem, CompletionKind, Document, Providers};
use openidea_plugin::views::{Body, Button, Table, View, ViewEvent, Viewport, Views};
use openidea_plugin::{
    Diagnostic, Error, Invocation, Location, NotificationLevel, Plugin, Position, Project, Range,
    Severity, register_plugin,
};
use serde_json::json;

use crate::extract::candidate_at;
use crate::locale::{
    KeyTarget, LocaleFormat, is_locale_path, parse_locale_document, parse_locale_file,
};
use crate::source::{SourceReference, reference_at, scan_references, split_namespace_for_edit};
use crate::table::TableModel;
use crate::workspace::{
    FileChange, apply_changes, changes_to_edits, create_key_changes, normalize_rename,
    rename_key_changes, update_locale_value,
};

const INDEX_TTL: Duration = Duration::from_secs(5);
const MAX_LOCALE_CANDIDATES: u32 = 2_000;
const MAX_LOCALE_FILES: usize = 64;
const MAX_TOTAL_TARGETS: usize = 20_000;
const MAX_COMPLETIONS: usize = 200;
const MAX_DEFINITIONS: usize = 32;
const MAX_HOVER_LOCALES: usize = 8;
const MAX_DIAGNOSTICS: usize = 200;
const DEFAULT_TABLE_ROWS: u32 = 100;
const MAX_TRANSLATIONS_PER_ACTION: usize = 8;
const LOCALE_GLOBS: &[&str] = &[
    "**/*.json",
    "**/*.yaml",
    "**/*.yml",
    "**/*.arb",
    "**/*.properties",
];

#[derive(Clone, Debug)]
pub(crate) struct LocaleFile {
    pub path: String,
    pub namespace: String,
}

#[derive(Default)]
pub(crate) struct TranslationIndex {
    files: usize,
    by_key: BTreeMap<String, Vec<KeyTarget>>,
    pub locale_files: Vec<LocaleFile>,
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
    selected_row: Option<u32>,
}

impl I18nLens {
    fn ensure_project_index(&mut self, project: &Project) -> Option<&TranslationIndex> {
        let root = project.root().ok()?;
        let stale = self
            .projects
            .get(&root)
            .is_none_or(|cached| cached.built_at.elapsed() >= INDEX_TTL);
        if stale {
            let index = build_index(project);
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

    fn ensure_index(&mut self, doc_path: &str) -> Option<&TranslationIndex> {
        let project = project_of(doc_path)?;
        self.ensure_project_index(&project)
    }

    fn invalidate_path(&mut self, path: &str) {
        if let Some(project) = project_of(path)
            && let Ok(root) = project.root()
        {
            self.projects.remove(&root);
        }
    }

    fn load_table_model(&self, project: &Project) -> Result<TableModel, Error> {
        let index = build_index(project);
        let mut documents = Vec::new();
        for file in index.locale_files {
            if let Ok(text) = project.read_file(&file.path) {
                documents.push((file.path, text));
            }
        }
        Ok(TableModel::build(documents))
    }

    fn add_table_key(&mut self, view: &str, project: &Project) -> Result<(), Error> {
        let Some(qualified_key) = host_input(
            tr(
                "New translation key (use namespace:key for one namespace)",
                "新翻译键（可用 namespace:key 指定命名空间）",
            ),
            None,
        )?
        else {
            return Ok(());
        };
        let Some(value) = host_input(
            tr(
                "Initial value for every matching locale file",
                "所有匹配语言包使用的初始值",
            ),
            Some(""),
        )?
        else {
            return Ok(());
        };
        let index = build_index(project);
        let changes = create_key_changes(project, &index.locale_files, &qualified_key, &value)?;
        apply_changes(project, &changes)?;
        self.invalidate_path(&changes[0].path);
        host_refresh(view);
        notify_info(tr("Translation key added", "翻译键已添加"));
        Ok(())
    }

    fn rename_table_row(
        &mut self,
        view: &str,
        project: &Project,
        row_index: u32,
        requested: Option<String>,
    ) -> Result<(), Error> {
        let model = self.load_table_model(project)?;
        let row = model
            .rows
            .get(row_index as usize)
            .ok_or_else(|| Error::Invalid(format!("no table row {row_index}")))?
            .clone();
        let requested = match requested {
            Some(value) => value,
            None => {
                let Some(value) = host_input(
                    tr(
                        "New key name (keep the same parent prefix)",
                        "新键名（保持相同的父级前缀）",
                    ),
                    Some(&row.key),
                )?
                else {
                    return Ok(());
                };
                value
            }
        };
        let new_key = normalize_rename(&row.key, &requested)?;
        let index = build_index(project);
        let changes =
            rename_key_changes(project, &index, &row.key, &new_key, Some(&row.namespace))?;
        apply_changes(project, &changes)?;
        self.invalidate_path(&changes[0].path);
        host_refresh(view);
        notify_info(tr("Translation key renamed", "翻译键已重命名"));
        Ok(())
    }

    fn edit_table_cell(
        &mut self,
        view: &str,
        project: &Project,
        row_index: u32,
        column: u32,
        value: String,
    ) -> Result<(), Error> {
        if column == 0 {
            return self.rename_table_row(view, project, row_index, Some(value));
        }
        let model = self.load_table_model(project)?;
        let row = model
            .rows
            .get(row_index as usize)
            .ok_or_else(|| Error::Invalid(format!("no table row {row_index}")))?;
        let file_index = column as usize - 1;
        let file = model
            .files
            .get(file_index)
            .ok_or_else(|| Error::Invalid(format!("no locale column {column}")))?;
        if !model.applicable(row, file_index) {
            return Err(Error::Invalid(
                "this locale belongs to a different namespace".into(),
            ));
        }
        let change = update_locale_value(project, &file.path, &row.key, &value)?;
        apply_changes(project, std::slice::from_ref(&change))?;
        self.invalidate_path(&file.path);
        host_refresh(view);
        Ok(())
    }

    fn translate_table_row(
        &mut self,
        view: &str,
        project: &Project,
        row_index: u32,
    ) -> Result<(), Error> {
        let model = self.load_table_model(project)?;
        let row = model
            .rows
            .get(row_index as usize)
            .ok_or_else(|| Error::Invalid(format!("no table row {row_index}")))?
            .clone();
        let Some(source) = row.source_text(&model.files) else {
            notify_info(tr(
                "This row has no non-empty source value to translate.",
                "这一行没有可供翻译的非空原文。",
            ));
            return Ok(());
        };
        let targets = model.missing_targets(&row);
        if targets.is_empty() {
            notify_info(tr(
                "No empty translations in this row. Clear a cell first to retranslate it.",
                "这一行没有空译文；如需重译，请先清空对应单元格。",
            ));
            return Ok(());
        }
        if !translate::configured() {
            notify_info(tr(
                "Set the DeepL API key in Settings › Plugins › i18n Lens before using machine translation.",
                "请先在 Settings › Plugins › i18n Lens 中设置 DeepL API key，再使用机器翻译。",
            ));
            return Ok(());
        }
        let count = targets.len().min(MAX_TRANSLATIONS_PER_ACTION);
        let confirmed = openidea_plugin::host::confirm(
            "i18n Lens",
            &tr(
                format!(
                    "Send the source text to the configured translation endpoint for {count} locale(s)? This may incur API usage."
                ),
                format!(
                    "将原文发送到已配置的翻译服务，为 {count} 个语言包生成译文？可能产生 API 费用。"
                ),
            ),
        )?;
        if !confirmed {
            return Ok(());
        }

        let mut translated = Vec::new();
        for index in targets.into_iter().take(MAX_TRANSLATIONS_PER_ACTION) {
            let locale = model.files[index].locale.clone();
            let text = translate::translate(&source, &locale)?;
            translated.push((index, text));
        }

        let mut changes = Vec::new();
        for (index, text) in translated {
            let file = &model.files[index];
            changes.push(update_locale_value(project, &file.path, &row.key, &text)?);
        }
        apply_changes(project, &changes)?;
        if let Some(change) = changes.first() {
            self.invalidate_path(&change.path);
        }
        host_refresh(view);
        notify_info(tr("Machine translation complete", "机器翻译已完成"));
        Ok(())
    }

    fn command_rename(&mut self, ctx: &Invocation) -> Result<(), Error> {
        let editor = ctx
            .editor()
            .ok_or_else(|| Error::Invalid("open a source or locale file first".into()))?;
        let doc = editor.document()?;
        let path = editor.path();
        let project = ctx
            .project()
            .or_else(|| project_of(&path))
            .ok_or_else(|| Error::NotFound("no open project".into()))?;
        let cursor = editor
            .selections()?
            .first()
            .map(|range| range.start)
            .and_then(|position| openidea_plugin::text::offset(&doc.text, position))
            .unwrap_or(0);

        let (old_key, namespace) = if let Some(reference) = scan_references(&doc.text)
            .into_iter()
            .find(|reference| reference.start <= cursor && cursor <= reference.end)
        {
            let (namespace, key) = split_namespace_for_edit(&reference.key);
            (key.to_owned(), namespace.map(str::to_owned))
        } else {
            let document = parse_locale_document(&path, &doc.text)
                .ok_or_else(|| Error::Invalid("place the cursor on a translation key".into()))?;
            let entry = document
                .entries
                .iter()
                .find(|entry| entry.key_start <= cursor && cursor <= entry.key_end)
                .ok_or_else(|| Error::Invalid("place the cursor on a translation key".into()))?;
            (entry.key.clone(), Some(document.namespace.clone()))
        };

        let Some(requested) = host_input(
            tr(
                "New key name (keep the same parent prefix)",
                "新键名（保持相同的父级前缀）",
            ),
            Some(&old_key),
        )?
        else {
            return Ok(());
        };
        let new_key = normalize_rename(&old_key, &requested)?;
        let index = build_index(&project);
        let changes =
            rename_key_changes(&project, &index, &old_key, &new_key, namespace.as_deref())?;
        let count = changes.len();
        apply_changes(&project, &changes)?;
        self.invalidate_path(&path);
        notify_info(tr(
            format!("Renamed {old_key} in {count} files."),
            format!("已在 {count} 个文件中重命名 {old_key}。"),
        ));
        Ok(())
    }
}

fn project_of(path: &str) -> Option<Project> {
    openidea_plugin::host::projects()
        .ok()?
        .into_iter()
        .filter(|project| project.root().is_ok_and(|root| is_under(path, &root)))
        .max_by_key(|project| project.root().map(|root| root.len()).unwrap_or(0))
}

fn is_under(path: &str, root: &str) -> bool {
    path.strip_prefix(root).is_some_and(|rest| {
        rest.is_empty() || root.ends_with(['/', '\\']) || rest.starts_with(['/', '\\'])
    })
}

fn build_index(project: &Project) -> TranslationIndex {
    let mut paths = BTreeSet::new();
    for glob in LOCALE_GLOBS {
        if let Ok(found) = project.find_files(glob, MAX_LOCALE_CANDIDATES) {
            paths.extend(found);
        }
    }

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
        let Some(format) = LocaleFormat::from_path(&path) else {
            continue;
        };
        let (_locale, namespace) = locale_identity_for(&path, format);
        index.files += 1;
        index.locale_files.push(LocaleFile {
            path: path.clone(),
            namespace,
        });

        let targets = parse_locale_file(&path, &text);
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

fn locale_identity_for(path: &str, format: LocaleFormat) -> (String, String) {
    crate::locale::identity_for(path, format)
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

fn code_action(title: String, kind: &str, preferred: bool, data: serde_json::Value) -> CodeAction {
    CodeAction {
        title,
        kind: Some(kind.to_owned()),
        preferred,
        edits: Vec::new(),
        data: Some(data.to_string()),
    }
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
        let (namespace_filter, key_prefix) = split_namespace_for_edit(typed);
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
                let insert_text = if namespace_filter.is_some()
                    || !table::is_default_namespace(&target.namespace)
                {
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
        let (namespace, key) = split_namespace_for_edit(&reference.key);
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

    fn code_actions(&mut self, doc: &Document, selection: Range) -> Vec<CodeAction> {
        let Some(cursor) = cursor_offset(doc, selection.start) else {
            return Vec::new();
        };
        let references = scan_references(&doc.text);
        let mut actions = Vec::new();

        if let Some(reference) = reference_at(&references, cursor).cloned() {
            let (namespace, key) = split_namespace_for_edit(&reference.key);
            if !key.is_empty() {
                let missing = self.ensure_index(&doc.path).is_some_and(|index| {
                    !index.locale_files.is_empty() && index.matches(key, namespace).is_empty()
                });
                if missing {
                    actions.push(code_action(
                        tr(
                            format!("Add missing key “{key}” to all locales"),
                            format!("将缺失键“{key}”添加到所有语言包"),
                        ),
                        "quickfix",
                        true,
                        json!({"kind": "create-key", "key": reference.key}),
                    ));
                }
                actions.push(code_action(
                    tr(
                        "Rename translation key across locales and references",
                        "跨语言包和源码引用批量重命名翻译键",
                    ),
                    "refactor",
                    false,
                    json!({"kind": "rename-key", "key": reference.key}),
                ));
            }
        }

        if let Some(candidate) = candidate_at(&doc.text, &doc.language, cursor, &references) {
            actions.push(code_action(
                tr(
                    "Extract hardcoded string to i18n Lens",
                    "将硬编码字符串提取为 i18n 翻译键",
                ),
                "refactor.extract",
                false,
                json!({
                    "kind": "extract-string",
                    "start": candidate.token_start,
                    "end": candidate.token_end,
                    "value": candidate.value,
                    "context": candidate.context.as_str(),
                }),
            ));
        }
        actions
    }

    fn resolve_code_action(
        &mut self,
        doc: &Document,
        mut action: CodeAction,
    ) -> Result<CodeAction, Error> {
        let data = action
            .data
            .take()
            .ok_or_else(|| Error::Invalid("code action has no data".into()))?;
        let data: serde_json::Value = serde_json::from_str(&data)
            .map_err(|_| Error::Invalid("invalid code action data".into()))?;
        let kind = data
            .get("kind")
            .and_then(|value| value.as_str())
            .unwrap_or("");
        let project = project_of(&doc.path)
            .ok_or_else(|| Error::NotFound("no open project for source file".into()))?;
        let index = build_index(&project);

        let changes = match kind {
            "create-key" => {
                let qualified_key = data
                    .get("key")
                    .and_then(|value| value.as_str())
                    .unwrap_or("");
                let Some(value) = host_input(
                    tr(
                        "Initial translation value for every matching locale",
                        "所有匹配语言包使用的初始译文",
                    ),
                    Some(""),
                )?
                else {
                    return Err(Error::Cancelled);
                };
                create_key_changes(&project, &index.locale_files, qualified_key, &value)?
            }
            "rename-key" => {
                let qualified_key = data
                    .get("key")
                    .and_then(|value| value.as_str())
                    .unwrap_or("");
                let (namespace, old_key) = split_namespace_for_edit(qualified_key);
                let Some(requested) = host_input(
                    tr(
                        "New key name (keep the same parent prefix)",
                        "新键名（保持相同的父级前缀）",
                    ),
                    Some(old_key),
                )?
                else {
                    return Err(Error::Cancelled);
                };
                let new_key = normalize_rename(old_key, &requested)?;
                rename_key_changes(&project, &index, old_key, &new_key, namespace)?
            }
            "extract-string" => {
                let start = data
                    .get("start")
                    .and_then(|value| value.as_u64())
                    .unwrap_or(0) as usize;
                let end = data
                    .get("end")
                    .and_then(|value| value.as_u64())
                    .unwrap_or(0) as usize;
                let original = data
                    .get("value")
                    .and_then(|value| value.as_str())
                    .unwrap_or("")
                    .to_owned();
                let context = extract::CandidateContext::parse(
                    data.get("context").and_then(|value| value.as_str()),
                );
                if start >= end || end > doc.text.len() {
                    return Err(Error::Stale);
                }
                let Some(key) = host_input(
                    tr("Translation key for extracted string", "提取后的翻译键"),
                    Some(&extract::default_key(&original)),
                )?
                else {
                    return Err(Error::Cancelled);
                };
                let (namespace, bare_key) = split_namespace_for_edit(&key);
                if index.matches(bare_key, namespace).is_empty() {
                    // The usual path: create the key in every matching locale.
                } else if !openidea_plugin::host::confirm(
                    "i18n Lens",
                    &tr(
                        "The key already exists. Replace its locale values with the extracted string?",
                        "该键已存在。要用提取的字符串覆盖语言包中的现有值吗？",
                    ),
                )? {
                    return Err(Error::Cancelled);
                }

                let mut changes =
                    create_key_changes(&project, &index.locale_files, &key, &original)?;
                let expression = extract::call_expression(&doc.language, &doc.text, start);
                let quoted_key = serde_json::to_string(&key).unwrap_or_else(|_| "\"key\"".into());
                let replacement =
                    extract::replacement(&doc.language, context, expression, &quoted_key);
                let new_source =
                    crate::locale::apply_byte_edits(&doc.text, vec![(start, end, replacement)]);
                changes.push(FileChange {
                    path: doc.path.clone(),
                    old_text: doc.text.clone(),
                    new_text: new_source,
                });
                changes
            }
            other => return Err(Error::Invalid(format!("unknown code action {other}"))),
        };

        if let Ok(root) = project.root() {
            self.projects.remove(&root);
        }
        action.edits = changes_to_edits(changes);
        Ok(action)
    }
}

impl HoverProvider for I18nLens {
    fn hover(&mut self, doc: &Document, at: Position) -> Option<Hover> {
        let reference = reference_at_cursor(doc, at)?;
        let (namespace, key) = split_namespace_for_edit(&reference.key);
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
            let (namespace, key) = split_namespace_for_edit(&reference.key);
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
        match id {
            "refresh" => {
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
                notify_info(&body);
                Ok(None)
            }
            "rename" => {
                self.command_rename(ctx)?;
                Ok(None)
            }
            "table" => {
                openidea_plugin::host::reveal_view("translations")?;
                Ok(None)
            }
            other => Err(Error::NotFound(format!("command {other}"))),
        }
    }
}

impl Views for I18nLens {
    fn render(
        &mut self,
        view: &str,
        viewport: Option<Viewport>,
        ctx: &Invocation,
    ) -> Result<View, Error> {
        if view != "translations" {
            return Err(Error::NotFound(view.into()));
        }
        let project = ctx
            .project()
            .ok_or_else(|| Error::NotFound("no open project".into()))?;
        let model = self.load_table_model(&project)?;
        let total_rows = model.rows.len() as u32;
        let range = Viewport::range(viewport, total_rows, DEFAULT_TABLE_ROWS);
        let mut columns = vec![tr("Key", "键")];
        columns.extend(model.column_labels());
        let rows = range
            .clone()
            .map(|row_index| {
                let row = &model.rows[row_index as usize];
                let mut cells = vec![row.qualified_key()];
                for column in 0..model.files.len() {
                    cells.push(if model.applicable(row, column) {
                        TableModel::display_cell(row, column)
                    } else {
                        "—".into()
                    });
                }
                cells
            })
            .collect();
        let table = Table {
            columns,
            total_rows,
            first_row: range.start,
            rows,
            editable: true,
        };
        let status = tr(
            format!(
                "{} keys · {} locale files · edit a value cell to save",
                total_rows,
                model.files.len()
            ),
            format!(
                "{total_rows} 个键 · {} 个语言包 · 直接编辑译文单元格即可保存",
                model.files.len()
            ),
        );
        Ok(View::new(Body::Table(table))
            .button(Button::new("add-key", &tr("Add key", "添加键")).icon("add"))
            .button(Button::new("rename", &tr("Rename selected", "重命名选中行")).icon("edit"))
            .button(Button::new("translate", &tr("Translate missing", "翻译缺失译文")).icon("run"))
            .button(Button::new("refresh", &tr("Refresh", "刷新")).icon("refresh"))
            .status(&status))
    }

    fn handle(&mut self, view: &str, event: ViewEvent, ctx: &Invocation) -> Result<(), Error> {
        if view != "translations" {
            return Err(Error::NotFound(view.into()));
        }
        if let Some(row) = event.table_select() {
            self.selected_row = Some(row);
            return Ok(());
        }
        let project = ctx
            .project()
            .ok_or_else(|| Error::NotFound("no open project".into()))?;

        match event {
            ViewEvent::Button(id) => match id.as_str() {
                "refresh" => {
                    if let Ok(root) = project.root() {
                        self.projects.remove(&root);
                    }
                    openidea_plugin::host::refresh_view(view);
                }
                "add-key" | "insert-row" => self.add_table_key(view, &project)?,
                "rename" => {
                    let row = self
                        .selected_row
                        .ok_or_else(|| Error::Invalid("select a key row first".into()))?;
                    self.rename_table_row(view, &project, row, None)?;
                }
                "translate" => {
                    let row = self
                        .selected_row
                        .ok_or_else(|| Error::Invalid("select a key row first".into()))?;
                    self.translate_table_row(view, &project, row)?;
                }
                other => return Err(Error::NotFound(format!("view button {other}"))),
            },
            ViewEvent::Cell { row, column, value } => {
                self.edit_table_cell(view, &project, row, column, value)?
            }
            ViewEvent::InsertRow(_) => self.add_table_key(view, &project)?,
            ViewEvent::DeleteRows(_) => {
                return Err(Error::Invalid(
                    "row deletion is not supported while source references may still use the key"
                        .into(),
                ));
            }
            _ => {}
        }
        Ok(())
    }
}

fn host_input(prompt: impl AsRef<str>, value: Option<&str>) -> Result<Option<String>, Error> {
    openidea_plugin::host::input(prompt.as_ref(), value)
}

fn host_refresh(view: &str) {
    openidea_plugin::host::refresh_view(view);
}

fn host_locale_is_chinese() -> bool {
    openidea_plugin::host::locale()
        .to_ascii_lowercase()
        .starts_with("zh")
}

fn tr(english: impl AsRef<str>, chinese: impl AsRef<str>) -> String {
    if host_locale_is_chinese() {
        chinese.as_ref().to_owned()
    } else {
        english.as_ref().to_owned()
    }
}

fn notify_info(body: impl AsRef<str>) {
    openidea_plugin::host::notify(NotificationLevel::Info, "i18n Lens", body.as_ref());
}

register_plugin!(I18nLens, providers, hover, diagnostics, views);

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

    #[test]
    fn missing_key_and_extraction_offer_code_actions() {
        let _host = setup();
        let mut plugin = I18nLens::default();
        let source = "const x = t(\"missing.key\");\nconst y = \"Hardcoded label\";";
        let doc = document("/project/src/app.ts", "typescript", source);
        let at = position_of(source, "missing.k");
        let actions = plugin.code_actions(&doc, Range::new(at, at));
        assert!(
            actions
                .iter()
                .any(|action| action.title.contains("Add missing key"))
        );

        let at = position_of(source, "Hardcoded lab");
        let actions = plugin.code_actions(&doc, Range::new(at, at));
        assert!(
            actions
                .iter()
                .any(|action| action.title.contains("Extract hardcoded"))
        );
    }

    #[test]
    fn rename_plan_covers_all_locales_and_source_references() {
        let host = setup();
        host.add_file("src/app.ts", "t(\"common.save\"); t(\"common.cancel\");");
        let project = host.invocation().project().unwrap();
        let index = build_index(&project);
        let changes =
            rename_key_changes(&project, &index, "common.save", "common.submit", None).unwrap();
        assert!(
            changes
                .iter()
                .any(|change| change.path.ends_with("en/translation.json"))
        );
        assert!(
            changes
                .iter()
                .any(|change| change.path.ends_with("zh-CN/translation.json"))
        );
        let source = changes
            .iter()
            .find(|change| change.path.ends_with("src/app.ts"))
            .unwrap();
        assert!(source.new_text.contains("common.submit"));
        assert!(source.new_text.contains("common.cancel"));
    }

    #[test]
    fn create_key_code_action_resolves_to_workspace_edits() {
        let host = setup();
        let mut plugin = I18nLens::default();
        let source = "const x = t(\"missing.key\");";
        let doc = document("/project/src/app.ts", "typescript", source);
        let at = position_of(source, "missing.k");
        let action = plugin
            .code_actions(&doc, Range::new(at, at))
            .into_iter()
            .find(|action| action.title.contains("Add missing key"))
            .unwrap();
        host.answer_next_prompt(Some(&["Missing translation"]));

        let resolved = plugin.resolve_code_action(&doc, action).unwrap();
        assert_eq!(resolved.edits.len(), 2);
        assert!(
            resolved
                .edits
                .iter()
                .all(|(path, _)| path.contains("locales/"))
        );
    }

    #[test]
    fn extraction_code_action_adds_locale_entries_and_replaces_literal() {
        let host = setup();
        let mut plugin = I18nLens::default();
        let source = "const label = \"Hardcoded label\";";
        let doc = document("/project/src/app.ts", "typescript", source);
        let at = position_of(source, "Hardcoded lab");
        let action = plugin
            .code_actions(&doc, Range::new(at, at))
            .into_iter()
            .find(|action| action.title.contains("Extract hardcoded"))
            .unwrap();
        host.answer_next_prompt(Some(&["extracted.label"]));

        let resolved = plugin.resolve_code_action(&doc, action).unwrap();
        assert_eq!(resolved.edits.len(), 3, "two locales and the source file");
        let source_edit = resolved
            .edits
            .iter()
            .find(|(path, _)| path.ends_with("app.ts"))
            .map(|(_, edits)| &edits[0])
            .unwrap();
        assert_eq!(source_edit.text, "t(\"extracted.label\")");
    }

    #[test]
    fn translation_table_renders_and_saves_a_cell() {
        let host = setup().with_capabilities(&[
            "project.read",
            "project.write",
            "editor.read",
            "editor.write",
        ]);
        let mut plugin = I18nLens::default();
        host.open_editor(
            "/project/locales/en/translation.json",
            "json",
            EN,
            &[(0, 0, 0, 0)],
        );
        let invocation = host.invocation();
        let view = plugin.render("translations", None, &invocation).unwrap();
        let Body::Table(table) = view.body else {
            panic!("expected table body");
        };
        assert!(table.editable);
        assert!(table.columns.len() >= 3);
        assert!(table.total_rows >= 3);

        let model = plugin
            .load_table_model(&invocation.project().unwrap())
            .unwrap();
        let row = model
            .rows
            .iter()
            .position(|row| row.namespace == "translation" && row.key == "user.name")
            .unwrap() as u32;
        plugin
            .handle(
                "translations",
                ViewEvent::Cell {
                    row,
                    column: 1,
                    value: "Full name".into(),
                },
                &invocation,
            )
            .unwrap();
        let text = host.editor_text();
        assert!(text.contains("\"name\": \"Full name\""));
    }

    #[test]
    fn create_key_plan_targets_only_selected_namespace() {
        let host = setup();
        host.add_file("locales/en/common.json", COMMON);
        let project = host.invocation().project().unwrap();
        let index = build_index(&project);
        let changes =
            create_key_changes(&project, &index.locale_files, "common:new.key", "New").unwrap();
        assert_eq!(changes.len(), 1);
        assert!(changes[0].path.ends_with("common.json"));
        assert!(changes[0].new_text.contains("\"new\""));
    }

    #[test]
    fn jsx_attribute_extraction_preserves_attribute_syntax() {
        let _host = setup();
        let mut plugin = I18nLens::default();
        let source = r#"const C = () => <input placeholder="Enter your name" />;"#;
        let doc = document("/project/src/component.tsx", "typescriptreact", source);
        let at = position_of(source, "Enter your name");
        let action = plugin
            .code_actions(&doc, Range::new(at, at))
            .into_iter()
            .find(|action| action.title.contains("Extract hardcoded"))
            .unwrap();
        _host.answer_next_prompt(Some(&["extracted.name"]));

        let resolved = plugin.resolve_code_action(&doc, action).unwrap();
        let (_, edits) = resolved
            .edits
            .iter()
            .find(|(path, _)| path.ends_with("component.tsx"))
            .unwrap();
        let edit = &edits[0];
        assert_eq!(edit.text, r#"{t("extracted.name")}"#);
        let start = text::offset(source, edit.range.start).unwrap();
        let end = text::offset(source, edit.range.end).unwrap();
        let mut new_source = source[..start].to_owned();
        new_source.push_str(&edit.text);
        new_source.push_str(&source[end..]);
        assert!(new_source.contains(r#"placeholder={t("extracted.name")}"#));
        assert!(!new_source.contains("placeholder=t("));
    }

    #[test]
    fn table_rename_collision_is_rejected_before_any_write() {
        let text = r#"{"save":"Save","cancel":"Cancel"}"#;
        let host = MockHost::install().with_capabilities(&["project.read"]);
        host.add_file("locales/en/translation.json", text);
        let mut plugin = I18nLens::default();
        let invocation = host.invocation();
        let project = invocation.project().unwrap();
        let model = plugin.load_table_model(&project).unwrap();
        let row = model.rows.iter().position(|row| row.key == "save").unwrap() as u32;

        let result = plugin.handle(
            "translations",
            ViewEvent::Cell {
                row,
                column: 0,
                value: "cancel".into(),
            },
            &invocation,
        );
        assert!(result.is_err(), "colliding rename must fail");
        let after = project
            .read_file("/project/locales/en/translation.json")
            .unwrap();
        assert_eq!(after, text, "failed rename must not mutate the file");
    }

    #[test]
    fn long_table_values_are_editable_without_truncation() {
        let long = "x".repeat(567);
        let text = serde_json::json!({"long": long}).to_string();
        let host = MockHost::install().with_capabilities(&[
            "project.read",
            "project.write",
            "editor.read",
            "editor.write",
        ]);
        host.add_file("locales/en/translation.json", &text);
        host.open_editor(
            "/project/locales/en/translation.json",
            "json",
            &text,
            &[(0, 0, 0, 0)],
        );
        let mut plugin = I18nLens::default();
        let invocation = host.invocation();
        let view = plugin.render("translations", None, &invocation).unwrap();
        let Body::Table(table) = view.body else {
            panic!("expected table");
        };
        assert_eq!(table.rows[0][1], long);

        plugin
            .handle(
                "translations",
                ViewEvent::Cell {
                    row: 0,
                    column: 1,
                    value: format!("{long}!"),
                },
                &invocation,
            )
            .unwrap();
        let edited = host.editor_text();
        let document =
            parse_locale_document("/project/locales/en/translation.json", &edited).unwrap();
        assert_eq!(document.entries[0].value, format!("{long}!"));
    }
}
