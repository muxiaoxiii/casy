import React from "react";
import { Keyboard, X } from "lucide-react";
import { useOverlayEscape } from "../lib/keyboard";
import { useAnimatedPresence } from "../lib/motion";

interface Props {
  open: boolean;
  onClose: () => void;
}

const SHORTCUT_GROUPS: Array<{
  title: string;
  items: Array<{ keys: string; desc: string }>;
}> = [
  {
    title: "全局导航与速记",
    items: [
      { keys: "⌘ 1 .. 5", desc: "切换今日待办 / 看板排期 / 案件项目 / 案卷证据 / 报告手账" },
      { keys: "⌘ K", desc: "打开全局命令面板（搜案号、节点、证据、切皮肤、发指令）" },
      { keys: "⌘ N", desc: "新建排期任务 / 粘贴邮件正文一键批量拆解" },
      { keys: "⌘ ⇧ N", desc: "打开一屏智能立案 · 四轨程序建档" },
      { keys: "⌘ I", desc: "打开万能大口袋（归档分拣 / 12368 / 随手记）" },
      { keys: "⌘ J", desc: "打开 / 收起右侧 AI 办案副驾" },
      { keys: "⌘ \\", desc: "收起 / 展开左侧导航栏" },
      { keys: "⌘ ,", desc: "打开偏好设置、归档公式与沙盒控制台" },
      { keys: "?", desc: "显示 / 关闭此快捷键指南" },
    ],
  },
  {
    title: "排期台账与抽屉键盘流",
    items: [
      { keys: "J / K", desc: "在排期台账 / 案件列表中上下移动聚焦行" },
      { keys: "Space / Enter", desc: "快速展开当前聚焦节点的详情与文书抽屉" },
      { keys: "X", desc: "勾选 / 取消勾选当前行，触发底部悬浮批处理条" },
      { keys: "S", desc: "在排期台账行上循环/切换节点状态" },
      { keys: "[ / ]", desc: "在节点详情抽屉中切换同案上一项 / 下一项" },
      { keys: "⌘ S", desc: "保存节点详情修改并即时同步" },
      { keys: "Esc", desc: "逐层关闭当前最顶层的抽屉、弹窗或筛选浮层" },
    ],
  },
  {
    title: "甘特图与日历安全操作",
    items: [
      { keys: "拖动条形", desc: "普通任务直接改期；法定绝限/正式日期默认锁定，仅调整内部准备窗口" },
      { keys: "⌥ Option + 拖", desc: "显式解锁并改期法定绝限或正式庭期（支持一键撤销）" },
      { keys: "⌘ + 滚轮", desc: "平滑缩放甘特时间轴颗粒度（4 ~ 48 px/天）" },
    ],
  },
];

export const ShortcutHelpModal: React.FC<Props> = ({ open, onClose }) => {
  const { shouldRender, state } = useAnimatedPresence(open, 160);
  useOverlayEscape(open, onClose);

  if (!shouldRender) return null;

  return (
    <div
      className="casy-backdrop"
      data-state={state}
      onClick={onClose}
      style={{
        position: "fixed",
        inset: 0,
        zIndex: 112,
        background: "var(--c-overlay)",
        display: "flex",
        alignItems: "center",
        justifyContent: "center",
        padding: 20,
      }}
    >
      <div
        className="ui-card casy-dialog"
        data-state={state}
        onClick={(e) => e.stopPropagation()}
        style={{
          width: "min(760px, 94vw)",
          maxHeight: "86vh",
          display: "flex",
          flexDirection: "column",
          overflow: "hidden",
        }}
      >
        <div
          style={{
            padding: "13px 18px",
            borderBottom: "1px solid var(--c-border-light)",
            display: "flex",
            alignItems: "center",
            justifyContent: "space-between",
          }}
        >
          <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
            <Keyboard size={16} style={{ color: "var(--c-primary)" }} />
            <strong style={{ fontSize: 14.5 }}>Casy Next 全键盘流与交互快捷键</strong>
          </div>
          <button type="button" className="btn-ghost" onClick={onClose} aria-label="关闭">
            <X size={15} />
          </button>
        </div>

        <div style={{ padding: 18, overflowY: "auto", display: "flex", flexDirection: "column", gap: 16 }}>
          {SHORTCUT_GROUPS.map((grp) => (
            <div key={grp.title}>
              <div
                style={{
                  fontSize: 11.5,
                  fontWeight: 700,
                  color: "var(--c-primary)",
                  marginBottom: 8,
                  letterSpacing: "0.04em",
                }}
              >
                {grp.title}
              </div>
              <div className="ui-panel-subtle" style={{ padding: "4px 10px" }}>
                {grp.items.map((item, idx) => (
                  <div
                    key={item.keys}
                    style={{
                      display: "flex",
                      alignItems: "center",
                      justifyContent: "space-between",
                      gap: 12,
                      padding: "7px 4px",
                      borderBottom:
                        idx < grp.items.length - 1 ? "1px solid var(--c-border-light)" : "none",
                      fontSize: 12.5,
                    }}
                  >
                    <span style={{ color: "var(--c-text-regular)" }}>{item.desc}</span>
                    <kbd className="kbd-cap" style={{ fontSize: 11, flexShrink: 0 }}>
                      {item.keys}
                    </kbd>
                  </div>
                ))}
              </div>
            </div>
          ))}
        </div>
      </div>
    </div>
  );
};
