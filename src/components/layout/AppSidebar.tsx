import {
  BarChart3,
  Clock,
  CreditCard,
  PanelLeftClose,
  PanelLeftOpen,
  Settings,
} from "lucide-react";
import { HoverTip } from "@/components/ui/HoverTip";
import { cn } from "@/lib/utils";
import type { Page } from "@/components/usage/UsageHeader";

export interface AppSidebarProps {
  page: Page;
  onPage: (page: Page) => void;
  collapsed: boolean;
  onToggleCollapse: () => void;
  showSettingsDot?: boolean;
  autoSyncMinutes: number;
}

function formatCadenceShort(minutes: number): string {
  if (minutes < 60) return `${minutes} 分钟`;
  const hours = Math.floor(minutes / 60);
  const rem = minutes % 60;
  return rem === 0 ? `${hours} 小时` : `${hours}h${rem}m`;
}

const NAV_ITEMS = [
  { id: "usage", label: "用量统计", icon: BarChart3 },
  { id: "subscriptions", label: "我的订阅", icon: CreditCard },
  { id: "settings", label: "设置", icon: Settings },
] as const;

export function AppSidebar({
  page,
  onPage,
  collapsed,
  onToggleCollapse,
  showSettingsDot = false,
  autoSyncMinutes,
}: AppSidebarProps) {
  return (
    <aside
      aria-label="侧边导航栏"
      data-collapsed={collapsed ? "true" : "false"}
      className={cn(
        "app-sidebar flex shrink-0 select-none flex-col justify-between border-r border-border bg-titlebar py-2.5 transition-[width] duration-200 ease-out",
        collapsed ? "w-[56px] px-1.5" : "w-[184px] px-2.5",
      )}
    >
      <nav className="sidebar-nav flex flex-col gap-1" aria-label="主导航">
        {NAV_ITEMS.map(({ id, label, icon: Icon }) => {
          const active = page === id;
          const hasDot = id === "settings" && showSettingsDot;
          const btn = (
            <button
              key={id}
              type="button"
              aria-label={label}
              aria-current={active ? "page" : undefined}
              onClick={() => onPage(id)}
              className={cn(
                "sidebar-item relative flex h-9 w-full items-center rounded-lg text-[13px] transition-colors",
                collapsed ? "justify-center px-0" : "gap-2.5 px-2.5",
                active
                  ? "bg-action-soft font-semibold text-action-text"
                  : "font-medium text-fg-2 hover:bg-subtle hover:text-fg-1",
              )}
            >
              {active && (
                <span
                  aria-hidden="true"
                  className="absolute bottom-2 left-0 top-2 w-[3px] rounded-r-full bg-action"
                />
              )}
              <span className="relative inline-flex shrink-0">
                <Icon
                  aria-hidden="true"
                  className={cn(
                    "h-4 w-4",
                    active ? "text-action-text" : "text-fg-3",
                  )}
                />
                {hasDot && (
                  <span
                    aria-label="设置中有待查看项"
                    className="absolute -right-0.5 -top-0.5 h-2 w-2 rounded-full bg-action ring-2 ring-[var(--bg-titlebar)]"
                  />
                )}
              </span>
              {!collapsed && <span className="truncate">{label}</span>}
            </button>
          );

          return collapsed ? (
            <HoverTip key={id} content={label} side="right">
              {btn}
            </HoverTip>
          ) : (
            btn
          );
        })}
      </nav>

      <div className="flex flex-col gap-1.5 border-t border-border pt-2">
        {!collapsed && (
          <button
            type="button"
            onClick={() => onPage("settings")}
            title="前往设置调整自动同步周期"
            className="flex h-7 w-full items-center gap-2 rounded-md px-2 text-[11px] text-fg-3 transition-colors hover:bg-subtle hover:text-fg-2"
          >
            <Clock aria-hidden="true" className="h-3.5 w-3.5 shrink-0" />
            <span className="truncate tabular-nums">
              每 {formatCadenceShort(autoSyncMinutes)} 自动同步
            </span>
          </button>
        )}

        <HoverTip
          content={collapsed ? "展开侧边栏" : "收起侧边栏"}
          side="right"
        >
          <button
            type="button"
            aria-label={collapsed ? "展开侧边栏" : "收起侧边栏"}
            aria-expanded={!collapsed}
            onClick={onToggleCollapse}
            className={cn(
              "flex h-8 w-full items-center rounded-lg text-xs font-medium text-fg-3 transition-colors hover:bg-subtle hover:text-fg-1",
              collapsed ? "justify-center px-0" : "gap-2 px-2.5",
            )}
          >
            {collapsed ? (
              <PanelLeftOpen aria-hidden="true" className="h-4 w-4 shrink-0" />
            ) : (
              <>
                <PanelLeftClose
                  aria-hidden="true"
                  className="h-4 w-4 shrink-0"
                />
                <span className="truncate">收起侧边栏</span>
              </>
            )}
          </button>
        </HoverTip>
      </div>
    </aside>
  );
}
