# i18n Lens for OpenIDEA

i18n Lens provides translation-key completion, hover, navigation, diagnostics, quick fixes, batch rename, extraction and an editable translation table for **i18next**, **vue-i18n**, Flutter ARB, YAML and Java Properties projects.

English is the primary documentation language. Simplified Chinese is available in [README.zh-CN.md](README.zh-CN.md).

## Features

### Navigation and inspection

- **Key completion** inside `t("...")`, `$t("...")`, `i18n.t("...")`, `i18n.global.t("...")`, and `<Trans i18nKey="..." />`.
- **Hover translations** from every detected locale.
- **Go to Definition** from a source key to the matching key in each locale file.
- **Missing-key warnings** for statically analyzable keys when no matching locale contains them.
- **Namespace prefixes** such as `common:button.save`.
- **Manual refresh** through **Tools › i18n Lens: Refresh Translation Index**; the index also refreshes after five seconds.

### Editing and refactoring

- **Missing-key quick fix**: place the cursor on a warned key and choose **Add missing key** to insert it into every matching locale file. You provide the initial value.
- **Batch rename**: use **Tools › i18n Lens: Rename Key Across Locales**, the editor code action, or edit the key column in the table. Locale entries and static source references are updated together.
- **Hardcoded-string extraction**: place the cursor on a quoted UI string and choose **Extract hardcoded string to i18n Lens**. The action adds the key to locale files and replaces the literal with a translation call.
- **Translation table**: **Tools › i18n Lens: Open Translation Table** shows key/namespace rows and one column per locale file. Edit a value cell to save it, add a key, or rename the selected row.

Open documents are changed through versioned, undoable editor edits. Closed files are written only after an explicit edit/refactoring action. A stale open document causes the operation to stop rather than overwriting its contents.

### Locale formats

- JSON and JSON-with-comments; nested objects are flattened with dots.
- ARB; `@metadata` and `@@locale` metadata are not shown as translation rows.
- YAML block mappings, quoted/plain scalars and common block scalars.
- Java `.properties`, including `:`/`=` separators, continuation lines and `\uXXXX` decoding.
- Conventional layouts:
  - `locales/en.json`, `locales/zh-CN.json`
  - `locales/en/translation.json`, `locales/en/common.json`
  - `public/locales/pt_BR/common.json`
  - `src/i18n/en/user.yaml`
  - `lib/l10n/app_en.arb`
  - `src/main/resources/i18n/messages_en.properties`

Supported source languages are JavaScript, TypeScript, JSX/TSX, Vue and Svelte.

### Optional machine translation

Machine translation is **off until you use it**:

1. Enter your DeepL API key under **Settings › Plugins › i18n Lens**. It is stored in the system keychain; the plugin cannot read it.
2. Optionally change the DeepL-compatible endpoint in the plugin settings. The default is `https://api-free.deepl.com/v2/translate`; DeepL Pro users can change it to the Pro endpoint.
3. Open the translation table and select a key row.
4. Choose **Translate missing**, review the confirmation, and approve the host connection if OpenIDEA asks.

Only empty/missing cells in that row are translated, at most eight per action. The source text is sent to the configured endpoint; no indexing, completion, hover or diagnostic request uses the network. Review machine output and placeholder preservation before committing it.

## Local development

Build and link the source folder:

```bash
cargo build
openidea-plugin build
openidea-plugin check .
openidea-plugin link /path/to/openidea-i18n-lens
```

Then open **Settings › Plugins**, find **i18n Lens**, enable it and approve the requested capabilities. After rebuilding, use **Reload from Disk** on the plugin's detail page.

Development checks:

```bash
cargo fmt --check
cargo test --all-targets
cargo clippy --all-targets -- -D warnings
openidea-plugin check .
openidea-plugin build
```

## Permissions and privacy

| Capability | Why it is needed |
| --- | --- |
| `project.read` | Discover/read locale and source files, build the index and plan edits. |
| `project.write` | Save changes to locale/source files that are not open in an editor. |
| `editor.read` | Read the focused document, selection and versions for safe edits. |
| `editor.write` | Apply undoable edits to open documents. |
| `net:ask` (optional) | Connect to the configured translation endpoint only after explicit approval. |
| `secrets` (optional) | Let the IDE insert the DeepL key into the request authorization header. |

Ordinary indexing and editing are local. Network access happens only for the explicit **Translate missing** action. The plugin has no process-execution, clipboard or database capability.

## Current limitations

- YAML support covers common block maps; flow mappings, anchors/aliases and complex sequences are not edited structurally.
- Properties support targets conventional resource bundles; advanced syntax may be parsed conservatively.
- Renaming a nested JSON/YAML key currently keeps its parent prefix. Moving `common.save` to `user.save` is rejected rather than performing an unsafe structural move. Properties keys are flat and can be renamed arbitrarily.
- Table row deletion is intentionally blocked because source references would need separate review.
- Extraction handles quoted string literals, JSX attributes and plain JSX/Vue text nodes. Vue/Svelte attributes are currently declined because their binding syntax requires an attribute-name rewrite. Extraction chooses an existing `$t`/`i18n.t` call when possible and otherwise emits `t("key")`; it does not automatically add imports or React hooks, so `t` must already be in scope or be added manually.
- Runtime-constructed keys, concatenated strings and template literals containing `${...}` are skipped.
- Missing-key diagnostics mean “not found in the selected namespace or, without a namespace qualifier, in any indexed namespace”; they do not report per-locale completeness.
- Very large projects are bounded: at most 5,000 entries per locale file, 64 locale files, 20,000 indexed targets and 400 source files during a project-wide rename.
- Nonstandard locale directories without a conventional name or locale-coded filename may not be discovered.

See [docs/PUBLISHING.md](docs/PUBLISHING.md) for release and marketplace steps.

## License

MIT. See [LICENSE](LICENSE).
