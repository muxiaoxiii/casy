import type { ReactNode } from "react";
import { createPortal } from "react-dom";
import { useOverlayEscape } from "../lib/keyboard";

export function Dialog({
  title,
  children,
  onClose,
  className = "",
}: {
  title: string;
  children: ReactNode;
  onClose: () => void;
  className?: string;
}) {
  useOverlayEscape(true, onClose);

  const overlay = (
    <div
      className="dadaduck-scope casy-backdrop"
      style={{
        position: "fixed",
        inset: 0,
        zIndex: 132,
        background: "var(--c-overlay)",
        display: "grid",
        placeItems: "center",
        padding: 18,
      }}
      onClick={onClose}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label={title}
        className={`modal-card casy-dialog ${className}`.trim()}
        style={{ maxHeight: "85dvh", overflowY: "auto" }}
        onClick={(e) => e.stopPropagation()}
      >
        {children}
      </div>
    </div>
  );

  if (typeof document !== "undefined") {
    return createPortal(overlay, document.body);
  }
  return overlay;
}
