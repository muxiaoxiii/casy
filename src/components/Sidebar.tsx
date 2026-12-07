import React from "react";
import {
  BookOpenText,
  Briefcase,
  ChevronLeft,
  ChevronRight,
  FolderOpenDot,
  GanttChartSquare,
  Settings,
  Sun,
} from "lucide-react";
import {
  CASY_THEMES,
  type AppUpdateStatus,
  type EcosystemHealth,
  type ThemeId,
  type UpdateProgressEvent,
  type ViewId,
} from "../lib/types";
import { APP_VERSION } from "../lib/version";
import { BrandSeal } from "./BrandSeal";

interface Props {
  activeView: ViewId;
  onSelectView: (v: ViewId) => void;
  collapsed: boolean;
  onToggleCollapse: () => void;
  theme: ThemeId;
  onChangeTheme: (t: ThemeId) => void;
  health: EcosystemHealth | null;
  sandboxMode?: boolean;
  onOpenSandbox?: () => void;
  urgentCount?: number;
  dossierCount?: number;
  updateStatus?: AppUpdateStatus | null;
  updateProgress?: UpdateProgressEvent | null;
  updateInstalling?: boolean;
  onInstallUpdate?: () => void;
  onOpenUpdateSettings?: () => void;
  onOpenSettings: () => void;
}

const NAV_ITEMS: Array<{
  id: ViewId;
  label: string;
  shortcut: string;
  icon: React.ComponentType<{ size?: number }>;
}> = [
  { id: "today", label: "今日 · 待办", shortcut: "⌘1", icon: Sun },
  { id: "schedule", label: "看板 · 排期", shortcut: "⌘2", icon: GanttChartSquare },
  { id: "cases", label: "案件 · 项目", shortcut: "⌘3", icon: Briefcase },
  { id: "dossier", label: "案卷 · 证据", shortcut: "⌘4", icon: FolderOpenDot },
  { id: "reports", label: "工作汇报", shortcut: "⌘5", icon: BookOpenText },
];

export const Sidebar: React.FC<Props> = ({
  activeView,
  onSelectView,
  collapsed,
  onToggleCollapse,
  theme,
  onChangeTheme,
  health,
  sandboxMode,
  onOpenSandbox,
  urgentCount,
  dossierCount,
  updateStatus,
  updateProgress,
  updateInstalling,
  onInstallUpdate,
  onOpenUpdateSettings,
  onOpenSettings,
}) => {
  const showUpdateBanner = Boolean(
    updateInstalling ||
      (updateStatus?.hasUpdate && updateStatus.latestVersion !== updateStatus.skippedVersion)
  );
  return (
    <aside
      className="paper-grain-surface"
      style={{
        width: collapsed ? 68 : 222,
        flexShrink: 0,
        background: "var(--c-bg-sidebar)",
        borderRight: "1px solid var(--c-border)",
        display: "flex",
        flexDirection: "column",
        overflow: "hidden",
        whiteSpace: "nowrap",
        transition: "width var(--motion-base) var(--ease-out)",
        userSelect: "none",
      }}
    >
      {/* Brand */}
      <div
        style={{
          height: 60,
          padding: collapsed ? "12px" : "12px 14px",
          display: "flex",
          alignItems: "center",
          justifyContent: "space-between",
          borderBottom: "1px solid var(--c-border-light)",
        }}
      >
        <div style={{ display: "flex", alignItems: "center", gap: 10 }}>
          <div
            style={{
              width: 34,
              height: 34,
              borderRadius: 9,
              background: "linear-gradient(145deg, #7B2219 0%, #4E130D 100%)",
              color: "#F8E5BC",
              border: "1px solid rgba(230, 194, 122, 0.45)",
              display: "grid",
              placeItems: "center",
              flexShrink: 0,
              boxShadow: "0 3px 8px rgba(78, 19, 13, 0.28)",
            }}
          >
            <BrandSeal className="w-6 h-6" />
          </div>
          {!collapsed && (
            <div>
              <div
                className="font-serif-sc"
                style={{ fontSize: 19, fontWeight: 700, color: "var(--c-text-heading)", lineHeight: 1.05 }}
              >
                Casy
              </div>
              <div style={{ fontSize: 10, letterSpacing: "0.08em", color: "var(--c-text-secondary)", marginTop: 2 }}>
                RUST · CASY v{APP_VERSION}
              </div>
            </div>
          )}
        </div>
        <button
          type="button"
          className="btn-ghost"
          style={{ padding: 4 }}
          onClick={onToggleCollapse}
          title={collapsed ? "展开侧栏" : "收起侧栏"}
        >
          {collapsed ? <ChevronRight size={14} /> : <ChevronLeft size={14} />}
        </button>
      </div>

        {sandboxMode && !collapsed && (
          <button
            type="button"
            onClick={onOpenSandbox}
            title="当前处于沙盒演练模式，已停用真实库与远端飞书写入"
            style={{
              margin: "8px 10px 0",
              padding: "5px 9px",
              borderRadius: 8,
              border: "1px solid color-mix(in srgb, var(--c-warning) 45%, transparent)",
              background: "var(--c-warning-light)",
              color: "var(--c-warning)",
              fontSize: 11.5,
              fontWeight: 600,
              cursor: "pointer",
              display: "flex",
              alignItems: "center",
              justifyContent: "space-between",
              gap: 6,
            }}
          >
            <span>沙盒演练模式</span>
            <span style={{ fontSize: 10, opacity: 0.85 }}>已隔离</span>
          </button>
        )}

        {showUpdateBanner && !collapsed && (
          <div
            style={{
              margin: "8px 10px 0",
              padding: "7px 9px",
              borderRadius: 8,
              border: "1px solid color-mix(in srgb, var(--c-primary) 42%, transparent)",
              background: "color-mix(in srgb, var(--c-primary) 8%, var(--c-bg-card))",
              display: "flex",
              flexDirection: "column",
              gap: 6,
            }}
          >
            <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 6 }}>
              <span style={{ fontSize: 11.5, fontWeight: 700, color: "var(--c-primary)" }}>
                {updateInstalling ? "正在更新 Casy…" : `发现新版本 v${updateStatus?.latestVersion}`}
              </span>
              {!updateInstalling && (
                <button
                  type="button"
                  className="btn-ghost"
                  style={{ fontSize: 10.5, padding: "1px 4px", color: "var(--c-text-secondary)" }}
                  onClick={onOpenUpdateSettings}
                >
                  详情
                </button>
              )}
            </div>
            {updateInstalling && updateProgress ? (
              <div style={{ display: "flex", flexDirection: "column", gap: 4 }}>
                <div style={{ fontSize: 10.5, color: "var(--c-text-secondary)", overflow: "hidden", textOverflow: "ellipsis" }}>
                  {updateProgress.message}
                </div>
                <div style={{ height: 4, borderRadius: 99, background: "var(--c-border-light)", overflow: "hidden" }}>
                  <div
                    style={{
                      height: "100%",
                      width: `${Math.max(4, Math.min(100, updateProgress.percent))}%`,
                      background: "var(--c-primary)",
                      transition: "width 120ms ease-out",
                    }}
                  />
                </div>
              </div>
            ) : (
              <button
                type="button"
                className="btn-primary"
                style={{ fontSize: 11, padding: "4px 8px", width: "100%", justifyContent: "center" }}
                onClick={updateStatus?.canAutoInstall && onInstallUpdate ? onInstallUpdate : onOpenUpdateSettings}
              >
                {updateStatus?.canAutoInstall ? "一键更新并重启" : "查看更新说明"}
              </button>
            )}
          </div>
        )}

      {/* Navigation */}
      <nav style={{ flex: 1, padding: "12px 10px", display: "flex", flexDirection: "column", gap: 4 }}>
        {!collapsed && (
          <div style={{ fontSize: 10, letterSpacing: "0.1em", color: "var(--c-text-secondary)", padding: "2px 8px 6px", fontWeight: 600 }}>
            法律工作台
          </div>
        )}
        {NAV_ITEMS.map((item) => {
          const Icon = item.icon;
          const active = activeView === item.id;
          const badge =
            item.id === "today" && urgentCount
              ? urgentCount
              : item.id === "dossier" && dossierCount
              ? dossierCount
              : undefined;
          return (
            <button
              key={item.id}
              type="button"
              onClick={() => onSelectView(item.id)}
              title={`${item.label} (${item.shortcut})`}
              style={{
                display: "flex",
                alignItems: "center",
                justifyContent: collapsed ? "center" : "space-between",
                gap: 8,
                padding: collapsed ? "10px 8px" : "9px 11px",
                borderRadius: 9,
                border: 0,
                position: "relative",
                cursor: "pointer",
                background: active ? "var(--c-bg-selected)" : "transparent",
                color: active ? "var(--c-primary)" : "var(--c-text-regular)",
                fontWeight: active ? 600 : 500,
                fontSize: 13.5,
                transition: "background var(--motion-fast) var(--ease-out)",
              }}
            >
              {active && !collapsed && (
                <span
                  style={{
                    position: "absolute",
                    left: 0,
                    width: 3,
                    height: 18,
                    borderRadius: 2,
                    background: "var(--c-primary)",
                  }}
                />
              )}
              <span style={{ display: "flex", alignItems: "center", gap: 9 }}>
                <Icon size={16} />
                {!collapsed && <span>{item.label}</span>}
              </span>
              {!collapsed && typeof badge === "number" && (
                <span
                  className="tabular-nums"
                  style={{
                    fontSize: 11,
                    padding: "1px 6px",
                    borderRadius: 99,
                    background: active ? "var(--c-bg-card)" : "var(--c-bg-subtle)",
                    color: active ? "var(--c-primary)" : "var(--c-text-secondary)",
                    fontWeight: 600,
                  }}
                >
                  {badge}
                </span>
              )}
            </button>
          );
        })}
      </nav>

      {/* Bottom Compact Theme Strip + Preferences Trigger */}
      <div
        style={{
          padding: collapsed ? "10px 8px" : "12px 14px",
          borderTop: "1px solid var(--c-border-light)",
          display: "flex",
          flexDirection: "column",
          gap: 10,
        }}
      >
        {!collapsed ? (
          <>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
              <span style={{ fontSize: 11, fontWeight: 600, color: "var(--c-text-secondary)" }}>皮肤</span>
              <span style={{ fontSize: 11, color: "var(--c-primary)", fontWeight: 600 }}>
                {CASY_THEMES.find((t) => t.id === theme)?.label}
              </span>
            </div>
            <div style={{ display: "flex", justifyContent: "space-between", gap: 5 }}>
              {CASY_THEMES.map((t) => {
                const selected = t.id === theme;
                return (
                  <button
                    key={t.id}
                    type="button"
                    onClick={() => onChangeTheme(t.id)}
                    title={`${t.label} · ${t.subtitle}`}
                    style={{
                      flex: 1,
                      height: 22,
                      borderRadius: 6,
                      background: `linear-gradient(135deg, ${t.swatchBg} 55%, ${t.swatchCard} 100%)`,
                      border: selected ? `2px solid ${t.swatchAccent}` : "1px solid var(--c-border-strong)",
                      display: "flex",
                      alignItems: "center",
                      justifyContent: "center",
                      cursor: "pointer",
                      padding: 0,
                    }}
                  >
                    <span style={{ width: 7, height: 7, borderRadius: "50%", background: t.swatchAccent }} />
                  </button>
                );
              })}
            </div>
            <button
              type="button"
              className="btn-secondary"
              style={{ width: "100%", justifyContent: "space-between", fontSize: 12, padding: "6px 9px" }}
              onClick={onOpenSettings}
              title="皮肤 / 归档公式 / 剧本库 / 12368尾号 / 期限算表 (⌘,)"
            >
              <span style={{ display: "inline-flex", alignItems: "center", gap: 6 }}>
                <Settings size={13} /> 偏好与规则
              </span>
              <span className="kbd-cap">⌘,</span>
            </button>
            <div style={{ display: "flex", gap: 8, flexWrap: "wrap", fontSize: 10.5, color: "var(--c-text-secondary)" }}>
              {[
                { label: "DB", ok: Boolean(health?.sqliteOk), hint: "本地数据库" },
                {
                  label: "Maiia",
                  ok: Boolean(health?.maiiaOk),
                  hint:
                    health?.maiiaRoute === "remote"
                      ? "Maiia 邮件侧车（外网 HTTPS 直连）"
                      : health?.maiiaRoute === "local"
                      ? "Maiia 邮件侧车（本机/内网直连）"
                      : "Maiia 邮件侧车",
                },
                {
                  label: "Myna",
                  ok: Boolean(health?.mynaOk),
                  hint:
                    health?.mynaRoute === "remote"
                      ? "Myna 兼容桥（外网 HTTPS 直连）"
                      : health?.mynaRoute === "local"
                      ? "Myna 兼容桥（本机/内网直连）"
                      : "Myna 兼容桥",
                },
                {
                  label: "AI",
                  ok: Boolean(health?.mimoConfigured),
                  hint: "AI 模型与接口",
                },
                { label: "飞书", ok: Boolean(health?.feishuConfigured), hint: "飞书多维表同步" },
              ].map((s) => (
                <span key={s.label} title={s.hint} style={{ display: "inline-flex", alignItems: "center", gap: 4 }}>
                  <span style={{ width: 6, height: 6, borderRadius: "50%", background: s.ok ? "var(--c-success)" : "var(--c-border-strong)" }} />
                  {s.label}
                </span>
              ))}
            </div>
          </>
        ) : (
          <div style={{ display: "flex", flexDirection: "column", gap: 6, alignItems: "center" }}>
            <button
              type="button"
              className="btn-ghost"
              style={{ padding: 6, position: "relative" }}
              onClick={showUpdateBanner && onOpenUpdateSettings ? onOpenUpdateSettings : onOpenSettings}
              title={showUpdateBanner ? `发现新版本 v${updateStatus?.latestVersion} (点击查看)` : "偏好与规则 (⌘,)"}
            >
              <Settings size={15} />
              {showUpdateBanner && (
                <span
                  style={{
                    position: "absolute",
                    top: 4,
                    right: 4,
                    width: 6,
                    height: 6,
                    borderRadius: "50%",
                    background: "var(--c-primary)",
                  }}
                />
              )}
            </button>
            <button
              type="button"
              onClick={() => {
                const idx = CASY_THEMES.findIndex((t) => t.id === theme);
                onChangeTheme(CASY_THEMES[(idx + 1) % CASY_THEMES.length].id);
              }}
              title="切换皮肤"
              style={{
                width: 28,
                height: 28,
                borderRadius: 8,
                border: "1px solid var(--c-border)",
                background: CASY_THEMES.find((t) => t.id === theme)?.swatchBg,
                display: "grid",
                placeItems: "center",
                cursor: "pointer",
              }}
            >
              <span
                style={{
                  width: 10,
                  height: 10,
                  borderRadius: "50%",
                  background: CASY_THEMES.find((t) => t.id === theme)?.swatchAccent,
                }}
              />
            </button>
          </div>
        )}
      </div>
    </aside>
  );
};
