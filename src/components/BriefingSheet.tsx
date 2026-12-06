import React from "react";
import { BRIEFING_STYLE_MAP, COLLECTIBLE_COPY } from "../lib/briefingStyles";
import { formatShortCaseName } from "../lib/nodeSemantics";
import type { Matter, PersonalBriefPayload } from "../lib/types";
import { BRIEFING_THEMES_CSS } from "../styles/briefingThemes";
import { getOverflowItemCount, splitVisibleBriefSections } from "../views/reports/reportHelpers";

export const BriefingIllustration: React.FC<{ variant: string; className?: string }> = ({
  variant,
  className = "collectible-art",
}) => {
  if (!["magic-prophet", "herbarium", "lunar-log", "airmail"].includes(variant)) {
    return null;
  }
  return (
    <svg
      className={className}
      viewBox="0 0 320 200"
      fill="none"
      xmlns="http://www.w3.org/2000/svg"
      aria-hidden="true"
    >
      {variant === "magic-prophet" && (
        <g stroke="currentColor">
          <ellipse cx="160" cy="96" rx="85" ry="82" strokeWidth="0.7" />
          <ellipse cx="160" cy="96" rx="79" ry="76" strokeDasharray="1 4" />
          <path
            d="M85 168h150M103 173h114M115 158c-14-32-13-74 0-114l24 18q21-9 42 0l24-18c14 43 12 83-1 114l-44 13z"
            strokeWidth="2"
          />
          <path d="M116 55l22 25M204 55l-22 25M117 109q-13 28 11 47M203 109q13 28-11 47M145 120l15 15 15-15M150 139l10 9 10-9M148 153l12 9 12-9M138 165v10m7-10v10m30-10v10m7-10v10" />
          <circle cx="137" cy="96" r="23" strokeWidth="2" />
          <circle cx="183" cy="96" r="23" strokeWidth="2" />
          <circle cx="137" cy="96" r="16" />
          <circle cx="183" cy="96" r="16" />
          <ellipse cx="137" cy="96" rx="5" ry="10" fill="currentColor" />
          <ellipse cx="183" cy="96" rx="5" ry="10" fill="currentColor" />
          <path d="M154 113l6 12 6-12z" fill="currentColor" />
          {[0, 7, 14, 21].map((offset) => (
            <path
              key={offset}
              d={`M${117 + offset / 3} ${120 + offset}l8 9M${203 - offset / 3} ${120 + offset}l-8 9`}
            />
          ))}
          <path d="M52 73v18m-9-9h18M256 108v14m-7-7h14M228 32l3 7 7 3-7 3-3 7-3-7-7-3 7-3zM78 133l2 5 5 2-5 2-2 5-2-5-5-2 5-2z" />
          <path d="M25 181h270M32 185h256" strokeWidth="0.6" />
        </g>
      )}
      {variant === "herbarium" && (
        <g stroke="currentColor" strokeWidth="1.3">
          <path d="M144 185Q166 112 183 24M158 132q-40-18-54-65 43 11 54 65ZM170 94q36-7 56-40-40-1-56 40ZM178 59q-29-13-33-42 29 8 33 42ZM150 161q35 1 62-26-43-12-62 26Z" />
          <path d="M112 78l42 47m25-38 37-24m-62-33 22 23m-18 104 43-17M126 180h71" strokeWidth="0.6" />
          <path d="M76 39h23M87 28v23M241 150h14m-7-7v14" strokeWidth="0.6" />
          <rect
            x="135"
            y="158"
            width="37"
            height="13"
            fill="currentColor"
            opacity="0.16"
            transform="rotate(-16 135 158)"
          />
        </g>
      )}
      {variant === "lunar-log" && (
        <g stroke="currentColor">
          <circle cx="160" cy="98" r="67" fill="currentColor" fillOpacity="0.08" />
          <path d="M180 35c-45 36-45 91 0 126" strokeWidth="0.6" />
          <ellipse
            cx="160"
            cy="98"
            rx="132"
            ry="32"
            transform="rotate(-23 160 98)"
            strokeWidth="0.6"
          />
          <circle cx="135" cy="76" r="13" />
          <circle cx="177" cy="126" r="17" />
          <circle cx="185" cy="65" r="7" />
          <circle cx="128" cy="116" r="6" />
          <circle cx="135" cy="76" r="9" strokeDasharray="1 3" />
          <circle cx="177" cy="126" r="12" strokeDasharray="2 3" />
          <path d="M41 43h14m-7-7v14M255 150h18m-9-9v18M156 14v9m0 151v9M75 98h9m153 0h9" />
          <circle cx="274" cy="53" r="3" fill="currentColor" />
          <circle cx="76" cy="155" r="1" fill="currentColor" />
        </g>
      )}
      {variant === "airmail" && (
        <g stroke="currentColor">
          <path d="M178 24h106v139H178z" strokeWidth="6" strokeDasharray="3 5" />
          <path d="M188 34h86v119h-86zM188 128l29-41 18 22 13-17 26 36M197 139h67" />
          <circle cx="249" cy="63" r="13" />
          <circle cx="131" cy="115" r="48" />
          <circle cx="131" cy="115" r="41" strokeDasharray="2 3" />
          <path d="M92 105h78m-78 21h78M105 116h53M29 91q20-10 40 0m-40 12q20-10 40 0m-40 12q20-10 40 0m-40 12q20-10 40 0" />
        </g>
      )}
    </svg>
  );
};

interface BriefingSheetCustomBlock {
  id: string;
  title: string;
  subtitle?: string;
  body: string;
}

interface BriefingSheetProps {
  sheetRef?: React.RefObject<HTMLElement | null>;
  payload: PersonalBriefPayload;
  styleId: string;
  matters: Matter[];
  polishedNarrative?: string;
  hiddenBlocks?: string[];
  customBlocks?: BriefingSheetCustomBlock[];
}

export const BriefingSheet: React.FC<BriefingSheetProps> = ({
  sheetRef,
  payload,
  styleId,
  matters,
  polishedNarrative,
  hiddenBlocks,
  customBlocks,
}) => {
  const hiddenSet = new Set(hiddenBlocks ?? []);
  const isBlockVisible = (id: string) => !hiddenSet.has(id);
  const meta = BRIEFING_STYLE_MAP[styleId] ?? BRIEFING_STYLE_MAP.gazette;
  const collectible = COLLECTIBLE_COPY[styleId];
  const matterByCode = new Map(matters.map((m) => [m.matterCode, m]));

  const kindMeta = {
    morning: { tag: "MORNING PLAN", cn: "每日晨报 · 今日规划" },
    evening: { tag: "EVENING SUMMARY", cn: "每日晚报 · 总结与明日待办" },
    todo: { tag: "TODO CHECKLIST", cn: "办案待办行动专报" },
    weekly: { tag: "WEEKLY REVIEW", cn: "每周办案复盘" },
  }[payload.kind as "morning" | "evening" | "todo" | "weekly"] ?? {
    tag: "CASY BRIEF",
    cn: "个人办案手账",
  };

  const reportCode = `CASY-${payload.kind.toUpperCase()}-${payload.date.replace(/-/g, "")}`;
  const sealSrc =
    meta.seal === "gold"
      ? "/assets/wax-seal-antique-gold.png"
      : "/assets/wax-seal-oxblood.png";

  const focusItem =
    payload.kind === "evening"
      ? payload.tomorrowPreview[0] ?? payload.completedToday[0] ?? null
      : payload.sections.flatMap((s) => s.items)[0] ?? null;

  const focusCase = focusItem
    ? (() => {
        const m = matterByCode.get(focusItem.matterCode);
        return m ? formatShortCaseName(m) : `${focusItem.clientGroup} · ${focusItem.matterCode}`;
      })()
    : "今日无单点阻塞";

  const visibleSections = payload.sections.filter((s) => !hiddenSet.has(`section:${s.key}`));
  const { leftSection, rightSection, extraSections } = splitVisibleBriefSections(visibleSections);

  const showTodoChecklist = payload.kind === "todo" || payload.kind === "morning" || payload.kind === "evening";

  return (
    <>
      <style>{BRIEFING_THEMES_CSS}</style>
      <article
        ref={sheetRef}
        className={`report-sheet style-${meta.id}`}
        data-style={meta.id}
        data-family={meta.family}
        style={
          {
            "--paper-texture": "url(/assets/paper-fiber-warm.png)",
          } as React.CSSProperties
        }
      >
        <div className="material-rule material-rule-top" aria-hidden="true" />
        <div className="report-corner report-corner-a" aria-hidden="true" />
        <div className="report-corner report-corner-b" aria-hidden="true" />
        <div className="skin-ornaments" aria-hidden="true">
          <span className="ornament-medallion">C</span>
          <span className="ornament-route">{kindMeta.tag}</span>
          <span className="ornament-serial">{reportCode}</span>
          <span className="ornament-pin ornament-pin-a" />
          <span className="ornament-pin ornament-pin-b" />
        </div>

        <header className="report-header">
          <div className="brand-lockup">
            <span className="brand-mark">C</span>
            <span className="brand-copy">
              <strong>CASY</strong>
              <small>CASE INTELLIGENCE</small>
            </span>
          </div>
          <div className="report-index">
            <span>{kindMeta.tag}</span>
            <strong>{reportCode}</strong>
          </div>
        </header>

        <div className="title-block">
          <p className="style-kicker">
            {collectible?.kicker || `${meta.name} / ${meta.label}`}
          </p>
          {collectible ? (
            <>
              <p className="collectible-edition">{collectible.edition}</p>
              <h1>{collectible.heading}</h1>
              <div className="collectible-frontispiece">
                {meta.id !== "receipt" && (
                  <BriefingIllustration variant={meta.id} className="collectible-art" />
                )}
                <div className="collectible-caption">
                  <span>{payload.headline}</span>
                  <p>{collectible.note}</p>
                </div>
              </div>
            </>
          ) : (
            <h1>{payload.headline}</h1>
          )}
          <div className="title-meta">
            <span>{payload.kind === "weekly" ? `${payload.weekStart} ~ ${payload.weekEnd}` : payload.date}</span>
            <span>{kindMeta.cn}</span>
          </div>
        </div>

        {/* Primary Focus Block */}
        {isBlockVisible("focus") && (
          <section className="focus-panel">
            <div className="section-number">01</div>
            <div className="focus-copy">
              <p className="section-label">
                {payload.kind === "evening"
                  ? "明日首位接棒事项 / TOMORROW PRIORITY"
                  : payload.kind === "todo"
                  ? "最优先待办行动 / TOP ACTION"
                  : "首要焦点 / PRIMARY FOCUS"}
              </p>
              <h2>{focusItem ? focusItem.title : "当前节奏平稳，按清单稳步推进"}</h2>
              <p>
                {focusItem
                  ? focusItem.nextAction ||
                    `${focusItem.nodeKind} · ${focusItem.dueDate || focusItem.windowLabel || "待定"} (${focusItem.status})`
                  : payload.reflectionQuote}
              </p>
              <div className="matter-reference">
                <span>{focusCase}</span>
                <strong>{focusItem?.dueDate || focusItem?.matterCode || "ON TRACK"}</strong>
              </div>
            </div>
          </section>
        )}

        {/* 4 Metrics Strip */}
        {isBlockVisible("stats") && (
          <section className="metric-grid" aria-label="核心统计">
            {payload.stats.slice(0, 4).map((st) => (
              <div key={st.label} className="metric-cell">
                <span>{st.label}</span>
                <strong>{st.value}</strong>
                <small>{st.note}</small>
              </div>
            ))}
          </section>
        )}

        {/* Journal / Reflection / Polished Narrative */}
        {isBlockVisible("narrative") && (payload.journalNote || polishedNarrative) && (
          <section className="narrative-section">
            <div className="section-heading">
              <span className="section-number">02</span>
              <div>
                <p>NOTES &amp; REFLECTION</p>
                <h2>
                  {payload.kind === "evening"
                    ? `今日复盘手记（${payload.mood}）`
                    : payload.kind === "morning"
                    ? `今日晨间规划手记`
                    : "案头手记与 AI 润色"}
                </h2>
              </div>
            </div>
            <div className="markdown-body">
              {payload.journalNote && <p>{payload.journalNote}</p>}
              {polishedNarrative && <p>{polishedNarrative}</p>}
            </div>
          </section>
        )}

        {/* Quick Todos Checklist Section */}
        {isBlockVisible("todos") && showTodoChecklist && (payload.todosOpen.length > 0 || payload.todosDoneToday.length > 0) && (
          <section className="narrative-section">
            <div className="section-heading">
              <span className="section-number">TD</span>
              <div>
                <p>QUICK TODOS</p>
                <h2>
                  {payload.kind === "evening"
                    ? `随手待办（今日已勾 ${payload.todosDoneToday.length} · 剩余 ${payload.todosOpen.length}）`
                    : `个人随手待办勾选清单 (${payload.todosOpen.length})`}
                </h2>
              </div>
            </div>
            <div className="todo-checklist-grid">
              {payload.kind === "evening" &&
                payload.todosDoneToday.map((t) => (
                  <div key={`done-${t.id}`} className="todo-sheet-row" style={{ opacity: 0.72 }}>
                    <span>
                      <span className="todo-box-glyph">[x]</span>
                      <span style={{ textDecoration: "line-through" }}>{t.title}</span>
                      {t.matterCode && (
                        <small style={{ marginLeft: 8, opacity: 0.75 }}>({t.clientGroup || t.matterCode})</small>
                      )}
                    </span>
                    <span className="mono">{t.completedAt.slice(0, 10)}</span>
                  </div>
                ))}
              {payload.todosOpen.map((t) => (
                <div key={`open-${t.id}`} className="todo-sheet-row">
                  <span>
                    <span className="todo-box-glyph">[ ]</span>
                    <strong>{t.title}</strong>
                    {t.matterCode && (
                      <small style={{ marginLeft: 8, opacity: 0.78 }}>({t.clientGroup || t.matterCode})</small>
                    )}
                  </span>
                  <span className="mono">{t.dueDate || "待定"}</span>
                </div>
              ))}
            </div>
          </section>
        )}

        {/* Two-Column Action / Schedule Grid */}
        {visibleSections.length > 0 && (
          <div className={`detail-grid ${(!isBlockVisible("narrative") || (!payload.journalNote && !polishedNarrative)) ? "without-narrative" : ""}`}>
            {[leftSection, rightSection].map(
              (sec, sIdx) => {
                if (!sec) return null;
                const overflowCount = getOverflowItemCount(sec.items.length, 10);
                return (
                  <section key={sec.key} className="detail-section">
                    <div className="section-heading">
                      <span className="section-number">0{sIdx + 3}</span>
                      <div>
                        <p>{sec.subtitle}</p>
                        <h2>{sec.title}</h2>
                      </div>
                    </div>
                    {sec.items.length > 0 ? (
                      <>
                        <div className="item-list">
                          {sec.items.slice(0, 10).map((item, idx) => {
                            const m = matterByCode.get(item.matterCode);
                            const caseLbl = m
                              ? formatShortCaseName(m)
                              : item.clientGroup || item.matterCode;
                            return (
                              <article key={`${item.code}-${idx}`} className="report-item">
                                <div className="item-sequence">{String(idx + 1).padStart(2, "0")}</div>
                                <div className="item-copy">
                                  <strong>{item.title}</strong>
                                  <span>
                                    {caseLbl} · {item.status}
                                    {item.nextAction ? ` · ${item.nextAction}` : ""}
                                  </span>
                                </div>
                                <time>{item.dueDate || item.windowLabel || "待定"}</time>
                              </article>
                            );
                          })}
                        </div>
                        {overflowCount > 0 && (
                          <p className="honest-empty" style={{ marginTop: 8, fontSize: 11.5 }}>
                            另有 {overflowCount} 项未展开（共 {sec.items.length} 项）
                          </p>
                        )}
                      </>
                    ) : (
                      <p className="honest-empty">当前时段暂无该类别事项。</p>
                    )}
                  </section>
                );
              }
            )}
          </div>
        )}

        {/* Optional Extra Sections (3rd+ sections) */}
        {extraSections.map(
          (sec, idxExtra) => {
            if (sec.items.length === 0) return null;
            const overflowCount = getOverflowItemCount(sec.items.length, 8);
            return (
              <section key={sec.key} className="narrative-section" style={{ marginTop: 26 }}>
                <div className="section-heading">
                  <span className="section-number">{String(idxExtra + 5).padStart(2, "0")}</span>
                  <div>
                    <p>{sec.subtitle}</p>
                    <h2>{sec.title}</h2>
                  </div>
                </div>
                <div className="item-list">
                  {sec.items.slice(0, 8).map((item, idx) => {
                    const m = matterByCode.get(item.matterCode);
                    return (
                      <article key={`${item.code}-extra-${idx}`} className="report-item">
                        <div className="item-sequence">{String(idx + 1).padStart(2, "0")}</div>
                        <div className="item-copy">
                          <strong>{item.title}</strong>
                          <span>
                            {m ? formatShortCaseName(m) : item.matterCode} · {item.status}
                          </span>
                        </div>
                        <time>{item.dueDate || item.windowLabel || "待定"}</time>
                      </article>
                    );
                  })}
                </div>
                {overflowCount > 0 && (
                  <p className="honest-empty" style={{ marginTop: 8, fontSize: 11.5 }}>
                    另有 {overflowCount} 项未展开（共 {sec.items.length} 项）
                  </p>
                )}
              </section>
            );
          }
        )}

        {/* User-added Custom Keepsake Blocks */}
        {(customBlocks ?? [])
          .filter((cb) => isBlockVisible(`custom:${cb.id}`) && (cb.title.trim() || cb.body.trim()))
          .map((cb, idxCustom) => (
            <section key={cb.id} className="narrative-section" style={{ marginTop: 22 }}>
              <div className="section-heading">
                <span className="section-number">N{idxCustom + 1}</span>
                <div>
                  <p>{cb.subtitle || "CUSTOM KEEPSAKE NOTE"}</p>
                  <h2>{cb.title}</h2>
                </div>
              </div>
              <div className="markdown-body">
                {cb.body
                  .split(/\r?\n/)
                  .filter((line) => line.trim().length > 0)
                  .map((line, i) => (
                    <p key={i}>{line}</p>
                  ))}
              </div>
            </section>
          ))}

        {collectible && isBlockVisible("colophon") && (
          <div className="collectible-colophon">
            <span>{collectible.note}</span>
            {meta.id === "receipt" && <div className="receipt-barcode" aria-hidden="true" />}
            <small>
              {meta.id === "receipt"
                ? "非交易凭证 · 只记录真实的日常"
                : "A LITTLE KEEPSAKE / 为每一段办案日常留一份纪念"}
            </small>
          </div>
        )}

        <footer className="report-signoff">
          <div>
            <span>CASY KEEPSAKE BRIEF</span>
            <small>{payload.reflectionQuote}</small>
          </div>
          {meta.seal !== "none" && (
            <img className="material-seal" src={sealSrc} alt="Casy Wax Seal" />
          )}
          <strong>{reportCode}</strong>
        </footer>
        <div className="material-rule material-rule-bottom" aria-hidden="true" />
      </article>
    </>
  );
};

export function buildStandaloneBriefingHtml(
  articleOuterHtml: string,
  title: string,
  styleId: string
): string {
  const safeTitle = title.replace(/[<>&"]/g, "");
  return `<!DOCTYPE html>
<html lang="zh-CN">
<head>
<meta charset="UTF-8" />
<meta name="viewport" content="width=device-width, initial-scale=1.0" />
<title>${safeTitle}</title>
<style>
* { box-sizing: border-box; }
body {
  margin: 0;
  padding: ${styleId === "receipt" ? "24px 12px" : "24px"};
  background: #e9e4d9;
  display: flex;
  justify-content: center;
  -webkit-print-color-adjust: exact;
  print-color-adjust: exact;
}
.report-sheet { width: ${styleId === "receipt" ? "500px" : "800px"}; max-width: 100%; }
${BRIEFING_THEMES_CSS}
</style>
</head>
<body>
${articleOuterHtml}
</body>
</html>`;
}
