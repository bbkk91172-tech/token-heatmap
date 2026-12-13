import { useId } from "react";
import * as Popover from "@radix-ui/react-popover";
import { Check, ChevronDown, Moon, Palette, Sun } from "lucide-react";
import { useAppSettings } from "@/context/AppSettingsContext";
import { THEME_STYLES, type ThemeStyle } from "@/types/usage";

const styles: Record<ThemeStyle, { name: string; caption: string }> = {
  claude: { name: "Claude", caption: "暖纸色与陶土橙" },
  apple: { name: "Apple", caption: "柔和圆角与海蓝" },
  github: { name: "GitHub", caption: "细边框与草木绿" },
  linear: { name: "Linear", caption: "冷灰与鸢尾紫" },
  vercel: { name: "Vercel", caption: "高对比黑白" },
};

const preview = [
  0, 1, 0, 2, 3, 1, 0, 4,
  1, 2, 3, 0, 4, 2, 3, 1,
  0, 3, 1, 4, 2, 1, 4, 3,
];

export function ThemePicker() {
  const { settings, setThemeStyle, setTheme } = useAppSettings();
  const group = useId();
  return (
    <Popover.Root>
      <Popover.Trigger asChild>
        <button
          type="button"
          aria-label={`主题外观，当前为 ${styles[settings.themeStyle].name}`}
          className="theme-trigger inline-flex h-7 items-center justify-center gap-1.5 rounded-md border border-strong bg-surface px-2 text-xs font-medium text-fg-1 transition-colors hover:bg-subtle"
        >
          <Palette aria-hidden="true" className="h-3.5 w-3.5 text-action-text" />
          主题
          <ChevronDown aria-hidden="true" className="h-3 w-3 text-fg-2" />
        </button>
      </Popover.Trigger>
      <Popover.Portal>
        <Popover.Content
          align="end"
          sideOffset={7}
          collisionPadding={10}
          aria-label="主题外观"
          className="theme-menu animate-surface-in z-[120] border border-strong bg-surface text-fg-1 shadow-surface-lg outline-none"
        >
          <div className="flex items-center justify-between gap-4 px-1.5 pb-3 pt-1">
            <h2 className="text-sm font-semibold">主题外观</h2>
            <div role="group" aria-label="明暗模式" className="theme-modes">
              {(["light", "dark"] as const).map((mode) => {
                const Icon = mode === "light" ? Sun : Moon;
                return (
                  <button
                    key={mode}
                    type="button"
                    onClick={() => setTheme(mode)}
                    aria-pressed={settings.theme === mode}
                  >
                    <Icon className="h-3.5 w-3.5" aria-hidden="true" />
                    {mode === "light" ? "浅色" : "深色"}
                  </button>
                );
              })}
            </div>
          </div>
          <fieldset className="grid min-w-0 gap-1">
            <legend className="sr-only">主题风格</legend>
            {THEME_STYLES.map((style) => (
              <label className="theme-choice" key={style}>
                <input
                  name={group}
                  type="radio"
                  value={style}
                  checked={settings.themeStyle === style}
                  onChange={() => setThemeStyle(style)}
                  aria-label={styles[style].name}
                  className="sr-only"
                />
                <span className="theme-sample" data-theme-style={style} aria-hidden="true">
                  {preview.map((level, i) => (
                    <span key={i} style={{ background: `var(--heat-${level})` }} />
                  ))}
                </span>
                <span className="flex flex-col gap-0.5">
                  <span className="text-[13px] font-semibold leading-4">{styles[style].name}</span>
                  <span className="text-[11px] leading-4 text-fg-2">{styles[style].caption}</span>
                </span>
                {settings.themeStyle === style && (
                  <span className="ml-auto rounded-full bg-action p-0.5 text-action-fg">
                    <Check aria-hidden="true" className="h-3 w-3" strokeWidth={3} />
                  </span>
                )}
              </label>
            ))}
          </fieldset>
        </Popover.Content>
      </Popover.Portal>
    </Popover.Root>
  );
}
