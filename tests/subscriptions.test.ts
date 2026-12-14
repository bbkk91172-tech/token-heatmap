import { describe, expect, it } from "vitest";
import {
  anniversary, billingWindow, modelBrand, modelConflict, summarize,
  type Subscription, type SubscriptionDay,
} from "@/lib/subscriptions";

const plan = (overrides: Partial<Subscription> = {}): Subscription => ({
  id: "first", brand: "gpt", name: "Plus", vendor: "", start: "2026-10-15",
  months: 3, amountCents: 10000, currency: "CNY", models: [], prefixes: [],
  ...overrides,
});
const day = (date: string, usd: string | null, model = "gpt-5.4"): SubscriptionDay =>
  ({ date, model, usd, tokens: 500, requests: 2 });
const today = "2026-12-14";

describe("订阅月", () => {
  it("短月取月末，跳过短月后恢复原日，支持闰年和跨年", () => {
    expect(anniversary("2023-12-31", 2)).toBe("2024-02-29");
    expect(anniversary("2026-01-31", 1)).toBe("2026-02-28");
    expect(anniversary("2026-01-31", 2)).toBe("2026-03-31");
    const p = plan({start:"2026-01-31"});
    expect(billingWindow(p, "2026-02-27", "month").start).toBe("2026-01-31");
    expect(billingWindow(p, "2026-03-30", "month").start).toBe("2026-02-28");
    expect(billingWindow(p, "2026-03-31", "month").start).toBe("2026-03-31");
  });

  it("月均分摊到分，尾差仅记在最后一个月", () => {
    expect(["2026-10-15", today, "2026-12-15"].map(d => billingWindow(plan(), d, "month").cost))
      .toEqual([3333, 3333, 3334]);
    expect(billingWindow(plan(), today, "all").cost).toBe(10000);
  });

  it("从开通当天算到到期前一天，累计中保留过期订阅", () => {
    const rows = ["2026-10-14","2026-10-15","2027-01-14","2027-01-15"].map(d => day(d,"1"));
    const at = (d: string) => summarize([plan()],rows,d,"all", 8)[0];
    expect(at("2026-10-14")).toMatchObject({ future:true, usd:0, cost:null });
    expect(at("2026-10-15")).toMatchObject({ active:true, usd:1 });
    expect(at("2027-01-15")).toMatchObject({ active:false, usd:2 });
    expect(summarize([plan()],rows,"2027-01-15","month",8)[0].included).toHaveLength(0);
  });
});

describe("同厂商归并", () => {
  it("两份 GPT 订阅，等值 800 元仅计一次，实付合计 160 元", () => {
    const rows = [day("2026-10-15","50"),day(today,"50","gpt-5-mini")];
    const plans = [plan(),plan({id:"second",start:"2026-11-01", amountCents:6000})];
    const [group] = summarize(plans,rows,today,"all",8);
    expect(group).toMatchObject({ usd:100, cost:20, tokens:1000, requests:4, missing:0 });
    expect((group.usd - group.cost!) * 8).toBe(640);
    expect(group.usd / group.cost!).toBe(5);
    expect(summarize(plans,rows,today,"all",8)[0]).toEqual(group);
  });

  it("各自按开通日确定本月窗口，重叠区间只统计一次，保留原始币种", () => {
    const plans = [plan(),plan({id:"second",start:"2026-12-02",currency:"USD",amountCents:6000})];
    const rows = [day("2026-11-14","50"),day("2026-11-15","20"),day("2026-12-02","10"),day("2026-12-15","50")];
    const [group] = summarize(plans,rows,today,"month",8);
    expect(group.included.map(r => r.start)).toEqual(["2026-11-15","2026-12-02"]);
    expect(group.usd).toBe(30);
    expect(group.cost).toBeCloseTo(33.33/8 + 20);
  });

  it("不跨越无订阅的空档，也不合并不同供应商", () => {
    const plans = [plan({months:1}),plan({id:"second",start:"2026-12-01"}),plan({id:"third",brand:"claude"})];
    const rows = [day("2026-11-15","10"),day(today,"2"),day(today,"3","claude-opus-4-6")];
    expect(summarize(plans,rows,today,"all",8).map(g=>g.usd)).toEqual([2,3]);
  });

  it("区分未填、免费、部分实付、缺价及无用量", () => {
    const rows = [day(today,"20"),day(today,null,"gpt-new")];
    const blank = plan({amountCents:null});
    const calc = (plans: Subscription[]) => summarize(plans,rows,today,"all",8)[0];
    expect(calc([blank])).toMatchObject({cost:null,partial:false,missing:1,usd:20,tokens:1000});
    expect(calc([plan({amountCents:0})])).toMatchObject({cost:0,partial:false});
    expect(calc([blank,plan({id:"2"})])).toMatchObject({cost:null,partial:true});
    expect(calc([plan({brand:"glm"})]).models).toHaveLength(0);
  });
});

describe("按模型匹配", () => {
  it.each([
    ["OpenAI/gpt-5.4","gpt"],["o3-mini","gpt"],["us.anthropic.claude-sonnet-4-6:0","claude"],
    ["claude-glm-4.7","glm"],["google/gemini-3-pro","gemini"],["moonshotai/kimi-k2","kimi"],
    ["deepseek-chat","custom"],
  ])("%s → %s", (raw, brand) => expect(modelBrand(raw)).toBe(brand));

  it("历史模型、补录名称和前缀能并用，重复规则不会重复统计", () => {
    const p = plan({brand:"custom",vendor:"Demo",models:["demo-1","legacy"],prefixes:["demo-"]});
    const rows = ["Demo-1","demo-2","provider/legacy","other"].map(m=>day(today,"5",m));
    expect(summarize([p],rows,today,"all",8)[0].usd).toBe(15);
    expect(modelConflict(p,[],[])).toBe("");
    expect(modelConflict({...p,models:[],prefixes:[]},[],[])).not.toBe("");
  });

  it("拦截已识别的跨厂商套餐以及重叠的自定义规则", () => {
    const p = plan({brand:"custom",vendor:"Demo",models:["deepseek-chat"]});
    expect(modelConflict({...p,prefixes:["gpt-"]},[],[])).toContain("一家厂商");
    expect(modelConflict({...p,prefixes:["qwen-"]},[],[])).toContain("一家厂商");
    expect(modelConflict(p,[{...p,id:"another",vendor:"Other",prefixes:["deepseek-"]}],[])).toContain("已关联");
  });
});
