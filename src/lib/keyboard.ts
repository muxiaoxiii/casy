import { useEffect, useId, useRef } from "react";
import type React from "react";

export function isImeComposing(
  e: KeyboardEvent | React.KeyboardEvent | { isComposing?: boolean; keyCode?: number; nativeEvent?: { isComposing?: boolean; keyCode?: number } }
): boolean {
  const native = "nativeEvent" in e && e.nativeEvent ? e.nativeEvent : e;
  return Boolean(
    (e as { isComposing?: boolean }).isComposing ||
      (native as { isComposing?: boolean }).isComposing ||
      (e as { keyCode?: number }).keyCode === 229 ||
      (native as { keyCode?: number }).keyCode === 229
  );
}

interface OverlayEntry {
  id: string;
  onClose: () => void;
}

const overlayStack: OverlayEntry[] = [];
let listenerAttached = false;

function ensureGlobalEscListener() {
  if (listenerAttached || typeof window === "undefined") return;
  listenerAttached = true;
  window.addEventListener(
    "keydown",
    (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      if (isImeComposing(e)) return;
      const top = overlayStack[overlayStack.length - 1];
      if (!top) return;
      e.preventDefault();
      e.stopPropagation();
      top.onClose();
    },
    true
  );
}

export function hasOpenOverlay(): boolean {
  return overlayStack.length > 0;
}

/**
 * Registers an overlay (popover / modal / drawer) on a LIFO stack while open.
 * Pressing Escape closes ONLY the top-most registered overlay, preventing
 * stacked Esc double-close bugs across macOS dialogs and dropdowns.
 */
export function useOverlayEscape(
  open: boolean,
  onClose: () => void,
  enabled = true
): void {
  const id = useId();
  const onCloseRef = useRef(onClose);
  onCloseRef.current = onClose;

  useEffect(() => {
    if (!open || !enabled) return;
    ensureGlobalEscListener();
    const entry: OverlayEntry = {
      id,
      onClose: () => onCloseRef.current(),
    };
    const existingIdx = overlayStack.findIndex((x) => x.id === id);
    if (existingIdx >= 0) {
      overlayStack.splice(existingIdx, 1);
    }
    overlayStack.push(entry);

    return () => {
      const idx = overlayStack.findIndex((x) => x.id === id);
      if (idx >= 0) {
        overlayStack.splice(idx, 1);
      }
    };
  }, [open, enabled, id]);
}
