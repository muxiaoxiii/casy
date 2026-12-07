import { REPORT_FONTS_CSS } from "./reportFonts";

export const BRIEFING_THEMES_CSS = `
${REPORT_FONTS_CSS}

.report-sheet {
  --paper: #fff1e5;
  --ink: #262a33;
  --muted: #66605a;
  --accent: #990f3d;
  --accent-contrast: #fff9f2;
  --line: rgba(38, 42, 51, 0.22);
  --export-mat: #dfd8cf;
  --texture-opacity: 0.22;
  --display-font: var(--font-report-editorial);
  --body-font: var(--font-report-swiss);
  --mono-font: var(--font-report-mono);
  position: relative;
  isolation: isolate;
  min-height: 920px;
  padding: 50px 56px 40px;
  overflow: hidden;
  color: var(--ink);
  background: var(--paper);
  font-family: var(--body-font);
  -webkit-font-smoothing: antialiased;
  box-shadow: 0 22px 58px rgba(15, 23, 42, 0.16);
}

.report-sheet::before {
  position: absolute;
  z-index: -2;
  inset: 0;
  content: '';
  pointer-events: none;
  background-image: var(--paper-texture);
  background-size: 760px 760px;
  opacity: var(--texture-opacity);
  mix-blend-mode: multiply;
}

.report-sheet::after {
  position: absolute;
  z-index: -1;
  inset: 0;
  content: '';
  pointer-events: none;
  opacity: 0.9;
}

.report-header, .brand-lockup, .report-index, .title-meta, .matter-reference,
.section-heading, .report-item, .report-signoff {
  display: flex;
  align-items: center;
}

.report-header {
  justify-content: space-between;
  gap: 24px;
  padding-bottom: 16px;
  border-bottom: 1px solid var(--line);
}

.brand-lockup { gap: 10px; }
.brand-mark {
  display: grid;
  width: 34px;
  height: 34px;
  place-items: center;
  color: var(--accent-contrast);
  background: var(--accent);
  border: 1px solid var(--accent);
  font: 700 20px/1 var(--display-font);
}
.brand-copy { display: grid; gap: 2px; }
.brand-copy strong { font: 700 12.5px/1 var(--body-font); letter-spacing: 0.11em; }
.brand-copy small { color: var(--muted); font: 600 8.5px/1.2 var(--mono-font); letter-spacing: 0.1em; }

.report-index { align-items: flex-end; flex-direction: column; gap: 3px; text-align: right; }
.report-index span, .report-index strong { font-family: var(--mono-font); letter-spacing: 0.08em; }
.report-index span { color: var(--accent); font-size: 9px; font-weight: 700; }
.report-index strong { color: var(--muted); font-size: 9px; font-weight: 500; }

/* Specialized Mastheads */
.memo-header-grid {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  border: 1px solid var(--ink);
  margin: 18px 0 6px;
}
.memo-cell {
  display: flex;
  gap: 10px;
  padding: 9px 12px;
  border-bottom: 1px solid var(--line);
  border-right: 1px solid var(--line);
  font-size: 11.5px;
  align-items: baseline;
}
.memo-cell:nth-child(even) { border-right: 0; }
.memo-cell:nth-last-child(-n+2) { border-bottom: 0; }
.memo-cell label {
  min-width: 52px;
  color: var(--accent);
  font: 700 9.5px/1 var(--mono-font);
  letter-spacing: 0.08em;
}
.memo-cell span { font-weight: 600; color: var(--ink); }

.redline-banner {
  padding: 18px 0 14px;
  text-align: center;
  border-bottom: 3px solid var(--accent);
  box-shadow: 0 3px 0 var(--paper), 0 4.5px 0 var(--accent);
  margin-bottom: 10px;
}
.redline-doc-title {
  margin: 0;
  color: var(--accent);
  font: 700 clamp(26px, 4vw, 38px)/1.15 var(--display-font);
  letter-spacing: 0.14em;
}
.redline-meta-bar {
  display: flex;
  justify-content: space-between;
  margin-top: 12px;
  color: var(--muted);
  font: 600 10px/1.2 var(--mono-font);
}

.prophet-masthead {
  text-align: center;
  padding: 14px 0 16px;
  border-top: 3px double var(--ink);
  border-bottom: 3px double var(--ink);
  margin-bottom: 10px;
}
.prophet-overline {
  display: flex;
  justify-content: space-between;
  align-items: center;
  font: 600 9px/1 var(--mono-font);
  letter-spacing: 0.12em;
  color: var(--muted);
  padding-bottom: 10px;
  border-bottom: 1px solid var(--line);
}
.prophet-title-row {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: 20px;
  padding-top: 14px;
}
.prophet-crest {
  width: 62px;
  height: 62px;
  flex-shrink: 0;
  color: var(--ink);
  opacity: 0.85;
}
.prophet-wordmark {
  margin: 0;
  font: 700 clamp(24px, 3.8vw, 34px)/1.05 var(--font-report-engraved);
  letter-spacing: 0.09em;
  color: var(--ink);
}
.prophet-cn-sub {
  margin-top: 4px;
  font: 700 13px/1.3 var(--font-report-editorial);
  letter-spacing: 0.24em;
  color: var(--accent);
}

.dossier-tab {
  position: absolute;
  top: 0;
  left: 56px;
  padding: 8px 18px;
  background: var(--accent);
  color: var(--accent-contrast);
  font: 700 10px/1 var(--mono-font);
  letter-spacing: 0.12em;
}

.terminal-cli-bar {
  padding: 10px 14px;
  border: 1px solid var(--line);
  background: rgba(52, 211, 153, 0.06);
  font: 500 11px/1.4 var(--mono-font);
  color: var(--accent);
  margin-bottom: 14px;
}

.blueprint-cad-block {
  display: grid;
  grid-template-columns: 1fr auto auto;
  border: 1.5px solid var(--ink);
  margin-top: 24px;
  font: 500 10px/1.4 var(--mono-font);
}
.blueprint-cad-block > div {
  padding: 8px 12px;
  border-right: 1px solid var(--ink);
}
.blueprint-cad-block > div:last-child { border-right: 0; }
.blueprint-cad-block label { display: block; font-size: 8.5px; color: var(--muted); }
.blueprint-cad-block strong { font-size: 10.5px; color: var(--ink); }

/* Title Block */
.title-block { padding: 30px 0 24px; position: relative; }
.style-kicker { margin: 0 0 10px; color: var(--accent); font: 700 10px/1.3 var(--mono-font); letter-spacing: 0.1em; text-transform: uppercase; }
.title-block h1 { max-width: 680px; margin: 0; color: var(--ink); font: 700 clamp(26px, 4vw, 40px)/1.12 var(--display-font); letter-spacing: -0.02em; }
.title-meta { justify-content: space-between; gap: 20px; margin-top: 16px; color: var(--muted); font: 600 10px/1.3 var(--mono-font); letter-spacing: 0.06em; flex-wrap: wrap; }

/* Focus Panel */
.focus-panel {
  display: grid;
  grid-template-columns: 44px 1fr;
  gap: 18px;
  padding: 22px 0 24px;
  border-top: 2.5px solid var(--ink);
  border-bottom: 1px solid var(--line);
}
.section-number { color: var(--accent); font: 700 11px/1.2 var(--mono-font); letter-spacing: 0.05em; }
.section-label { margin: 0 0 6px; color: var(--muted); font: 700 9px/1.2 var(--mono-font); letter-spacing: 0.1em; }
.focus-copy h2 { margin: 0 0 8px; font: 700 20px/1.35 var(--display-font); letter-spacing: -0.01em; color: var(--ink); }
.focus-copy > p:not(.section-label) { max-width: 660px; margin: 0; color: var(--ink); opacity: 0.84; font-size: 12.5px; line-height: 1.72; white-space: pre-line; }
.matter-reference { gap: 8px; margin-top: 12px; flex-wrap: wrap; }
.matter-reference span, .matter-reference strong { padding: 3px 8px; border: 1px solid var(--line); font: 600 9.5px/1.3 var(--mono-font); letter-spacing: 0.03em; }
.matter-reference strong { color: var(--accent); border-color: var(--accent); }
.case-merged-tag { background: color-mix(in srgb, var(--accent) 8%, transparent); color: var(--accent); border-color: var(--accent) !important; font-weight: 700 !important; }

/* Metrics */
.metric-grid { display: grid; grid-template-columns: repeat(4, 1fr); margin: 20px 0 26px; border-block: 1px solid var(--line); }
.metric-cell { display: grid; align-content: start; min-height: 92px; padding: 14px 14px 12px; border-right: 1px solid var(--line); }
.metric-cell:last-child { border-right: 0; }
.metric-cell span { color: var(--muted); font: 700 9px/1.2 var(--mono-font); letter-spacing: 0.06em; }
.metric-cell strong { margin: 8px 0 4px; font: 700 28px/1 var(--display-font); font-variant-numeric: tabular-nums; color: var(--ink); }
.metric-cell.is-zero strong { opacity: 0.36; }
.metric-cell small { color: var(--muted); font-size: 9px; line-height: 1.3; }

/* Sections & Details */
.narrative-section { margin-bottom: 26px; }
.section-heading { align-items: flex-start; gap: 14px; margin-bottom: 12px; }
.section-heading > div { display: grid; gap: 2px; }
.section-heading p { margin: 0; color: var(--accent); font: 700 8.5px/1 var(--mono-font); letter-spacing: 0.1em; }
.section-heading h2 { margin: 0; font: 700 16.5px/1.25 var(--display-font); color: var(--ink); }
.markdown-body { padding-left: 32px; color: var(--ink); font: 12.5px/1.78 var(--body-font); opacity: 0.92; }
.markdown-body p { margin: 0 0 8px; white-space: pre-line; }

.todo-checklist-grid { display: grid; gap: 5px; padding-left: 32px; }
.todo-sheet-row { display: flex; align-items: baseline; justify-content: space-between; gap: 10px; padding: 7px 6px; border-bottom: 1px dashed var(--line); font-size: 12px; }
.todo-box-glyph { color: var(--accent); font-family: var(--mono-font); font-weight: 700; margin-right: 7px; font-size: 12.5px; }
.todo-text-done { opacity: 0.78; }

.detail-grid { display: grid; grid-template-columns: 1fr 1fr; gap: 26px; padding-top: 22px; border-top: 1px solid var(--line); }
.detail-grid.without-narrative { margin-top: 4px; }
.detail-section { min-width: 0; }
.item-list { display: grid; }
.report-item { align-items: flex-start; gap: 9px; padding: 10px 0; border-top: 1px solid var(--line); }
.report-item:first-child { border-top-color: var(--ink); }
.item-sequence { flex: 0 0 auto; padding-top: 2px; color: var(--accent); font: 700 9px/1 var(--mono-font); }
.item-copy { display: grid; min-width: 0; flex: 1; gap: 4px; }
.item-copy strong { font: 600 12px/1.45 var(--body-font); color: var(--ink); }
.item-sub-meta { overflow-wrap: anywhere; color: var(--muted); font-size: 10.5px; line-height: 1.45; }
.item-detail-note { overflow-wrap: anywhere; color: var(--ink); opacity: 0.78; font-size: 11px; line-height: 1.55; margin-top: 2px; white-space: pre-line; }
.report-item > time { flex: 0 0 auto; max-width: 96px; color: var(--accent); font: 700 9.5px/1.35 var(--mono-font); text-align: right; white-space: nowrap; }
.honest-empty { margin: 0; padding: 14px 0; border-block: 1px solid var(--line); color: var(--muted); font-size: 11px; line-height: 1.5; }

.report-signoff { justify-content: space-between; min-height: 76px; gap: 20px; margin-top: 34px; padding-top: 18px; border-top: 2.5px solid var(--ink); }
.report-signoff > div { display: grid; gap: 4px; }
.report-signoff span { font: 700 9.5px/1 var(--mono-font); letter-spacing: 0.1em; }
.report-signoff small { color: var(--muted); font: 500 10px/1.45 var(--body-font); }
.report-signoff > strong { margin-left: auto; color: var(--muted); font: 600 9px/1.2 var(--mono-font); letter-spacing: 0.05em; }
.material-seal { width: 82px; height: 82px; margin: -18px 0 -10px; object-fit: contain; transform: rotate(-6deg); filter: drop-shadow(0 5px 8px rgba(30, 16, 8, 0.2)); }

.material-rule, .report-corner { position: absolute; pointer-events: none; }
.material-rule { right: 56px; left: 56px; height: 1px; background: var(--line); }
.material-rule-top { top: 14px; }
.material-rule-bottom { bottom: 14px; }
.report-corner { width: 15px; height: 15px; border-color: var(--accent); opacity: 0.55; }
.report-corner-a { top: 22px; left: 22px; border-top: 1px solid; border-left: 1px solid; }
.report-corner-b { right: 22px; bottom: 22px; border-right: 1px solid; border-bottom: 1px solid; }

.receipt-barcode { width: 180px; height: 32px; margin: 12px auto 4px; background: repeating-linear-gradient(90deg, var(--ink) 0 2px, transparent 2px 5px, var(--ink) 5px 6px, transparent 6px 9px, var(--ink) 9px 13px, transparent 13px 16px, var(--ink) 16px 17px, transparent 17px 21px); }

/* ==================== 12 SIGNATURE EDITIONS ==================== */

/* 1. FT Gazette (Broadsheet) */
.style-gazette {
  --paper: #fff1e5;
  --ink: #262a33;
  --muted: #665c54;
  --accent: #990f3d;
  --line: rgba(38, 42, 51, 0.22);
  --texture-opacity: 0.2;
}
.style-gazette .report-header { border-top: 5px double var(--ink); border-bottom: 2px solid var(--ink); padding-top: 10px; }
.style-gazette .title-block { text-align: center; padding: 24px 0 20px; border-bottom: 1px solid var(--ink); }
.style-gazette .title-block h1 { margin-inline: auto; font-weight: 700; }
.style-gazette .title-meta { justify-content: center; gap: 28px; }
.style-gazette .detail-grid { column-gap: 30px; border-top: 4px double var(--ink); }

/* 2. Partner Brief (Counsel Memo) */
.style-partner-brief {
  --paper: #faf8f3;
  --ink: #14243e;
  --muted: #5b6574;
  --accent: #9b6d20;
  --accent-contrast: #fffbf2;
  --line: rgba(20, 36, 62, 0.22);
  --display-font: var(--font-report-memo);
  --texture-opacity: 0.16;
  padding-inline: 64px;
}
.style-partner-brief::after { inset: 14px; border: 1px solid rgba(155, 109, 32, 0.35); }
.style-partner-brief .report-header { border-bottom: 2px solid var(--ink); }
.style-partner-brief .focus-panel { border-top-color: var(--accent); padding: 20px; border: 1px solid var(--line); background: rgba(255, 255, 255, 0.45); margin-top: 16px; }
.style-partner-brief .metric-grid { border: 1px solid var(--ink); }
.style-partner-brief .metric-cell { border-right: 1px solid var(--ink); }

/* 3. Redline Brief (Chinese Official Legal Dispatch) */
.style-redline-brief {
  --paper: #fcfbf9;
  --ink: #1c1c1a;
  --muted: #605c58;
  --accent: #c8161d;
  --accent-contrast: #ffffff;
  --line: rgba(28, 28, 26, 0.2);
  --display-font: var(--font-report-editorial);
  --texture-opacity: 0.08;
}
.style-redline-brief .report-header,
.style-redline-brief .material-rule,
.style-redline-brief .report-corner { display: none; }
.style-redline-brief .title-block { padding: 14px 0 18px; }
.style-redline-brief .title-block h1 { font-size: clamp(22px, 3vw, 28px); }
.style-redline-brief .focus-panel { border-top: 2px solid var(--accent); background: rgba(200, 22, 29, 0.025); padding: 18px; }
.style-redline-brief .metric-cell strong { color: var(--accent); }
.style-redline-brief .report-signoff { border-top: 2px solid var(--accent); }

/* 4. Swiss Grid */
.style-swiss-grid {
  --paper: #f7f7f5;
  --ink: #111111;
  --muted: #5c5c5c;
  --accent: #e03c31;
  --accent-contrast: #ffffff;
  --line: #111111;
  --display-font: var(--font-report-swiss);
  --body-font: var(--font-report-swiss);
  --texture-opacity: 0.03;
}
.style-swiss-grid .report-header { border-bottom: 4px solid var(--ink); }
.style-swiss-grid .style-kicker { display: inline-block; padding: 4px 8px; background: var(--accent); color: var(--accent-contrast); }
.style-swiss-grid .title-block { border-bottom: 1.5px solid var(--ink); }
.style-swiss-grid .focus-panel { border: 1.5px solid var(--ink); padding: 20px; margin-top: 18px; grid-template-columns: 64px 1fr; }
.style-swiss-grid .section-number { font-size: 24px; color: var(--ink); }
.style-swiss-grid .metric-grid { border: 1.5px solid var(--ink); }
.style-swiss-grid .metric-cell { border-right: 1.5px solid var(--ink); }
.style-swiss-grid .detail-grid { border-top: 0; gap: 0; border: 1.5px solid var(--ink); }
.style-swiss-grid .detail-section { padding: 16px; border-right: 1.5px solid var(--ink); }
.style-swiss-grid .detail-section:last-child { border-right: 0; }

/* 5. Xuan Scroll (Literary Wenkai) */
.style-scroll {
  --paper: #f5eedc;
  --ink: #2c241b;
  --muted: #706252;
  --accent: #9e3b2e;
  --accent-contrast: #fff7eb;
  --line: rgba(112, 98, 82, 0.28);
  --display-font: var(--font-report-wenkai);
  --body-font: var(--font-report-wenkai);
  --texture-opacity: 0.32;
  border-block: 12px solid #8f2d24;
  padding-inline: 68px;
}
.style-scroll .report-header { border-bottom: 1px solid var(--accent); }
.style-scroll .title-block { text-align: center; }
.style-scroll .title-block h1 { margin-inline: auto; font-weight: 700; letter-spacing: 0.05em; }
.style-scroll .title-meta { justify-content: center; }
.style-scroll .focus-panel { border-block-color: var(--accent); }
.style-scroll .section-number { background: var(--accent); color: var(--accent-contrast); text-align: center; padding: 4px 0; height: 24px; width: 28px; }

/* 6. Botanical Folio */
.style-botanical {
  --paper: #eff3ec;
  --ink: #233827;
  --muted: #5d6e5e;
  --accent: #2d4732;
  --accent-contrast: #f4f8f2;
  --line: rgba(45, 71, 50, 0.24);
  --display-font: var(--font-report-editorial);
  --body-font: var(--font-report-wenkai);
  --texture-opacity: 0.24;
  border: 12px solid #dbe2d6;
}
.style-botanical::after { inset: 16px; border: 1px solid rgba(45, 71, 50, 0.25); }
.style-botanical .focus-panel { padding: 20px; border: 1px solid var(--line); background: rgba(255, 255, 255, 0.45); margin-top: 10px; }
.style-botanical .metric-grid { border: 1px solid var(--line); background: rgba(255, 255, 255, 0.35); }

/* 7. Case Dossier */
.style-dossier {
  --paper: #e9dec8;
  --ink: #24211d;
  --muted: #65594a;
  --accent: #8f2d22;
  --accent-contrast: #fdf5ea;
  --line: rgba(36, 33, 29, 0.26);
  --display-font: var(--font-report-swiss);
  --body-font: var(--font-report-swiss);
  --texture-opacity: 0.35;
  padding-top: 66px;
}
.style-dossier::after { inset: 16px; border: 1.5px solid rgba(36, 33, 29, 0.32); }
.style-dossier .focus-panel { padding: 20px; background: rgba(255, 250, 238, 0.38); border: 1px solid var(--ink); }
.style-dossier .metric-grid { border: 1.5px solid var(--ink); background: rgba(255, 250, 238, 0.26); }
.style-dossier .metric-cell { border-right: 1.5px solid var(--ink); }

/* 8. Thermal Receipt */
.style-receipt {
  --paper: #faf9f5;
  --ink: #1a1a18;
  --muted: #5c5c56;
  --accent: #1a1a18;
  --accent-contrast: #faf9f5;
  --line: rgba(26, 26, 24, 0.28);
  --display-font: var(--font-report-mono);
  --body-font: var(--font-report-mono);
  --texture-opacity: 0.06;
  max-width: 560px;
  margin-inline: auto;
  padding: 36px 32px;
  border-top: 6px dashed var(--ink);
  border-bottom: 6px dashed var(--ink);
}
.style-receipt .report-header { border-bottom: 1px dashed var(--ink); }
.style-receipt .brand-mark,
.style-receipt .material-rule,
.style-receipt .report-corner { display: none; }
.style-receipt .title-block { text-align: center; padding: 20px 0; }
.style-receipt .title-block h1 { font-size: 22px; margin-inline: auto; }
.style-receipt .title-meta { justify-content: center; }
.style-receipt .focus-panel { grid-template-columns: 28px 1fr; gap: 12px; border-block: 1px dashed var(--ink); }
.style-receipt .metric-grid { display: block; border-block: 1.5px dashed var(--ink); }
.style-receipt .metric-cell { display: grid; grid-template-columns: 1fr auto; gap: 8px; padding: 9px 0; border-right: 0; border-bottom: 1px dotted var(--line); min-height: 0; }
.style-receipt .metric-cell:last-child { border-bottom: 0; }
.style-receipt .metric-cell strong { font-size: 20px; margin: 0; }
.style-receipt .detail-grid { grid-template-columns: 1fr; }
.style-receipt .report-signoff { flex-wrap: wrap; border-top: 1px dashed var(--ink); }

/* 9. Magic Prophet Broadsheet */
.style-magic-prophet {
  --paper: #eadec4;
  --ink: #1e1915;
  --muted: #63533e;
  --accent: #6e4e1e;
  --accent-contrast: #fbf4e4;
  --line: rgba(30, 25, 21, 0.25);
  --display-font: var(--font-report-engraved);
  --body-font: var(--font-report-editorial);
  --texture-opacity: 0.34;
}
.style-magic-prophet .report-header { display: none; }
.style-magic-prophet .title-block { padding: 18px 0 18px; text-align: center; border-bottom: 1px solid var(--ink); }
.style-magic-prophet .title-block h1 { max-width: none; margin-inline: auto; font-size: clamp(24px, 3.6vw, 32px); }
.style-magic-prophet .title-meta { justify-content: center; }
.style-magic-prophet .focus-panel { border-block: 3px double var(--ink); background: rgba(255, 248, 232, 0.28); padding: 20px; }
.style-magic-prophet .detail-grid { border-top: 3px double var(--ink); }

/* 10. Engineering Blueprint */
.style-blueprint {
  --paper: #0f2d4a;
  --ink: #edf5fc;
  --muted: #a6c4de;
  --accent: #6cd4ff;
  --accent-contrast: #0f2d4a;
  --line: rgba(166, 196, 222, 0.34);
  --display-font: var(--font-report-swiss);
  --body-font: var(--font-report-swiss);
  --texture-opacity: 0.03;
  border: 2px solid rgba(108, 212, 255, 0.65);
}
.style-blueprint::after {
  background-image:
    linear-gradient(rgba(108, 212, 255, 0.09) 1px, transparent 1px),
    linear-gradient(90deg, rgba(108, 212, 255, 0.09) 1px, transparent 1px);
  background-size: 20px 20px;
}
.style-blueprint .report-header { border: 1px solid var(--line); padding: 12px; }
.style-blueprint .focus-panel { border: 1px solid var(--accent); padding: 20px; margin-top: 14px; }
.style-blueprint .metric-grid { border: 1px solid var(--line); }
.style-blueprint .metric-cell { border-right: 1px solid var(--line); }
.style-blueprint .detail-section { border: 1px solid var(--line); padding: 16px; }
.style-blueprint .detail-grid { border-top: 0; gap: 14px; }

/* 11. Midnight Ledger */
.style-ledger {
  --paper: #121820;
  --ink: #eae4d7;
  --muted: #9da6b3;
  --accent: #c89d54;
  --accent-contrast: #121820;
  --line: rgba(200, 157, 84, 0.28);
  --display-font: var(--font-report-memo);
  --body-font: var(--font-report-swiss);
  --texture-opacity: 0.03;
}
.style-ledger::after { inset: 16px; border: 1.5px solid rgba(200, 157, 84, 0.38); }
.style-ledger .report-header { border-bottom: 2px double var(--accent); }
.style-ledger .focus-panel { border-block: 2px double var(--accent); }
.style-ledger .metric-grid { border: 1px solid var(--accent); }
.style-ledger .metric-cell { border-right: 1px solid var(--accent); }
.style-ledger .metric-cell strong { color: var(--accent); }
.style-ledger .detail-grid { border-top: 2px double var(--accent); }

/* 12. Terminal Dispatch */
.style-terminal {
  --paper: #0d1117;
  --ink: #d1fae5;
  --muted: #6ee7b7;
  --accent: #34d399;
  --accent-contrast: #06130d;
  --line: rgba(52, 211, 153, 0.24);
  --display-font: var(--font-report-mono);
  --body-font: var(--font-report-mono);
  --texture-opacity: 0.02;
  border: 2px solid #1f2e3a;
}
.style-terminal .report-header { border-bottom: 1px dashed var(--accent); }
.style-terminal .focus-panel { border: 1px solid var(--accent); padding: 18px; }
.style-terminal .metric-grid { gap: 8px; border: 0; }
.style-terminal .metric-cell { border: 1px solid var(--line); }

@page { size: A4; margin: 10mm; }
@media print {
  body { margin: 0; padding: 0; }
  .report-sheet { box-shadow: none !important; min-height: auto; }
}
`;
