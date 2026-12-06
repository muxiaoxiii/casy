import React, { useEffect, useRef, useState } from "react";
import { BookmarkPlus, ListFilter, RotateCcw, Search, Trash2, X } from "lucide-react";
import { useOverlayEscape } from "../lib/keyboard";
import type { WorkspaceSavedView } from "../lib/types";

export interface FilterToken {
  id: string;
  label: string;
  onRemove: () => void;
}

export interface QuickPresetPill {
  id: string;
  label: string;
  active: boolean;
  onClick: () => void;
}

interface Props {
  search: string;
  onSearchChange: (val: string) => void;
  searchPlaceholder?: string;
  quickPresets: QuickPresetPill[];
  savedViews: WorkspaceSavedView[];
  activeSavedViewId: number | null;
  savedViewDirty: boolean;
  onApplySavedView: (v: WorkspaceSavedView) => void;
  onSaveCurrentView: (name: string) => Promise<void>;
  onDeleteSavedView: (id: number) => Promise<void>;
  tokens: FilterToken[];
  onResetAll: () => void;
  popoverContent: React.ReactNode;
  rightAccessory?: React.ReactNode;
}

export const FilterPillBar: React.FC<Props> = ({
  search,
  onSearchChange,
  searchPlaceholder = "筛选标题、案号、承办人…",
  quickPresets,
  savedViews,
  activeSavedViewId,
  savedViewDirty,
  onApplySavedView,
  onSaveCurrentView,
  onDeleteSavedView,
  tokens,
  onResetAll,
  popoverContent,
  rightAccessory,
}) => {
  const [filterPopoverOpen, setFilterPopoverOpen] = useState(false);
  const [savePromptOpen, setSavePromptOpen] = useState(false);
  const [viewName, setViewName] = useState("");
  const [saving, setSaving] = useState(false);
  const popRef = useRef<HTMLDivElement | null>(null);

  useOverlayEscape(filterPopoverOpen, () => setFilterPopoverOpen(false));
  useOverlayEscape(savePromptOpen, () => setSavePromptOpen(false));

  useEffect(() => {
    if (!filterPopoverOpen) return;
    const onDown = (e: MouseEvent) => {
      if (popRef.current && !popRef.current.contains(e.target as Node)) {
        setFilterPopoverOpen(false);
      }
    };
    window.addEventListener("mousedown", onDown);
    return () => window.removeEventListener("mousedown", onDown);
  }, [filterPopoverOpen]);

  const handleSaveView = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!viewName.trim() || saving) return;
    setSaving(true);
    try {
      await onSaveCurrentView(viewName.trim());
      setViewName("");
      setSavePromptOpen(false);
    } finally {
      setSaving(false);
    }
  };

  return (
    <div className="ui-card filter-pill-bar">
      {/* Left: Built-in Presets + Saved Views + Save Trigger */}
      <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap", minWidth: 0 }}>
        {quickPresets.map((p) => (
          <button
            key={p.id}
            type="button"
            className={`saved-view-pill ${p.active ? "is-active" : ""}`}
            onClick={p.onClick}
          >
            {p.label}
          </button>
        ))}

        {savedViews.map((sv) => {
          const active = activeSavedViewId === sv.id;
          return (
            <span key={sv.id} style={{ display: "inline-flex", alignItems: "center", gap: 2 }}>
              <button
                type="button"
                className={`saved-view-pill ${active ? "is-active" : ""}`}
                onClick={() => onApplySavedView(sv)}
                title="应用已保存视图"
              >
                <span>{sv.name}</span>
                {active && savedViewDirty && <span title="条件已调整">*</span>}
              </button>
              <button
                type="button"
                className="btn-ghost"
                style={{ padding: "2px 3px", color: "var(--c-text-secondary)" }}
                title="删除此保存视图"
                onClick={() => void onDeleteSavedView(sv.id)}
              >
                <Trash2 size={11} />
              </button>
            </span>
          );
        })}

        {savePromptOpen ? (
          <form onSubmit={handleSaveView} style={{ display: "inline-flex", alignItems: "center", gap: 4 }}>
            <input
              autoFocus
              className="input-token"
              style={{ width: 130, padding: "3px 8px", fontSize: 11.5 }}
              value={viewName}
              onChange={(e) => setViewName(e.target.value)}
              placeholder="视图名称…"
            />
            <button type="submit" className="btn-primary" style={{ padding: "3px 8px", fontSize: 11.5 }} disabled={saving || !viewName.trim()}>
              保存
            </button>
            <button type="button" className="btn-ghost" style={{ padding: 3 }} onClick={() => setSavePromptOpen(false)}>
              <X size={12} />
            </button>
          </form>
        ) : (
          <button
            type="button"
            className="btn-ghost"
            style={{ fontSize: 11.5, padding: "3px 7px" }}
            onClick={() => setSavePromptOpen(true)}
            title="将当前筛选与视图排版保存为常用视图"
          >
            <BookmarkPlus size={12} /> 存视图
          </button>
        )}
      </div>

      {/* Right: Compact Search + Active Filter Token Chips + Filter Popover + Summary */}
      <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap", flex: "1 1 auto", justifyContent: "flex-end" }}>
        {tokens.map((tok) => (
          <span key={tok.id} className="filter-token-chip">
            <span>{tok.label}</span>
            <button
              type="button"
              onClick={tok.onRemove}
              style={{
                border: 0,
                background: "transparent",
                color: "inherit",
                padding: 0,
                cursor: "pointer",
                display: "grid",
                placeItems: "center",
              }}
              aria-label={`移除筛选 ${tok.label}`}
            >
              <X size={11} />
            </button>
          </span>
        ))}

        <div style={{ position: "relative", minWidth: 165, maxWidth: 230, flex: "0 1 200px" }}>
          <Search
            size={12}
            style={{
              position: "absolute",
              left: 8,
              top: "50%",
              transform: "translateY(-50%)",
              color: "var(--c-text-placeholder)",
            }}
          />
          <input
            className="input-token"
            style={{ width: "100%", padding: "4px 8px 4px 25px", fontSize: 12 }}
            value={search}
            onChange={(e) => onSearchChange(e.target.value)}
            placeholder={searchPlaceholder}
          />
        </div>

        <div ref={popRef} style={{ position: "relative" }}>
          <button
            type="button"
            className={filterPopoverOpen || tokens.length > 0 ? "pill-btn is-active" : "pill-btn"}
            style={{ fontSize: 11.5, padding: "4px 10px" }}
            onClick={() => setFilterPopoverOpen((v) => !v)}
          >
            <ListFilter size={12} /> + 筛选{tokens.length > 0 ? ` (${tokens.length})` : ""}
          </button>
          {filterPopoverOpen && (
            <div
              className="ui-card casy-popover"
              data-state="open"
              style={{
                position: "absolute",
                right: 0,
                top: "calc(100% + 6px)",
                width: "min(480px, 86vw)",
                padding: 14,
                zIndex: 65,
                boxShadow: "var(--c-shadow-pop)",
                display: "flex",
                flexDirection: "column",
                gap: 10,
              }}
            >
              <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                <strong style={{ fontSize: 12.5 }}>组合筛选条件（AND）</strong>
                <div style={{ display: "flex", alignItems: "center", gap: 6 }}>
                  {(tokens.length > 0 || search.trim()) && (
                    <button type="button" className="btn-ghost" style={{ fontSize: 11.5 }} onClick={onResetAll}>
                      <RotateCcw size={11} /> 清空全部
                    </button>
                  )}
                  <button type="button" className="btn-ghost" style={{ padding: 3 }} onClick={() => setFilterPopoverOpen(false)}>
                    <X size={13} />
                  </button>
                </div>
              </div>
              {popoverContent}
            </div>
          )}
        </div>

        {(tokens.length > 0 || search.trim()) && (
          <button
            type="button"
            className="btn-ghost"
            style={{ fontSize: 11.5, color: "var(--c-primary)", padding: "3px 7px" }}
            onClick={onResetAll}
          >
            <RotateCcw size={11} /> 重置
          </button>
        )}

        {rightAccessory}
      </div>
    </div>
  );
};
