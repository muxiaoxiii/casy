import { useEffect, useState } from "react";

export type PresenceState = "entering" | "open" | "exiting";

function prefersReducedMotion(): boolean {
  if (typeof window === "undefined" || typeof window.matchMedia !== "function") {
    return false;
  }
  return window.matchMedia("(prefers-reduced-motion: reduce)").matches;
}

/**
 * Drives smooth enter/exit animations before unmounting modals, drawers, and popovers.
 */
export function useAnimatedPresence(
  open: boolean,
  exitMs = 170
): { shouldRender: boolean; state: PresenceState } {
  const [shouldRender, setShouldRender] = useState(open);
  const [state, setState] = useState<PresenceState>(open ? "open" : "exiting");

  useEffect(() => {
    if (open) {
      setShouldRender(true);
      if (prefersReducedMotion()) {
        setState("open");
        return;
      }
      setState("entering");
      let raf2 = 0;
      const raf1 = requestAnimationFrame(() => {
        raf2 = requestAnimationFrame(() => setState("open"));
      });
      return () => {
        cancelAnimationFrame(raf1);
        if (raf2) cancelAnimationFrame(raf2);
      };
    }

    if (!shouldRender) return;
    if (prefersReducedMotion()) {
      setShouldRender(false);
      return;
    }
    setState("exiting");
    const timer = window.setTimeout(() => {
      setShouldRender(false);
    }, exitMs);
    return () => window.clearTimeout(timer);
  }, [open, exitMs, shouldRender]);

  return { shouldRender, state };
}
