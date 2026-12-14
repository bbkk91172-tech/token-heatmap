import { Boxes } from "lucide-react";
import type { Brand } from "@/lib/subscriptions";
import gpt from "@/assets/agents/openai.svg";
import claude from "@/assets/agents/claude-color.svg";
import gemini from "@/assets/agents/gemini-color.svg";
import glm from "@/assets/agents/zhipu-color.svg";
import kimi from "@/assets/agents/kimi-color.svg";

const logos = { gpt, claude, gemini, glm, kimi };

export function BrandIcon({ brand }: { brand: Brand }) {
  return brand === "custom" ? <Boxes aria-hidden="true" size={23} />
    : <img className={brand === "gpt" || brand === "kimi" ? "dark:invert dark:hue-rotate-180" : ""} width={24} height={24} src={logos[brand]} alt="" />;
}
