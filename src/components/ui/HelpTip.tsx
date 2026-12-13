import * as React from "react";
import * as PopoverPrimitive from "@radix-ui/react-popover";
import { CircleHelp } from "lucide-react";
import { cn } from "@/lib/utils";

const OPEN_DELAY = 260;
const CLOSE_DELAY = 180;

export interface HelpTipProps {
  title: string;
  children: React.ReactNode;
  side?: "top" | "bottom" | "left" | "right";
  align?: "start" | "center" | "end";
  className?: string;
}

/** Hover / click "?" formula explanation popover card */
export function HelpTip({
  title,
  children,
  side = "bottom",
  align = "start",
  className,
}: HelpTipProps) {
  const [open, setOpen] = React.useState(false);
  const [pinned, setPinned] = React.useState(false);
  const timerRef = React.useRef<number | undefined>(undefined);
  const descId = React.useId();

  const clearTimer = () => {
    if (timerRef.current !== undefined) {
      window.clearTimeout(timerRef.current);
      timerRef.current = undefined;
    }
  };

  React.useEffect(() => clearTimer, []);

  const schedule = (next: boolean, delay: number) => {
    clearTimer();
    timerRef.current = window.setTimeout(() => setOpen(next), delay);
  };

  const isOpen = open || pinned;

  return (
    <PopoverPrimitive.Root
      open={isOpen}
      onOpenChange={(next) => {
        if (!next) {
          clearTimer();
          setPinned(false);
          setOpen(false);
        }
      }}
    >
      <span id={descId} className="sr-only">
        {children}
      </span>
      <PopoverPrimitive.Trigger asChild>
        <button
          type="button"
          aria-label={title}
          aria-describedby={descId}
          onPointerEnter={() => {
            if (!pinned) schedule(true, OPEN_DELAY);
          }}
          onPointerLeave={() => {
            if (!pinned) schedule(false, CLOSE_DELAY);
          }}
          onClick={(event) => {
            event.preventDefault();
            event.stopPropagation();
            clearTimer();
            setPinned((prev) => !prev);
            setOpen(true);
          }}
          className={cn(
            "inline-flex h-4 w-4 shrink-0 items-center justify-center rounded-full text-fg-3 transition-colors hover:bg-subtle hover:text-fg-1 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
            className,
          )}
        >
          <CircleHelp className="h-3.5 w-3.5" strokeWidth={1.6} />
        </button>
      </PopoverPrimitive.Trigger>
      <PopoverPrimitive.Portal>
        <PopoverPrimitive.Content
          side={side}
          align={align}
          sideOffset={6}
          collisionPadding={10}
          onOpenAutoFocus={(event) => event.preventDefault()}
          onCloseAutoFocus={(event) => event.preventDefault()}
          onPointerEnter={() => {
            if (!pinned) clearTimer();
          }}
          onPointerLeave={() => {
            if (!pinned) schedule(false, CLOSE_DELAY);
          }}
          className="animate-surface-in z-[120] w-max max-w-[320px] whitespace-normal rounded-lg border border-strong bg-surface px-3 py-2.5 text-xs leading-relaxed text-fg-2 shadow-surface-lg outline-none"
        >
          <div className="mb-1 text-xs font-semibold text-fg-1">{title}</div>
          <div>{children}</div>
        </PopoverPrimitive.Content>
      </PopoverPrimitive.Portal>
    </PopoverPrimitive.Root>
  );
}
