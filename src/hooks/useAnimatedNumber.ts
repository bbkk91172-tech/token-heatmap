import { useEffect, useRef, useState } from "react";
import { readPrefersReducedMotion } from "./usePrefersReducedMotion";

/**
 * Smoothly interpolates numeric transitions when filter state changes.
 *
 * - Snaps immediately on initial hydration (no artificial 0 -> N jump on load).
 * - Respects `prefers-reduced-motion: reduce`.
 * - Interrupts smoothly from the current in-flight value when filters change rapidly.
 */
export function useAnimatedNumber(
  target: number | null | undefined,
  durationMs: number = 280,
): number | null {
  const normalizedTarget =
    typeof target === "number" && Number.isFinite(target) ? target : null;
  const [value, setValue] = useState<number | null>(normalizedTarget);
  const currentRef = useRef<number | null>(normalizedTarget);
  const rafRef = useRef<number | null>(null);

  useEffect(() => {
    if (rafRef.current != null) {
      window.cancelAnimationFrame(rafRef.current);
      rafRef.current = null;
    }

    const from = currentRef.current;

    if (
      normalizedTarget == null ||
      from == null ||
      durationMs <= 0 ||
      readPrefersReducedMotion() ||
      Math.abs(normalizedTarget - from) < 1e-9 ||
      typeof window === "undefined" ||
      typeof window.requestAnimationFrame !== "function"
    ) {
      currentRef.current = normalizedTarget;
      setValue(normalizedTarget);
      return;
    }

    const startTime = window.performance.now();

    const step = (now: number) => {
      const elapsed = now - startTime;
      const progress = Math.min(Math.max(elapsed / durationMs, 0), 1);
      // Cubic ease-out
      const eased = 1 - Math.pow(1 - progress, 3);
      const next =
        progress >= 1
          ? normalizedTarget
          : from + (normalizedTarget - from) * eased;

      currentRef.current = next;
      setValue(next);

      if (progress < 1) {
        rafRef.current = window.requestAnimationFrame(step);
      } else {
        rafRef.current = null;
      }
    };

    rafRef.current = window.requestAnimationFrame(step);

    return () => {
      if (rafRef.current != null) {
        window.cancelAnimationFrame(rafRef.current);
        rafRef.current = null;
      }
    };
  }, [normalizedTarget, durationMs]);

  return value;
}
