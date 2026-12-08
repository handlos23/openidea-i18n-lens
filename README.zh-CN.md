# i18n Lens for OpenIDEA

i18n Lens 为使用 **i18next** 和 **vue-i18n**、并采用 JSON 语言包的项目提供翻译键补全、悬停预览、跳转和缺失键检查。

英文说明见 [README.md](README.md)。

## 功能

- 在 `t("...")`、`$t("...")`、`i18n.t("...")`、`i18n.global.t("...")` 和 `<Trans i18nKey="..." />` 中补全翻译键。
- 悬停键时显示所有已识别语言中的译文。
- 从源码中的键跳转到对应 JSON 语言包位置。
- 静态可分析的键在所有语言包中都不存在时显示警告。
- 支持 `common:button.save` 这类命名空间前缀。
- 自动识别常见目录：`locales`、`locale`、`i18n`、`l10n`、`lang`、`langs`、`language`、`translations`、`messages`。
- 支持常见文件结构：
  - `locales/en.json`
  - `locales/zh-CN.json`
  - `locales/en/translation.json`
  - `public/locales/pt_BR/common.json`
  - `src/i18n/en/user.json`
- 可通过 **Tools › i18n Lens: Refresh Translation Index** 手动刷新；索引也会在 5 秒后自动失效并重建。

## 支持的源码语言

- JavaScript / TypeScript
- JSX / TSX
- Vue
- Svelte

语言包目前只支持 `.json`。嵌套对象会使用点号展开，例如：

```json
{
  "common": {
    "save": "保存"
  }
}
```

对应键为 `common.save`。

## 本地安装与调试

```bash
cargo build
openidea-plugin build
openidea-plugin check .
openidea-plugin link /path/to/openidea-i18n-lens
```

然后打开 **Settings › Plugins**，启用 **i18n Lens**。重新构建后，可在插件详情页点击 **Reload from Disk**。

## 权限与数据

i18n Lens 只请求：

| 权限 | 用途 |
| --- | --- |
| `project.read` | 查找并读取 JSON 语言包，提供补全、悬停、诊断和跳转目标。 |

不请求网络、进程执行、编辑器或项目写入、剪贴板、数据库、密钥或本地存储权限。语言包内容只在本机读取，插件不会修改源码或翻译文件。

## v0.1 的限制

- 仅支持 JSON；暂不支持 YAML、TOML、ARB 和 TypeScript 语言包。
- 仅支持点号展开的嵌套键；键名本身包含点时可能被当作嵌套层级。
- 语言和命名空间根据文件路径启发式识别。
- 运行时拼接的键、字符串拼接以及包含 `${...}` 的模板字符串会被跳过。
- “缺失键”表示所有已建立索引的语言包中都没有该键，不表示某一种语言缺少翻译。
- 暂不支持重命名、缺失键快速修复、硬编码文案提取或语言包编辑界面。
- 超大语言包和项目有数量限制：单个文件最多 5,000 个键，每个项目最多索引 64 个语言包文件、20,000 个翻译目标。

如果项目使用非标准语言包目录，v0.1 可能无法自动发现；后续版本计划增加配置文件和自定义 glob。

## 开发与验证

```bash
cargo fmt --check
cargo check --all-targets
cargo clippy --all-targets -- -D warnings
cargo test
openidea-plugin check .
openidea-plugin build
```

测试覆盖 JSON 键位置、UTF-16 编辑器列、常见调用形式、补全、悬停、跳转、诊断、命名空间和缓存刷新。

发布步骤见 [docs/PUBLISHING.md](docs/PUBLISHING.md)。

## 许可证

MIT，详见 [LICENSE](LICENSE)。
