import React, { useCallback, useEffect, useMemo, useState } from "react";
import {
  ArrowDown,
  ArrowUp,
  FileDown,
  FileText,
  ListOrdered,
  Sparkles,
  Trash2,
  X,
} from "lucide-react";
import { CustomSelect } from "../../components/ui/Primitives";
import { api } from "../../lib/ipc";
import { useOverlayEscape } from "../../lib/keyboard";
import { useAnimatedPresence } from "../../lib/motion";
import type {
  DossierCollectionSummary,
  EvidenceCollectionItem,
  UpdateCollectionItemInput,
} from "../../lib/types";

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

  const handleMove = async (idx: number, dir: -1 | 1) => {
    if (!collection) return;
    const targetIdx = idx + dir;
    if (targetIdx < 0 || targetIdx >= items.length) return;
    const reordered = [...items];
    const [moved] = reordered.splice(idx, 1);
    reordered.splice(targetIdx, 0, moved);
    setItems(reordered);
    try {
      let latest = reordered;
      for (let i = 0; i < reordered.length; i++) {
        const nextOrder = (i + 1) * 10;
        if (reordered[i].sortOrder !== nextOrder || reordered[i].entryId === moved.entryId) {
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
        aria-label="法院标准化 Word 证据目录编排器"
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
          <div style={{ display: "flex", flexDirection: "column", gap: 3 }}>
            <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
              <FileText size={16} style={{ color: "var(--c-primary)" }} />
              <strong style={{ fontSize: 15 }}>法院标准 Word 证据目录编排器（A4 横版 OOXML）</strong>
              <span className="dl-chip dl-chip--r2">{collection.name}</span>
              {collection.matterCode && <span className="dl-chip">{collection.matterCode}</span>}
              <span className="dl-chip tabular-nums">
                共 {items.length} 组 · 总计 {totalPages} 页
              </span>
            </div>
            <span style={{ fontSize: 11.5, color: "var(--c-text-secondary)" }}>
              页数修改后自动连续推算起止页码（p.1-N）；导出生成的 `.docx` 自动采用标准法院横向表格排版，仿宋/宋体双体。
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
          <div style={{ display: "flex", alignItems: "center", gap: 8, flex: "1 1 320px" }}>
            <span style={{ fontSize: 12, fontWeight: 600, whiteSpace: "nowrap" }}>目录主标题：</span>
            <input
              className="input-token"
              style={{ flex: 1, maxWidth: 380, fontSize: 12.5 }}
              value={customTitle}
              onChange={(e) => setCustomTitle(e.target.value)}
              placeholder="例如：原告证据目录（第一批）"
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
              <ListOrdered size={13} /> {renumbering ? "重排中..." : "一键连编 证据1..N"}
            </button>
            <button
              type="button"
              className="btn-secondary"
              style={{ fontSize: 12 }}
              disabled={exportingHtml || items.length === 0}
              onClick={() => void handleExportHtml()}
            >
              <FileDown size={13} /> 导出 HTML 清册
            </button>
            <button
              type="button"
              className="btn-primary"
              style={{ fontSize: 12 }}
              disabled={exportingDocx || items.length === 0}
              onClick={() => void handleExportDocx()}
            >
              <Sparkles size={13} /> {exportingDocx ? "正在生成 .docx..." : "📄 导出法院 Word (.docx)"}
            </button>
          </div>
        </div>

        {/* Editable Court Directory Table */}
        <div style={{ flex: 1, overflow: "auto", padding: "12px 18px" }}>
          {loading && items.length === 0 ? (
            <div style={{ padding: 40, textAlign: "center", color: "var(--c-text-secondary)" }}>
              正在读取提交批次材料并估算 PDF 页数…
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
                  return (
                    <tr key={it.entryId} style={{ borderBottom: "1px solid var(--c-border-light)", verticalAlign: "top" }}>
                      <td style={{ padding: "8px 6px" }}>
                        <div style={{ display: "inline-flex", alignItems: "center", gap: 2 }}>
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
                        <div className="font-mono-code" style={{ fontSize: 10.5, color: "var(--c-text-muted)", marginTop: 2, wordBreak: "break-all" }}>
                          原件：{it.snapshotName}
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
                          options={SOURCE_LABEL_OPTIONS.map((opt) => ({ value: opt, label: opt }))}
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
                          title="从本批次移出（不删除磁盘原件）"
                          onClick={() => void handleRemoveItem(it.entryId, it.snapshotName)}
                        >
                          <Trash2 size={13} />
                        </button>
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          )}
        </div>
      </div>
    </div>
  );
};
