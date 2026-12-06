import React, { useCallback, useEffect, useMemo, useState } from "react";
import {
  Check,
  ChevronLeft,
  ChevronRight,
  ExternalLink,
  FileText,
  Link2,
  PanelRightClose,
  SlidersHorizontal,
  WifiOff,
  X,
  ZoomIn,
  ZoomOut,
} from "lucide-react";
import { CustomSelect } from "../../components/ui/Primitives";
import { api, toAssetUrl } from "../../lib/ipc";
import { isImeComposing } from "../../lib/keyboard";
import { isNodeClosed } from "../../lib/nodeSemantics";
import type {
  DossierEntry,
  DossierInspectResult,
  NodeDossierLinkItem,
  NodeItem,
} from "../../lib/types";

interface Props {
  entry: DossierEntry;
  inspect: DossierInspectResult | null;
  nodes: NodeItem[];
  onInspectNode?: (nodeCode: string) => void;
  onSavedNote: () => void;
  onError?: (title: string, detail: string) => void;
  onSwitchToMeta?: () => void;
  onCloseSplit: () => void;
}

export const DossierSplitPreview: React.FC<Props> = ({
  entry,
  inspect,
  nodes,
  onInspectNode,
  onSavedNote,
  onError,
  onSwitchToMeta,
  onCloseSplit,
}) => {
  const [pdfPage, setPdfPage] = useState<number>(1);
  const [imgZoom, setImgZoom] = useState<number>(100);
  const [noteDraft, setNoteDraft] = useState<string>(entry.notes || "");
  const [noteSavedFlash, setNoteSavedFlash] = useState(false);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [linkedNodes, setLinkedNodes] = useState<NodeDossierLinkItem[]>([]);
  const [addingNodeCode, setAddingNodeCode] = useState<string>("");

  useEffect(() => {
    setPdfPage(1);
    setImgZoom(100);
    setNoteDraft(entry.notes || "");
    setNoteSavedFlash(false);
    setErrorMsg(null);
  }, [entry.id, entry.notes]);

  const loadLinks = useCallback(async () => {
    try {
      const rows = await api.nodeLinkDossierList(undefined, entry.id);
      setLinkedNodes(rows);
    } catch (err) {
      setLinkedNodes([]);
      setErrorMsg(`加载关联排期节点失败：${String(err)}`);
    }
  }, [entry.id]);

  useEffect(() => {
    void loadLinks();
  }, [loadLinks]);

  const extLower = entry.ext.toLowerCase();
  const isPdf =
    inspect?.previewKind === "pdf" || extLower === "pdf" || extLower === ".pdf";
  const isImage =
    inspect?.previewKind === "image" ||
    [".png", ".jpg", ".jpeg", ".webp", ".gif", ".svg", "png", "jpg", "jpeg", "webp"].includes(
      extLower
    );

  const candidateNodes = useMemo(() => {
    const linkedSet = new Set(linkedNodes.map((l) => l.nodeCode));
    const scoped = entry.matterCode
      ? nodes.filter((n) => n.matterCode === entry.matterCode)
      : nodes;
    return scoped
      .filter((n) => !linkedSet.has(n.nodeCode))
      .sort((a, b) => Number(isNodeClosed(a.status)) - Number(isNodeClosed(b.status)))
      .slice(0, 60);
  }, [nodes, entry.matterCode, linkedNodes]);

  const handleSaveNote = async () => {
    if (noteDraft === (entry.notes || "")) return;
    setErrorMsg(null);
    try {
      await api.dossierUpdate(entry.id, { notes: noteDraft });
      setNoteSavedFlash(true);
      onSavedNote();
      window.setTimeout(() => setNoteSavedFlash(false), 1500);
    } catch (err) {
      const msg = String(err);
      setErrorMsg(`保存批注失败：${msg}`);
      onError?.("保存阅卷批注失败", msg);
    }
  };

  const handleBindNode = async (nodeCode: string) => {
    if (!nodeCode) return;
    setAddingNodeCode("");
    setErrorMsg(null);
    try {
      await api.nodeLinkDossierAdd(nodeCode, entry.id, "依据文书", "");
      await loadLinks();
    } catch (err) {
      const msg = String(err);
      setErrorMsg(`绑定排期节点失败：${msg}`);
      onError?.("绑定排期节点失败", msg);
    }
  };

  const handleUnbindNode = async (nodeCode: string) => {
    setErrorMsg(null);
    try {
      await api.nodeLinkDossierRemove(nodeCode, entry.id);
      await loadLinks();
    } catch (err) {
      const msg = String(err);
      setErrorMsg(`解绑排期节点失败：${msg}`);
      onError?.("解绑排期节点失败", msg);
    }
  };

  const handleOpenExternal = () => {
    setErrorMsg(null);
    void api.openLocalPath(entry.fullPath, false).catch((err) => {
      const msg = String(err);
      setErrorMsg(`打开原件失败：${msg}`);
      onError?.("打开原件失败", msg);
    });
  };

  return (
    <div style={{ display: "flex", flexDirection: "column", height: "100%", overflow: "hidden" }}>
      {/* Preview Toolbar */}
      <div
        style={{
          padding: "8px 12px",
          borderBottom: "1px solid var(--c-border-light)",
          display: "flex",
          justifyContent: "space-between",
          alignItems: "center",
          gap: 8,
          background: "var(--c-bg-subtle)",
          flexWrap: "wrap",
        }}
      >
        <div style={{ display: "flex", alignItems: "center", gap: 6, minWidth: 0 }}>
          {isPdf && entry.pathOnline && (
            <div style={{ display: "inline-flex", alignItems: "center", gap: 4 }}>
              <button
                type="button"
                className="btn-ghost"
                style={{ padding: "2px 5px" }}
                disabled={pdfPage <= 1}
                onClick={() => setPdfPage((p) => Math.max(1, p - 1))}
                title="上一页"
              >
                <ChevronLeft size={13} />
              </button>
              <span style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>第</span>
              <input
                type="number"
                min={1}
                className="input-token font-mono-code tabular-nums"
                style={{ width: 46, padding: "2px 5px", fontSize: 11.5, textAlign: "center" }}
                value={pdfPage}
                onChange={(e) => setPdfPage(Math.max(1, Number(e.target.value) || 1))}
              />
              <span style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>页</span>
              <button
                type="button"
                className="btn-ghost"
                style={{ padding: "2px 5px" }}
                onClick={() => setPdfPage((p) => p + 1)}
                title="下一页"
              >
                <ChevronRight size={13} />
              </button>
            </div>
          )}

          {isImage && entry.pathOnline && (
            <div style={{ display: "inline-flex", alignItems: "center", gap: 3 }}>
              <button
                type="button"
                className="btn-ghost"
                style={{ padding: "2px 5px" }}
                onClick={() => setImgZoom((z) => Math.max(50, z - 25))}
                title="缩小"
              >
                <ZoomOut size={12} />
              </button>
              <span className="font-mono-code tabular-nums" style={{ fontSize: 11, minWidth: 38, textAlign: "center" }}>
                {imgZoom}%
              </span>
              <button
                type="button"
                className="btn-ghost"
                style={{ padding: "2px 5px" }}
                onClick={() => setImgZoom((z) => Math.min(200, z + 25))}
                title="放大"
              >
                <ZoomIn size={12} />
              </button>
            </div>
          )}

          {!isPdf && !isImage && (
            <span style={{ fontSize: 11.5, fontWeight: 600, color: "var(--c-text-secondary)", display: "inline-flex", alignItems: "center", gap: 4 }}>
              <FileText size={12} />{" "}
              {inspect?.previewKind === "text" && extLower
                ? `${extLower.replace(/^\./, "").toUpperCase()} 正文摘录预看`
                : "文档摘录预看"}
            </span>
          )}
        </div>

        <div style={{ display: "flex", alignItems: "center", gap: 4 }}>
          {onSwitchToMeta && (
            <button
              type="button"
              className="btn-ghost"
              style={{ fontSize: 11.5, padding: "3px 7px" }}
              onClick={onSwitchToMeta}
              title="切换编辑编目字段"
            >
              <SlidersHorizontal size={12} /> 编目属性
            </button>
          )}
          <button
            type="button"
            className="btn-secondary"
            style={{ fontSize: 11, padding: "3px 8px" }}
            disabled={!entry.pathOnline}
            onClick={handleOpenExternal}
          >
            <ExternalLink size={11} /> 原件
          </button>
          <button
            type="button"
            className="btn-ghost"
            style={{ padding: "3px 6px" }}
            onClick={onCloseSplit}
            title="退出分屏阅卷"
          >
            <PanelRightClose size={13} />
          </button>
        </div>
      </div>

      {/* Main Split Document Viewport */}
      <div style={{ flex: 1, overflow: "auto", background: "var(--c-bg-page)", minHeight: 240 }}>
        {!entry.pathOnline || inspect?.previewKind === "missing" ? (
          <div style={{ padding: 28, textAlign: "center", display: "flex", flexDirection: "column", alignItems: "center", gap: 8 }}>
            <WifiOff size={22} style={{ color: "var(--c-warning)" }} />
            <div style={{ fontSize: 13, fontWeight: 700, color: "var(--c-text-heading)" }}>
              文件当前处于离线索引状态
            </div>
            <div className="font-mono-code" style={{ fontSize: 11.5, color: "var(--c-text-secondary)", wordBreak: "break-all" }}>
              {entry.fullPath}
            </div>
          </div>
        ) : isPdf ? (
          <iframe
            key={`${entry.id}-${pdfPage}`}
            src={`${toAssetUrl(entry.fullPath)}#page=${pdfPage}&view=FitH`}
            title={entry.originalName}
            style={{ width: "100%", height: "100%", border: 0, minHeight: 360 }}
          />
        ) : isImage ? (
          <div style={{ padding: 12, overflow: "auto", height: "100%" }}>
            <img
              src={toAssetUrl(entry.fullPath)}
              alt={entry.originalName}
              style={{
                width: `${imgZoom}%`,
                maxWidth: imgZoom <= 100 ? "100%" : "none",
                display: "block",
                margin: "0 auto",
                borderRadius: 6,
                border: "1px solid var(--c-border-light)",
              }}
            />
          </div>
        ) : inspect?.previewKind === "text" && inspect.textPreview ? (
          <pre
            className="font-mono-code"
            style={{
              padding: 14,
              margin: 0,
              fontSize: 12,
              lineHeight: 1.55,
              whiteSpace: "pre-wrap",
              wordBreak: "break-word",
              color: "var(--c-text-regular)",
            }}
          >
            {inspect.textPreview}
          </pre>
        ) : inspect?.previewKind === "zip" && inspect.zipEntries.length > 0 ? (
          <div style={{ padding: 12 }}>
            <div style={{ fontSize: 11.5, fontWeight: 700, marginBottom: 6, color: "var(--c-text-secondary)" }}>
              压缩包内部文件清单（共 {inspect.zipEntries.length} 项）
            </div>
            <div className="ui-hairline-list">
              {inspect.zipEntries.slice(0, 80).map((z, idx) => (
                <div key={idx} className="ui-hairline-row" style={{ fontSize: 11.5, padding: "4px 6px" }}>
                  <span className="font-mono-code" style={{ wordBreak: "break-all" }}>{z.name}</span>
                  <span className="tabular-nums" style={{ color: "var(--c-text-secondary)" }}>
                    {z.isDir ? "DIR" : `${Math.max(1, Math.round(z.sizeBytes / 1024))} KB`}
                  </span>
                </div>
              ))}
            </div>
          </div>
        ) : (
          <div style={{ padding: 28, textAlign: "center", display: "flex", flexDirection: "column", alignItems: "center", gap: 10 }}>
            <FileText size={24} style={{ color: "var(--c-primary)" }} />
            <div style={{ fontSize: 13, fontWeight: 600 }}>{entry.originalName}</div>
            <div style={{ fontSize: 12, color: "var(--c-text-secondary)" }}>
              此格式（.{entry.ext || "未知"}）暂不支持浏览器内嵌预览，可调用系统默认应用审阅。
            </div>
            <button
              type="button"
              className="btn-primary"
              style={{ fontSize: 12 }}
              onClick={handleOpenExternal}
            >
              <ExternalLink size={12} /> 用 macOS 预览打开
            </button>
          </div>
        )}
      </div>

      {errorMsg && (
        <div
          style={{
            padding: "6px 12px",
            background: "var(--c-danger-light)",
            color: "var(--c-danger)",
            fontSize: 11.5,
            borderTop: "1px solid var(--c-border-light)",
            display: "flex",
            justifyContent: "space-between",
            alignItems: "center",
            gap: 8,
          }}
        >
          <span>{errorMsg}</span>
          <button
            type="button"
            className="btn-ghost"
            style={{ padding: 2, color: "inherit" }}
            onClick={() => setErrorMsg(null)}
            aria-label="关闭错误提示"
          >
            <X size={12} />
          </button>
        </div>
      )}

      {/* Bottom Compact Notes + Node Linker Strip */}
      <div
        style={{
          padding: "10px 12px",
          borderTop: "1px solid var(--c-border-light)",
          background: "var(--c-bg-card)",
          display: "flex",
          flexDirection: "column",
          gap: 8,
        }}
      >
        {/* Linked Nodes */}
        <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
          <span style={{ fontSize: 11, fontWeight: 700, color: "var(--c-text-secondary)", display: "inline-flex", alignItems: "center", gap: 4 }}>
            <Link2 size={11} /> 关联排期节点：
          </span>
          {linkedNodes.map((lnk) => (
            <span
              key={lnk.nodeCode}
              className="dl-chip dl-chip--r2"
              style={{ fontSize: 11, padding: "1px 6px", display: "inline-flex", alignItems: "center", gap: 4 }}
            >
              <button
                type="button"
                style={{ border: 0, background: "transparent", cursor: "pointer", color: "inherit", padding: 0, fontSize: 11, fontWeight: 700 }}
                onClick={() => onInspectNode?.(lnk.nodeCode)}
                title={`跳转查看节点 ${lnk.nodeCode}`}
              >
                {lnk.nodeCode}
              </button>
              <button
                type="button"
                style={{ border: 0, background: "transparent", cursor: "pointer", color: "inherit", padding: 0, opacity: 0.7 }}
                onClick={() => void handleUnbindNode(lnk.nodeCode)}
                title="解除绑定"
              >
                <X size={10} />
              </button>
            </span>
          ))}
          {candidateNodes.length > 0 && (
            <CustomSelect
              compact
              width={168}
              value={addingNodeCode}
              onChange={(val) => void handleBindNode(val)}
              placeholder="+ 绑定节点…"
              options={[
                { value: "", label: "+ 绑定节点…" },
                ...candidateNodes.map((n) => ({
                  value: n.nodeCode,
                  label: `${n.nodeCode} · ${n.title.slice(0, 14)}`,
                })),
              ]}
            />
          )}
        </div>

        {/* Instant Note Box */}
        <div style={{ display: "flex", flexDirection: "column", gap: 4 }}>
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
            <span style={{ fontSize: 11, fontWeight: 700, color: "var(--c-text-secondary)" }}>
              律师质证 / 阅卷批注（失焦或 ⌘S 自动保存）
            </span>
            {noteSavedFlash && (
              <span style={{ fontSize: 11, color: "var(--c-success)", display: "inline-flex", alignItems: "center", gap: 3 }}>
                <Check size={11} /> 已保存
              </span>
            )}
          </div>
          <textarea
            className="input-token"
            rows={2}
            style={{ width: "100%", fontSize: 12, padding: "5px 8px", resize: "vertical" }}
            placeholder="摘录关键页码、证明要点、原件核对结论…"
            value={noteDraft}
            onChange={(e) => setNoteDraft(e.target.value)}
            onBlur={() => void handleSaveNote()}
            onKeyDown={(e) => {
              if (!isImeComposing(e) && (e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "s") {
                e.preventDefault();
                void handleSaveNote();
              }
            }}
          />
        </div>
      </div>
    </div>
  );
};
