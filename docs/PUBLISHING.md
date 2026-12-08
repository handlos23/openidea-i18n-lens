# Publishing i18n Lens

This checklist is for the maintainer. Automated tests and package validation do not replace exercising editing actions in a real OpenIDEA window.

## 1. Release checks

1. Update the version in `Cargo.toml` and `plugin.toml`.
2. Update `change-notes` and both README files when behavior changes.
3. Run:

   ```bash
   cargo fmt --check
   cargo test --all-targets
   cargo clippy --all-targets -- -D warnings
   openidea-plugin check .
   openidea-plugin build
   ```

4. Link the plugin and test in OpenIDEA:
   - Open a project with JSON/YAML/ARB/Properties locale files.
   - Verify completion, hover, definition and diagnostics.
   - Apply a missing-key quick fix and verify both open and closed locale files.
   - Rename a key and check locale files plus source references.
   - Extract quoted and JSX/Vue text.
   - Edit cells, add a key and rename a row in the Translation Table.
   - If machine translation is used, verify the explicit host/API-key consent and review the translated values.
   - Review the permission prompt: `project.read`, `project.write`, `editor.read` and `editor.write` are required; `net:ask` and `secrets` are optional.

## 2. Sign and package

Reuse the private key for the existing `handlos23` publisher. Keep it outside the repository and never commit it.

```bash
VERSION=0.2.0
openidea-plugin build
openidea-plugin pack . \
  --key /secure/path/to/handlos23.key \
  --publisher handlos23 \
  --out "dist/handlos23.i18n-lens-$VERSION.oiplugin"

openidea-plugin check "dist/handlos23.i18n-lens-$VERSION.oiplugin"
sha256sum "dist/handlos23.i18n-lens-$VERSION.oiplugin"
```

## 3. GitHub release

The expected public repository is:

```text
https://github.com/handlos23/openidea-i18n-lens
```

Push the source without `target/`, `dist/`, `.openidea/` or private keys, tag `v<version>`, and attach the signed `.oiplugin` package to the GitHub Release.

## 4. Community registry

Update `plugins/handlos23.i18n-lens.toml` in the registry worktree. Keep the existing versions and prepend/append the new fixed version:

```toml
[[versions]]
version = "0.2.0"
package = "https://github.com/handlos23/openidea-i18n-lens/releases/download/v0.2.0/handlos23.i18n-lens-0.2.0.oiplugin"
sha256 = "<package SHA-256>"
```

The `handlos23` publisher already exists; do not add it again unless the signing key has changed. Open or update the registry pull request and wait for registry CI and maintainer review.

## 5. Review notes

i18n Lens reads project files to build its index. It writes locale/source files only after explicit user actions such as quick fixes, rename, extraction or table edits. Machine translation is optional, requires a separately approved network host and DeepL secret, and never runs during indexing or provider requests.
