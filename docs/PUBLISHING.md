# Publishing i18n Lens

This checklist is for the maintainer. Do not publish until the release has been exercised in a real OpenIDEA window, not only through `MockHost` tests.

## 1. Release checks

1. Update the version in `Cargo.toml` and `plugin.toml`.
2. Update `change-notes` and both README files when behavior changes.
3. Run:

   ```bash
   cargo fmt --check
   cargo check --all-targets
   cargo clippy --all-targets -- -D warnings
   cargo test
   openidea-plugin check .
   openidea-plugin build
   ```

4. Link the plugin and test in OpenIDEA:
   - Open a project with `locales/en.json` and `locales/zh-CN.json`.
   - Verify completion in `t()`, `$t()`, `i18n.t()` and `<Trans i18nKey>`.
   - Verify hover, Go to Definition and missing-key diagnostics.
   - Test a `common:` namespace file under `locales/en/common.json`.
   - Test an incomplete JSON file and an incomplete string while typing.
   - Run **Tools › i18n Lens: Refresh Translation Index**.
   - Review the permission prompt: only `project.read` should be requested.

## 2. Sign and package

Reuse the private key for the existing `handlos23` publisher. Keep it outside the repository and never commit it.

```bash
openidea-plugin build
openidea-plugin pack . \
  --key /secure/path/to/handlos23.key \
  --publisher handlos23 \
  --out dist/handlos23.i18n-lens-0.1.0.oiplugin

openidea-plugin check dist/handlos23.i18n-lens-0.1.0.oiplugin
sha256sum dist/handlos23.i18n-lens-0.1.0.oiplugin
```

## 3. GitHub release

The expected public repository is:

```text
https://github.com/handlos23/openidea-i18n-lens
```

Push the source without `target/`, `dist/`, `.openidea/` or private keys, tag `v0.1.0`, and attach the signed `.oiplugin` package to the GitHub Release.

## 4. Community registry

Add `plugins/handlos23.i18n-lens.toml` to a fork of <https://github.com/l0ng-ai/openidea-plugins>:

```toml
repository = "https://github.com/handlos23/openidea-i18n-lens"
suggest = ["package.json"]

[[versions]]
version = "0.1.0"
package = "https://github.com/handlos23/openidea-i18n-lens/releases/download/v0.1.0/handlos23.i18n-lens-0.1.0.oiplugin"
sha256 = "<package SHA-256>"
```

The `handlos23` publisher already exists; do not add it again unless the signing key has changed. Open a pull request and wait for registry CI and maintainer review.

## 5. Review notes

i18n Lens reads project files but never writes them, runs no process, makes no network requests, and stores no data outside OpenIDEA's normal plugin lifetime. Its README explains the locale-directory heuristics and current limitations.
