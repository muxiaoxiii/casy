import React, { useEffect, useState } from "react";
import { RotateCcw, X } from "lucide-react";

export interface WaxSealNotification {
  id: string;
  tone: "oxblood" | "gold";
  title: string;
  subtitle?: string;
  durationMs?: number;
  undoLabel?: string;
  onUndo?: () => void;
}

export const WaxSealToast: React.FC<{
  toast: WaxSealNotification | null;
  bottomOffset?: number;
  onDismiss: () => void;
}> = ({ toast, bottomOffset = 24, onDismiss }) => {
  const [hovered, setHovered] = useState(false);

  useEffect(() => {
    setHovered(false);
  }, [toast?.id]);

  useEffect(() => {
    if (!toast || hovered) return;
    const ms = toast.durationMs ?? (toast.onUndo ? 6200 : 3400);
    const timer = window.setTimeout(() => {
      onDismiss();
    }, ms);
    return () => window.clearTimeout(timer);
  }, [toast, hovered, onDismiss]);

  if (!toast) return null;

  const sealSrc =
    toast.tone === "gold" ? "/assets/wax-seal-antique-gold.png" : "/assets/wax-seal-oxblood.png";
  const durationMs = toast.durationMs ?? (toast.onUndo ? 6200 : 3400);

  return (
    <div
      key={toast.id}
      role="status"
      aria-live="polite"
      onMouseEnter={() => setHovered(true)}
      onMouseLeave={() => setHovered(false)}
      style={{
        position: "fixed",
        right: 28,
        bottom: bottomOffset,
        zIndex: 120,
        background: "var(--c-bg-elevated)",
        border: "1px solid var(--c-border-strong)",
        boxShadow: "0 18px 40px rgba(0,0,0,0.26)",
        borderRadius: 14,
        padding: "12px 16px",
        display: "flex",
        alignItems: "center",
        gap: 14,
        maxWidth: 430,
        overflow: "hidden",
        transition: "bottom 180ms var(--ease-out)",
      }}
      className="wax-stamp-animate paper-grain-surface"
    >
      <img
        src={sealSrc}
        alt="Casy Wax Seal"
        style={{
          width: 48,
          height: 48,
          objectFit: "contain",
          flexShrink: 0,
          filter: "drop-shadow(0 4px 10px rgba(0,0,0,0.24))",
        }}
      />
      <div style={{ minWidth: 0, flex: 1 }}>
        <div
          className="font-serif-sc"
          style={{ fontSize: 15, fontWeight: 600, color: "var(--c-primary)", lineHeight: 1.3 }}
        >
          {toast.title}
        </div>
        {toast.subtitle && (
          <div style={{ fontSize: 12, color: "var(--c-text-secondary)", marginTop: 3, wordBreak: "break-word" }}>
            {toast.subtitle}
          </div>
        )}
        {toast.onUndo && (
          <button
            type="button"
            className="btn-secondary"
            style={{ marginTop: 7, fontSize: 11.5, padding: "3px 9px" }}
            onClick={(e) => {
              e.stopPropagation();
              toast.onUndo?.();
              onDismiss();
            }}
          >
            <RotateCcw size={11} /> {toast.undoLabel || "撤销完成"}
          </button>
        )}
      </div>
      <button
        type="button"
        onClick={(e) => {
          e.stopPropagation();
          onDismiss();
        }}
        style={{
          background: "transparent",
          border: 0,
          color: "var(--c-text-secondary)",
          cursor: "pointer",
          padding: 4,
          alignSelf: "flex-start",
        }}
        aria-label="关闭印章提示"
      >
        <X size={14} />
      </button>
      {!hovered && (
        <div
          className="casy-toast-bar"
          style={{
            position: "absolute",
            left: 0,
            right: 0,
            bottom: 0,
            animationDuration: `${durationMs}ms`,
          }}
        />
      )}
    </div>
  );
};
