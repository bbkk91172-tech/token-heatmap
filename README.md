![Token Heatmap 主界面，Apple 浅色主题下的 53 周用量热力图和模型统计](docs/images/overview.png)

<p align="center">
  <strong>Windows x64</strong>　·　
  <a href="https://github.com/bbkk91172-tech/token-heatmap/releases/latest"><strong>下载最新版</strong></a>　·　
  <a href="https://github.com/bbkk91172-tech/token-heatmap/issues">反馈问题</a>　·　
  <a href="LICENSE">MIT</a>
</p>

**Token Heatmap** 把 Codex、Claude Code、Gemini CLI、OpenCode 等工具的本地用量放进同一张日历。每个格子代表一天。点一下上方的指标，就能在 Token 消耗、请求数、预估费用和缓存命中率之间切换。

## 第一次使用

1. 在 [Releases](https://github.com/bbkk91172-tech/token-heatmap/releases/latest) 里下载 Windows x64 安装包。也可以选免安装 ZIP，完整解压后运行 `token-heatmap.exe`，让 `WebView2Loader.dll` 和它留在同一目录。
2. 打开应用，等待第一次扫描。如果页面仍为空，确认本机有受支持工具的会话记录，再点「扫描本地会话」。已有 CC Switch 数据库的用户可以点「导入历史」。
3. 点选一个工具或模型，看看它在这一年里最忙的几天。默认每 30 分钟更新一次，右上角可以调整到 5 分钟至 2 小时。

运行需要 Microsoft Edge WebView2。安装版随附引导程序，如果电脑缺少运行时，安装时需要联网。

## 从一年看到一天

| 想了解什么 | 在界面里这样做 |
| --- | --- |
| 哪些天用量最集中？ | 在「全部」里看 53 周热力图，悬停查看当天的用量。 |
| 哪几个小时用得最多？ | 点击日期展开分时趋势。已归档的日期只保留按日汇总。 |
| 一段时间内消耗了多少？ | 点击起始日，按住 `Shift` 再点击结束日。 |
| 哪个模型的预估费用最高？ | 选择时间范围，在模型表格中点击「成本」列排序。 |

![Linear 深色主题下的近 30 天曲线，悬停可查看峰值当日的请求和用量](docs/images/trend.png)

*页面截图均使用示例数据。切换到「近 30 天」后，可在柱状图和曲线图之间切换。*

## 五种主题，十种外观

右上角的「主题」可以切换 Claude、Apple、GitHub、Linear 和 Vercel 五种风格。旁边的太阳或月亮按钮只切换明暗，应用会记住你的选择。

![同一组示例数据在五款主题浅色与深色模式下的对比](docs/images/themes.png)

## 数据与统计口径

- 应用从本地会话记录提取用量，统计和偏好保存在 `%LOCALAPPDATA%\token-heatmap\usage.db`。导入 CC Switch 时以只读方式打开源数据库。
- 「真实消耗 Tokens」合计新增输入、输出、缓存写入和缓存命中。不同工具记录的字段不同，缺少的细项可能影响比较。
- 「总成本」按模型的 API 单价估算，可切换美元和人民币。订阅、折扣及实际扣费以服务商账单为准。
- 更新价格时会从 GitHub 或 jsDelivr 获取 LiteLLM 价格表，汇率来自 ExchangeRate-API 或 FloatRates。价格和汇率请求不附带本地会话内容。

## 本地开发

前端使用 React、TypeScript 和 Vite，桌面端使用 Tauri 2、Rust 和 SQLite。在 Windows 上准备好 Node.js、pnpm、Rust、C++ 构建工具和 WebView2 后运行以下命令。

```powershell
git clone https://github.com/bbkk91172-tech/token-heatmap.git
cd token-heatmap
pnpm install --frozen-lockfile
pnpm dev
```

检查类型、运行测试并构建 Windows 安装包。

```powershell
pnpm typecheck
pnpm test:unit
pnpm build:renderer
cargo test --manifest-path src-tauri/Cargo.toml --lib
pnpm build
```

## 致谢与许可

项目采用 [MIT 许可](LICENSE)。部分用量解析和统计组件改编自 [CC Switch](https://github.com/farion1231/cc-switch)，工具图标来自 [Lobe Icons](https://github.com/lobehub/lobe-icons)。完整说明见 [第三方声明](THIRD_PARTY_NOTICES.md)。
