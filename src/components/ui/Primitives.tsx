import React, { useEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { AlertTriangle, Check, ChevronDown, Hourglass, RefreshCw, Search, SearchX } from "lucide-react";
import { isImeComposing, useOverlayEscape } from "../../lib/keyboard";
import { useAnimatedPresence } from "../../lib/motion";
import { classifyNodeNature, compactWindowBadge } from "../../lib/nodeSemantics";
import type { DayEffortCell, NodeItem } from "../../lib/types";

/* ─── Unified Legal Deadline Channel Badge (R1–R4 + △待核对) ─── */
export const DeadlineChip: React.FC<{
  daysRemaining?: number | null;
  status?: string;
  needsReview?: boolean;
  dateCertainty?: string;
  dueDate?: string;
  windowLabel?: string;
}> = ({ daysRemaining, status, needsReview, dateCertainty, dueDate, windowLabel }) => {
  const closed = status === "已完成" || status === "已取消";
  if (closed) {
    return <span className="dl-chip dl-chip--r4">✓ 已完成</span>;
  }
  if (status === "待通知" || dateCertainty === "待通知") {
    return (
      <span className="dl-chip dl-chip--r3" title={windowLabel || "等待法院或国知局正式通知"}>
        <Hourglass size={10} /> {compactWindowBadge(windowLabel)}
      </span>
    );
  }
  if (needsReview) {
    return (
      <span className="dl-chip dl-chip--review" title="日期或原件待核实">
        △ 待核对{dueDate ? ` · ${dueDate.slice(5)}` : ""}
      </span>
    );
  }
  if (status === "待客户确认") {
    return (
      <span className="dl-chip dl-chip--r3">
        <Hourglass size={10} /> 待客户确认
      </span>
    );
  }
  if (daysRemaining === undefined || daysRemaining === null) {
    return <span className="dl-chip">{windowLabel ? compactWindowBadge(windowLabel) : dateCertainty || "待定"}</span>;
  }
  if (daysRemaining < 0) {
    return <span className="dl-chip dl-chip--r1">▲ 逾期 {Math.abs(daysRemaining)}d</span>;
  }
  if (daysRemaining === 0) {
    return <span className="dl-chip dl-chip--r1">▲ 今天截止</span>;
  }
  if (daysRemaining === 1) {
    return <span className="dl-chip dl-chip--r1">R1 · 明天 (D-1)</span>;
  }
  if (daysRemaining === 2) {
    return <span className="dl-chip dl-chip--r1">R1 · 后天 (D-2)</span>;
  }
  if (daysRemaining <= 3) {
    return <span className="dl-chip dl-chip--r1">R1 · D-{daysRemaining}</span>;
  }
  if (daysRemaining <= 14) {
    return <span className="dl-chip dl-chip--r2">R2 · D-{daysRemaining}</span>;
  }
  return <span className="dl-chip">{daysRemaining} 天后</span>;
};

/* ─── Node Nature Semantic Badge ─── */
export const NodeNatureBadge: React.FC<{ node: NodeItem }> = ({ node }) => {
  const meta = classifyNodeNature(node);
  return <span className={meta.chipClass}>{meta.label}</span>;
};

/* ─── Segmented Tabs ─── */
export interface TabItem<T extends string> {
  id: T;
  label: string;
  count?: number;
}

export function SegmentedTabs<T extends string>({
  items,
  value,
  onChange,
}: {
  items: TabItem<T>[];
  value: T;
  onChange: (id: T) => void;
}) {
  return (
    <div className="seg-tabs" role="tablist">
      {items.map((item) => {
        const active = item.id === value;
        return (
          <button
            key={item.id}
            type="button"
            role="tab"
            aria-selected={active}
            className={`seg-tab ${active ? "is-active" : ""}`}
            onClick={() => onChange(item.id)}
          >
            <span>{item.label}</span>
            {typeof item.count === "number" && (
              <span
                className="tabular-nums"
                style={{
                  fontSize: 11,
                  padding: "0 5px",
                  borderRadius: 99,
                  background: active ? "var(--c-primary-light)" : "transparent",
                  color: active ? "var(--c-primary)" : "var(--c-text-secondary)",
                }}
              >
                {item.count}
              </span>
            )}
          </button>
        );
      })}
    </div>
  );
}

/* ─── Custom Theme-Safe Popover Select (Never Ugly Native OS <select>) ─── */
export interface SelectOption {
  value: string;
  label: string;
  sublabel?: string;
}

export const CustomSelect: React.FC<{
  value: string;
  options: SelectOption[];
  onChange: (val: string) => void;
  placeholder?: string;
  compact?: boolean;
  width?: number | string;
  searchable?: boolean;
  disabled?: boolean;
  ariaLabel?: string;
}> = ({
  value,
  options,
  onChange,
  placeholder = "请选择",
  compact = false,
  width,
  searchable,
  disabled = false,
  ariaLabel,
}) => {
  const [open, setOpen] = useState(false);
  const [highlightIdx, setHighlightIdx] = useState(0);
  const [searchQuery, setSearchQuery] = useState("");
  const [coords, setCoords] = useState<{
    top?: number;
    bottom?: number;
    left: number;
    minWidth: number;
    maxWidth: number;
    maxHeight: number;
    flipUp: boolean;
  } | null>(null);
  const rootRef = useRef<HTMLDivElement | null>(null);
  const triggerRef = useRef<HTMLButtonElement | null>(null);
  const portalRef = useRef<HTMLDivElement | null>(null);
  const listRef = useRef<HTMLDivElement | null>(null);
  const searchInputRef = useRef<HTMLInputElement | null>(null);
  const { shouldRender, state } = useAnimatedPresence(open, 130);

  const isSearchable = searchable ?? options.length >= 12;

  const filteredOptions = useMemo(() => {
    const q = searchQuery.trim().toLowerCase();
    if (!isSearchable || !q) return options;
    return options.filter(
      (o) =>
        o.label.toLowerCase().includes(q) ||
        (o.sublabel && o.sublabel.toLowerCase().includes(q)) ||
        o.value.toLowerCase().includes(q)
    );
  }, [options, isSearchable, searchQuery]);

  useOverlayEscape(open, () => {
    setOpen(false);
    triggerRef.current?.focus();
  });

  useEffect(() => {
    if (!open) {
      setSearchQuery("");
      return;
    }
    const updatePosition = () => {
      const el = triggerRef.current;
      if (!el) return;
      const rect = el.getBoundingClientRect();
      const spaceBelow = window.innerHeight - rect.bottom;
      const spaceAbove = rect.top;
      const flipUp = spaceBelow < 280 && spaceAbove > spaceBelow;
      const maxWidth = Math.min(Math.max(320, rect.width), Math.max(160, window.innerWidth - 16));
      const minWidth = Math.min(rect.width, maxWidth);
      const clampedLeft = Math.max(8, Math.min(rect.left, window.innerWidth - minWidth - 8));
      const availH = flipUp ? spaceAbove - 10 : spaceBelow - 10;
      const maxHeight = Math.max(140, Math.min(280, availH));
      setCoords({
        top: flipUp ? undefined : rect.bottom + 4,
        bottom: flipUp ? window.innerHeight - rect.top + 4 : undefined,
        left: clampedLeft,
        minWidth,
        maxWidth,
        maxHeight,
        flipUp,
      });
    };
    updatePosition();
    window.addEventListener("resize", updatePosition);
    window.addEventListener("scroll", updatePosition, true);
    return () => {
      window.removeEventListener("resize", updatePosition);
      window.removeEventListener("scroll", updatePosition, true);
    };
  }, [open]);

  useEffect(() => {
    if (!open) return;
    if (searchQuery.trim()) {
      setHighlightIdx(0);
    } else {
      const idx = Math.max(0, filteredOptions.findIndex((o) => o.value === value));
      setHighlightIdx(idx);
    }
  }, [open, filteredOptions, value, searchQuery]);

  useEffect(() => {
    if (!open || !isSearchable) return;
    const raf = window.requestAnimationFrame(() => {
      searchInputRef.current?.focus();
    });
    return () => window.cancelAnimationFrame(raf);
  }, [open, isSearchable]);

  useEffect(() => {
    if (!open) return;
    const onDocClick = (e: MouseEvent) => {
      const target = e.target as Node;
      if (
        rootRef.current &&
        !rootRef.current.contains(target) &&
        (!portalRef.current || !portalRef.current.contains(target))
      ) {
        setOpen(false);
      }
    };
    window.addEventListener("mousedown", onDocClick);
    return () => window.removeEventListener("mousedown", onDocClick);
  }, [open]);

  const current = options.find((o) => o.value === value);

  const scrollOptionIntoView = (idx: number) => {
    const btn = listRef.current?.children[idx] as HTMLElement | undefined;
    btn?.scrollIntoView({ block: "nearest" });
  };

  const handleNavKeyDown = (e: React.KeyboardEvent, fromSearch = false) => {
    if (isImeComposing(e)) return;
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      if (!open) {
        setOpen(true);
        return;
      }
      if (filteredOptions.length === 0) return;
      setHighlightIdx((prev) => {
        const next =
          e.key === "ArrowDown"
            ? (prev + 1) % filteredOptions.length
            : (prev - 1 + filteredOptions.length) % filteredOptions.length;
        scrollOptionIntoView(next);
        return next;
      });
    } else if (e.key === "Home" && open && filteredOptions.length > 0) {
      e.preventDefault();
      setHighlightIdx(0);
      scrollOptionIntoView(0);
    } else if (e.key === "End" && open && filteredOptions.length > 0) {
      e.preventDefault();
      const last = filteredOptions.length - 1;
      setHighlightIdx(last);
      scrollOptionIntoView(last);
    } else if (e.key === "Enter" && open) {
      e.preventDefault();
      const opt = filteredOptions[highlightIdx];
      if (opt) {
        onChange(opt.value);
        setOpen(false);
        triggerRef.current?.focus();
      }
    } else if (!fromSearch && (e.key === " " || e.key === "Enter") && !open) {
      e.preventDefault();
      setOpen(true);
    }
  };

  const listMaxHeight = isSearchable && coords ? Math.max(110, coords.maxHeight - 42) : coords?.maxHeight ?? 280;

  return (
    <div ref={rootRef} style={{ position: "relative", width: width ?? "auto", display: "inline-block" }}>
      <button
        ref={triggerRef}
        type="button"
        className="btn-secondary"
        aria-label={ariaLabel}
        aria-expanded={open}
        aria-haspopup="listbox"
        disabled={disabled}
        onClick={() => !disabled && setOpen((v) => !v)}
        onKeyDown={(e) => {
          if (isImeComposing(e)) return;
          handleNavKeyDown(e, false);
        }}
        style={{
          width: "100%",
          justifyContent: "space-between",
          padding: compact ? "4px 9px" : "6px 11px",
          fontSize: compact ? 12 : 12.5,
          opacity: disabled ? 0.55 : 1,
        }}
      >
        <span style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
          {current?.label || placeholder}
        </span>
        <ChevronDown
          size={13}
          className="casy-chevron"
          data-open={open ? "true" : "false"}
          style={{ opacity: 0.7, flexShrink: 0 }}
        />
      </button>

      {shouldRender &&
        coords &&
        typeof document !== "undefined" &&
        createPortal(
          <div
            ref={portalRef}
            className="casy-popover"
            data-state={state}
            style={{
              position: "fixed",
              top: coords.top,
              bottom: coords.bottom,
              left: coords.left,
              minWidth: coords.minWidth,
              maxWidth: coords.maxWidth,
              zIndex: 145,
              background: "var(--c-bg-elevated)",
              border: "1px solid var(--c-border-strong)",
              borderRadius: 10,
              boxShadow: "var(--c-shadow-pop)",
              padding: 4,
              pointerEvents: open ? "auto" : "none",
              transformOrigin: coords.flipUp ? "bottom left" : "top left",
            }}
          >
            {isSearchable && (
              <div
                style={{
                  position: "relative",
                  padding: "2px 2px 6px",
                  borderBottom: "1px solid var(--c-border-light)",
                  marginBottom: 4,
                }}
              >
                <Search
                  size={12}
                  style={{
                    position: "absolute",
                    left: 9,
                    top: 10,
                    color: "var(--c-text-placeholder)",
                    pointerEvents: "none",
                  }}
                />
                <input
                  ref={searchInputRef}
                  type="text"
                  className="input-token"
                  value={searchQuery}
                  onChange={(e) => setSearchQuery(e.target.value)}
                  onKeyDown={(e) => {
                    if (isImeComposing(e)) return;
                    handleNavKeyDown(e, true);
                  }}
                  placeholder="输入关键词筛选…"
                  style={{
                    width: "100%",
                    padding: "4px 8px 4px 25px",
                    fontSize: 12,
                  }}
                />
              </div>
            )}
            <div
              ref={listRef}
              role="listbox"
              style={{
                maxHeight: listMaxHeight,
                overflowY: "auto",
              }}
            >
              {filteredOptions.length === 0 ? (
                <div style={{ padding: "10px 8px", fontSize: 12, color: "var(--c-text-secondary)", textAlign: "center" }}>
                  无匹配选项
                </div>
              ) : (
                filteredOptions.map((opt, idx) => {
                  const selected = opt.value === value;
                  const highlighted = idx === highlightIdx;
                  return (
                    <button
                      key={opt.value}
                      type="button"
                      role="option"
                      aria-selected={selected}
                      onMouseEnter={() => setHighlightIdx(idx)}
                      onClick={() => {
                        onChange(opt.value);
                        setOpen(false);
                        triggerRef.current?.focus();
                      }}
                      style={{
                        width: "100%",
                        textAlign: "left",
                        border: 0,
                        borderRadius: 7,
                        padding: "6px 9px",
                        cursor: "pointer",
                        background: selected
                          ? "var(--c-bg-selected)"
                          : highlighted
                          ? "var(--c-bg-hover)"
                          : "transparent",
                        color: selected ? "var(--c-primary)" : "var(--c-text)",
                        fontSize: 12.5,
                        display: "flex",
                        alignItems: "center",
                        justifyContent: "space-between",
                        gap: 8,
                      }}
                    >
                      <span style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                        {opt.label}
                        {opt.sublabel && (
                          <span style={{ fontSize: 11, color: "var(--c-text-secondary)", marginLeft: 6 }}>
                            {opt.sublabel}
                          </span>
                        )}
                      </span>
                      {selected && <Check size={13} style={{ flexShrink: 0 }} />}
                    </button>
                  );
                })
              )}
            </div>
          </div>,
          document.body
        )}
    </div>
  );
};

/* ─── Unified 4-State Handler (Loading / Error / Empty / Filtered Empty) ─── */
export const DataState: React.FC<{
  loading?: boolean;
  error?: string | null;
  empty?: boolean;
  filtered?: boolean;
  emptyTitle?: string;
  emptyHint?: string;
  onRetry?: () => void;
  onResetFilter?: () => void;
  children: React.ReactNode;
}> = ({
  loading,
  error,
  empty,
  filtered,
  emptyTitle = "暂无记录",
  emptyHint,
  onRetry,
  onResetFilter,
  children,
}) => {
  if (error) {
    return (
      <div
        className="ui-card"
        style={{
          padding: 20,
          borderColor: "var(--c-danger)",
          background: "var(--c-danger-light)",
          display: "flex",
          justifyContent: "space-between",
          alignItems: "center",
          gap: 12,
        }}
      >
        <div style={{ display: "flex", alignItems: "center", gap: 10, color: "var(--c-danger)", fontSize: 13 }}>
          <AlertTriangle size={16} />
          <span>读取数据失败：{error}</span>
        </div>
        {onRetry && (
          <button type="button" className="btn-secondary" onClick={onRetry}>
            <RefreshCw size={13} /> 重试
          </button>
        )}
      </div>
    );
  }
  if (loading) {
    return (
      <div className="ui-card" style={{ padding: 24, display: "flex", flexDirection: "column", gap: 10 }}>
        {[1, 2, 3].map((i) => (
          <div
            key={i}
            style={{
              height: 18,
              borderRadius: 6,
              background: "var(--c-bg-subtle)",
              width: i === 2 ? "76%" : i === 3 ? "54%" : "92%",
            }}
          />
        ))}
      </div>
    );
  }
  if (empty) {
    return (
      <div className="ui-card" style={{ padding: 28, textAlign: "center" }}>
        <div style={{ display: "inline-flex", color: "var(--c-text-secondary)", marginBottom: 6 }}>
          <SearchX size={20} />
        </div>
        <div style={{ fontSize: 13.5, fontWeight: 600, color: "var(--c-text-heading)" }}>
          {filtered ? "当前筛选条件下无匹配项" : emptyTitle}
        </div>
        {emptyHint && (
          <div style={{ fontSize: 12, color: "var(--c-text-secondary)", marginTop: 4 }}>{emptyHint}</div>
        )}
        {filtered && onResetFilter && (
          <button type="button" className="btn-secondary" style={{ marginTop: 12 }} onClick={onResetFilter}>
            清除筛选条件
          </button>
        )}
      </div>
    );
  }
  return <>{children}</>;
};

/* ─── 28-Day Effort Footprint Strip ─── */
export const EffortFootprint: React.FC<{ cells: DayEffortCell[] }> = ({ cells }) => {
  const colors = [
    "var(--c-heat-0)",
    "var(--c-heat-1)",
    "var(--c-heat-2)",
    "var(--c-heat-3)",
    "var(--c-heat-4)",
  ];
  const totalFocus = cells.reduce((acc, c) => acc + c.focusMinutes, 0);
  const activeDays = cells.filter((c) => c.scoreLevel > 0).length;

  return (
    <div style={{ display: "flex", alignItems: "center", gap: 10 }} title="近 28 天办结、专注与文书沉淀足迹">
      <div style={{ display: "flex", gap: 3 }}>
        {cells.map((c) => (
          <span
            key={c.date}
            title={`${c.date} · 办结 ${c.nodesDone} · 专注 ${c.focusMinutes}m · 动态 ${c.eventsCount} · 归档 ${c.filesCount}`}
            style={{
              width: 9,
              height: 18,
              borderRadius: 2.5,
              background: colors[Math.max(0, Math.min(4, c.scoreLevel))],
              display: "inline-block",
              transition: "transform var(--motion-fast) var(--ease-out)",
            }}
          />
        ))}
      </div>
      <span className="tabular-nums" style={{ fontSize: 11.5, color: "var(--c-text-secondary)", whiteSpace: "nowrap" }}>
        近4周活跃 {activeDays}/28 天{totalFocus > 0 ? ` · 专注 ${totalFocus}m` : ""}
      </span>
    </div>
  );
};

/* ─── Linear-Style Issue Status Vector Glyph ─── */
export const LinearStatusGlyph: React.FC<{ status: string; size?: number }> = ({
  status,
  size = 14,
}) => {
  if (status === "已完成") {
    return (
      <svg width={size} height={size} viewBox="0 0 16 16" aria-label="已完成" style={{ flexShrink: 0 }}>
        <circle cx="8" cy="8" r="6.5" fill="var(--c-success)" />
        <path d="M5 8.2L7 10.2L11 6" fill="none" stroke="var(--c-on-solid)" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round" />
      </svg>
    );
  }
  if (status === "已取消") {
    return (
      <svg width={size} height={size} viewBox="0 0 16 16" aria-label="已取消" style={{ flexShrink: 0 }}>
        <circle cx="8" cy="8" r="6" fill="none" stroke="var(--c-text-muted)" strokeWidth="1.4" />
        <line x1="5" y1="11" x2="11" y2="5" stroke="var(--c-text-muted)" strokeWidth="1.4" strokeLinecap="round" />
      </svg>
    );
  }
  if (status === "进行中" || status === "待召开") {
    return (
      <svg width={size} height={size} viewBox="0 0 16 16" aria-label={status} style={{ flexShrink: 0 }}>
        <circle cx="8" cy="8" r="6" fill="none" stroke="var(--c-primary)" strokeWidth="1.5" />
        <path d="M8 2 A6 6 0 0 1 14 8 L8 8 Z" fill="var(--c-primary)" />
      </svg>
    );
  }
  if (status === "待客户确认" || status === "待核验") {
    return (
      <svg width={size} height={size} viewBox="0 0 16 16" aria-label={status} style={{ flexShrink: 0 }}>
        <circle cx="8" cy="8" r="6" fill="none" stroke="var(--c-warning)" strokeWidth="1.5" />
        <circle cx="8" cy="8" r="2.4" fill="var(--c-warning)" />
      </svg>
    );
  }
  if (status === "待通知") {
    return (
      <svg width={size} height={size} viewBox="0 0 16 16" aria-label="待通知" style={{ flexShrink: 0 }}>
        <circle cx="8" cy="8" r="6" fill="none" stroke="var(--c-waiting)" strokeWidth="1.4" strokeDasharray="2.2 2" />
      </svg>
    );
  }
  return (
    <svg width={size} height={size} viewBox="0 0 16 16" aria-label={status || "未开始"} style={{ flexShrink: 0 }}>
      <circle cx="8" cy="8" r="6" fill="none" stroke="var(--c-text-secondary)" strokeWidth="1.4" strokeDasharray="2.4 1.6" />
    </svg>
  );
};

/* ─── Linear-Style Priority Signal Bars ─── */
export const LinearPriorityBars: React.FC<{ node: NodeItem; size?: number }> = ({
  node,
  size = 13,
}) => {
  const closed = node.status === "已完成" || node.status === "已取消";
  const waiting = node.status === "待通知" || node.dateCertainty === "待通知";
  const d = node.daysRemaining;

  if (closed || waiting) {
    return (
      <svg width={size} height={size} viewBox="0 0 14 14" aria-label={waiting ? "静默待通知" : "已结束"} style={{ flexShrink: 0, opacity: 0.55 }}>
        <line x1="2.5" y1="7" x2="11.5" y2="7" stroke="var(--c-text-secondary)" strokeWidth="1.6" strokeLinecap="round" />
      </svg>
    );
  }

  if (node.isOverdue || (d !== null && d !== undefined && d <= 3)) {
    return (
      <svg width={size} height={size} viewBox="0 0 14 14" aria-label="紧急优先" style={{ flexShrink: 0 }}>
        <rect x="1" y="1" width="12" height="12" rx="3" fill="var(--c-danger)" />
        <path d="M7 3.6V7.7M7 10.1V10.4" stroke="var(--c-on-solid)" strokeWidth="1.7" strokeLinecap="round" />
      </svg>
    );
  }

  const level =
    node.dateCertainty === "正式日期" || (d !== null && d !== undefined && d <= 7)
      ? 3
      : (d !== null && d !== undefined && d <= 14) || node.status === "待客户确认"
      ? 2
      : 1;
  const activeColor = level === 3 ? "var(--c-danger)" : level === 2 ? "var(--c-primary)" : "var(--c-text-secondary)";
  const mutedColor = "var(--c-border-strong)";

  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 14 14"
      aria-label={`优先级 P${4 - level}`}
      style={{ flexShrink: 0 }}
    >
      <rect x="1.5" y="8" width="2.5" height="4.5" rx="0.8" fill={level >= 1 ? activeColor : mutedColor} />
      <rect x="5.7" y="5.2" width="2.5" height="7.3" rx="0.8" fill={level >= 2 ? activeColor : mutedColor} />
      <rect x="9.9" y="2.2" width="2.5" height="10.3" rx="0.8" fill={level >= 3 ? activeColor : mutedColor} />
    </svg>
  );
};

/* ─── Linear Project Progress Ring ─── */
export const ProjectProgressRing: React.FC<{ pct: number; size?: number }> = ({
  pct,
  size = 16,
}) => {
  const clamped = Math.max(0, Math.min(100, pct));
  const r = 6;
  const c = 2 * Math.PI * r;
  const offset = c - (clamped / 100) * c;
  const strokeColor = clamped >= 100 ? "var(--c-success)" : "var(--c-primary)";
  return (
    <svg width={size} height={size} viewBox="0 0 16 16" aria-label={`进度 ${clamped}%`} style={{ flexShrink: 0, transform: "rotate(-90deg)" }}>
      <circle cx="8" cy="8" r={r} fill="none" stroke="var(--c-border)" strokeWidth="2.2" />
      {clamped > 0 && (
        <circle
          cx="8"
          cy="8"
          r={r}
          fill="none"
          stroke={strokeColor}
          strokeWidth="2.2"
          strokeDasharray={c}
          strokeDashoffset={offset}
          strokeLinecap="round"
        />
      )}
    </svg>
  );
};
