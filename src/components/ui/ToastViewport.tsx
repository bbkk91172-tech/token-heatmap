import { AlertTriangle, CheckCircle2, Info, X, XCircle } from "lucide-react";
import { useAppSettings, type ToastTone } from "@/context/AppSettingsContext";
import { cn } from "@/lib/utils";

const TONE_META: Record<
  ToastTone,
  { icon: typeof Info; className: string }
> = {
  success: {
    icon: CheckCircle2,
    className: "border-emerald-500/30 bg-surface text-fg-1",
  },
  warning: {
    icon: AlertTriangle,
    className: "border-amber-500/35 bg-surface text-fg-1",
  },
  error: {
    icon: XCircle,
    className: "border-red-500/35 bg-surface text-fg-1",
  },
  info: {
    icon: Info,
    className: "border-strong bg-surface text-fg-1",
  },
};

const ICON_COLOR: Record<ToastTone, string> = {
  success: "text-success-text",
  warning: "text-warning-text",
  error: "text-danger-text",
  info: "text-action-text",
};

export function ToastViewport() {
  const { toasts, dismissToast } = useAppSettings();

  if (toasts.length === 0) return null;

  return (
    <div
      aria-live="polite"
      className="pointer-events-none fixed bottom-4 right-4 z-[200] flex max-w-[380px] flex-col gap-2"
    >
      {toasts.map((toast) => {
        const meta = TONE_META[toast.tone];
        const Icon = meta.icon;
        return (
          <div
            key={toast.id}
            role="status"
            className={cn(
              "animate-surface-in pointer-events-auto flex items-start gap-2.5 rounded-lg border px-3 py-2.5 text-xs shadow-surface-lg",
              meta.className,
            )}
          >
            <Icon
              aria-hidden="true"
              className={cn("mt-0.5 h-4 w-4 shrink-0", ICON_COLOR[toast.tone])}
            />
            <span className="min-w-0 flex-1 leading-relaxed">
              {toast.message}
            </span>
            <button
              type="button"
              aria-label="关闭通知"
              onClick={() => dismissToast(toast.id)}
              className="rounded p-0.5 text-fg-3 transition-colors hover:bg-subtle hover:text-fg-1"
            >
              <X className="h-3.5 w-3.5" />
            </button>
          </div>
        );
      })}
    </div>
  );
}
