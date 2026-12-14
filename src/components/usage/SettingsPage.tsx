import { useEffect, useState } from "react";
import {
  BadgeDollarSign,
  Bell,
  Database,
  RefreshCw,
  Settings2,
} from "lucide-react";
import {
  DEFAULT_AUTO_SYNC_MINUTES,
  DEFAULT_DAILY_BUDGET_AMOUNT,
  MAX_AUTO_SYNC_MINUTES,
  MIN_AUTO_SYNC_MINUTES,
  sanitizeDailyBudgetAmount,
  useAppSettings,
} from "@/context/AppSettingsContext";
import { usageApi } from "@/lib/api/usage";
import type { DisplayCurrency, LiteLlmPricingStatus } from "@/types/usage";
import { ThemeOptions } from "./ThemePicker";
import { formatPricingSourceZh } from "./UsageHeader";
import { fmtInt } from "./format";
import { version } from "../../../package.json";

type Props = {
  pricing?: LiteLlmPricingStatus;
  onImport: () => void;
  onSync: () => void;
  onPricing: () => void;
  syncing: boolean;
  syncingPricing: boolean;
  showImportDot?: boolean;
};

const SYNC_PRESETS = [5, 15, 30, 60, 120] as const;

function formatIntervalZh(minutes: number): string {
  if (minutes < 60) return `${minutes} 分钟`;
  const h = Math.floor(minutes / 60);
  const rem = minutes % 60;
  return rem === 0 ? `${h} 小时` : `${h} 小时 ${rem} 分`;
}

function ToggleSwitch({
  checked,
  disabled,
  label,
  onChange,
}: {
  checked: boolean;
  disabled?: boolean;
  label: string;
  onChange: (next: boolean) => void;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      disabled={disabled}
      onClick={() => onChange(!checked)}
      className="desk-toggle"
    >
      <span className="desk-toggle-thumb" />
    </button>
  );
}

function IntervalField({ minutes }: { minutes: number }) {
  const { setAutoSyncIntervalSec, pushToast } = useAppSettings();
  const [value, setValue] = useState(String(minutes));

  const applyMinutes = (rawMinutes: number) => {
    const clamped = Math.min(
      MAX_AUTO_SYNC_MINUTES,
      Math.max(MIN_AUTO_SYNC_MINUTES, Math.round(rawMinutes)),
    );
    setValue(String(clamped));
    setAutoSyncIntervalSec(clamped * 60);
    pushToast(`已将自动同步间隔调整为每 ${formatIntervalZh(clamped)}`, "info");
  };

  return (
    <div className="flex flex-col items-end gap-2">
      <form
        className="desk-actions"
        onSubmit={(e) => {
          e.preventDefault();
          const parsed = Number(value);
          if (!Number.isFinite(parsed)) return;
          applyMinutes(parsed);
        }}
      >
        <input
          type="number"
          required
          aria-label="每隔多少分钟同步"
          className="desk-input"
          style={{ width: 72 }}
          min={MIN_AUTO_SYNC_MINUTES}
          max={MAX_AUTO_SYNC_MINUTES}
          value={value}
          onChange={(e) => setValue(e.target.value)}
        />
        <span className="desk-note">分钟</span>
        <button
          type="submit"
          className="desk-button"
          disabled={String(minutes) === value}
        >
          保存
        </button>
      </form>
      <div className="settings-preset-row" role="group" aria-label="常用同步周期">
        {SYNC_PRESETS.map((preset) => (
          <button
            key={preset}
            type="button"
            aria-pressed={minutes === preset}
            onClick={() => applyMinutes(preset)}
            className="settings-preset-btn"
          >
            {formatIntervalZh(preset)}
            {preset === DEFAULT_AUTO_SYNC_MINUTES ? " (默认)" : ""}
          </button>
        ))}
      </div>
    </div>
  );
}

function DailyBudgetField({
  enabled,
  amount,
  currency,
}: {
  enabled: boolean;
  amount: number;
  currency: DisplayCurrency;
}) {
  const { setDailyBudget, pushToast } = useAppSettings();
  const [draftAmount, setDraftAmount] = useState(String(amount));
  const [testing, setTesting] = useState(false);

  useEffect(() => {
    setDraftAmount(String(amount));
  }, [amount]);

  const parsedDraft = Number(draftAmount);
  const canSave =
    Number.isFinite(parsedDraft) &&
    parsedDraft > 0 &&
    Math.abs(sanitizeDailyBudgetAmount(parsedDraft) - amount) > 0.001;

  const handleSave = (e: React.FormEvent) => {
    e.preventDefault();
    if (!Number.isFinite(parsedDraft) || parsedDraft <= 0) return;
    const clean = sanitizeDailyBudgetAmount(parsedDraft);
    setDraftAmount(String(clean));
    setDailyBudget({ amount: clean });
    pushToast(
      `每日消费提醒阈值已更新为 ${currency === "USD" ? "$" : "¥"}${clean.toFixed(2)}`,
      "info",
    );
  };

  const handleTest = async () => {
    if (testing) return;
    setTesting(true);
    try {
      await usageApi.sendTestBudgetAlert?.();
      pushToast("已发送测试系统通知", "info");
    } catch (err) {
      pushToast(`发送测试通知失败：${String(err)}`, "error");
    } finally {
      setTesting(false);
    }
  };

  return (
    <div className="desk-setting flex-col items-stretch gap-3">
      <div className="desk-between">
        <div>
          每日消费额度提醒
          <p className="desk-note">
            当日官方 API 估算金额达到阈值时弹出系统通知（每日至多提醒一次）
          </p>
        </div>
        <ToggleSwitch
          checked={enabled}
          label="启用每日消费提醒"
          onChange={(next) => {
            setDailyBudget({ enabled: next });
            pushToast(next ? "已开启每日消费额度提醒" : "已关闭每日消费额度提醒", "info");
          }}
        />
      </div>

      {enabled && (
        <form
          onSubmit={handleSave}
          className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-border bg-subtle/60 px-3 py-2.5"
        >
          <div className="desk-actions flex-wrap">
            <span className="desk-note">提醒阈值</span>
            <select
              aria-label="提醒币种"
              value={currency}
              onChange={(e) =>
                setDailyBudget({
                  currency: e.target.value === "USD" ? "USD" : "CNY",
                })
              }
              className="desk-input"
              style={{ width: 92, height: 32 }}
            >
              <option value="CNY">¥ CNY</option>
              <option value="USD">$ USD</option>
            </select>
            <input
              type="number"
              aria-label="每日消费提醒金额"
              step="0.01"
              min="0.01"
              max="1000000"
              required
              value={draftAmount}
              onChange={(e) => setDraftAmount(e.target.value)}
              className="desk-input"
              style={{ width: 100, height: 32 }}
            />
            <button
              type="submit"
              className="desk-button"
              style={{ minHeight: 32, paddingBlock: 4 }}
              disabled={!canSave}
            >
              保存
            </button>
          </div>
          <button
            type="button"
            className="desk-button"
            style={{ minHeight: 32, paddingBlock: 4 }}
            disabled={testing}
            onClick={() => void handleTest()}
          >
            {testing ? "发送中…" : "测试提醒"}
          </button>
        </form>
      )}
    </div>
  );
}

export default function SettingsPage({
  pricing,
  onImport,
  onSync,
  onPricing,
  syncing,
  syncingPricing,
  showImportDot = false,
}: Props) {
  const {
    settings,
    setCurrency,
    setCloseToTray,
    exchangeRateSource,
    pushToast,
  } = useAppSettings();
  const interval = Math.round(settings.autoSyncIntervalSec / 60);
  const closeToTray = settings.closeToTray ?? true;
  const dailyBudgetEnabled = settings.dailyBudgetEnabled ?? false;
  const dailyBudgetAmount =
    settings.dailyBudgetAmount ?? DEFAULT_DAILY_BUDGET_AMOUNT;
  const dailyBudgetCurrency = settings.dailyBudgetCurrency ?? "CNY";

  const [autostartEnabled, setAutostartEnabled] = useState(false);
  const [autostartBusy, setAutostartBusy] = useState(false);
  const [autostartAvailable, setAutostartAvailable] = useState(true);

  useEffect(() => {
    let active = true;
    const loader = usageApi.getAutostartEnabled;
    if (!loader) {
      setAutostartAvailable(false);
      return;
    }
    loader()
      .then((enabled) => {
        if (active) setAutostartEnabled(Boolean(enabled));
      })
      .catch(() => {
        if (active) setAutostartAvailable(false);
      });
    return () => {
      active = false;
    };
  }, []);

  const handleToggleAutostart = async (next: boolean) => {
    if (autostartBusy || !usageApi.setAutostartEnabled) return;
    setAutostartBusy(true);
    try {
      const actual = await usageApi.setAutostartEnabled(next);
      setAutostartEnabled(actual);
      pushToast(
        actual
          ? "已开启开机自启（登录后将静默驻留系统托盘）"
          : "已关闭开机自启",
        "info",
      );
    } catch (err) {
      pushToast(`更新开机自启失败：${String(err)}`, "error");
    } finally {
      setAutostartBusy(false);
    }
  };

  return (
    <div className="desktop-page">
      <div className="desk-between">
        <h2 className="desk-heading">设置</h2>
        <span className="desk-note">Token Heatmap · v{version}</span>
      </div>
      <div className="settings-layout">
        <section className="desk-panel settings-appearance">
          <ThemeOptions />
        </section>
        <div className="settings-stack">
          <section className="desk-panel">
            <h3 className="desk-heading-sm">
              <BadgeDollarSign />
              币种与价格
            </h3>
            <div className="desk-setting">
              <div>
                显示币种
                <p className="desk-note">
                  1 USD ≈ {settings.cnyRate.toFixed(4)} CNY ·{" "}
                  {exchangeRateSource || "已保存汇率"}
                </p>
              </div>
              <div className="desk-switch" role="group" aria-label="显示币种">
                {(["CNY", "USD"] as const).map((c) => (
                  <button
                    type="button"
                    key={c}
                    aria-pressed={settings.currency === c}
                    onClick={() => setCurrency(c)}
                  >
                    {c === "CNY" ? "¥ 人民币" : "$ 美元"}
                  </button>
                ))}
              </div>
            </div>
            <div className="desk-setting">
              <div className="min-w-0">
                API 参考单价{" "}
                <span className="desk-note">
                  · {fmtInt(pricing?.totalPricingCount)} 个模型
                </span>
                <p className="desk-note">
                  {formatPricingSourceZh(pricing?.source)}
                  {!!pricing?.updatedAt &&
                    " · " +
                      new Date(pricing.updatedAt * 1000).toLocaleString(
                        "zh-CN",
                      )}
                </p>
                {pricing?.lastError && (
                  <p className="desk-note warning-text">
                    上次同步异常：{pricing.lastError}
                  </p>
                )}
              </div>
              <button
                type="button"
                className="desk-button"
                disabled={syncingPricing}
                onClick={onPricing}
              >
                {syncingPricing ? "更新中…" : "更新价格库"}
              </button>
            </div>
          </section>

          <section className="desk-panel">
            <h3 className="desk-heading-sm">
              <Settings2 />
              数据与同步
            </h3>
            <div className="desk-setting items-start">
              <div>
                自动同步间隔
                <p className="desk-note">支持 5 分钟至 2 小时，默认每 30 分钟</p>
              </div>
              <IntervalField key={interval} minutes={interval} />
            </div>
            <div className="desk-setting">
              <div>
                本地会话
                <p className="desk-note">扫描本机支持的 AI 工具日志</p>
              </div>
              <button
                type="button"
                className="desk-button"
                onClick={onSync}
                disabled={syncing}
              >
                <RefreshCw />
                {syncing ? "同步中…" : "立即同步"}
              </button>
            </div>
            <div className="desk-setting">
              <div>
                CC Switch
                <p className="desk-note">只读导入历史用量，保留源数据库</p>
              </div>
              <button
                type="button"
                className="desk-button relative"
                onClick={onImport}
              >
                <Database />
                导入历史
                {showImportDot && (
                  <span
                    aria-label="检测到可导入的 cc-switch 数据库"
                    className="absolute -right-1 -top-1 h-2.5 w-2.5 rounded-full bg-action ring-2 ring-[var(--bg-card)]"
                  />
                )}
              </button>
            </div>
          </section>

          <section className="desk-panel">
            <h3 className="desk-heading-sm">
              <Bell />
              桌面驻留与提醒
            </h3>
            <div className="desk-setting">
              <div>
                关闭窗口时最小化到系统托盘
                <p className="desk-note">
                  留在后台持续统计，鼠标悬停托盘图标可实时查看今日 Token 与花费
                </p>
              </div>
              <ToggleSwitch
                checked={closeToTray}
                label="关闭窗口最小化到系统托盘"
                onChange={(next) => {
                  setCloseToTray(next);
                  pushToast(
                    next
                      ? "关闭窗口时将最小化到系统托盘"
                      : "关闭窗口时将直接退出程序",
                    "info",
                  );
                }}
              />
            </div>
            <div className="desk-setting">
              <div>
                开机自动启动
                <p className="desk-note">
                  登录 Windows 后自动启动，开启托盘驻留时静默运行于后台
                </p>
              </div>
              <ToggleSwitch
                checked={autostartEnabled}
                disabled={autostartBusy || !autostartAvailable}
                label="开机自动启动"
                onChange={(next) => void handleToggleAutostart(next)}
              />
            </div>
            <DailyBudgetField
              enabled={dailyBudgetEnabled}
              amount={dailyBudgetAmount}
              currency={dailyBudgetCurrency}
            />
          </section>
        </div>
      </div>
    </div>
  );
}
