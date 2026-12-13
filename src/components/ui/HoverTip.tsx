import * as React from "react";
import * as TooltipPrimitive from "@radix-ui/react-tooltip";
import { cn } from "@/lib/utils";

export interface HoverTipProps {
  content?: React.ReactNode;
  children: React.ReactElement;
  side?: "top" | "bottom" | "left" | "right";
  align?: "start" | "center" | "end";
  className?: string;
}

export function HoverTip({
  content,
  children,
  side = "bottom",
  align = "center",
  className,
}: HoverTipProps) {
  if (content === undefined || content === null || content === "") {
    return children;
  }
  return (
    <TooltipPrimitive.Provider delayDuration={120} skipDelayDuration={80}>
      <TooltipPrimitive.Root>
        <TooltipPrimitive.Trigger asChild>{children}</TooltipPrimitive.Trigger>
        <TooltipPrimitive.Portal>
          <TooltipPrimitive.Content
            side={side}
            align={align}
            sideOffset={6}
            collisionPadding={8}
            className={cn(
              "animate-surface-in z-[130] max-w-[280px] rounded-md border border-strong bg-surface px-2.5 py-1.5 text-xs leading-snug text-fg-1 shadow-surface-md",
              className,
            )}
          >
            {content}
          </TooltipPrimitive.Content>
        </TooltipPrimitive.Portal>
      </TooltipPrimitive.Root>
    </TooltipPrimitive.Provider>
  );
}
