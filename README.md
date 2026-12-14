![Token Heatmap 主界面，Apple 浅色主题下的 53 周用量热力图和模型统计](docs/images/overview.png)

<p align="center">
  <strong>Windows x64</strong>　·　
  <a href="https://github.com/bbkk91172-tech/token-heatmap/releases/latest"><strong>下载最新版</strong></a>　·　
  <a href="https://github.com/bbkk91172-tech/token-heatmap/issues">反馈问题</a>　·　
  <a href="LICENSE">MIT</a>
</p>

**Token Heatmap** 把 Codex、Claude Code、Gemini CLI、OpenCode、Antigravity 等 20+ 种 AI 工具的本地用量放进同一张日历。每个格子代表一天，点选上方指标即可在总成本、总请求数、真实消耗 Tokens 与缓存命中率之间切换，并支持按官方 API 单价核算包月/包年订阅的真实回本情况。

## 第一次使用

1. 在 [Releases](https://github.com/bbkk91172-tech/token-heatmap/releases/latest) 里下载 Windows x64 安装包；也可以选免安装 ZIP，完整解压后运行 `token-heatmap.exe`，让 `WebView2Loader.dll` 和它留在同一目录。
2. 打开应用，等待首次扫描。如果页面仍为空，确认本机有受支持工具的会话记录，再点右上角「同步」或在左侧「设置」页扫描本地会话；已有 CC Switch 数据库的用户可在「设置」页只读导入历史。
3. 通过左侧导航栏在 **用量统计**、**我的订阅** 和 **设置** 之间切换。筛选范围、选中的工具/指标和侧栏折叠状态都会自动记住；默认每 30 分钟自动同步一次，可在「设置」页调整到 5 分钟至 2 小时。

运行需要 Microsoft Edge WebView2。安装版随附引导程序，如果电脑缺少运行时，安装时需要联网。

## 核心功能

| 想了解什么 | 在界面里这样做 |
| --- | --- |
| 哪些天用量最集中？ | 在「全部 / 近 90 天 / 今年」看热力图，悬停查看当天明细。 |
| 哪几个小时或哪几天峰值最高？ | 点击热力图日期展开分时趋势，或在「今天 / 近 7 天 / 近 30 天」切换柱状图与曲线图。 |
| 一段时间内消耗了多少？ | 点击起始日，按住 `Shift` 再点击结束日；指标卡自动给出较上一周期的环比变化。 |
| 包月/包年订阅值回票价了吗？ | 进入左侧「我的订阅」登记订阅周期和实付金额，自动按官方 API 单价统计折合价值、省下金额与回本倍数。 |
| 后台常驻与费用提醒 | 在左侧「设置」开启关闭最小化到系统托盘、开机静默自启，以及每日消费超额通知。 |

![Linear 深色主题下的近 30 天曲线，悬停可查看峰值当日的请求和用量](docs/images/trend.png)

*页面截图均使用示例数据。切换到「近 30 天」等短周期后，可在柱状图和曲线图之间切换。*

## 五种主题，十种外观

右上角的「主题」可以切换 Claude、Apple、GitHub、Linear 和 Vercel 五种风格，旁边的太阳或月亮按钮切换明暗，应用会记住你的选择；也可在「设置」页集中调整外观、托盘行为与同步周期。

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
