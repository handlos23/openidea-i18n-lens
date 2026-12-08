# i18n Lens for OpenIDEA

i18n Lens 为 **i18next**、**vue-i18n**、Flutter ARB、YAML 和 Java Properties 项目提供翻译键补全、悬停、导航、诊断、缺失键修复、批量重命名、硬编码提取和可编辑语言包表格。

英文为主要文档语言，简体中文说明见本文件。

## 功能

### 导航与检查

- 在 `t("...")`、`$t("...")`、`i18n.t("...")`、`i18n.global.t("...")` 和 `<Trans i18nKey="..." />` 中补全翻译键。
- 悬停查看各语言译文。
- 从源码引用跳转到所有匹配语言包中的键。
- 对可静态分析且未找到的键显示缺失警告。
- 支持 `common:button.save` 这类命名空间前缀。
- **Tools › i18n Lens: Refresh Translation Index** 可手动刷新；索引也会在五秒后自动失效重建。

### 编辑与重构

- **缺失键 quick fix**：把光标放在警告键上，选择添加缺失键，即可写入所有匹配语言包；初始值由你输入。
- **多语言批量重命名**：通过 **Tools › i18n Lens: Rename Key Across Locales**、编辑器 Code Action 或表格键列触发，同时更新语言包和静态源码引用。
- **硬编码字符串提取**：把光标放在带引号的 UI 字符串上，选择 **Extract hardcoded string to i18n Lens**，添加语言包条目并替换原字符串。
- **语言包表格**：通过 **Tools › i18n Lens: Open Translation Table** 查看“键/命名空间 × 语言”表格。编辑译文单元格即可保存，也可以添加键或重命名选中行。

已打开文档使用带版本检查、可撤销的编辑器编辑；未打开文件只在你明确执行编辑或重构后写盘。如果文档在操作期间发生变化，操作会停止，避免覆盖未保存内容。

### 支持的语言包格式

- JSON 和带注释的 JSON；嵌套对象按点号展开。
- ARB；`@metadata`、`@@locale` 不会作为翻译行显示。
- YAML 块级映射、引号/普通标量和常见块标量。
- Java `.properties`，支持 `=`/`:` 分隔、续行和 `\uXXXX` 解码。
- 常见目录和布局：
  - `locales/en.json`、`locales/zh-CN.json`
  - `locales/en/translation.json`、`locales/en/common.json`
  - `public/locales/pt_BR/common.json`
  - `src/i18n/en/user.yaml`
  - `lib/l10n/app_en.arb`
  - `src/main/resources/i18n/messages_en.properties`

源码支持 JavaScript、TypeScript、JSX/TSX、Vue 和 Svelte。

### 可选机器翻译

机器翻译默认不会运行，只有明确操作才会使用：

1. 在 **Settings › Plugins › i18n Lens** 中填写 DeepL API key。密钥保存在系统钥匙串中，插件本身无法读取。
2. 如需使用 DeepL Pro 或兼容端点，可在插件设置中修改地址；默认是 `https://api-free.deepl.com/v2/translate`。
3. 打开翻译表格并选中一行。
4. 点击 **Translate missing**，确认提示，并在 OpenIDEA 询问时允许主机连接。

每次只翻译该行缺失或为空的单元格，一次最多 8 个。原文会发送到所配置的翻译服务；索引、补全、悬停和诊断不会发起网络请求。提交前请检查机器译文以及占位符是否被保留。

## 本地开发

构建并链接源码目录：

```bash
cargo build
openidea-plugin build
openidea-plugin check .
openidea-plugin link /path/to/openidea-i18n-lens
```

然后打开 **Settings › Plugins**，找到 **i18n Lens**，启用并批准权限。重新构建后，在插件详情页使用 **Reload from Disk**。

开发检查：

```bash
cargo fmt --check
cargo test --all-targets
cargo clippy --all-targets -- -D warnings
openidea-plugin check .
openidea-plugin build
```

## 权限与隐私

| 权限 | 用途 |
| --- | --- |
| `project.read` | 发现/读取语言包和源码，建立索引并规划编辑。 |
| `project.write` | 保存未在编辑器中打开的语言包或源码文件。 |
| `editor.read` | 读取当前文档、选择区和版本，保证编辑安全。 |
| `editor.write` | 对已打开文档应用可撤销编辑。 |
| `net:ask`（可选） | 仅在明确翻译操作并批准后连接配置的翻译端点。 |
| `secrets`（可选） | 由 IDE 将 DeepL 密钥注入请求 Authorization 头。 |

常规索引和编辑均在本地完成。只有点击 **Translate missing** 才可能联网。插件不申请进程执行、剪贴板或数据库权限。

## 当前限制

- YAML 支持常见块级映射；flow mapping、锚点/别名和复杂序列暂不支持结构化编辑。
- Properties 面向常见资源包；复杂语法可能采用保守解析。
- JSON/YAML 嵌套键重命名目前保持相同父级前缀。例如不允许直接把 `common.save` 移到 `user.save`，以避免不安全的结构搬迁；Properties 是扁平键，可任意重命名。
- 表格行删除暂未开放，因为删除后源码引用需要单独检查。
- 硬编码提取支持带引号的字符串、JSX 属性以及普通 JSX/Vue 裸文本节点。Vue/Svelte 属性需要改写绑定形式，当前不提供提取。存在 `$t`/`i18n.t` 时会优先复用，否则生成 `t("key")`；不会自动添加 import 或 React Hook，需要确保 `t` 已在作用域内或手动补充。
- 运行时拼接键、字符串拼接和含 `${...}` 的模板字符串会跳过。
- 缺失诊断表示“指定命名空间中未找到；未指定命名空间时表示所有已索引命名空间均未找到”，不表示某一种语言缺少译文。
- 大项目有上限：每个语言包最多 5,000 条、最多 64 个语言包、20,000 个索引目标；批量重命名最多扫描 400 个源码文件。
- 非标准且没有常见目录名或 locale 文件名特征的语言包可能无法自动发现。

发布和市场步骤见 [docs/PUBLISHING.md](docs/PUBLISHING.md)。

## License

MIT，见 [LICENSE](LICENSE)。
