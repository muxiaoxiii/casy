import React, { useCallback, useEffect, useMemo, useState } from "react";
import {
  ArrowDown,
  ArrowUp,
  FileDown,
  FileText,
  GripVertical,
  ListOrdered,
  Sparkles,
  Trash2,
  X,
} from "lucide-react";
import { AiPreviewFillCard } from "../../components/AiPreviewFillCard";
import { CustomSelect } from "../../components/ui/Primitives";
import { buildFallbackEvidencePreview } from "../../lib/aiPreviewFallback";
import { COMPANION_HIT_ATTRS } from "../../lib/companionPool";
import { beginPointerDrag } from "../../lib/dragState";
import { api } from "../../lib/ipc";
import { isImeComposing, useOverlayEscape } from "../../lib/keyboard";
import { useAnimatedPresence } from "../../lib/motion";
import type {
  DossierCollectionSummary,
  DossierEvidenceAiPreview,
  EvidenceCollectionItem,
  UpdateCollectionItemInput,
} from "../../lib/types";
import { reorderArrayItems } from "./dossierHelpers";

interface Props {
  open: boolean;
  collection: DossierCollectionSummary | null;
  onClose: () => void;
  onMutated: () => void;
  onTriggerSeal: (title: string, subtitle?: string, tone?: "oxblood" | "gold") => void;
}

const SOURCE_LABEL_OPTIONS = [
  "原件",
  "复印件",
  "公证件",
  "网页打印件",
  "电子数据截图",
  "鉴定意见书",
  "域外公证认证件",
] as const;

export const EvidenceDirectoryModal: React.FC<Props> = ({
  open,
  collection,
  onClose,
  onMutated,
  onTriggerSeal,
}) => {
  const [items, setItems] = useState<EvidenceCollectionItem[]>([]);
  const [loading, setLoading] = useState(false);
  const [customTitle, setCustomTitle] = useState("");
  const [exportingDocx, setExportingDocx] = useState(false);
  const [exportingHtml, setExportingHtml] = useState(false);
  const [renumbering, setRenumbering] = useState(false);
  const [removingId, setRemovingId] = useState<number | null>(null);
  const [aiHint, setAiHint] = useState("");
  const [aiLoadingEntryId, setAiLoadingEntryId] = useState<number | null>(null);
  const [aiPreviewState, setAiPreviewState] = useState<{
    entryId: number;
    snapshotName: string;
    preview: DossierEvidenceAiPreview;
  } | null>(null);
  const [rowDrag, setRowDrag] = useState<{
    fromIdx: number;
    title: string;
    x: number;
    y: number;
    hoverIdx: number | null;
  } | null>(null);

  // Local editable buffer keyed by entryId
  const [drafts, setDrafts] = useState<
    Record<
      number,
      {
        evidenceNo: string;
        evidenceContent: string;
        proofPurpose: string;
        sourceLabel: string;
        pageCount: number;
      }
    >
  >({});

  useOverlayEscape(open, onClose);
  const { shouldRender, state } = useAnimatedPresence(open, 170);

  const syncDrafts = useCallback((rows: EvidenceCollectionItem[]) => {
    const map: typeof drafts = {};
    for (const r of rows) {
      map[r.entryId] = {
        evidenceNo: r.evidenceNo || "",
        evidenceContent: r.evidenceContent || r.snapshotName,
        proofPurpose: r.proofPurpose || "",
        sourceLabel: r.sourceLabel || "复印件",
        pageCount: Math.max(1, r.pageCount || 1),
      };
    }
    setDrafts(map);
  }, []);

  const loadItems = useCallback(async () => {
    if (!collection) return;
    setLoading(true);
    try {
      const rows = await api.dossierListCollectionItems(collection.id);
      setItems(rows);
      syncDrafts(rows);
    } catch (err) {
      setItems([]);
      onTriggerSeal("读取批次明细失败", String(err), "oxblood");
    } finally {
      setLoading(false);
    }
  }, [collection, syncDrafts, onTriggerSeal]);

  useEffect(() => {
    if (open && collection) {
      setCustomTitle(collection.name ? `${collection.name}（证据目录）` : "");
      setAiPreviewState(null);
      setAiHint("");
      void loadItems();
    }
  }, [open, collection, loadItems]);

  const totalPages = useMemo(
    () => items.reduce((acc, it) => acc + Math.max(1, it.pageCount || 1), 0),
    [items]
  );

  const patchItem = async (entryId: number, patch: UpdateCollectionItemInput) => {
    if (!collection) return;
    try {
      const updated = await api.dossierUpdateCollectionItem(collection.id, entryId, patch);
      setItems(updated);
      syncDrafts(updated);
      onMutated();
    } catch (err) {
      onTriggerSeal("更新证据条目失败", String(err), "oxblood");
    }
  };

  const persistOrder = async (reordered: EvidenceCollectionItem[], movedEntryId: number) => {
    if (!collection) return;
    setItems(reordered);
    try {
      let latest = reordered;
      for (let i = 0; i < reordered.length; i++) {
        const nextOrder = (i + 1) * 10;
        if (reordered[i].sortOrder !== nextOrder || reordered[i].entryId === movedEntryId) {
          latest = await api.dossierUpdateCollectionItem(collection.id, reordered[i].entryId, {
            sortOrder: nextOrder,
          });
        }
      }
      setItems(latest);
      syncDrafts(latest);
      onMutated();
    } catch (err) {
      onTriggerSeal("调整排序失败，已重新同步", String(err), "oxblood");
      await loadItems();
    }
  };

  const handleMove = async (idx: number, dir: -1 | 1) => {
    if (!collection) return;
    const targetIdx = idx + dir;
    if (targetIdx < 0 || targetIdx >= items.length) return;
    const moved = items[idx];
    const reordered = reorderArrayItems(items, idx, targetIdx);
    await persistOrder(reordered, moved.entryId);
  };

  const handleEnrichEvidence = async (item: EvidenceCollectionItem, hintText?: string) => {
    if (!collection) return;
    setAiLoadingEntryId(item.entryId);
    const input = {
      entryId: item.entryId,
      filePath: item.snapshotPath,
      matterCode: collection.matterCode || undefined,
      existingName: item.snapshotName,
      hint: (hintText ?? aiHint).trim() || undefined,
    };
    try {
      let preview: DossierEvidenceAiPreview;
      try {
        preview = await api.dossierEnrichEvidenceAi(input);
      } catch {
        preview = buildFallbackEvidencePreview(input);
      }
      setAiPreviewState({
        entryId: item.entryId,
        snapshotName: item.snapshotName,
        preview,
      });
    } finally {
      setAiLoadingEntryId(null);
    }
  };

  const handleAdoptAiPreview = async () => {
    if (!collection || !aiPreviewState) return;
    const { entryId, preview } = aiPreviewState;
    const existingItem = items.find((x) => x.entryId === entryId);
    const existingDraft = drafts[entryId];
    const nextEvidenceContent = preview.evidenceContent || existingDraft?.evidenceContent || "";
    const nextProofPurpose = preview.proofPurpose || existingDraft?.proofPurpose || "";
    const nextSourceLabel = preview.sourceLabel || existingDraft?.sourceLabel || "复印件";
    const nextPartyRole = preview.partyRole || existingItem?.partyRole || "";

    setDrafts((prev) => ({
      ...prev,
      [entryId]: {
        evidenceNo: prev[entryId]?.evidenceNo ?? existingItem?.evidenceNo ?? "",
        evidenceContent: nextEvidenceContent,
        proofPurpose: nextProofPurpose,
        sourceLabel: nextSourceLabel,
        pageCount: prev[entryId]?.pageCount ?? Math.max(1, existingItem?.pageCount || 1),
      },
    }));
    setAiPreviewState(null);

    try {
      const updated = await api.dossierUpdateCollectionItem(collection.id, entryId, {
        evidenceContent: nextEvidenceContent,
        proofPurpose: nextProofPurpose,
        sourceLabel: nextSourceLabel,
        partyRole: nextPartyRole,
      });
      setItems(updated);
      onMutated();
      onTriggerSeal("已填入提炼结果", existingItem?.snapshotName, "gold");
    } catch (err) {
      onTriggerSeal("保存提炼内容失败", String(err), "oxblood");
    }
  };

  const handleAutoNumber = async () => {
    if (!collection || items.length === 0 || renumbering) return;
    setRenumbering(true);
    try {
      let latest = items;
      for (let i = 0; i < items.length; i++) {
        latest = await api.dossierUpdateCollectionItem(collection.id, items[i].entryId, {
          evidenceNo: `证据${i + 1}`,
          sortOrder: (i + 1) * 10,
        });
      }
      setItems(latest);
      syncDrafts(latest);
      onMutated();
      const pages = latest.reduce((acc, it) => acc + Math.max(1, it.pageCount || 1), 0);
      onTriggerSeal("已完成连续证据编号", `共 ${latest.length} 组 · 总计 ${pages} 页`, "gold");
    } catch (err) {
      onTriggerSeal("重编序号失败，已重新同步", String(err), "oxblood");
      await loadItems();
    } finally {
      setRenumbering(false);
    }
  };

  const handleRemoveItem = async (entryId: number, snapshotName: string) => {
    if (!collection || removingId !== null) return;
    setRemovingId(entryId);
    try {
      await api.dossierRemoveFromCollection(collection.id, [entryId]);
      await loadItems();
      onMutated();
      onTriggerSeal("已从当前批次移出材料", snapshotName, "gold");
    } catch (err) {
      onTriggerSeal("移出证据条目失败", String(err), "oxblood");
      await loadItems();
    } finally {
      setRemovingId(null);
    }
  };

  const handleExportDocx = async () => {
    if (!collection || exportingDocx) return;
    setExportingDocx(true);
    try {
      const res = await api.dossierExportEvidenceDocx(
        collection.id,
        customTitle.trim() || undefined
      );
      onTriggerSeal("法院标准 Word 证据目录 (.docx) 已生成", res.path, "gold");
      await api.openLocalPath(res.path, true);
    } catch (err) {
      onTriggerSeal("导出 Word 证据目录失败", String(err), "oxblood");
    } finally {
      setExportingDocx(false);
    }
  };

  const handleExportHtml = async () => {
    if (!collection || exportingHtml) return;
    setExportingHtml(true);
    try {
      const res = await api.dossierExportCollection(collection.id);
      onTriggerSeal("HTML 清册已导出", res.path, "gold");
      await api.openLocalPath(res.path, false);
    } catch (err) {
      onTriggerSeal("导出清册失败", String(err), "oxblood");
    } finally {
      setExportingHtml(false);
    }
  };

  if (!shouldRender || !collection) return null;

  return (
    <div
      className="casy-backdrop"
      data-state={state}
      style={{
        position: "fixed",
        inset: 0,
        zIndex: 92,
        background: "var(--c-overlay)",
        display: "flex",
        justifyContent: "center",
        alignItems: "center",
        padding: 20,
      }}
      onClick={onClose}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label="证据目录编排"
        className="ui-card casy-dialog"
        data-state={state}
        onClick={(e) => e.stopPropagation()}
        style={{
          width: "min(1160px, 95vw)",
          height: "88vh",
          background: "var(--c-bg-elevated)",
          border: "1px solid var(--c-border-strong)",
          display: "flex",
          flexDirection: "column",
          overflow: "hidden",
        }}
      >
        {/* Top Modal Header */}
        <div
          style={{
            padding: "13px 18px",
            borderBottom: "1px solid var(--c-border-light)",
            display: "flex",
            justifyContent: "space-between",
            alignItems: "center",
            gap: 12,
            flexWrap: "wrap",
          }}
        >
          <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
            <FileText size={16} style={{ color: "var(--c-primary)" }} />
            <strong style={{ fontSize: 15 }}>证据目录编排</strong>
            <span className="dl-chip dl-chip--r2">{collection.name}</span>
            {collection.matterCode && <span className="dl-chip">{collection.matterCode}</span>}
            <span className="dl-chip tabular-nums">
              共 {items.length} 组 · 总计 {totalPages} 页
            </span>
          </div>
          <button type="button" className="btn-ghost" onClick={onClose} title="关闭 (Esc)">
            <X size={15} />
          </button>
        </div>

        {/* Builder Action Bar */}
        <div
          style={{
            padding: "10px 18px",
            borderBottom: "1px solid var(--c-border-light)",
            background: "var(--c-bg-subtle)",
            display: "flex",
            justifyContent: "space-between",
            alignItems: "center",
            gap: 10,
            flexWrap: "wrap",
          }}
        >
          <div style={{ display: "flex", alignItems: "center", gap: 8, flex: "1 1 320px", flexWrap: "wrap" }}>
            <span style={{ fontSize: 12, fontWeight: 600, whiteSpace: "nowrap" }}>目录主标题：</span>
            <input
              className="input-token"
              style={{ flex: "1 1 200px", maxWidth: 320, fontSize: 12.5 }}
              value={customTitle}
              onChange={(e) => setCustomTitle(e.target.value)}
              placeholder="例如：原告证据目录（第一批）"
            />
            <input
              className="input-token"
              style={{ flex: "1 1 170px", maxWidth: 250, fontSize: 12 }}
              value={aiHint}
              onChange={(e) => setAiHint(e.target.value)}
              onKeyDown={(e) => {
                if (isImeComposing(e)) return;
                if (e.key === "Enter" && items.length > 0) {
                  e.preventDefault();
                  const target =
                    items.find((x) => x.entryId === aiPreviewState?.entryId) ?? items[0];
                  void handleEnrichEvidence(target);
                }
              }}
              placeholder="AI 提炼补充要点（可选）…"
            />
          </div>
          <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
            <button
              type="button"
              className="btn-secondary"
              style={{ fontSize: 12 }}
              disabled={renumbering || items.length === 0}
              onClick={() => void handleAutoNumber()}
            >
              <ListOrdered size={13} /> {renumbering ? "重排中..." : "连续编号"}
            </button>
            <button
              type="button"
              className="btn-secondary"
              style={{ fontSize: 12 }}
              disabled={exportingHtml || items.length === 0}
              onClick={() => void handleExportHtml()}
            >
              <FileDown size={13} /> 导出 HTML
            </button>
            <button
              type="button"
              className="btn-primary"
              style={{ fontSize: 12 }}
              disabled={exportingDocx || items.length === 0}
              onClick={() => void handleExportDocx()}
            >
              <Sparkles size={13} /> {exportingDocx ? "正在生成 .docx..." : "导出 Word (.docx)"}
            </button>
          </div>
        </div>

        {/* Editable Court Directory Table */}
        <div style={{ flex: 1, overflow: "auto", padding: "12px 18px" }}>
          {loading && items.length === 0 ? (
            <div style={{ padding: 40, textAlign: "center", color: "var(--c-text-secondary)" }}>
              正在读取批次材料…
            </div>
          ) : items.length === 0 ? (
            <div style={{ padding: 40, textAlign: "center", color: "var(--c-text-secondary)" }}>
              当前提交批次暂无证据文件。请先在案卷库中勾选文件加入此批次。
            </div>
          ) : (
            <table style={{ width: "100%", borderCollapse: "collapse", fontSize: 12 }}>
              <thead>
                <tr style={{ textAlign: "left", color: "var(--c-text-secondary)", borderBottom: "1.5px solid var(--c-border)" }}>
                  <th style={{ padding: "8px 6px", width: 58 }}>调序</th>
                  <th style={{ padding: "8px 6px", width: 92 }}>证据号</th>
                  <th style={{ padding: "8px 6px", width: "26%" }}>证据名称与内容</th>
                  <th style={{ padding: "8px 6px", width: "28%" }}>证明目的</th>
                  <th style={{ padding: "8px 6px", width: 132 }}>来源 / 形式</th>
                  <th style={{ padding: "8px 6px", width: 68 }}>页数</th>
                  <th style={{ padding: "8px 6px", width: 88 }}>起止页码</th>
                  <th style={{ padding: "8px 6px", width: 44, textAlign: "center" }}>移出</th>
                </tr>
              </thead>
              <tbody>
                {items.map((it, idx) => {
                  const d = drafts[it.entryId] ?? {
                    evidenceNo: it.evidenceNo,
                    evidenceContent: it.evidenceContent || it.snapshotName,
                    proofPurpose: it.proofPurpose,
                    sourceLabel: it.sourceLabel || "复印件",
                    pageCount: it.pageCount || 1,
                  };
                  const sourceOptions = SOURCE_LABEL_OPTIONS.includes(
                    d.sourceLabel as (typeof SOURCE_LABEL_OPTIONS)[number]
                  )
                    ? [...SOURCE_LABEL_OPTIONS]
                    : [d.sourceLabel, ...SOURCE_LABEL_OPTIONS];
                  const isDragHover =
                    rowDrag !== null && rowDrag.hoverIdx === idx && rowDrag.fromIdx !== idx;
                  const isDragSource = rowDrag !== null && rowDrag.fromIdx === idx;
                  const showAiPreview = aiPreviewState?.entryId === it.entryId;

                  return (
                    <React.Fragment key={it.entryId}>
                    <tr
                      data-evidence-row-index={idx}
                      style={{
                        borderBottom: showAiPreview ? 0 : "1px solid var(--c-border-light)",
                        verticalAlign: "top",
                        background: isDragHover
                          ? "var(--c-bg-selected)"
                          : isDragSource
                          ? "var(--c-bg-subtle)"
                          : undefined,
                        boxShadow: isDragHover ? "inset 0 2px 0 var(--c-primary)" : undefined,
                      }}
                    >
                      <td style={{ padding: "8px 6px" }}>
                        <div style={{ display: "inline-flex", alignItems: "center", gap: 2 }}>
                          <span
                            role="button"
                            tabIndex={-1}
                            title="拖拽调整证据顺序"
                            onPointerDown={(ev) => {
                              if (ev.button !== 0) return;
                              ev.preventDefault();
                              beginPointerDrag({
                                startX: ev.clientX,
                                startY: ev.clientY,
                                hitAttr: COMPANION_HIT_ATTRS.evidenceRowIndex,
                                onMove: (x, y, target) => {
                                  const parsed = target !== null ? Number(target) : NaN;
                                  setRowDrag({
                                    fromIdx: idx,
                                    title: d.evidenceNo || it.snapshotName,
                                    x,
                                    y,
                                    hoverIdx: Number.isFinite(parsed) ? parsed : null,
                                  });
                                },
                                onCancel: () => setRowDrag(null),
                                onDrop: (target) => {
                                  setRowDrag(null);
                                  if (target === null) return;
                                  const targetIdx = Number(target);
                                  if (!Number.isFinite(targetIdx) || targetIdx === idx) return;
                                  const reordered = reorderArrayItems(items, idx, targetIdx);
                                  void persistOrder(reordered, it.entryId);
                                },
                              });
                            }}
                            style={{
                              cursor: "grab",
                              color: "var(--c-text-secondary)",
                              display: "inline-flex",
                              alignItems: "center",
                              padding: "2px 1px",
                            }}
                          >
                            <GripVertical size={12} />
                          </span>
                          <span className="font-mono-code tabular-nums" style={{ fontSize: 11, color: "var(--c-text-secondary)", minWidth: 16 }}>
                            {idx + 1}
                          </span>
                          <button
                            type="button"
                            className="btn-ghost"
                            style={{ padding: 2 }}
                            disabled={idx === 0}
                            onClick={() => void handleMove(idx, -1)}
                            title="上移"
                          >
                            <ArrowUp size={11} />
                          </button>
                          <button
                            type="button"
                            className="btn-ghost"
                            style={{ padding: 2 }}
                            disabled={idx === items.length - 1}
                            onClick={() => void handleMove(idx, 1)}
                            title="下移"
                          >
                            <ArrowDown size={11} />
                          </button>
                        </div>
                      </td>
                      <td style={{ padding: "8px 6px" }}>
                        <input
                          className="input-token font-mono-code"
                          style={{ width: "100%", padding: "4px 6px", fontSize: 12, fontWeight: 700 }}
                          value={d.evidenceNo}
                          placeholder={`证据${idx + 1}`}
                          onChange={(e) =>
                            setDrafts((prev) => ({
                              ...prev,
                              [it.entryId]: { ...d, evidenceNo: e.target.value },
                            }))
                          }
                          onBlur={() => {
                            if (d.evidenceNo !== it.evidenceNo) {
                              void patchItem(it.entryId, { evidenceNo: d.evidenceNo });
                            }
                          }}
                        />
                      </td>
                      <td style={{ padding: "8px 6px" }}>
                        <textarea
                          className="input-token"
                          rows={2}
                          style={{ width: "100%", padding: "4px 7px", fontSize: 12, resize: "vertical" }}
                          value={d.evidenceContent}
                          onChange={(e) =>
                            setDrafts((prev) => ({
                              ...prev,
                              [it.entryId]: { ...d, evidenceContent: e.target.value },
                            }))
                          }
                          onBlur={() => {
                            if (d.evidenceContent !== it.evidenceContent) {
                              void patchItem(it.entryId, { evidenceContent: d.evidenceContent });
                            }
                          }}
                        />
                        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 6, marginTop: 4, flexWrap: "wrap" }}>
                          <span className="font-mono-code" style={{ fontSize: 10.5, color: "var(--c-text-muted)", wordBreak: "break-all" }}>
                            原件：{it.snapshotName}
                          </span>
                          <button
                            type="button"
                            className="btn-ghost"
                            style={{ fontSize: 10.5, padding: "1px 6px", color: "var(--c-primary)" }}
                            disabled={aiLoadingEntryId === it.entryId}
                            onClick={() => void handleEnrichEvidence(it)}
                          >
                            <Sparkles size={10} className={aiLoadingEntryId === it.entryId ? "icon-spin" : undefined} />
                            {aiLoadingEntryId === it.entryId ? "提炼中…" : "AI 提炼内容与证明目的"}
                          </button>
                        </div>
                      </td>
                      <td style={{ padding: "8px 6px" }}>
                        <textarea
                          className="input-token"
                          rows={2}
                          style={{ width: "100%", padding: "4px 7px", fontSize: 12, resize: "vertical" }}
                          value={d.proofPurpose}
                          placeholder="拟证明的案件事实与法律关系…"
                          onChange={(e) =>
                            setDrafts((prev) => ({
                              ...prev,
                              [it.entryId]: { ...d, proofPurpose: e.target.value },
                            }))
                          }
                          onBlur={() => {
                            if (d.proofPurpose !== it.proofPurpose) {
                              void patchItem(it.entryId, { proofPurpose: d.proofPurpose });
                            }
                          }}
                        />
                      </td>
                      <td style={{ padding: "8px 6px" }}>
                        <CustomSelect
                          compact
                          width="100%"
                          value={d.sourceLabel}
                          onChange={(val) => {
                            setDrafts((prev) => ({
                              ...prev,
                              [it.entryId]: { ...d, sourceLabel: val },
                            }));
                            void patchItem(it.entryId, { sourceLabel: val });
                          }}
                          options={sourceOptions.map((opt) => ({ value: opt, label: opt }))}
                        />
                      </td>
                      <td style={{ padding: "8px 6px" }}>
                        <input
                          type="number"
                          min={1}
                          className="input-token font-mono-code tabular-nums"
                          style={{ width: "100%", padding: "4px 6px", fontSize: 12, textAlign: "center" }}
                          value={d.pageCount}
                          onChange={(e) => {
                            const val = Math.max(1, Number(e.target.value) || 1);
                            setDrafts((prev) => ({
                              ...prev,
                              [it.entryId]: { ...d, pageCount: val },
                            }));
                          }}
                          onBlur={() => {
                            if (d.pageCount !== it.pageCount) {
                              void patchItem(it.entryId, { pageCount: d.pageCount });
                            }
                          }}
                        />
                      </td>
                      <td style={{ padding: "12px 6px" }}>
                        <span className="dl-chip dl-chip--r4 font-mono-code tabular-nums" style={{ fontSize: 11.5 }}>
                          {it.pageRange || "1"}
                        </span>
                      </td>
                      <td style={{ padding: "8px 6px", textAlign: "center" }}>
                        <button
                          type="button"
                          className="btn-ghost"
                          style={{ padding: 4, color: "var(--c-danger)" }}
                          disabled={removingId === it.entryId}
                          title="从当前批次移出"
                          onClick={() => void handleRemoveItem(it.entryId, it.snapshotName)}
                        >
                          <Trash2 size={13} />
                        </button>
                      </td>
                    </tr>
                    {showAiPreview && aiPreviewState && (
                      <tr style={{ borderBottom: "1px solid var(--c-border-light)" }}>
                        <td colSpan={8} style={{ padding: "4px 8px 12px" }}>
                          <AiPreviewFillCard
                            title={`提炼预览 · ${aiPreviewState.snapshotName}`}
                            aiUsed={aiPreviewState.preview.aiUsed}
                            loading={aiLoadingEntryId === it.entryId}
                            chips={[
                              { label: aiPreviewState.preview.stageFolder },
                              { label: aiPreviewState.preview.partyRole, tone: "accent" },
                            ]}
                            fields={[
                              { label: "证据内容", value: aiPreviewState.preview.evidenceContent },
                              { label: "证明目的", value: aiPreviewState.preview.proofPurpose },
                              { label: "来源形式", value: aiPreviewState.preview.sourceLabel },
                              { label: "阶段目录", value: aiPreviewState.preview.stageFolder },
                              { label: "提交方角色", value: aiPreviewState.preview.partyRole },
                            ]}
                            adoptLabel="采纳填入"
                            onAdopt={() => void handleAdoptAiPreview()}
                            onRegenerate={() => void handleEnrichEvidence(it)}
                            onDismiss={() => setAiPreviewState(null)}
                          />
                        </td>
                      </tr>
                    )}
                    </React.Fragment>
                  );
                })}
              </tbody>
            </table>
          )}
        </div>
        {rowDrag && (
          <div
            className="ui-card"
            style={{
              position: "fixed",
              left: rowDrag.x + 12,
              top: rowDrag.y + 12,
              zIndex: 140,
              padding: "5px 10px",
              fontSize: 11.5,
              fontWeight: 600,
              pointerEvents: "none",
              borderColor: "var(--c-primary)",
            }}
          >
            调整顺序：{rowDrag.title}
          </div>
        )}
      </div>
    </div>
  );
};
