import { useEffect, useRef } from "react";
import type React from "react";

export type ZoomDirection = "in" | "out";

/**
 * Pure helper to step through an ordered list of zoom levels.
 * Index 0 is the widest / macro overview; the last index is the closest / most detailed tier.
 * "in" moves toward higher detail (index + 1); "out" moves toward macro overview (index - 1).
 */
export function stepZoomLevel<T>(
  levels: readonly T[],
  current: T,
  direction: ZoomDirection
): T {
  if (levels.length === 0) return current;
  const idx = levels.indexOf(current);
  const safeIdx = idx === -1 ? 0 : idx;
  if (direction === "in") {
    return levels[Math.min(levels.length - 1, safeIdx + 1)];
  }
  return levels[Math.max(0, safeIdx - 1)];
}

/**
 * Accumulates trackpad pinch / Ctrl+Wheel deltaY until crossing `threshold`.
 * Negative deltaY (pinch open / scroll up with Ctrl) zooms in; positive deltaY zooms out.
 */
export function accumulateZoomDelta(
  accDelta: number,
  deltaY: number,
  threshold = 42
): { nextAcc: number; step: ZoomDirection | null } {
  if (!Number.isFinite(deltaY) || deltaY === 0) {
    return { nextAcc: accDelta, step: null };
  }
  const safeThreshold = Math.max(1, threshold);
  const sameSign = (accDelta >= 0 && deltaY > 0) || (accDelta <= 0 && deltaY < 0);
  const combined = sameSign ? accDelta + deltaY : deltaY;
  if (combined <= -safeThreshold) {
    return { nextAcc: 0, step: "in" };
  }
  if (combined >= safeThreshold) {
    return { nextAcc: 0, step: "out" };
  }
  return { nextAcc: combined, step: null };
}

export function clampContinuousZoom(value: number, min: number, max: number): number {
  if (!Number.isFinite(value)) return min;
  return Math.min(max, Math.max(min, value));
}

/**
 * Computes the next horizontal scrollLeft so the timeline coordinate under `clientX`
 * stays visually pinned when px-per-unit changes from `prevValue` to `nextValue`.
 */
export function computeAnchoredScrollLeft(params: {
  prevScrollLeft: number;
  containerLeft: number;
  clientX: number;
  stickyLeftWidth?: number;
  prevValue: number;
  nextValue: number;
}): number {
  const {
    prevScrollLeft,
    containerLeft,
    clientX,
    stickyLeftWidth = 0,
    prevValue,
    nextValue,
  } = params;
  if (prevValue <= 0 || nextValue <= 0 || prevValue === nextValue) {
    return Math.max(0, prevScrollLeft);
  }
  const pointerOffsetInTimeline = Math.max(0, clientX - containerLeft - stickyLeftWidth);
  const contentX = prevScrollLeft + pointerOffsetInTimeline;
  const ratio = nextValue / prevValue;
  const nextContentX = contentX * ratio;
  return Math.max(0, Math.round(nextContentX - pointerOffsetInTimeline));
}

export interface UseWheelZoomOptions<T> {
  containerRef: React.RefObject<HTMLElement | null>;
  levels: readonly T[];
  current: T;
  onChange: (next: T) => void;
  stepThreshold?: number;
  cooldownMs?: number;
  enabled?: boolean;
}

/**
 * Discrete semantic-density zoom hook.
 * Attaches a native `{ passive: false }` wheel listener to `containerRef.current`
 * and intercepts ONLY when `e.ctrlKey || e.metaKey` (trackpad pinch or Ctrl/Cmd+wheel).
 * Normal scrolling never calls `preventDefault()`.
 */
export function useWheelZoom<T>({
  containerRef,
  levels,
  current,
  onChange,
  stepThreshold = 42,
  cooldownMs = 180,
  enabled = true,
}: UseWheelZoomOptions<T>): void {
  const levelsRef = useRef(levels);
  levelsRef.current = levels;
  const currentRef = useRef(current);
  currentRef.current = current;
  const onChangeRef = useRef(onChange);
  onChangeRef.current = onChange;

  const accRef = useRef(0);
  const lastStepTsRef = useRef(0);

  useEffect(() => {
    if (!enabled) return;
    const el = containerRef.current;
    if (!el) return;

    const handleWheel = (e: WheelEvent) => {
      if (!e.ctrlKey && !e.metaKey) return;
      e.preventDefault();

      const now = Date.now();
      if (now - lastStepTsRef.current < cooldownMs) return;

      const { nextAcc, step } = accumulateZoomDelta(accRef.current, e.deltaY, stepThreshold);
      accRef.current = nextAcc;
      if (!step) return;

      const next = stepZoomLevel(levelsRef.current, currentRef.current, step);
      if (next !== currentRef.current) {
        lastStepTsRef.current = now;
        currentRef.current = next;
        onChangeRef.current(next);
      }
    };

    el.addEventListener("wheel", handleWheel, { passive: false });
    return () => {
      el.removeEventListener("wheel", handleWheel);
    };
  }, [containerRef, stepThreshold, cooldownMs, enabled]);
}

export interface ZoomAnchorPayload {
  clientX: number;
  clientY: number;
  prevValue: number;
  nextValue: number;
}

export interface UseContinuousWheelZoomOptions {
  containerRef: React.RefObject<HTMLElement | null>;
  value: number;
  min: number;
  max: number;
  step: number;
  onChange: (next: number) => void;
  onZoomAnchor?: (anchor: ZoomAnchorPayload) => void;
  enabled?: boolean;
}

/**
 * Continuous cursor-anchored zoom hook (e.g. Gantt `pxPerDay` 4..48).
 * Attaches a native `{ passive: false }` wheel listener to `containerRef.current`
 * and intercepts ONLY when `e.ctrlKey || e.metaKey`.
 */
export function useContinuousWheelZoom({
  containerRef,
  value,
  min,
  max,
  step,
  onChange,
  onZoomAnchor,
  enabled = true,
}: UseContinuousWheelZoomOptions): void {
  const valueRef = useRef(value);
  valueRef.current = value;
  const onChangeRef = useRef(onChange);
  onChangeRef.current = onChange;
  const onZoomAnchorRef = useRef(onZoomAnchor);
  onZoomAnchorRef.current = onZoomAnchor;
  const rafRef = useRef<number | null>(null);
  const accRef = useRef(0);

  useEffect(() => {
    if (!enabled) return;
    const el = containerRef.current;
    if (!el) return;

    const handleWheel = (e: WheelEvent) => {
      if (!e.ctrlKey && !e.metaKey) return;
      e.preventDefault();

      // Trackpad pinch emits small fractional deltaY; accumulate gently so both
      // crisp mouse wheel ticks and smooth trackpad pinches feel responsive.
      accRef.current += e.deltaY;
      if (Math.abs(accRef.current) < 8) return;

      const dir = accRef.current < 0 ? 1 : -1;
      accRef.current = 0;

      const prevValue = valueRef.current;
      const nextValue = clampContinuousZoom(prevValue + dir * step, min, max);
      if (nextValue === prevValue) return;

      valueRef.current = nextValue;
      onChangeRef.current(nextValue);

      if (onZoomAnchorRef.current) {
        const clientX = e.clientX;
        const clientY = e.clientY;
        if (rafRef.current !== null) {
          cancelAnimationFrame(rafRef.current);
        }
        rafRef.current = requestAnimationFrame(() => {
          rafRef.current = null;
          onZoomAnchorRef.current?.({
            clientX,
            clientY,
            prevValue,
            nextValue,
          });
        });
      }
    };

    el.addEventListener("wheel", handleWheel, { passive: false });
    return () => {
      el.removeEventListener("wheel", handleWheel);
      if (rafRef.current !== null) {
        cancelAnimationFrame(rafRef.current);
        rafRef.current = null;
      }
    };
  }, [containerRef, min, max, step, enabled]);
}
