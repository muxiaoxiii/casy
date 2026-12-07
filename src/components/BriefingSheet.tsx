import React from "react";
import {
  resolveBriefingStyle,
  type PersonalReportKind,
} from "../lib/briefingStyles";
import { formatShortCaseName } from "../lib/nodeSemantics";
import {
  groupParallelBriefItems,
  type MergedBriefItem,
} from "../lib/parallelNodes";
import type { Matter, PersonalBriefPayload, PersonalBriefSection } from "../lib/types";
import { BRIEFING_THEMES_CSS } from "../styles/briefingThemes";
import {
  getOverflowItemCount,
  resolveKeepsakeFocusItem,
  sanitizeHumanLegalNote,
  splitVisibleBriefSections,
} from "../views/reports/reportHelpers";

export const BriefingIllustration: React.FC<{ variant: string; className?: string }> = ({
  variant,
  className = "collectible-art",
}) => {
  if (variant !== "magic-prophet" && variant !== "botanical") {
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
          <ellipse cx="160" cy="96" rx="85" ry="82" strokeWidth="1" />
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
        </g>
      )}
      {variant === "botanical" && (
        <g stroke="currentColor" strokeWidth="1.3">
          <path d="M144 185Q166 112 183 24M158 132q-40-18-54-65 43 11 54 65ZM170 94q36-7 56-40-40-1-56 40ZM178 59q-29-13-33-42 29 8 33 42ZM150 161q35 1 62-26-43-12-62 26Z" />
          <path d="M112 78l42 47m25-38 37-24m-62-33 22 23m-18 104 43-17M126 180h71" strokeWidth="0.6" />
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

function formatBriefItemCaseLabel(
  item: MergedBriefItem,
  matterByCode: Map<string, Matter>
): string {
  if (item.mergedCaseDisplay) return item.mergedCaseDisplay;
  if (item.matterCode.includes(" / ")) {
    return item.clientGroup
      ? `${item.clientGroup} · ${item.matterTitle || item.matterCode}`
      : item.matterCode;
  }
  const m = matterByCode.get(item.matterCode);
  return m ? formatShortCaseName(m) : item.clientGroup || item.matterCode;
}

function renderReportItemRow(
  item: MergedBriefItem,
  idx: number,
  matterByCode: Map<string, Matter>,
  keyPrefix: string
) {
  const caseLbl = formatBriefItemCaseLabel(item, matterByCode);
  const cleanNote = sanitizeHumanLegalNote(item.nextAction);
  return (
    <article key={`${keyPrefix}-${item.code}-${idx}`} className="report-item">
      <div className="item-sequence">{String(idx + 1).padStart(2, "0")}</div>
      <div className="item-copy">
        <strong>{item.title}</strong>
        <span className="item-sub-meta">
          {caseLbl} · {item.status}
        </span>
        {cleanNote && <div className="item-detail-note">{cleanNote}</div>}
      </div>
      <time>{item.dueDate || item.windowLabel || "待定"}</time>
    </article>
  );
}

function renderSectionBlock(
  sec: PersonalBriefSection,
  sectionNumberLabel: string,
  maxItems: number,
  matterByCode: Map<string, Matter>,
  isExtra = false
) {
  const mergedItems = groupParallelBriefItems(sec.items);
  const overflowCount = getOverflowItemCount(mergedItems.length, maxItems);
  const listContent =
    mergedItems.length > 0 ? (
      <>
        <div className="item-list">
          {mergedItems
            .slice(0, maxItems)
            .map((item, idx) => renderReportItemRow(item, idx, matterByCode, sec.key))}
        </div>
        {overflowCount > 0 && (
          <p className="honest-empty" style={{ marginTop: 8, fontSize: 11.5 }}>
            另有 {overflowCount} 项未展开（共 {mergedItems.length} 项）
          </p>
        )}
      </>
    ) : (
      <p className="honest-empty">当前时段暂无该类别事项。</p>
    );

  return (
    <section
      key={sec.key}
      className={isExtra ? "narrative-section" : "detail-section"}
      style={isExtra ? { marginTop: 24 } : undefined}
    >
      <div className="section-heading">
        <span className="section-number">{sectionNumberLabel}</span>
        <div>
          <p>{sec.subtitle}</p>
          <h2>{sec.title}</h2>
        </div>
      </div>
      {listContent}
    </section>
  );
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
  const meta = resolveBriefingStyle(styleId);
  const matterByCode = new Map(matters.map((m) => [m.matterCode, m]));

  const kindKey = (
    ["morning", "evening", "todo", "weekly"].includes(payload.kind)
      ? payload.kind
      : "morning"
  ) as PersonalReportKind;

  const kindMeta = {
    morning: { tag: "MORNING BRIEF", cn: "每日晨报 · 今日规划" },
    evening: { tag: "EVENING SUMMARY", cn: "每日晚报 · 总结与明日待办" },
    todo: { tag: "TODO CHECKLIST", cn: "办案待办行动专报" },
    weekly: { tag: "WEEKLY REVIEW", cn: "每周办案复盘" },
  }[kindKey];

  const reportCode = `CASY-${payload.kind.toUpperCase()}-${payload.date.replace(/-/g, "")}`;
  const sealSrc =
    meta.seal === "gold"
      ? "/assets/wax-seal-antique-gold.png"
      : "/assets/wax-seal-oxblood.png";

  const focusResolved = resolveKeepsakeFocusItem(payload);
  let focusItem: MergedBriefItem | null = null;
  if (focusResolved) {
    const pool =
      focusResolved.location.kind === "section"
        ? payload.sections[focusResolved.location.sectionIndex]?.items ?? []
        : focusResolved.location.kind === "tomorrowPreview"
        ? payload.tomorrowPreview
        : payload.completedToday;
    focusItem = groupParallelBriefItems(pool)[0] ?? focusResolved.item;
  }

  const focusCase = focusItem
    ? formatBriefItemCaseLabel(focusItem, matterByCode)
    : "当前在办排期平稳";
  const focusNoteClean = focusItem ? sanitizeHumanLegalNote(focusItem.nextAction) : "";

  const visibleSections = payload.sections.filter((s) => !hiddenSet.has(`section:${s.key}`));
  const { leftSection, rightSection, extraSections } = splitVisibleBriefSections(visibleSections);

  const showTodoChecklist =
    payload.kind === "todo" || payload.kind === "morning" || payload.kind === "evening";
  const dateDisplay =
    payload.kind === "weekly" ? `${payload.weekStart} ~ ${payload.weekEnd}` : payload.date;
  const kickerText =
    meta.kickerByKind?.[kindKey] ?? `${meta.name} / ${meta.label}`;
  const footerQuote = sanitizeHumanLegalNote(payload.reflectionQuote);

  return (
    <>
      <style>{BRIEFING_THEMES_CSS}</style>
      <article
        ref={sheetRef}
        className={`report-sheet style-${meta.id} layout-${meta.layout}`}
        data-style={meta.id}
        data-layout={meta.layout}
        style={
          {
            "--paper-texture": "url(/assets/paper-fiber-warm.png)",
          } as React.CSSProperties
        }
      >
        <div className="material-rule material-rule-top" aria-hidden="true" />
        <div className="report-corner report-corner-a" aria-hidden="true" />
        <div className="report-corner report-corner-b" aria-hidden="true" />

        {meta.layout === "dossier" && (
          <div className="dossier-tab">ARCHIVE RECORD // {reportCode}</div>
        )}

        {meta.layout === "prophet" && (
          <header className="prophet-masthead">
            <div className="prophet-overline">
              <span>{meta.kickerByKind?.[kindKey] ?? "SPECIAL BROADSHEET"}</span>
              <span>{dateDisplay}</span>
              <span>NO. {reportCode}</span>
            </div>
            <div className="prophet-title-row">
              <BriefingIllustration variant="magic-prophet" className="prophet-crest" />
              <div>
                <h2 className="prophet-wordmark">THE DAILY PROPHET</h2>
                <div className="prophet-cn-sub">预言家日报 · 号外版</div>
              </div>
            </div>
          </header>
        )}

        {meta.layout === "redline" && (
          <header className="redline-banner">
            <h2 className="redline-doc-title">法 务 工 作 简 报</h2>
            <div className="redline-meta-bar">
              <span>文号：{reportCode}</span>
              <span>签发日期：{dateDisplay}</span>
            </div>
          </header>
        )}

        {meta.layout !== "prophet" && meta.layout !== "redline" && (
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
        )}

        {meta.layout === "memo" && (
          <div className="memo-header-grid">
            <div className="memo-cell">
              <label>TO</label>
              <span>团队合伙人 / 主办律师</span>
            </div>
            <div className="memo-cell">
              <label>DATE</label>
              <span>{dateDisplay}</span>
            </div>
            <div className="memo-cell">
              <label>FROM</label>
              <span>Casy 案件工作台</span>
            </div>
            <div className="memo-cell">
              <label>RE</label>
              <span>{kindMeta.cn}</span>
            </div>
          </div>
        )}

        {meta.layout === "terminal" && (
          <div className="terminal-cli-bar">
            {meta.kickerByKind?.[kindKey]} --date={dateDisplay} --matters={matters.length}
          </div>
        )}

        <div className="title-block">
          <p className="style-kicker">{kickerText}</p>
          <h1>{payload.headline}</h1>
          <div className="title-meta">
            <span>{dateDisplay}</span>
            <span>{kindMeta.cn}</span>
          </div>
        </div>

        {/* 01 Primary Focus Block */}
        {isBlockVisible("focus") && (
          <section className="focus-panel">
            <div className="section-number">01</div>
            <div className="focus-copy">
              <p className="section-label">
                {payload.kind === "evening"
                  ? "明日及近 3 日优先事项 / TOMORROW PRIORITY"
                  : payload.kind === "todo"
                  ? "首要待办行动 / TOP ACTION"
                  : "首要焦点事项 / PRIMARY FOCUS"}
              </p>
              <h2>{focusItem ? focusItem.title : "当前节奏平稳，无单点阻塞事项"}</h2>
              <p>
                {focusItem
                  ? focusNoteClean ||
                    `${focusItem.nodeKind} · ${focusItem.dueDate || focusItem.windowLabel || "待定"}（${focusItem.status}）`
                  : footerQuote}
              </p>
              <div className="matter-reference">
                <span>{focusCase}</span>
                {focusItem?.mergedMatterCodes && focusItem.mergedMatterCodes.length > 1 && (
                  <span className="case-merged-tag">
                    并行：{focusItem.mergedMatterCodes.join(" / ")}
                  </span>
                )}
                <strong>{focusItem?.dueDate || focusItem?.matterCode || "ON TRACK"}</strong>
              </div>
            </div>
          </section>
        )}

        {/* 4 Metrics Strip */}
        {isBlockVisible("stats") && (
          <section className="metric-grid" aria-label="核心统计">
            {payload.stats.slice(0, 4).map((st) => {
              const isZero = st.value.trim() === "0";
              return (
                <div key={st.label} className={`metric-cell${isZero ? " is-zero" : ""}`}>
                  <span>{st.label}</span>
                  <strong>{st.value}</strong>
                  <small>{st.note}</small>
                </div>
              );
            })}
          </section>
        )}

        {/* 02 Journal / Notes */}
        {isBlockVisible("narrative") && (payload.journalNote || polishedNarrative) && (
          <section className="narrative-section">
            <div className="section-heading">
              <span className="section-number">02</span>
              <div>
                <p>NOTES &amp; SUMMARY</p>
                <h2>
                  {payload.kind === "evening"
                    ? `工作备注与复盘（${payload.mood}）`
                    : payload.kind === "morning"
                    ? "今日工作备忘"
                    : "工作备注与附注"}
                </h2>
              </div>
            </div>
            <div className="markdown-body">
              {payload.journalNote && <p>{sanitizeHumanLegalNote(payload.journalNote)}</p>}
              {polishedNarrative && <p>{sanitizeHumanLegalNote(polishedNarrative)}</p>}
            </div>
          </section>
        )}

        {/* Quick Todos Checklist Section */}
        {isBlockVisible("todos") &&
          showTodoChecklist &&
          (payload.todosOpen.length > 0 || payload.todosDoneToday.length > 0) && (
            <section className="narrative-section">
              <div className="section-heading">
                <span className="section-number">TD</span>
                <div>
                  <p>QUICK TODOS</p>
                  <h2>
                    {payload.kind === "evening"
                      ? `随手待办（已完 ${payload.todosDoneToday.length} · 待办 ${payload.todosOpen.length}）`
                      : `随手待办清单（${payload.todosOpen.length} 项）`}
                  </h2>
                </div>
              </div>
              <div className="todo-checklist-grid">
                {payload.kind === "evening" &&
                  payload.todosDoneToday.map((t) => (
                    <div key={`done-${t.id}`} className="todo-sheet-row todo-text-done">
                      <span>
                        <span className="todo-box-glyph">✓</span>
                        <span style={{ textDecoration: "line-through" }}>{t.title}</span>
                        {(t.clientGroup || t.matterCode) && (
                          <small style={{ marginLeft: 8, opacity: 0.75 }}>
                            （{t.clientGroup || t.matterCode}）
                          </small>
                        )}
                      </span>
                      <span className="mono">{t.completedAt.slice(0, 10)}</span>
                    </div>
                  ))}
                {payload.todosOpen.map((t) => (
                  <div key={`open-${t.id}`} className="todo-sheet-row">
                    <span>
                      <span className="todo-box-glyph">□</span>
                      <strong>{t.title}</strong>
                      {(t.clientGroup || t.matterCode) && (
                        <small style={{ marginLeft: 8, opacity: 0.78 }}>
                          （{t.clientGroup || t.matterCode}）
                        </small>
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
          <div
            className={`detail-grid ${
              !isBlockVisible("narrative") || (!payload.journalNote && !polishedNarrative)
                ? "without-narrative"
                : ""
            }`}
          >
            {[leftSection, rightSection].map((sec, sIdx) => {
              if (!sec) return null;
              return renderSectionBlock(sec, `0${sIdx + 3}`, 10, matterByCode, false);
            })}
          </div>
        )}

        {/* Extra Sections (3rd+ sections) */}
        {extraSections.map((sec, idxExtra) => {
          if (sec.items.length === 0) return null;
          return renderSectionBlock(
            sec,
            String(idxExtra + 5).padStart(2, "0"),
            8,
            matterByCode,
            true
          );
        })}

        {/* User-added Custom Blocks */}
        {(customBlocks ?? [])
          .filter((cb) => isBlockVisible(`custom:${cb.id}`) && (cb.title.trim() || cb.body.trim()))
          .map((cb, idxCustom) => (
            <section key={cb.id} className="narrative-section" style={{ marginTop: 22 }}>
              <div className="section-heading">
                <span className="section-number">N{idxCustom + 1}</span>
                <div>
                  <p>{cb.subtitle || "ADDITIONAL NOTE"}</p>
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

        {meta.layout === "blueprint" && (
          <div className="blueprint-cad-block">
            <div>
              <label>PROJECT / DOCKET</label>
              <strong>{payload.headline}</strong>
            </div>
            <div>
              <label>DATE</label>
              <strong>{dateDisplay}</strong>
            </div>
            <div>
              <label>REV</label>
              <strong>{reportCode}</strong>
            </div>
          </div>
        )}

        {meta.layout === "receipt" && <div className="receipt-barcode" aria-hidden="true" />}

        {isBlockVisible("colophon") && (
          <footer className="report-signoff">
            <div>
              <span>CASY WORKLOG DISPATCH</span>
              {isBlockVisible("footer_quote") && footerQuote && <small>{footerQuote}</small>}
            </div>
            {meta.seal !== "none" && (
              <img className="material-seal" src={sealSrc} alt="Casy Wax Seal" />
            )}
            <strong>{reportCode}</strong>
          </footer>
        )}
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
  const resolved = resolveBriefingStyle(styleId);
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
  padding: ${resolved.id === "receipt" ? "24px 12px" : "24px"};
  background: ${resolved.tone === "dark" ? "#080c12" : "#e9e4d9"};
  display: flex;
  justify-content: center;
  -webkit-print-color-adjust: exact;
  print-color-adjust: exact;
}
.report-sheet { width: ${resolved.id === "receipt" ? "560px" : "820px"}; max-width: 100%; }
${BRIEFING_THEMES_CSS}
</style>
</head>
<body>
${articleOuterHtml}
</body>
</html>`;
}
