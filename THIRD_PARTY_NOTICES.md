# Third-Party Notices

This project selectively reuses and adapts usage-statistics modules from the following MIT-licensed open-source project:

## cc-switch
- Repository: https://github.com/farion1231/cc-switch
- Upstream Commit: `49e07f608a3875d2ccc59fefe0a68ef80f71ab47` (2026-12-13)
- License: MIT License
- Copyright (c) 2025-2026 Jason Young (`farion1231`) and cc-switch contributors

Adapted components:
- Local session usage log parsers (`src-tauri/src/collectors/*`, adapted from `src-tauri/src/services/session_usage*.rs` and read-only session helpers)
- Token cost calculation, SQL aggregation semantics, and daily rollup logic (`src-tauri/src/pricing/*`, `src-tauri/src/database/usage_rollup.rs`, `src-tauri/src/services/sql_helpers.rs`, `src-tauri/src/services/usage_stats.rs`)
- Usage visualization UI components (`src/components/usage/*`, adapted from `src/components/usage/UsageHeatmap.tsx`, `UsageTrendChart.tsx`, `UsageHero.tsx`, `ModelStatsTable.tsx`, `UsageDateRangePicker.tsx`, `UsageTooltipCard.tsx`, and helper utilities)

All agent switching, proxy server, provider management, MCP, skills, prompts, and account management features have been removed.

## @lobehub/icons-static-svg (MIT License)
Brand vector icons for AI agents and model providers bundled in `src/assets/agents/` are sourced from `@lobehub/icons-static-svg` (https://github.com/lobehub/lobe-icons), licensed under the MIT License.
