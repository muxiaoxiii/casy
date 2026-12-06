/**
 * Shared guard & pointer-drag engine so in-app Kanban / Gantt / Calendar drags
 * never trigger the Tauri webview native file drop overlay (OmniPocket).
 */
let internalDragActive = false;

export function setInternalDragActive(active: boolean): void {
  internalDragActive = active;
}

export function isInternalDragActive(): boolean {
  return internalDragActive;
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

  const handleMove = (ev: PointerEvent) => {
    const dist = Math.hypot(ev.clientX - session.startX, ev.clientY - session.startY);
    if (!dragging) {
      if (dist < 5) return;
      dragging = true;
      setInternalDragActive(true);
    }
    ev.preventDefault();
    lastTarget = findHitTarget(ev.clientX, ev.clientY, session.hitAttr);
    session.onMove?.(ev.clientX, ev.clientY, lastTarget);
  };

  const cleanup = () => {
    window.removeEventListener("pointermove", handleMove);
    window.removeEventListener("pointerup", handleUp);
    window.removeEventListener("pointercancel", handleCancel);
    setInternalDragActive(false);
  };

  const handleUp = (ev: PointerEvent) => {
    cleanup();
    if (!dragging) {
      session.onClick?.();
      return;
    }
    const target = findHitTarget(ev.clientX, ev.clientY, session.hitAttr) ?? lastTarget;
    session.onDrop?.(target);
  };

  const handleCancel = () => {
    cleanup();
    if (dragging) {
      session.onCancel?.();
    }
  };

  window.addEventListener("pointermove", handleMove, { passive: false });
  window.addEventListener("pointerup", handleUp);
  window.addEventListener("pointercancel", handleCancel);
}
