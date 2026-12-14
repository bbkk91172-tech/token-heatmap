import { useMemo, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import * as Dialog from "@radix-ui/react-dialog";
import {
  Plus,
  Pencil,
  Trash2,
  CircleHelp,
  ChevronRight,
  Sparkles,
} from "lucide-react";
import { usageApi } from "@/lib/api/usage";
import { usageKeys } from "@/lib/query/usage";
import {
  groupKey, localDay, presets, previousDay, summarize,
  type Period, type Subscription, type VendorSummary, type Brand,
} from "@/lib/subscriptions";
import { useAppSettings } from "@/context/AppSettingsContext";
import { useAnimatedNumber } from "@/hooks/useAnimatedNumber";
import type { LiteLlmPricingStatus } from "@/types/usage";
import { fmtInt, formatTokensCompact } from "../usage/format";
import { formatPricingSourceZh } from "../usage/UsageHeader";
import { SubscriptionEditor } from "./SubscriptionEditor";
import { BrandIcon } from "./Brand";

const key = ["subscriptions"] as const;
const rangeText = (r: VendorSummary["ranges"][number]) => r.start + " 至 " + r.until;
type Editor = { action: "add" } | { action: "edit" | "delete"; item: Subscription };

function OverviewBanner({
  groups,
  period,
}: {
  groups: VendorSummary[];
  period: Period;
}) {
  const { money, display } = useAppSettings();

  const stats = useMemo(() => {
    let totalUsd = 0;
    let totalCost = 0;
    let totalTokens = 0;
    let totalRequests = 0;
    let totalPlans = 0;
    let activePlans = 0;
    let hasAnyCost = false;
    let anyMissing = false;
    let anyUnfilledCost = false;
    let anyModels = false;

    for (const g of groups) {
      totalUsd += g.usd;
      totalTokens += g.tokens;
      totalRequests += g.requests;
      totalPlans += g.ranges.length;
      activePlans += g.included.length;
      if (g.cost != null) {
        totalCost += g.cost;
        hasAnyCost = true;
      } else if (g.included.length > 0) {
        anyUnfilledCost = true;
      }
      if (g.partial) anyUnfilledCost = true;
      if (g.missing > 0) anyMissing = true;
      if (g.models.length > 0) anyModels = true;
    }

    const netDelta =
      Math.round((totalUsd - totalCost) * display.rate * 100) /
      (display.rate * 100);
    const canCompare =
      hasAnyCost && !anyMissing && !anyUnfilledCost && anyModels;
    const ratio = totalCost > 0 ? totalUsd / totalCost : null;

    return {
      totalUsd,
      totalCost,
      totalTokens,
      totalRequests,
      totalPlans,
      activePlans,
      hasAnyCost,
      anyMissing,
      anyUnfilledCost,
      canCompare,
      netDelta,
      ratio,
    };
  }, [groups, display.rate]);

  const animatedHeadlineAmount = useAnimatedNumber(
    stats.canCompare ? Math.abs(stats.netDelta) : stats.totalUsd,
    280,
  );
  const headlineValue =
    animatedHeadlineAmount ??
    (stats.canCompare ? Math.abs(stats.netDelta) : stats.totalUsd);

  const periodPrefix = period === "month" ? "本月订阅" : "订阅期累计";

  return (
    <section
      aria-label="订阅价值总览"
      className="desk-panel subscription-overview"
    >
      <div className="overview-lead">
        <div className="overview-kicker">
          <Sparkles size={14} aria-hidden="true" />
          <span>{periodPrefix}总览</span>
          <span className="overview-badge">
            {stats.activePlans}/{stats.totalPlans} 份生效
          </span>
        </div>

        <div className="overview-headline">
          {stats.canCompare ? (
            <>
              <span className="overview-headline-label">
                {stats.netDelta < 0 ? `${periodPrefix}暂多花` : `${periodPrefix}共省下`}
              </span>
              <span
                className={
                  stats.netDelta < 0
                    ? "overview-headline-num warning-text"
                    : "overview-headline-num saving-text"
                }
              >
                {money(headlineValue)}
              </span>
              {stats.ratio != null && (
                <span className="ratio-tag">
                  综合回本{" "}
                  {stats.ratio.toLocaleString("zh-CN", {
                    maximumFractionDigits: 2,
                  })}
                  ×
                </span>
              )}
            </>
          ) : (
            <>
              <span className="overview-headline-label">
                {periodPrefix} API 等值合计
              </span>
              <span className="overview-headline-num">
                {stats.totalRequests > 0 ? money(headlineValue) : "—"}
              </span>
              {stats.anyMissing && (
                <span className="desk-note warning-text">含未计价模型</span>
              )}
              {stats.anyUnfilledCost && (
                <span className="desk-note warning-text">部分实付未填全</span>
              )}
            </>
          )}
        </div>
      </div>

      <div className="overview-metrics">
        <span className="overview-metric-chip">
          总 API 等值 {stats.totalRequests > 0 ? money(stats.totalUsd) : "—"}
        </span>
        <span className="overview-metric-chip">
          {period === "month" ? "本月总分摊" : "整期总实付"}{" "}
          {stats.hasAnyCost ? money(stats.totalCost) : "未填写"}
        </span>
        <span className="overview-metric-chip">
          匹配用量 {formatTokensCompact(stats.totalTokens)} ·{" "}
          {fmtInt(stats.totalRequests)} 次
        </span>
      </div>
    </section>
  );
}

function SummaryCard({ data, period, active, onSelect }: {
  data: VendorSummary; period: Period; active: boolean; onSelect: () => void;
}) {
  const { money, display } = useAppSettings();
  const { cost, usd, missing, models, included, ranges } = data;
  const noPrice = missing > 0 && missing === models.length;
  const delta = cost == null ? null : Math.round((usd - cost) * display.rate * 100) / (display.rate * 100);
  const compare = cost != null && delta != null && !missing && !!models.length;
  const ratio = cost ? usd / cost : 0;
  const scope = included.length === 1 ? rangeText(included[0]) : included.length > 1
    ? included.length + " 份订阅 · 用量已去重" : data.future ? "尚未开始" : "本月无生效订阅";
  return (
    <button type="button" className="desk-panel subscription-card" aria-pressed={active} onClick={onSelect}>
      <span className="desk-between">
        <span className="desk-actions min-w-0">
          <span className="issuer-icon"><BrandIcon brand={data.brand} /></span>
          <span className="min-w-0">
            <span className="card-name">{data.name}</span>
            <span className="desk-note block">{scope}</span>
          </span>
        </span>
        <span className="desk-actions desk-note">
          {data.future ? "待开始" : !data.active ? "已到期" : ranges.length > 1 || data.vendor === data.name ? "查看明细" : data.vendor}
          <ChevronRight size={15} />
        </span>
      </span>
      <span className="block">
        <span className="desk-note">{missing ? "API 等值金额 · 仅已计价" : "API 等值金额"}</span>
        <span className="plan-value">{noPrice || !models.length ? "—" : money(usd)}</span>
      </span>
      <span className="card-foot">
        {compare ? <>
          <span>{period === "all" ? "整期实付 " : "本月分摊 "}{money(cost)}</span>
          <span className={delta < 0 ? "warning-text" : "saving-text"}>
            {delta < 0 ? "多花 " : "预计节省 "}{money(Math.abs(delta))}
          </span>
          {cost > 0 && <span className="ratio-tag">{ratio.toLocaleString("zh-CN",{ maximumFractionDigits: 2 })} 倍</span>}
        </> : <>
          {models.length > 0 ? <span>{formatTokensCompact(data.tokens)} Tokens · {fmtInt(data.requests)} 次请求</span> :
            <span>{included.length ? "统计期内暂无用量记录" : data.future ? "开始后自动统计" : "切换至订阅期累计查看历史"}</span>}
          {missing > 0 && <span className="warning-text">{missing} 个模型未计价</span>}
          {data.partial && <span className="warning-text">实付金额未填全</span>}
        </>}
      </span>
    </button>
  );
}

function Detail({ data, period, today, onEdit }: {
  data: VendorSummary; period: Period; today: string; onEdit: (value: Editor) => void;
}) {
  const { money, moneyTitle } = useAppSettings();
  return (
    <section className="desk-panel subscription-detail" aria-label="订阅详情">
      <div className="desk-between detail-head">
        <h3>{data.name} · 模型明细</h3>
        <span className="desk-note">{fmtInt(data.requests)} 次请求 · {formatTokensCompact(data.tokens)} Tokens</span>
      </div>
      {data.models.length ? (
        <table className="subscription-table">
          <thead><tr><th>模型</th><th>请求数</th><th>Tokens</th><th>API 等值金额</th></tr></thead>
          <tbody>{data.models.map(m => <tr key={m.model}>
            <td>{m.model}</td><td>{fmtInt(m.requests)}</td><td>{fmtInt(m.tokens)}</td>
            <td title={m.missing ? undefined : moneyTitle(m.usd)}>
              {m.missing ? <span className="warning-text">未计价</span> : money(m.usd)}
            </td>
          </tr>)}</tbody>
        </table>
      ) : <div className="detail-empty">{!data.included.length ? "当前范围没有生效的订阅" :
        "暂无匹配的用量，可检查订阅日期和模型，或同步本地会话。"}</div>}
      {!!data.missing && <p className="desk-note warning-text detail-alert">未匹配到单价的模型保留用量，暂不计算节省和倍数。可在设置中更新价格库。</p>}
      <div className="detail-plans">
        <h3>订阅记录</h3>
        {data.ranges.map(r => {
          const plan = r.plan;
          const inScope = data.included.includes(r);
          return <div className="desk-setting" key={plan.id}>
            <div className="min-w-0 break-words">
              <strong>{plan.name}</strong>
              <span className="desk-note"> · {plan.months} 个月 · {plan.start} 至 {previousDay(r.end)}</span>
              <p className="desk-note">{inScope ?
                (period === "month" ? "本月统计 " : "累计统计 ") + rangeText(r) :
                plan.start > today ? "待开始" : "已到期"}
                {plan.brand === "custom" && " · " + [...plan.models, ...plan.prefixes.map(p => p + "*")].join("、")}
              </p>
            </div>
            <span className="desk-actions">
              <span className="desk-note">{plan.amountCents == null ? "未填实付金额" :
                "实付 " + (plan.currency === "CNY" ? "¥" : "$") + (plan.amountCents / 100).toFixed(2)}</span>
              <button type="button" className="desk-icon" aria-label={"编辑 " + plan.name} title="编辑订阅" onClick={() => onEdit({ action:"edit",item:plan })}><Pencil /></button>
              <button type="button" className="desk-icon danger" aria-label={"删除 " + plan.name} title="删除订阅" onClick={() => onEdit({ action:"delete",item:plan })}><Trash2 /></button>
            </span>
          </div>;
        })}
      </div>
    </section>
  );
}

export default function SubscriptionsPage({ nowMs, pricing }: { nowMs: number; pricing?: LiteLlmPricingStatus }) {
  const [period, setPeriod] = useState<Period>("all");
  const [selected, setSelected] = useState("");
  const [editor, setEditor] = useState<Editor | null>(null);
  const { settings, pushToast } = useAppSettings();
  const today = localDay(new Date(nowMs));
  const client = useQueryClient();
  const plans = useQuery({ queryKey: key, queryFn: usageApi.getSubscriptions, staleTime: Infinity });
  const usage = useQuery({
    queryKey: [...usageKeys.all, "subscription-days"],
    queryFn: usageApi.getSubscriptionUsage,
    enabled: !!plans.data?.length || !!editor,
  });
  const groups = useMemo(() => summarize(plans.data ?? [], usage.data ?? [], today, period, settings.cnyRate),
    [plans.data, usage.data, today, period, settings.cnyRate]);
  const history = useMemo(() => [...new Set(usage.data?.map(r => r.model))].sort(), [usage.data]);
  const detail = groups.find(item => item.key === selected) ?? groups[0];
  const save = useMutation({
    mutationFn: ({ next }: { next: Subscription[]; id?: string }) => usageApi.saveSubscriptions(next),
    onSuccess: (_, { next, id }) => {
      client.setQueryData(key, next);
      const saved = next.find(p => p.id === id);
      if (saved) {
        setSelected(groupKey(saved));
        setPeriod("all");
      }
      setEditor(null);
      pushToast(id ? "订阅已保存" : "订阅已删除", "success");
    },
  });
  const edit = (action: Editor | null) => {
    if (!save.isPending) {
      save.reset();
      setEditor(action);
    }
  };
  const error = save.error ? "未能保存订阅，" + String(save.error) : "";
  const loadError = plans.error || (plans.data?.length ? usage.error : null);
  const add = <button type="button" className="desk-button primary" disabled={!plans.data} onClick={() => edit({ action:"add" })}><Plus />添加订阅</button>;
  return (
    <div className="desktop-page">
      <div className="desk-between">
        <div className="desk-actions">
          <h2 className="desk-heading">我的订阅</h2>
          {period === "month" && <span className="desk-note">按各份订阅的开通日计算本月用量</span>}
        </div>
        {!!plans.data?.length && <div className="desk-actions">
          <div className="desk-switch" role="group" aria-label="订阅统计周期">
            <button type="button" aria-pressed={period === "all"} onClick={() => setPeriod("all")}>订阅期累计</button>
            <button type="button" aria-pressed={period === "month"} onClick={() => setPeriod("month")}>本月</button>
          </div>
          {add}
        </div>}
      </div>
      {loadError ? <div className="desk-panel page-wait" role="alert">用量或订阅读取失败 · {String(loadError)}
        <button type="button" className="desk-button" onClick={() => plans.error ? plans.refetch() : usage.refetch()}>重试</button>
      </div> : plans.isLoading || (!!plans.data?.length && usage.isLoading) ?
        <div className="flex flex-col gap-4" aria-label="正在汇总订阅用量">
          <div className="desk-panel p-5">
            <div className="skeleton-block h-4 w-32 rounded" />
            <div className="mt-3 flex flex-wrap items-center gap-3">
              <span className="skeleton-block h-8 w-44 rounded-md" />
              <span className="skeleton-block h-6 w-24 rounded-md" />
            </div>
            <div className="mt-3 flex gap-3">
              <span className="skeleton-block h-5 w-32 rounded" />
              <span className="skeleton-block h-5 w-32 rounded" />
            </div>
          </div>
          <div className="subscription-grid">
            {[0, 1].map((idx) => (
              <div key={idx} className="desk-panel flex flex-col gap-4 p-5">
                <div className="flex items-center gap-3">
                  <span className="skeleton-block h-10 w-10 rounded-lg" />
                  <div className="flex-1 space-y-1.5">
                    <span className="skeleton-block h-4 w-28 rounded" />
                    <span className="skeleton-block h-3 w-36 rounded" />
                  </div>
                </div>
                <span className="skeleton-block h-9 w-36 rounded-md" />
                <span className="skeleton-block h-4 w-full rounded" />
              </div>
            ))}
          </div>
        </div> :
        !detail ? <div className="desk-panel empty-subscriptions">
          <div className="empty-logos">{(Object.keys(presets) as Brand[]).map(brand =>
            <span key={brand} className="issuer-icon"><BrandIcon brand={brand} /></span>)}</div>
          <h3>这段时间的用量，按 API 计费值多少钱？</h3>
          <p>选择厂商和订阅周期，自动匹配本地模型用量。<br />填入实付金额，还可以对比节省金额与价值倍数。</p>
          {add}
        </div> :
        <>
          <OverviewBanner groups={groups} period={period} />
          <div className="subscription-grid">
            {groups.map(item => <SummaryCard data={item} period={period} key={item.key}
              active={item.key === detail.key} onSelect={() => setSelected(item.key)} />)}
          </div>
          <Detail key={detail.key} data={detail} period={period} today={today} onEdit={edit} />
        </>}
      <div className="desk-note desk-between subscription-caption">
        <span className="desk-actions"><CircleHelp size={14} />按模型名估算，可能包含其他渠道的同名调用</span>
        <span>{formatPricingSourceZh(pricing?.source)}
          {!!pricing?.updatedAt && " · " + new Date(pricing.updatedAt * 1000).toLocaleString("zh-CN")}</span>
      </div>
      {editor?.action === "delete" ?
        <Dialog.Root open onOpenChange={open => { if (!open) edit(null); }}>
          <Dialog.Portal>
            <Dialog.Overlay className="desk-scrim" />
            <Dialog.Content className="subscription-modal remove-modal">
              <Dialog.Title>删除这份订阅？</Dialog.Title>
              <Dialog.Description>将移除「{editor.item.name}」的订阅设置，原始用量记录会保留。</Dialog.Description>
              {error && <p className="desk-error" role="alert">{error}</p>}
              <div className="desk-actions justify-end">
                <Dialog.Close type="button" className="desk-button" disabled={save.isPending}>取消</Dialog.Close>
                <button type="button" disabled={save.isPending} className="desk-button destructive" onClick={() => save.mutate({
                  next: plans.data!.filter(p => p.id !== editor.item.id),
                })}>确认删除</button>
              </div>
            </Dialog.Content>
          </Dialog.Portal>
        </Dialog.Root> : editor && <SubscriptionEditor initial={editor.action === "edit" ? editor.item : undefined}
          today={today} plans={plans.data!} history={history} busy={save.isPending} error={error}
          onSave={(next, id) => save.mutate({ next, id })} onClose={() => edit(null)} />}
    </div>
  );
}
