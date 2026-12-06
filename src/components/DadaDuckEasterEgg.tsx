import React, { useEffect, useState } from "react";
import { FolderOpen, Inbox, Sparkles, X } from "lucide-react";
import { Airmail, DuckMark } from "../dadaduck/art/Postmark";

export interface DuckDeliveryEvent {
  id: string;
  taskId: string;
  caseNumber?: string | null;
  courtName?: string | null;
  docCount: number;
  savedPaths: string[];
  fileNames: string[];
}

interface Props {
  delivery: DuckDeliveryEvent | null;
  onDismiss: () => void;
  onSendToPocket: (paths: string[], caseHint?: string) => void;
  onOpenOutputDir: () => void;
}

export const DadaDuckEasterEgg: React.FC<Props> = ({
  delivery,
  onDismiss,
  onSendToPocket,
  onOpenOutputDir,
}) => {
  const [paused, setPaused] = useState(false);

  useEffect(() => {
    if (!delivery || paused) return;
    const timer = window.setTimeout(() => onDismiss(), 8500);
    return () => window.clearTimeout(timer);
  }, [delivery, paused, onDismiss]);

  if (!delivery) return null;

  return (
    <div
      key={delivery.id}
      role="status"
      aria-live="polite"
      onMouseEnter={() => setPaused(true)}
      onMouseLeave={() => setPaused(false)}
      className="paper-grain-surface"
      style={{
        position: "fixed",
        right: 26,
        bottom: 24,
        zIndex: 125,
        width: "min(410px, calc(100vw - 36px))",
        background: "var(--c-bg-elevated)",
        border: "1.5px solid var(--c-primary)",
        borderRadius: 16,
        boxShadow: "0 22px 48px rgba(0, 0, 0, 0.24)",
        overflow: "hidden",
        animation: "duckGlideIn 0.48s cubic-bezier(0.22, 1.35, 0.36, 1) forwards",
      }}
    >
      <style>{`
        @keyframes duckGlideIn {
          0% { opacity: 0; transform: translateY(30px) scale(0.92); }
          65% { opacity: 1; transform: translateY(-4px) scale(1.01); }
          100% { opacity: 1; transform: translateY(0) scale(1); }
        }
        @keyframes duckCourierBob {
          0%, 100% { transform: translateY(0px) rotate(-3deg); }
          50% { transform: translateY(-5px) rotate(4deg); }
        }
        @keyframes envelopeFloat {
          0%, 100% { transform: translateX(0px) rotate(0deg); }
          50% { transform: translateX(4px) rotate(2deg); }
        }
        @keyframes stampBurst {
          0% { opacity: 0; transform: scale(1.6) rotate(-18deg); }
          100% { opacity: 0.92; transform: scale(1) rotate(-6deg); }
        }
        @media (prefers-reduced-motion: reduce) {
          .duck-anim-bob, .duck-anim-mail, .duck-anim-stamp {
            animation: none !important;
          }
        }
      `}</style>

      {/* Top Courier Stage Banner */}
      <div
        style={{
          position: "relative",
          height: 82,
          padding: "10px 14px",
          background:
            "linear-gradient(125deg, color-mix(in srgb, var(--c-primary) 13%, var(--c-bg-card)) 0%, color-mix(in srgb, var(--c-gold, #c9a24c) 16%, var(--c-bg-elevated)) 100%)",
          borderBottom: "1px solid var(--c-border-light)",
          display: "flex",
          alignItems: "center",
          justifyContent: "space-between",
          overflow: "hidden",
        }}
      >
        <div style={{ display: "flex", alignItems: "center", gap: 10, zIndex: 2 }}>
          <div
            className="duck-anim-bob"
            style={{
              width: 52,
              height: 52,
              borderRadius: 14,
              background: "var(--c-bg-elevated)",
              border: "1px solid var(--c-border)",
              display: "grid",
              placeItems: "center",
              boxShadow: "0 6px 14px rgba(0,0,0,0.12)",
              animation: "duckCourierBob 1.8s ease-in-out infinite",
            }}
          >
            <div style={{ width: 40, height: 40 }}>
              <DuckMark />
            </div>
          </div>
          <div>
            <div style={{ display: "flex", alignItems: "center", gap: 6 }}>
              <span
                className="dl-chip dl-chip--r4"
                style={{ fontSize: 10.5, padding: "1px 7px", fontWeight: 700 }}
              >
                <Sparkles size={10} /> 小达鸭彩蛋 · 送达已取回
              </span>
            </div>
            <div
              className="font-serif-sc"
              style={{ fontSize: 16, fontWeight: 700, color: "var(--c-text-heading)", marginTop: 4 }}
            >
              叮！收到 {delivery.docCount} 份法院电子送达文书
            </div>
          </div>
        </div>

        {/* Floating Airmail Art */}
        <div
          className="duck-anim-mail"
          style={{
            position: "absolute",
            right: 26,
            top: -10,
            width: 132,
            opacity: 0.72,
            pointerEvents: "none",
            animation: "envelopeFloat 3.2s ease-in-out infinite",
          }}
        >
          <Airmail />
        </div>

        <button
          type="button"
          className="btn-ghost"
          onClick={onDismiss}
          style={{ position: "relative", zIndex: 3, padding: 4 }}
          aria-label="关闭送达彩蛋"
        >
          <X size={14} />
        </button>
      </div>

      {/* Details & Action Bar */}
      <div style={{ padding: "11px 14px", display: "flex", flexDirection: "column", gap: 9 }}>
        <div style={{ fontSize: 12.5, color: "var(--c-text-secondary)", lineHeight: 1.45 }}>
          <strong style={{ color: "var(--c-primary)" }}>
            {delivery.caseNumber || "未标注案号"}
          </strong>
          {delivery.courtName ? ` · ${delivery.courtName}` : " · 法院电子送达"}
        </div>

        {delivery.fileNames.length > 0 && (
          <div style={{ display: "flex", flexWrap: "wrap", gap: 5 }}>
            {delivery.fileNames.slice(0, 3).map((name) => (
              <span
                key={name}
                style={{
                  fontSize: 11,
                  padding: "2px 7px",
                  borderRadius: 6,
                  background: "var(--c-bg-subtle)",
                  border: "1px solid var(--c-border-light)",
                  color: "var(--c-text)",
                  maxWidth: 180,
                  overflow: "hidden",
                  textOverflow: "ellipsis",
                  whiteSpace: "nowrap",
                }}
              >
                {name}
              </span>
            ))}
            {delivery.fileNames.length > 3 && (
              <span style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>
                等 {delivery.fileNames.length} 份
              </span>
            )}
          </div>
        )}

        <div style={{ display: "flex", gap: 8, alignItems: "center", justifyContent: "flex-end" }}>
          <button
            type="button"
            className="btn-secondary"
            style={{ fontSize: 12, padding: "5px 10px" }}
            onClick={onOpenOutputDir}
          >
            <FolderOpen size={13} /> 下载目录
          </button>
          <button
            type="button"
            className="btn-primary"
            style={{ fontSize: 12, padding: "5px 12px" }}
            onClick={() => {
              onDismiss();
              onSendToPocket(delivery.savedPaths, delivery.caseNumber || undefined);
            }}
          >
            <Inbox size={13} /> 送入大口袋归档与推演排期
          </button>
        </div>
      </div>
    </div>
  );
};
