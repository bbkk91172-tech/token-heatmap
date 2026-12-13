import React from "react";
import { cn } from "@/lib/utils";

import antigravitySvg from "@/assets/agents/antigravity-color.svg?raw";
import claudeSvg from "@/assets/agents/claude-color.svg?raw";
import codebuddyColorSvg from "@/assets/agents/codebuddy-color.svg?raw";
import codebuddyMonoSvg from "@/assets/agents/codebuddy.svg?raw";
import deepseekSvg from "@/assets/agents/deepseek-color.svg?raw";
import geminiSvg from "@/assets/agents/gemini-color.svg?raw";
import githubCopilotSvg from "@/assets/agents/githubcopilot.svg?raw";
import grokSvg from "@/assets/agents/grok.svg?raw";
import hermesSvg from "@/assets/agents/hermesagent.svg?raw";
import kimiSvg from "@/assets/agents/kimi-color.svg?raw";
import kiroSvg from "@/assets/agents/kiro-color.svg?raw";
import minimaxSvg from "@/assets/agents/minimax-color.svg?raw";
import ompSvg from "@/assets/agents/omp.svg?raw";
import openaiSvg from "@/assets/agents/openai.svg?raw";
import openclawSvg from "@/assets/agents/openclaw-color.svg?raw";
import opencodeSvg from "@/assets/agents/opencode.svg?raw";
import piSvg from "@/assets/agents/pi.svg?raw";
import qoderSvg from "@/assets/agents/qoder-color.svg?raw";
import workbuddySvg from "@/assets/agents/workbuddy-color.svg?raw";
import xiaomiMimoSvg from "@/assets/agents/xiaomimimo.svg?raw";
import zcodeSvg from "@/assets/agents/zcode.svg?raw";

export interface AgentMeta {
  id: string;
  label: string;
  shortLabel: string;
  /** Optional tint color; omit to inherit crisp theme foreground (`text-fg-1`) */
  color?: string;
  renderIcon: (size: number) => React.ReactNode;
}

/**
 * Strip fixed `1em` width/height & `<title>` so bundled official SVGs scale crisply
 * to the exact requested container size and stay accessible (`aria-hidden` wrapper).
 */
function normalizeSvgMarkup(raw: string): string {
  return raw
    .replace(/<title>.*?<\/title>/gs, "")
    .replace(
      /<svg\b([^>]*)>/i,
      (_match, attrs: string) =>
        `<svg${attrs
          .replace(/\swidth="[^"]*"/gi, "")
          .replace(/\sheight="[^"]*"/gi, "")
          .replace(/\sstyle="[^"]*"/gi, "")} width="100%" height="100%" focusable="false" aria-hidden="true">`,
    );
}

function makeBrandIcon(rawSvg: string) {
  const normalized = normalizeSvgMarkup(rawSvg);
  return (_size: number) => (
    <span
      className="inline-flex h-full w-full items-center justify-center [&>svg]:block [&>svg]:h-full [&>svg]:w-full"
      dangerouslySetInnerHTML={{ __html: normalized }}
    />
  );
}

const AGENT_MAP: Record<string, AgentMeta> = {
  codex: {
    id: "codex",
    label: "Codex",
    shortLabel: "Codex",
    renderIcon: makeBrandIcon(openaiSvg),
  },
  opencode: {
    id: "opencode",
    label: "OpenCode",
    shortLabel: "OpenCode",
    renderIcon: makeBrandIcon(opencodeSvg),
  },
  claude: {
    id: "claude",
    label: "Claude Code",
    shortLabel: "Claude",
    renderIcon: makeBrandIcon(claudeSvg),
  },
  "claude-desktop": {
    id: "claude-desktop",
    label: "Claude Desktop",
    shortLabel: "Claude Desktop",
    renderIcon: makeBrandIcon(claudeSvg),
  },
  agy: {
    id: "agy",
    label: "Antigravity",
    shortLabel: "Antigravity",
    renderIcon: makeBrandIcon(antigravitySvg),
  },
  gemini: {
    id: "gemini",
    label: "Gemini CLI",
    shortLabel: "Gemini",
    renderIcon: makeBrandIcon(geminiSvg),
  },
  grokbuild: {
    id: "grokbuild",
    label: "Grok Build",
    shortLabel: "Grok",
    renderIcon: makeBrandIcon(grokSvg),
  },
  openclaw: {
    id: "openclaw",
    label: "OpenClaw",
    shortLabel: "OpenClaw",
    renderIcon: makeBrandIcon(openclawSvg),
  },
  hermes: {
    id: "hermes",
    label: "Hermes",
    shortLabel: "Hermes",
    renderIcon: makeBrandIcon(hermesSvg),
  },
  pi: {
    id: "pi",
    label: "Pi",
    shortLabel: "Pi",
    renderIcon: makeBrandIcon(piSvg),
  },
  mcode: {
    id: "mcode",
    label: "MiniMax Code",
    shortLabel: "MiniMax",
    renderIcon: makeBrandIcon(minimaxSvg),
  },
  mimocode: {
    id: "mimocode",
    label: "MiMo Code",
    shortLabel: "MiMo",
    renderIcon: makeBrandIcon(xiaomiMimoSvg),
  },
  mimo: {
    id: "mimo",
    label: "MiMo Code",
    shortLabel: "MiMo",
    renderIcon: makeBrandIcon(xiaomiMimoSvg),
  },
  kimi: {
    id: "kimi",
    label: "Kimi Code",
    shortLabel: "Kimi",
    renderIcon: makeBrandIcon(kimiSvg),
  },
  dsh: {
    id: "dsh",
    label: "DeepSeek Harness",
    shortLabel: "DSH",
    renderIcon: makeBrandIcon(deepseekSvg),
  },
  omp: {
    id: "omp",
    label: "Oh My Pi",
    shortLabel: "OMP",
    renderIcon: makeBrandIcon(ompSvg),
  },
  copilot: {
    id: "copilot",
    label: "GitHub Copilot CLI",
    shortLabel: "Copilot",
    renderIcon: makeBrandIcon(githubCopilotSvg),
  },
  codebuddy: {
    id: "codebuddy",
    label: "CodeBuddy CLI",
    shortLabel: "CodeBuddy",
    renderIcon: makeBrandIcon(codebuddyMonoSvg),
  },
  codebuddy_ide: {
    id: "codebuddy_ide",
    label: "CodeBuddy IDE",
    shortLabel: "CodeBuddy IDE",
    renderIcon: makeBrandIcon(codebuddyColorSvg),
  },
  workbuddy: {
    id: "workbuddy",
    label: "WorkBuddy",
    shortLabel: "WorkBuddy",
    renderIcon: makeBrandIcon(workbuddySvg),
  },
  qoder: {
    id: "qoder",
    label: "Qoder CLI CN",
    shortLabel: "Qoder",
    renderIcon: makeBrandIcon(qoderSvg),
  },
  zcode: {
    id: "zcode",
    label: "ZCode",
    shortLabel: "ZCode",
    renderIcon: makeBrandIcon(zcodeSvg),
  },
  kiro: {
    id: "kiro",
    label: "Kiro",
    shortLabel: "Kiro",
    renderIcon: makeBrandIcon(kiroSvg),
  },
};

const FALLBACK_COLORS = [
  "#38bdf8",
  "#34d399",
  "#fbbf24",
  "#f472b6",
  "#a78bfa",
  "#fb923c",
];

function hashColor(key: string): string {
  let hash = 0;
  for (let i = 0; i < key.length; i++) {
    hash = (hash * 31 + key.charCodeAt(i)) >>> 0;
  }
  return FALLBACK_COLORS[hash % FALLBACK_COLORS.length];
}

export function getAgentMeta(appType: string): AgentMeta {
  const normalized = appType.trim().toLowerCase();
  const known = AGENT_MAP[normalized];
  if (known) return known;

  const fallbackLabel = appType || "未知工具";
  const initial = Array.from(fallbackLabel)[0]?.toUpperCase() ?? "?";
  const color = hashColor(normalized);

  return {
    id: appType,
    label: fallbackLabel,
    shortLabel: fallbackLabel,
    color,
    renderIcon: (size) => (
      <svg
        width={size}
        height={size}
        viewBox="0 0 24 24"
        fill="none"
        aria-hidden="true"
      >
        <rect
          x="3"
          y="3"
          width="18"
          height="18"
          rx="5"
          stroke="currentColor"
          strokeWidth="1.9"
        />
        <text
          x="12"
          y="16"
          textAnchor="middle"
          fontSize="11"
          fontWeight="700"
          fill="currentColor"
        >
          {initial}
        </text>
      </svg>
    ),
  };
}

export function AgentGlyph({
  appType,
  size = 15,
  className,
}: {
  appType: string;
  size?: number;
  className?: string;
}) {
  const meta = getAgentMeta(appType);
  return (
    <span
      aria-hidden="true"
      data-agent-glyph={meta.id}
      className={cn(
        "inline-flex shrink-0 items-center justify-center text-fg-1",
        className,
      )}
      style={{
        color: meta.color,
        width: size,
        height: size,
      }}
    >
      {meta.renderIcon(size)}
    </span>
  );
}
