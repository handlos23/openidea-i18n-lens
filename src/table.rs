//! Row/column model for the native translation table.

use std::collections::{BTreeMap, BTreeSet};

use crate::locale::parse_locale_document;

#[derive(Clone, Debug)]
pub struct TableFile {
    pub path: String,
    pub locale: String,
    pub namespace: String,
}

#[derive(Clone, Debug)]
pub struct TableRow {
    pub namespace: String,
    pub key: String,
    /// One optional value per file. `None` means the key is absent.
    pub values: Vec<Option<String>>,
}

impl TableRow {
    pub fn qualified_key(&self) -> String {
        if is_default_namespace(&self.namespace) {
            self.key.clone()
        } else {
            format!("{}:{}", self.namespace, self.key)
        }
    }

    pub fn source_text(&self, files: &[TableFile]) -> Option<String> {
        let preferred = files
            .iter()
            .enumerate()
            .find(|(index, file)| {
                file.namespace == self.namespace
                    && file.locale.to_ascii_lowercase().starts_with("en")
                    && self.values[*index]
                        .as_deref()
                        .is_some_and(|value| !value.is_empty())
            })
            .or_else(|| {
                files.iter().enumerate().find(|(index, file)| {
                    file.namespace == self.namespace
                        && self.values[*index]
                            .as_deref()
                            .is_some_and(|value| !value.is_empty())
                })
            });
        preferred.and_then(|(index, _)| self.values[index].clone())
    }
}

#[derive(Clone, Debug, Default)]
pub struct TableModel {
    pub files: Vec<TableFile>,
    pub rows: Vec<TableRow>,
}

impl TableModel {
    pub fn build(documents: Vec<(String, String)>) -> Self {
        let mut files = Vec::new();
        let mut parsed: Vec<(usize, BTreeMap<String, String>)> = Vec::new();
        let mut row_ids = BTreeSet::new();

        for (path, text) in documents {
            let Some(document) = parse_locale_document(&path, &text) else {
                continue;
            };
            let file = TableFile {
                path,
                locale: document.locale.clone(),
                namespace: document.namespace.clone(),
            };
            let mut values = BTreeMap::new();
            for entry in &document.entries {
                row_ids.insert((document.namespace.clone(), entry.key.clone()));
                values.insert(entry.key.clone(), entry.value.clone());
            }
            files.push(file);
            parsed.push((files.len() - 1, values));
        }

        let rows = row_ids
            .into_iter()
            .map(|(namespace, key)| {
                let values = parsed
                    .iter()
                    .map(|(file_index, entries)| {
                        let file = &files[*file_index];
                        (file.namespace == namespace)
                            .then(|| entries.get(&key).cloned())
                            .flatten()
                    })
                    .collect();
                TableRow {
                    namespace,
                    key,
                    values,
                }
            })
            .collect();

        Self { files, rows }
    }

    pub fn column_labels(&self) -> Vec<String> {
        self.files
            .iter()
            .map(|file| format!("{} · {}", file.locale, file.namespace))
            .collect()
    }

    pub fn applicable(&self, row: &TableRow, column: usize) -> bool {
        self.files
            .get(column)
            .is_some_and(|file| file.namespace == row.namespace)
    }

    pub fn display_cell(row: &TableRow, column: usize) -> String {
        match row.values.get(column) {
            Some(Some(value)) => value.chars().take(500).collect(),
            Some(None) | None => String::new(),
        }
    }

    pub fn missing_targets(&self, row: &TableRow) -> Vec<usize> {
        self.files
            .iter()
            .enumerate()
            .filter(|(index, file)| {
                file.namespace == row.namespace
                    && row
                        .values
                        .get(*index)
                        .is_none_or(|value| value.as_deref().is_none_or(str::is_empty))
            })
            .map(|(index, _)| index)
            .collect()
    }
}

pub fn is_default_namespace(namespace: &str) -> bool {
    matches!(namespace, "translation" | "default")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aligns_keys_by_namespace_and_locale() {
        let model = TableModel::build(vec![
            (
                "/p/locales/en/common.json".into(),
                r#"{"save":"Save","delete":"Delete"}"#.into(),
            ),
            (
                "/p/locales/zh-CN/common.json".into(),
                r#"{"save":"保存"}"#.into(),
            ),
            (
                "/p/locales/en/translation.json".into(),
                r#"{"hello":"Hello"}"#.into(),
            ),
        ]);
        assert_eq!(model.files.len(), 3);
        assert_eq!(model.rows.len(), 3);
        let save = model.rows.iter().find(|row| row.key == "save").unwrap();
        assert_eq!(save.namespace, "common");
        assert_eq!(save.values[0].as_deref(), Some("Save"));
        assert_eq!(save.values[1].as_deref(), Some("保存"));
        assert_eq!(save.values[2], None);
        assert!(!model.applicable(save, 2));
        assert!(model.missing_targets(save).is_empty());

        let delete = model.rows.iter().find(|row| row.key == "delete").unwrap();
        assert_eq!(delete.values[1], None);
        assert_eq!(model.missing_targets(delete), vec![1]);
    }
}
