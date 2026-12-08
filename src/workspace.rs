//! Project-wide edit planning and safe application.

use std::collections::{BTreeMap, BTreeSet};

use openidea_plugin::{Error, Project, TextEdit};

use crate::locale::{LineIndex, apply_byte_edits, rename_key, upsert_value};
use crate::source::{scan_references, split_namespace_for_edit};

const MAX_SOURCE_FILES: usize = 400;
const MAX_SOURCE_BYTES: usize = 2 * 1024 * 1024;
const SOURCE_GLOBS: &[&str] = &[
    "**/*.js",
    "**/*.jsx",
    "**/*.mjs",
    "**/*.cjs",
    "**/*.ts",
    "**/*.tsx",
    "**/*.mts",
    "**/*.cts",
    "**/*.vue",
    "**/*.svelte",
];

#[derive(Clone, Debug)]
pub struct FileChange {
    pub path: String,
    pub old_text: String,
    pub new_text: String,
}

impl FileChange {
    pub fn text_edit(&self) -> TextEdit {
        minimal_edit(&self.old_text, &self.new_text)
    }
}

pub fn changes_to_edits(changes: Vec<FileChange>) -> Vec<(String, Vec<TextEdit>)> {
    changes
        .into_iter()
        .filter(|change| change.old_text != change.new_text)
        .map(|change| {
            let edit = change.text_edit();
            (change.path, vec![edit])
        })
        .collect()
}

pub fn apply_changes(project: &Project, changes: &[FileChange]) -> Result<(), Error> {
    for change in changes {
        if change.old_text == change.new_text {
            continue;
        }
        match project.document(&change.path) {
            Ok(document) => {
                if document.text != change.old_text {
                    return Err(Error::Stale);
                }
                let edit = change.text_edit();
                project.apply_document_edits(&change.path, document.version, &[edit])?;
            }
            Err(Error::NotFound(_)) => {
                project.write_file(&change.path, &change.new_text)?;
            }
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

pub fn minimal_edit(old: &str, new: &str) -> TextEdit {
    let mut prefix = old
        .as_bytes()
        .iter()
        .zip(new.as_bytes())
        .take_while(|(a, b)| a == b)
        .count();
    while prefix > 0 && (!old.is_char_boundary(prefix) || !new.is_char_boundary(prefix)) {
        prefix -= 1;
    }

    let mut suffix = 0;
    let max_suffix = (old.len() - prefix).min(new.len() - prefix);
    while suffix < max_suffix
        && old.as_bytes()[old.len() - 1 - suffix] == new.as_bytes()[new.len() - 1 - suffix]
    {
        suffix += 1;
    }
    while suffix > 0
        && (!old.is_char_boundary(old.len() - suffix) || !new.is_char_boundary(new.len() - suffix))
    {
        suffix -= 1;
    }

    let line_index = LineIndex::new(old);
    TextEdit {
        range: openidea_plugin::Range::new(
            line_index.position(old, prefix),
            line_index.position(old, old.len() - suffix),
        ),
        text: new[prefix..new.len() - suffix].to_owned(),
    }
}

pub fn create_key_changes(
    project: &Project,
    locale_files: &[crate::LocaleFile],
    qualified_key: &str,
    value: &str,
) -> Result<Vec<FileChange>, Error> {
    let (namespace, key) = split_namespace_for_edit(qualified_key);
    validate_key(key)?;
    let mut changes = Vec::new();
    for file in locale_files
        .iter()
        .filter(|file| namespace.is_none_or(|ns| file.namespace == ns))
    {
        let old_text = project.read_file(&file.path)?;
        let new_text = upsert_value(&file.path, &old_text, key, value)
            .map_err(|error| Error::Invalid(format!("{}: {error}", file.path)))?;
        if old_text != new_text {
            changes.push(FileChange {
                path: file.path.clone(),
                old_text,
                new_text,
            });
        }
    }
    if changes.is_empty() {
        return Err(Error::NotFound(format!(
            "no matching locale files for {qualified_key}"
        )));
    }
    Ok(changes)
}

pub fn update_locale_value(
    project: &Project,
    path: &str,
    key: &str,
    value: &str,
) -> Result<FileChange, Error> {
    let old_text = project.read_file(path)?;
    let new_text = upsert_value(path, &old_text, key, value)
        .map_err(|error| Error::Invalid(format!("{path}: {error}")))?;
    Ok(FileChange {
        path: path.to_owned(),
        old_text,
        new_text,
    })
}

pub fn normalize_rename(old_key: &str, requested: &str) -> Result<String, Error> {
    let requested = requested.trim();
    let (_, requested_key) = split_namespace_for_edit(requested);
    validate_key(requested_key)?;
    let old_parent = old_key.rsplit_once('.').map_or("", |(parent, _)| parent);
    let requested_parent = requested_key
        .rsplit_once('.')
        .map_or("", |(parent, _)| parent);
    let new_key = if requested_key.contains('.') {
        if requested_parent != old_parent {
            return Err(Error::Invalid(
                "moving a key between nested objects is unsupported; keep the same parent prefix"
                    .into(),
            ));
        }
        requested_key.to_owned()
    } else if old_parent.is_empty() {
        requested_key.to_owned()
    } else {
        format!("{old_parent}.{requested_key}")
    };
    if new_key == old_key {
        return Err(Error::Invalid("the new key is unchanged".into()));
    }
    Ok(new_key)
}

pub fn validate_key(key: &str) -> Result<(), Error> {
    if key.is_empty()
        || !key
            .chars()
            .all(|char| char.is_alphanumeric() || matches!(char, '.' | '_' | '-'))
    {
        return Err(Error::Invalid(
            "keys may contain only letters, digits, dots, underscores and hyphens".into(),
        ));
    }
    if key.split('.').any(str::is_empty) {
        return Err(Error::Invalid("key segments must not be empty".into()));
    }
    Ok(())
}

pub fn rename_key_changes(
    project: &Project,
    index: &crate::TranslationIndex,
    old_key: &str,
    new_key: &str,
    namespace: Option<&str>,
) -> Result<Vec<FileChange>, Error> {
    validate_key(old_key)?;
    validate_key(new_key)?;
    let mut changes = Vec::new();
    let mut locale_paths = BTreeSet::new();
    for target in index.matches(old_key, namespace) {
        locale_paths.insert(target.path.clone());
    }

    for path in locale_paths {
        let old_text = project.read_file(&path)?;
        let new_text = match rename_key(&path, &old_text, old_key, new_key) {
            Ok(text) => text,
            Err(error) if error.contains("key not found") => continue,
            Err(error) => return Err(Error::Invalid(format!("{path}: {error}"))),
        };
        if old_text != new_text {
            changes.push(FileChange {
                path,
                old_text,
                new_text,
            });
        }
    }

    for path in source_paths(project) {
        let Ok(old_text) = project.read_file(&path) else {
            continue;
        };
        if old_text.len() > MAX_SOURCE_BYTES {
            continue;
        }
        let references = scan_references(&old_text);
        let mut replacements = Vec::new();
        for reference in references {
            let (reference_namespace, reference_key) = split_namespace_for_edit(&reference.key);
            if reference_key != old_key {
                continue;
            }
            if let Some(required) = namespace
                && reference_namespace.is_some_and(|other| other != required)
            {
                continue;
            }
            let replacement = match reference_namespace {
                Some(namespace) => format!("{namespace}:{new_key}"),
                None => new_key.to_owned(),
            };
            replacements.push((reference.start, reference.end, replacement));
        }
        if replacements.is_empty() {
            continue;
        }
        let new_text = apply_byte_edits(&old_text, replacements);
        changes.push(FileChange {
            path,
            old_text,
            new_text,
        });
    }

    if changes.is_empty() {
        return Err(Error::NotFound(format!("no files contain key {old_key}")));
    }
    Ok(deduplicate_changes(changes))
}

fn deduplicate_changes(changes: Vec<FileChange>) -> Vec<FileChange> {
    let mut by_path: BTreeMap<String, FileChange> = BTreeMap::new();
    for change in changes {
        by_path.insert(change.path.clone(), change);
    }
    by_path.into_values().collect()
}

pub fn source_paths(project: &Project) -> Vec<String> {
    let mut paths = BTreeSet::new();
    for glob in SOURCE_GLOBS {
        if let Ok(found) = project.find_files(glob, MAX_SOURCE_FILES as u32) {
            paths.extend(found);
        }
        if paths.len() >= MAX_SOURCE_FILES {
            break;
        }
    }
    paths
        .into_iter()
        .filter(|path| {
            let normalized = path.replace('\\', "/").to_ascii_lowercase();
            !normalized.split('/').any(|part| {
                matches!(
                    part,
                    "node_modules" | ".git" | "target" | "dist" | "build" | ".next" | ".nuxt"
                )
            })
        })
        .take(MAX_SOURCE_FILES)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use openidea_plugin::text;

    #[test]
    fn minimal_edit_handles_unicode_and_insertions() {
        fn apply(old: &str, new: &str) -> String {
            let edit = minimal_edit(old, new);
            let start = text::offset(old, edit.range.start).unwrap();
            let end = text::offset(old, edit.range.end).unwrap();
            let mut result = old[..start].to_owned();
            result.push_str(&edit.text);
            result.push_str(&old[end..]);
            result
        }

        let old = "const 😀 = 1;\nt(\"save\");\n";
        let new = old.replace("save", "submit");
        assert_eq!(apply(old, &new), new);

        let old = "{}";
        let new = "{\n  \"a\": \"b\"\n}";
        assert_eq!(apply(old, new), new);
    }

    #[test]
    fn rename_normalization_preserves_parents_and_namespace_is_separate() {
        assert_eq!(
            normalize_rename("common.save", "submit").unwrap(),
            "common.submit"
        );
        assert_eq!(
            normalize_rename("common.save", "common.submit").unwrap(),
            "common.submit"
        );
        assert!(normalize_rename("common.save", "other.submit").is_err());
        assert!(normalize_rename("save", "bad key").is_err());
    }
}
