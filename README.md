# i18n Lens for OpenIDEA

i18n Lens provides translation-key completion, hover previews, navigation and missing-key diagnostics for **i18next** and **vue-i18n** projects with JSON locale files.

English is the primary documentation language. Simplified Chinese is available in [README.zh-CN.md](README.zh-CN.md).

## Features

- **Key completion** inside `t("...")`, `$t("...")`, `i18n.t("...")`, `i18n.global.t("...")`, and `<Trans i18nKey="..." />`.
- **Hover translations** from every detected locale.
- **Go to Definition** from a source key to the matching JSON key.
- **Missing-key warnings** for statically analyzable keys when the key is absent from every indexed locale.
- **Namespace prefixes** such as `common:button.save`.
- **Conventional locale directories**: `locales`, `locale`, `i18n`, `l10n`, `lang`, `langs`, `language`, `translations`, and `messages`.
- **Common file layouts**:
  - `locales/en.json`
  - `locales/zh-CN.json`
  - `locales/en/translation.json`
  - `public/locales/pt_BR/common.json`
  - `src/i18n/en/user.json`
- **Manual refresh**: run **Tools › i18n Lens: Refresh Translation Index**. The index also refreshes automatically after five seconds.

## Supported files

Source languages:

- JavaScript and TypeScript
- JSX and TSX
- Vue
- Svelte

Locale files must be `.json`. Nested objects are flattened with dots:

```json
{
  "common": {
    "save": "Save"
  }
}
```

becomes the key `common.save`.

## Installation for local development

Build the plugin and link the source folder:

```bash
cargo build
openidea-plugin build
openidea-plugin check .
openidea-plugin link /path/to/openidea-i18n-lens
```

Then open **Settings › Plugins**, find **i18n Lens**, and enable it. After rebuilding, use **Reload from Disk** on the plugin's detail page.

## Permissions and privacy

i18n Lens requests only:

| Capability | Why it is needed |
| --- | --- |
| `project.read` | Find JSON locale files, read their translations, and provide navigation targets. |

It does **not** request:

- network access
- process execution
- editor or project write access
- clipboard access
- database access
- secrets or storage

Locale contents stay local. The plugin does not modify source files or language packs.

## Current limitations of v0.1

- JSON only; YAML, TOML, ARB and TypeScript locale files are not indexed yet.
- Only dot-separated nested keys are supported. Keys that literally contain dots can be interpreted as nesting.
- Namespace and locale detection is heuristic and based on the file path.
- Keys constructed at runtime, concatenated strings, and template literals containing `${...}` are skipped.
- Missing-key diagnostics mean “not found in any indexed locale”, not “missing from one particular language”.
- There is no rename, missing-key quick fix, hardcoded-string extraction, or translation editing UI yet.
- Very large locale files and projects are bounded by file and entry limits: at most 5,000 entries per file, 64 locale files and 20,000 indexed targets per project.

If your project uses a nonstandard locale directory, v0.1 may not discover it automatically. A small configuration file and custom globs are planned for a later release.

## Development

Requires Rust with the `wasm32-wasip2` target and the OpenIDEA plugin CLI.

```bash
cargo fmt --check
cargo check --all-targets
cargo clippy --all-targets -- -D warnings
cargo test
openidea-plugin check .
openidea-plugin build
```

The test suite covers JSON key positions, UTF-16 editor ranges, common source-call shapes, completion, hover, definition, diagnostics, namespaces and cache refresh.

See [docs/PUBLISHING.md](docs/PUBLISHING.md) for release and marketplace steps.

## License

MIT. See [LICENSE](LICENSE).
