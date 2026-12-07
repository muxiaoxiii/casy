// SIL OFL 1.1 Commercial-Free Typography Definitions for Exported Reports & Briefings
// Latin display/mono faces are bundled under /fonts/*.woff2 (embedded as base64 data URIs on export).
// CJK faces prioritize locally-installed SIL OFL open-source families first, then progressive web fallback.

export const REPORT_FONTS_CSS = `
@import url('https://fonts.googleapis.com/css2?family=LXGW+WenKai:wght@400;700&family=Noto+Sans+SC:wght@400;600;700&family=Noto+Serif+SC:wght@500;700&display=swap');

@font-face {
  font-family: 'Playfair Display';
  font-style: normal;
  font-weight: 700;
  font-display: swap;
  src: url('/fonts/PlayfairDisplay-Bold.woff2') format('woff2');
}

@font-face {
  font-family: 'Cinzel';
  font-style: normal;
  font-weight: 700;
  font-display: swap;
  src: url('/fonts/Cinzel-Bold.woff2') format('woff2');
}

@font-face {
  font-family: 'EB Garamond';
  font-style: normal;
  font-weight: 600;
  font-display: swap;
  src: url('/fonts/EBGaramond-SemiBold.woff2') format('woff2');
}

@font-face {
  font-family: 'Plus Jakarta Sans';
  font-style: normal;
  font-weight: 700;
  font-display: swap;
  src: url('/fonts/PlusJakartaSans-Bold.woff2') format('woff2');
}

@font-face {
  font-family: 'JetBrains Mono';
  font-style: normal;
  font-weight: 400;
  font-display: swap;
  src: url('/fonts/JetBrainsMono-Regular.woff2') format('woff2');
}

:root {
  --font-report-editorial: 'Playfair Display', 'LXGW Neo ZhiSong Plus', 'LXGW Neo ZhiSong', 'Source Han Serif CN', 'Source Han Serif SC', 'Noto Serif CJK SC', 'Noto Serif SC', 'Songti SC', 'STSong', Georgia, serif;
  --font-report-engraved: 'Cinzel', 'Playfair Display', 'Source Han Serif CN', 'Source Han Serif SC', 'Noto Serif CJK SC', 'Noto Serif SC', 'Songti SC', serif;
  --font-report-memo: 'EB Garamond', 'Source Han Serif CN', 'Source Han Serif SC', 'Noto Serif CJK SC', 'Noto Serif SC', 'Songti SC', Georgia, serif;
  --font-report-wenkai: 'EB Garamond', 'LXGW WenKai GB', 'LXGW WenKai', 'LXGW WenKai TC', 'Kaiti SC', 'STKaiti', serif;
  --font-report-swiss: 'Plus Jakarta Sans', 'LXGW Neo XiHei Plus', 'LXGW Neo XiHei', 'Source Han Sans CN', 'Source Han Sans SC', 'Noto Sans CJK SC', 'Noto Sans SC', 'PingFang SC', -apple-system, sans-serif;
  --font-report-mono: 'JetBrains Mono', 'LXGW WenKai Mono GB', 'Source Han Mono', 'Source Han Mono SC', 'SF Mono', Menlo, Consolas, ui-monospace, monospace;
}
`;
