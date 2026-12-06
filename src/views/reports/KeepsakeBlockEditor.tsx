import React, { useMemo, useState } from "react";
import {
  ArrowDown,
  ArrowUp,
  Eye,
  EyeOff,
  Pencil,
  Plus,
  RotateCcw,
  Trash2,
} from "lucide-react";
import { isImeComposing } from "../../lib/keyboard";
import type { PersonalBriefPayload, PersonalBriefSection } from "../../lib/types";

export interface KeepsakeCustomBlock {
  id: string;
  title: string;
  subtitle?: string;
  body: string;
}

interface Props {
  payload: PersonalBriefPayload;
  onChangePayload: (next: PersonalBriefPayload) => void;
  hiddenBlocks: string[];
  onChangeHiddenBlocks: (next: string[]) => void;
  customBlocks: KeepsakeCustomBlock[];
  onChangeCustomBlocks: (next: KeepsakeCustomBlock[]) => void;
  onReset: () => void;
  isDirty: boolean;
}

const FIXED_BLOCKS = [
  { id: "focus", label: "01 首要焦点事项" },
  { id: "stats", label: "核心统计指标 (4格)" },
  { id: "narrative", label: "02 工作备注与润色区" },
  { id: "todos", label: "TD 轻量待办清单" },
  { id: "colophon", label: "底部落款与编号" },
];

export const KEEPSAKE_LEGAL_NOTE_PRESETS: Array<{ label: string; title: string; subtitle: string; body: string }> = [
  {
    label: "+ 保密与对外口径声明",
    title: "保密与对外口径声明",
    subtitle: "CONFIDENTIALITY NOTICE",
    body: "本工作日志所涉案件进度与策略备忘仅供团队内部复盘参考，对外发送客户或第三方前请切换为脱敏对外口径。",
  },
  {
    label: "+ 法定期间核对提示",
    title: "法定期间核对提示",
    subtitle: "STATUTORY DEADLINE CHECK",
    body: "标示 [待核对] 或涉及跨年节假日、邮路送达的法定期限，请于今日收工前复核原件与官方送达回证。",
  },
];

export const KeepsakeBlockEditor: React.FC<Props> = ({
  payload,
  onChangePayload,
  hiddenBlocks,
  onChangeHiddenBlocks,
  customBlocks,
  onChangeCustomBlocks,
  onReset,
  isDirty,
}) => {
  const [expandedSectionKey, setExpandedSectionKey] = useState<string | null>(
    payload.sections[0]?.key ?? null
  );
  const hiddenSet = useMemo(() => new Set(hiddenBlocks), [hiddenBlocks]);

  const toggleBlock = (id: string) => {
    if (hiddenSet.has(id)) {
      onChangeHiddenBlocks(hiddenBlocks.filter((x) => x !== id));
    } else {
      onChangeHiddenBlocks([...hiddenBlocks, id]);
    }
  };

  const moveSection = (idx: number, delta: -1 | 1) => {
    const target = idx + delta;
    if (target < 0 || target >= payload.sections.length) return;
    const nextSections = [...payload.sections];
    [nextSections[idx], nextSections[target]] = [nextSections[target], nextSections[idx]];
    onChangePayload({ ...payload, sections: nextSections });
  };

  const updateSection = (idx: number, patch: Partial<PersonalBriefSection>) => {
    const nextSections = payload.sections.map((s, i) => (i === idx ? { ...s, ...patch } : s));
    onChangePayload({ ...payload, sections: nextSections });
  };

  const updateSectionItem = (
    secIdx: number,
    itemIdx: number,
    field: "title" | "dueDate" | "status" | "nextAction",
    value: string
  ) => {
    const sec = payload.sections[secIdx];
    if (!sec) return;
    const nextItems = sec.items.map((it, i) => (i === itemIdx ? { ...it, [field]: value } : it));
    updateSection(secIdx, { items: nextItems });
  };

  const removeSectionItem = (secIdx: number, itemIdx: number) => {
    const sec = payload.sections[secIdx];
    if (!sec) return;
    updateSection(secIdx, { items: sec.items.filter((_, i) => i !== itemIdx) });
  };

  const addCustomSectionItem = (secIdx: number) => {
    const sec = payload.sections[secIdx];
    if (!sec) return;
    updateSection(secIdx, {
      items: [
        ...sec.items,
        {
          code: `custom-${Date.now().toString(36)}`,
          matterCode: "MEMO",
          clientGroup: "个人备忘",
          matterTitle: "",
          title: "临时补充重点事项",
          status: "进行中",
          nodeKind: "自定事项",
          dateCertainty: "临时备忘",
          dueDate: payload.date,
          windowLabel: "",
          nextAction: "",
          daysRemaining: 0,
        },
      ],
    });
  };

  const addCustomBlock = (preset?: { title: string; subtitle?: string; body: string }) => {
    onChangeCustomBlocks([
      ...customBlocks,
      {
        id: `kb-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 5)}`,
        title: preset?.title ?? "今日特别提醒与备忘",
        subtitle: preset?.subtitle ?? "CUSTOM NOTE",
        body: preset?.body ?? "输入需要保留在工作日志中的补充说明或项目备忘…",
      },
    ]);
  };

  return (
    <div
      className="scroll-stack"
      style={{
        display: "flex",
        flexDirection: "column",
        gap: 9,
        maxHeight: "64vh",
        overflowY: "auto",
        paddingRight: 2,
      }}
    >
      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 6, flexShrink: 0 }}>
        <span style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>
          实时同步右侧工作日志预览与导出
        </span>
        {isDirty && (
          <button
            type="button"
            className="btn-ghost"
            style={{ fontSize: 11, padding: "2px 6px", color: "var(--c-danger)" }}
            onClick={onReset}
          >
            <RotateCcw size={11} /> 还原原文
          </button>
        )}
      </div>

      {/* Headline & Quote */}
      <div
        style={{
          flexShrink: 0,
          border: "1px solid var(--c-border-light)",
          borderRadius: 8,
          padding: 8,
          background: "var(--c-bg-page)",
          display: "flex",
          flexDirection: "column",
          gap: 5,
        }}
      >
        <strong style={{ fontSize: 12 }}>标题与落款</strong>
        <input
          className="input-token"
          style={{ fontSize: 12 }}
          value={payload.headline}
          placeholder="日志主标题"
          onKeyDown={(e) => {
            if (isImeComposing(e)) return;
            if (e.key === "Escape") (e.currentTarget as HTMLInputElement).blur();
          }}
          onChange={(e) => onChangePayload({ ...payload, headline: e.target.value })}
        />
        <input
          className="input-token"
          style={{ fontSize: 11.5 }}
          value={payload.subtitle}
          placeholder="副标题"
          onKeyDown={(e) => {
            if (isImeComposing(e)) return;
            if (e.key === "Escape") (e.currentTarget as HTMLInputElement).blur();
          }}
          onChange={(e) => onChangePayload({ ...payload, subtitle: e.target.value })}
        />
        <input
          className="input-token"
          style={{ fontSize: 11.5 }}
          value={payload.reflectionQuote}
          placeholder="底部落款备注"
          onKeyDown={(e) => {
            if (isImeComposing(e)) return;
            if (e.key === "Escape") (e.currentTarget as HTMLInputElement).blur();
          }}
          onChange={(e) => onChangePayload({ ...payload, reflectionQuote: e.target.value })}
        />
      </div>

      {/* Built-in Blocks Toggles */}
      <div
        style={{
          flexShrink: 0,
          border: "1px solid var(--c-border-light)",
          borderRadius: 8,
          padding: 8,
          background: "var(--c-bg-page)",
          display: "flex",
          flexDirection: "column",
          gap: 5,
        }}
      >
        <strong style={{ fontSize: 12 }}>固定模块显示开关</strong>
        <div style={{ display: "flex", gap: 5, flexWrap: "wrap" }}>
          {FIXED_BLOCKS.map((fb) => {
            const visible = !hiddenSet.has(fb.id);
            return (
              <button
                key={fb.id}
                type="button"
                className={visible ? "pill-btn is-active" : "pill-btn"}
                style={{ fontSize: 11, padding: "3px 7px", display: "inline-flex", alignItems: "center", gap: 4 }}
                onClick={() => toggleBlock(fb.id)}
              >
                {visible ? <Eye size={11} /> : <EyeOff size={11} />} {fb.label}
              </button>
            );
          })}
        </div>
      </div>

      {/* Editable 4 Stats */}
      {!hiddenSet.has("stats") && payload.stats.length > 0 && (
        <div
          style={{
            flexShrink: 0,
            border: "1px solid var(--c-border-light)",
            borderRadius: 8,
            padding: 8,
            background: "var(--c-bg-page)",
            display: "flex",
            flexDirection: "column",
            gap: 5,
          }}
        >
          <strong style={{ fontSize: 12 }}>统计数字卡片微调</strong>
          <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 5 }}>
            {payload.stats.slice(0, 4).map((st, idx) => (
              <div key={idx} style={{ display: "flex", flexDirection: "column", gap: 3 }}>
                <input
                  className="input-token"
                  style={{ fontSize: 11, padding: "3px 6px" }}
                  value={st.label}
                  onChange={(e) => {
                    const nextStats = payload.stats.map((x, i) =>
                      i === idx ? { ...x, label: e.target.value } : x
                    );
                    onChangePayload({ ...payload, stats: nextStats });
                  }}
                />
                <input
                  className="input-token font-mono-code"
                  style={{ fontSize: 11.5, padding: "3px 6px", fontWeight: 700 }}
                  value={st.value}
                  onChange={(e) => {
                    const nextStats = payload.stats.map((x, i) =>
                      i === idx ? { ...x, value: e.target.value } : x
                    );
                    onChangePayload({ ...payload, stats: nextStats });
                  }}
                />
              </div>
            ))}
          </div>
        </div>
      )}

      {/* Draggable / Ordered Content Sections */}
      <div style={{ flexShrink: 0, display: "flex", flexDirection: "column", gap: 6 }}>
        <strong style={{ fontSize: 12 }}>内容分栏顺序、显隐与逐条微调</strong>
        {payload.sections.map((sec, secIdx) => {
          const secBlockId = `section:${sec.key}`;
          const visible = !hiddenSet.has(secBlockId);
          const isOpen = expandedSectionKey === sec.key;
          return (
            <div
              key={sec.key}
              style={{
                flexShrink: 0,
                border: "1px solid var(--c-border-light)",
                borderRadius: 8,
                padding: "7px 8px",
                background: visible ? "var(--c-bg-page)" : "var(--c-bg-subtle)",
                opacity: visible ? 1 : 0.65,
                display: "flex",
                flexDirection: "column",
                gap: 6,
              }}
            >
              <div style={{ display: "flex", alignItems: "center", gap: 4 }}>
                <button
                  type="button"
                  className="btn-ghost"
                  style={{ padding: "2px 4px" }}
                  onClick={() => toggleBlock(secBlockId)}
                >
                  {visible ? (
                    <Eye size={12} style={{ color: "var(--c-primary)" }} />
                  ) : (
                    <EyeOff size={12} />
                  )}
                </button>
                <input
                  className="input-token"
                  style={{ flex: 1, fontSize: 11.5, padding: "3px 6px", fontWeight: 600 }}
                  value={sec.title}
                  onChange={(e) => updateSection(secIdx, { title: e.target.value })}
                />
                <button
                  type="button"
                  className="btn-ghost"
                  style={{ padding: 3 }}
                  disabled={secIdx === 0}
                  onClick={() => moveSection(secIdx, -1)}
                  title="上移分栏"
                >
                  <ArrowUp size={12} />
                </button>
                <button
                  type="button"
                  className="btn-ghost"
                  style={{ padding: 3 }}
                  disabled={secIdx === payload.sections.length - 1}
                  onClick={() => moveSection(secIdx, 1)}
                  title="下移分栏"
                >
                  <ArrowDown size={12} />
                </button>
                <button
                  type="button"
                  className="btn-ghost"
                  style={{ fontSize: 10.5, padding: "2px 6px" }}
                  onClick={() => setExpandedSectionKey(isOpen ? null : sec.key)}
                >
                  <Pencil size={11} /> {sec.items.length}条
                </button>
              </div>

              {isOpen && (
                <div style={{ display: "flex", flexDirection: "column", gap: 5, paddingLeft: 18 }}>
                  {sec.items.map((item, itemIdx) => (
                    <div
                      key={`${item.code}-${itemIdx}`}
                      style={{
                        border: "1px dashed var(--c-border)",
                        borderRadius: 6,
                        padding: 6,
                        display: "flex",
                        flexDirection: "column",
                        gap: 4,
                      }}
                    >
                      <div style={{ display: "flex", gap: 4, alignItems: "center" }}>
                        <input
                          className="input-token"
                          style={{ flex: 1, fontSize: 11.5 }}
                          value={item.title}
                          onChange={(e) =>
                            updateSectionItem(secIdx, itemIdx, "title", e.target.value)
                          }
                        />
                        <button
                          type="button"
                          className="btn-ghost"
                          style={{ padding: 3, color: "var(--c-danger)" }}
                          onClick={() => removeSectionItem(secIdx, itemIdx)}
                          title="从导出移除该条"
                        >
                          <Trash2 size={11} />
                        </button>
                      </div>
                      <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 4 }}>
                        <input
                          className="input-token font-mono-code"
                          style={{ fontSize: 11 }}
                          value={item.dueDate}
                          placeholder="日期"
                          onChange={(e) =>
                            updateSectionItem(secIdx, itemIdx, "dueDate", e.target.value)
                          }
                        />
                        <input
                          className="input-token"
                          style={{ fontSize: 11 }}
                          value={item.status}
                          placeholder="状态"
                          onChange={(e) =>
                            updateSectionItem(secIdx, itemIdx, "status", e.target.value)
                          }
                        />
                      </div>
                    </div>
                  ))}
                  <button
                    type="button"
                    className="btn-ghost"
                    style={{ fontSize: 11, justifyContent: "flex-start", color: "var(--c-primary)" }}
                    onClick={() => addCustomSectionItem(secIdx)}
                  >
                    <Plus size={11} /> 新增一条事项
                  </button>
                </div>
              )}
            </div>
          );
        })}
      </div>

      {/* Custom Keepsake Blocks */}
      <div style={{ flexShrink: 0, display: "flex", flexDirection: "column", gap: 6 }}>
        {customBlocks.map((cb) => {
          const cid = `custom:${cb.id}`;
          const visible = !hiddenSet.has(cid);
          return (
            <div
              key={cb.id}
              style={{
                border: "1px solid var(--c-border-light)",
                borderRadius: 8,
                padding: 7,
                background: "var(--c-bg-page)",
                display: "flex",
                flexDirection: "column",
                gap: 5,
              }}
            >
              <div style={{ display: "flex", gap: 4, alignItems: "center" }}>
                <button
                  type="button"
                  className="btn-ghost"
                  style={{ padding: "2px 4px" }}
                  onClick={() => toggleBlock(cid)}
                >
                  {visible ? <Eye size={12} /> : <EyeOff size={12} />}
                </button>
                <input
                  className="input-token"
                  style={{ flex: 1, fontSize: 11.5, fontWeight: 600 }}
                  value={cb.title}
                  onChange={(e) =>
                    onChangeCustomBlocks(
                      customBlocks.map((x) => (x.id === cb.id ? { ...x, title: e.target.value } : x))
                    )
                  }
                />
                <button
                  type="button"
                  className="btn-ghost"
                  style={{ padding: 3, color: "var(--c-danger)" }}
                  onClick={() =>
                    onChangeCustomBlocks(customBlocks.filter((x) => x.id !== cb.id))
                  }
                >
                  <Trash2 size={12} />
                </button>
              </div>
              <textarea
                className="input-token"
                rows={2}
                style={{ fontSize: 11.5, resize: "vertical" }}
                value={cb.body}
                onChange={(e) =>
                  onChangeCustomBlocks(
                    customBlocks.map((x) => (x.id === cb.id ? { ...x, body: e.target.value } : x))
                  )
                }
              />
            </div>
          );
        })}
        <button
          type="button"
          className="btn-secondary"
          style={{ fontSize: 11.5, justifyContent: "center" }}
          onClick={() => addCustomBlock()}
        >
          <Plus size={12} /> 插入自定义说明板块
        </button>
        <div style={{ display: "flex", gap: 5, flexWrap: "wrap", alignItems: "center" }}>
          <span style={{ fontSize: 10.5, color: "var(--c-text-secondary)" }}>快捷法律提示：</span>
          {KEEPSAKE_LEGAL_NOTE_PRESETS.map((preset) => (
            <button
              key={preset.title}
              type="button"
              className="pill-btn"
              style={{ fontSize: 10.5, padding: "2px 7px" }}
              onClick={() => addCustomBlock(preset)}
            >
              {preset.label}
            </button>
          ))}
        </div>
      </div>
    </div>
  );
};
