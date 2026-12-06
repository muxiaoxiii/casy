import React from "react";
import { Check, RefreshCw, Sparkles, X } from "lucide-react";

export interface AiPreviewFieldRow {
  label: string;
  value: string;
  mono?: boolean;
}

export interface AiPreviewChip {
  label: string;
  tone?: "default" | "accent" | "warning";
}

interface Props {
  title?: string;
  aiUsed: boolean;
  chips?: AiPreviewChip[];
  beforeText?: string;
  afterText?: string;
  beforeLabel?: string;
  afterLabel?: string;
  fields?: AiPreviewFieldRow[];
  summaryText?: string;
  adoptLabel?: string;
  loading?: boolean;
  onAdopt: () => void;
  onRegenerate?: () => void;
  onDismiss: () => void;
}

export const AiPreviewFillCard: React.FC<Props> = ({
  title,
  aiUsed,
  chips = [],
  beforeText,
  afterText,
  beforeLabel = "原文",
  afterLabel = "建议整理",
  fields = [],
  summaryText,
  adoptLabel = "采纳填入",
  loading = false,
  onAdopt,
  onRegenerate,
  onDismiss,
}) => {
  const showDiff = Boolean(beforeText !== undefined && afterText !== undefined);

  return (
    <div className="ai-preview-fill-card" role="region" aria-label={title || "整理结果预览"}>
      <div
        style={{
          display: "flex",
          justifyContent: "space-between",
          alignItems: "center",
          gap: 8,
          flexWrap: "wrap",
        }}
      >
        <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
          <span
            className="dl-chip"
            style={{
              fontSize: 10.5,
              background: aiUsed
                ? "color-mix(in srgb, var(--c-primary) 14%, transparent)"
                : "color-mix(in srgb, var(--c-accent) 12%, transparent)",
              color: aiUsed ? "var(--c-primary)" : "var(--c-accent)",
              borderColor: aiUsed
                ? "color-mix(in srgb, var(--c-primary) 32%, transparent)"
                : "color-mix(in srgb, var(--c-accent) 30%, transparent)",
            }}
          >
            <Sparkles size={10} /> {aiUsed ? "AI 整理" : "本地规则整理"}
          </span>
          {title && (
            <strong style={{ fontSize: 12, color: "var(--c-text-heading)" }}>{title}</strong>
          )}
          {chips.map((c, idx) => (
            <span
              key={`${c.label}-${idx}`}
              className={
                c.tone === "warning"
                  ? "dl-chip dl-chip--r2"
                  : c.tone === "accent"
                  ? "dl-chip dl-chip--r3"
                  : "dl-chip"
              }
              style={{ fontSize: 10.5 }}
            >
              {c.label}
            </span>
          ))}
        </div>

        <button
          type="button"
          className="btn-ghost"
          style={{ fontSize: 11, padding: "2px 6px" }}
          onClick={onDismiss}
          title="收起预览"
        >
          <X size={12} /> 收起
        </button>
      </div>

      {showDiff && (
        <div className="ai-preview-diff-grid">
          <div className="ai-preview-diff-col">
            <div className="ai-preview-diff-label">{beforeLabel}</div>
            <div className="ai-preview-diff-text">
              {beforeText?.trim() || "（空）"}
            </div>
          </div>
          <div className="ai-preview-diff-col is-after">
            <div className="ai-preview-diff-label">{afterLabel}</div>
            <div className="ai-preview-diff-text">
              {afterText?.trim() || "（空）"}
            </div>
          </div>
        </div>
      )}

      {fields.length > 0 && (
        <div style={{ display: "flex", flexDirection: "column", gap: 5 }}>
          {fields.map((f, idx) => (
            <div
              key={`${f.label}-${idx}`}
              style={{
                display: "grid",
                gridTemplateColumns: "84px minmax(0, 1fr)",
                gap: 8,
                alignItems: "baseline",
                fontSize: 12,
                lineHeight: 1.45,
              }}
            >
              <span style={{ fontSize: 11, color: "var(--c-text-secondary)", fontWeight: 600 }}>
                {f.label}
              </span>
              <span
                className={f.mono ? "font-mono-code" : undefined}
                style={{
                  color: "var(--c-text-heading)",
                  whiteSpace: "pre-wrap",
                  wordBreak: "break-word",
                }}
              >
                {f.value || "—"}
              </span>
            </div>
          ))}
        </div>
      )}

      {summaryText && (
        <div
          style={{
            padding: "8px 10px",
            borderRadius: 7,
            background: "var(--c-bg-page)",
            border: "1px solid var(--c-border-light)",
            fontSize: 12,
            lineHeight: 1.55,
            color: "var(--c-text)",
            whiteSpace: "pre-wrap",
            maxHeight: 200,
            overflowY: "auto",
          }}
        >
          {summaryText}
        </div>
      )}

      <div
        style={{
          display: "flex",
          justifyContent: "flex-end",
          alignItems: "center",
          gap: 7,
          flexWrap: "wrap",
          paddingTop: 2,
        }}
      >
        {onRegenerate && (
          <button
            type="button"
            className="btn-secondary"
            style={{ fontSize: 11.5, padding: "4px 9px" }}
            disabled={loading}
            onClick={onRegenerate}
          >
            <RefreshCw size={12} className={loading ? "icon-spin" : undefined} /> 重新生成
          </button>
        )}
        <button
          type="button"
          className="btn-primary"
          style={{ fontSize: 11.5, padding: "4px 11px" }}
          disabled={loading}
          onClick={onAdopt}
        >
          <Check size={12} /> {adoptLabel}
        </button>
      </div>
    </div>
  );
};
