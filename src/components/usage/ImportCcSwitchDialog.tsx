import { useEffect, useState } from "react";
import * as Dialog from "@radix-ui/react-dialog";
import { open as openFileDialog } from "@tauri-apps/plugin-dialog";
import { useQueryClient } from "@tanstack/react-query";
import {
  AlertCircle,
  CheckCircle2,
  Database,
  FolderOpen,
  Loader2,
  ShieldCheck,
  X,
} from "lucide-react";
import { useAppSettings } from "@/context/AppSettingsContext";
import { usageApi } from "@/lib/api/usage";
import { usageKeys } from "@/lib/query/usage";
import type { CcSwitchDbInfo, CcSwitchImportResult } from "@/types/usage";
import { fmtInt } from "./format";

export interface ImportCcSwitchDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  dbInfo: CcSwitchDbInfo | undefined;
  isDetecting: boolean;
  onImported?: () => void;
}

export function ImportCcSwitchDialog({
  open,
  onOpenChange,
  dbInfo,
  isDetecting,
  onImported,
}: ImportCcSwitchDialogProps) {
  const queryClient = useQueryClient();
  const { pushToast } = useAppSettings();
  const [customPath, setCustomPath] = useState<string | null>(null);
  const [importing, setImporting] = useState(false);
  const [result, setResult] = useState<CcSwitchImportResult | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (open) {
      setResult(null);
      setError(null);
    }
  }, [open]);

  const effectivePath =
    customPath ?? (dbInfo?.found ? dbInfo.defaultPath : null);
  const canImport = Boolean(effectivePath) && !importing;

  const handlePickFile = async () => {
    setError(null);
    try {
      const selected = await openFileDialog({
        multiple: false,
        directory: false,
        title: "选择 cc-switch SQLite 数据库文件",
        filters: [
          {
            name: "SQLite 数据库",
            extensions: ["db", "sqlite", "sqlite3"],
          },
        ],
      });
      if (typeof selected === "string" && selected.trim()) {
        setCustomPath(selected);
        setResult(null);
      }
    } catch (err) {
      setError(`打开文件选择器失败：${String(err)}`);
    }
  };

  const handleImport = async () => {
    if (!effectivePath) return;
    setImporting(true);
    setError(null);
    setResult(null);

    try {
      const importRes = await usageApi.importCcSwitchDb(
        customPath ?? undefined,
      );
      setResult(importRes);
      await queryClient.invalidateQueries({ queryKey: usageKeys.all });
      onImported?.();
      pushToast(
        `导入完成：新增 ${fmtInt(importRes.importedLogs)} 条明细、${fmtInt(importRes.importedRollups)} 条日汇总`,
        "success",
      );
    } catch (err) {
      const msg = String(err);
      setError(msg);
      pushToast(`导入失败：${msg}`, "error");
    } finally {
      setImporting(false);
    }
  };

  return (
    <Dialog.Root open={open} onOpenChange={onOpenChange}>
      <Dialog.Portal>
        <Dialog.Overlay className="fixed inset-0 z-[140] bg-black/55 backdrop-blur-[2px]" />
        <Dialog.Content className="animate-surface-in fixed left-1/2 top-1/2 z-[150] w-[480px] max-w-[calc(100vw-2rem)] -translate-x-1/2 -translate-y-1/2 rounded-2xl border border-strong bg-surface p-5 shadow-surface-lg outline-none">
          <div className="flex items-start justify-between gap-3">
            <div className="flex items-center gap-2.5">
              <span className="inline-flex h-8 w-8 items-center justify-center rounded-lg bg-action-soft text-action-text">
                <Database className="h-4 w-4" />
              </span>
              <div>
                <Dialog.Title className="m-0 text-sm font-semibold text-fg-1">
                  导入 cc-switch 历史数据
                </Dialog.Title>
                <Dialog.Description className="m-0 mt-0.5 text-xs text-fg-3">
                  仅合并历史请求明细与按日汇总，额度统一按 LiteLLM 官方 API 单价估算
                </Dialog.Description>
              </div>
            </div>
            <Dialog.Close asChild>
              <button
                type="button"
                aria-label="关闭对话框"
                className="rounded-md p-1 text-fg-3 transition-colors hover:bg-subtle hover:text-fg-1"
              >
                <X className="h-4 w-4" />
              </button>
            </Dialog.Close>
          </div>

          {/* Read-only safety notice */}
          <div className="mt-4 flex items-start gap-2 rounded-lg border border-border bg-subtle px-3 py-2.5 text-xs text-fg-2">
            <ShieldCheck
              aria-hidden="true"
              className="mt-0.5 h-4 w-4 shrink-0 text-success-text"
            />
            <span>严格只读访问，不修改原文件，自动去重且支持重复导入。</span>
          </div>

          {/* Database Preview / Selection */}
          <div className="mt-3.5 rounded-xl border border-border bg-app/60 p-3.5">
            {isDetecting && !customPath ? (
              <div className="flex items-center gap-2 py-2 text-xs text-fg-3">
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
                <span>正在检测默认 ~/.cc-switch/cc-switch.db ...</span>
              </div>
            ) : (
              <>
                <div className="flex items-center justify-between gap-2">
                  <span className="text-xs font-medium text-fg-2">
                    {customPath
                      ? "已选自定义数据库"
                      : dbInfo?.found
                        ? "已自动检测到 cc-switch 数据库"
                        : "未检测到默认数据库"}
                  </span>
                  <button
                    type="button"
                    onClick={() => void handlePickFile()}
                    disabled={importing}
                    className="inline-flex h-7 items-center gap-1.5 rounded-md border border-strong bg-surface px-2.5 text-xs font-medium text-fg-1 transition-colors hover:bg-subtle disabled:opacity-50"
                  >
                    <FolderOpen className="h-3.5 w-3.5 text-fg-2" />
                    <span>选择 .db 文件</span>
                  </button>
                </div>

                <div
                  data-selectable="true"
                  className="mt-2 break-all rounded-md border border-border bg-surface px-2.5 py-1.5 font-mono text-[11px] text-fg-2"
                >
                  {effectivePath ?? dbInfo?.defaultPath ?? "~/.cc-switch/cc-switch.db"}
                </div>

                {!customPath && dbInfo?.found && (
                  <dl className="m-0 mt-3 grid grid-cols-2 gap-2">
                    <div className="rounded-lg bg-surface px-2.5 py-2 text-center">
                      <dt className="text-[11px] text-fg-3">请求明细</dt>
                      <dd className="m-0 mt-0.5 text-sm font-semibold tabular-nums text-fg-1">
                        {fmtInt(dbInfo.proxyLogCount)}
                      </dd>
                    </div>
                    <div className="rounded-lg bg-surface px-2.5 py-2 text-center">
                      <dt className="text-[11px] text-fg-3">按日汇总</dt>
                      <dd className="m-0 mt-0.5 text-sm font-semibold tabular-nums text-fg-1">
                        {fmtInt(dbInfo.rollupCount)}
                      </dd>
                    </div>
                  </dl>
                )}

                {customPath && dbInfo?.found && (
                  <button
                    type="button"
                    onClick={() => setCustomPath(null)}
                    className="mt-2 text-[11px] text-action-text hover:underline"
                  >
                    恢复使用默认路径
                  </button>
                )}
              </>
            )}
          </div>

          {/* Import Result Summary */}
          {result && (
            <div className="mt-3.5 rounded-xl border border-emerald-500/30 bg-success-soft px-3.5 py-3 text-xs">
              <div className="flex items-center gap-1.5 font-semibold text-success-text">
                <CheckCircle2 className="h-4 w-4" />
                <span>导入成功</span>
              </div>
              <ul className="m-0 mt-1.5 list-disc space-y-0.5 pl-5 tabular-nums text-fg-1">
                <li>
                  新增请求明细：{fmtInt(result.importedLogs)} 条（跳过重复{" "}
                  {fmtInt(result.skippedDuplicateLogs)} 条）
                </li>
                <li>合并按日汇总：{fmtInt(result.importedRollups)} 条</li>
              </ul>
            </div>
          )}

          {/* Error Banner */}
          {error && (
            <div className="mt-3.5 flex items-start gap-2 rounded-xl border border-red-500/30 bg-danger-soft px-3 py-2.5 text-xs text-danger-text">
              <AlertCircle className="mt-0.5 h-4 w-4 shrink-0" />
              <span className="break-all">{error}</span>
            </div>
          )}

          {/* Footer Buttons */}
          <div className="mt-5 flex items-center justify-end gap-2">
            <Dialog.Close asChild>
              <button
                type="button"
                className="h-8 rounded-lg border border-border bg-surface px-3.5 text-xs font-medium text-fg-2 transition-colors hover:bg-subtle hover:text-fg-1"
              >
                {result ? "完成" : "取消"}
              </button>
            </Dialog.Close>
            <button
              type="button"
              disabled={!canImport}
              onClick={() => void handleImport()}
              className="inline-flex h-8 items-center gap-1.5 rounded-lg bg-action px-4 text-xs font-semibold text-action-fg transition-opacity hover:opacity-90 disabled:cursor-not-allowed disabled:opacity-45"
            >
              {importing && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
              <span>{importing ? "导入中..." : "开始只读导入"}</span>
            </button>
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
