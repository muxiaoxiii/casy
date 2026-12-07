/**
 * Shared guard & pointer-drag engine so in-app Kanban / Gantt / Calendar drags
 * never trigger the Tauri webview native file drop overlay (OmniPocket) or
 * WebKit text selection highlights.
 */
let internalDragActive = false;

export function setInternalDragActive(active: boolean): void {
  internalDragActive = active;
}

export function isInternalDragActive(): boolean {
  return internalDragActive;
}

export interface DragSelectionLock {
  activateGrabbing: () => void;
  release: (didDrag: boolean) => void;
}

/**
 * Acquires a DOM-wide text-selection lock immediately on pointerdown so WebKit
 * never starts selecting surrounding card/table text while dragging tasks.
 * Safe to call in non-DOM test environments.
 */
export function acquireDragSelectionLock(): DragSelectionLock {
  if (typeof document === "undefined" || typeof window === "undefined") {
    return {
      activateGrabbing: () => {},
      release: () => {},
    };
  }

  const root = document.documentElement;
  root?.classList.add("casy-drag-noselect");
  try {
    window.getSelection?.()?.removeAllRanges();
  } catch {
    // ignore
  }

  const preventSelectStart = (ev: Event) => {
    ev.preventDefault();
  };
  let released = false;

  const unlockDom = () => {
    root?.classList.remove("casy-drag-noselect", "casy-drag-grabbing");
    document.removeEventListener("selectstart", preventSelectStart, true);
    window.removeEventListener("blur", handleBlur);
    document.removeEventListener("visibilitychange", handleVisibility);
  };

  const handleBlur = () => {
    if (!released) {
      released = true;
      unlockDom();
    }
  };
  const handleVisibility = () => {
    if (document.hidden && !released) {
      released = true;
      unlockDom();
    }
  };

  document.addEventListener("selectstart", preventSelectStart, true);
  window.addEventListener("blur", handleBlur);
  document.addEventListener("visibilitychange", handleVisibility);

  return {
    activateGrabbing: () => {
      if (released) return;
      root?.classList.add("casy-drag-grabbing");
      try {
        window.getSelection?.()?.removeAllRanges();
      } catch {
        // ignore
      }
    },
    release: (didDrag: boolean) => {
      if (released) return;
      released = true;
      unlockDom();
      if (didDrag) {
        try {
          window.getSelection?.()?.removeAllRanges();
        } catch {
          // ignore
        }
        // Suppress trailing click event fired after pointerup on draggable cards
        const suppressClick = (ev: MouseEvent) => {
          ev.preventDefault();
          ev.stopPropagation();
        };
        window.addEventListener("click", suppressClick, true);
        window.setTimeout(() => {
          window.removeEventListener("click", suppressClick, true);
        }, 0);
      }
    },
  };
}

export interface PointerDragSession {
  startX: number;
  startY: number;
  hitAttr: string;
  onMove?: (clientX: number, clientY: number, targetValue: string | null) => void;
  onDrop?: (targetValue: string | null) => void;
  onCancel?: () => void;
  onClick?: () => void;
}

function findHitTarget(clientX: number, clientY: number, hitAttr: string): string | null {
  const els = document.elementsFromPoint(clientX, clientY);
  for (const el of els) {
    const host = (el as HTMLElement).closest?.(`[${hitAttr}]`) as HTMLElement | null;
    if (host) {
      const val = host.getAttribute(hitAttr);
      if (val) return val;
    }
  }
  return null;
}

export function beginPointerDrag(session: PointerDragSession): void {
  let dragging = false;
  let lastTarget: string | null = null;
  const selLock = acquireDragSelectionLock();

  const handleMove = (ev: PointerEvent) => {
    const dist = Math.hypot(ev.clientX - session.startX, ev.clientY - session.startY);
    if (!dragging) {
      if (dist < 5) return;
      dragging = true;
      setInternalDragActive(true);
      selLock.activateGrabbing();
    }
    ev.preventDefault();
    lastTarget = findHitTarget(ev.clientX, ev.clientY, session.hitAttr);
    session.onMove?.(ev.clientX, ev.clientY, lastTarget);
  };

  const cleanup = (didDrag: boolean) => {
    window.removeEventListener("pointermove", handleMove);
    window.removeEventListener("pointerup", handleUp);
    window.removeEventListener("pointercancel", handleCancel);
    setInternalDragActive(false);
    selLock.release(didDrag);
  };

  const handleUp = (ev: PointerEvent) => {
    const didDrag = dragging;
    cleanup(didDrag);
    if (!didDrag) {
      session.onClick?.();
      return;
    }
    const target = findHitTarget(ev.clientX, ev.clientY, session.hitAttr) ?? lastTarget;
    session.onDrop?.(target);
  };

  const handleCancel = () => {
    const didDrag = dragging;
    cleanup(didDrag);
    if (didDrag) {
      session.onCancel?.();
    }
  };

  window.addEventListener("pointermove", handleMove, { passive: false });
  window.addEventListener("pointerup", handleUp);
  window.addEventListener("pointercancel", handleCancel);
}
