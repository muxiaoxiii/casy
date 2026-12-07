export type PersonalReportKind = "morning" | "evening" | "todo" | "weekly";
export type BriefingSealTone = "none" | "oxblood" | "gold";
export type BriefingTone = "light" | "paper" | "dark";
export type BriefingCategory = "editorial" | "firm" | "archival" | "craft";
export type BriefingLayoutKind =
  | "broadsheet"
  | "memo"
  | "redline"
  | "swiss"
  | "literary"
  | "prophet"
  | "dossier"
  | "receipt"
  | "blueprint"
  | "ledger"
  | "terminal";

export interface BriefingStyleOption {
  id: string;
  name: string;
  label: string;
  tagline: string;
  desc: string;
  layout: BriefingLayoutKind;
  fontLabel: string;
  kickerByKind?: Partial<Record<PersonalReportKind, string>>;
  category: BriefingCategory;
  seal: BriefingSealTone;
  tone: BriefingTone;
  themeColor: string;
  recommendedFor: PersonalReportKind[];
}

export interface CollectibleCopyMeta {
  heading: string;
  kicker: string;
  note: string;
  edition: string;
}

export const COLLECTIBLE_COPY: Record<string, CollectibleCopyMeta> = {
  "magic-prophet": {
    heading: "预言家日报 · 号外版",
    kicker: "DAILY PROPHET BROADSHEET",
    note: "",
    edition: "THE DAILY PROPHET",
  },
  botanical: {
    heading: "林间素笺日志",
    kicker: "BOTANICAL FOLIO",
    note: "",
    edition: "CASY WORKLOG",
  },
  receipt: {
    heading: "核销凭条",
    kicker: "DISPATCH RECEIPT",
    note: "",
    edition: "LEDGER SLIP",
  },
};

export const BRIEFING_STYLES: BriefingStyleOption[] = [
  {
    id: "gazette",
    name: "FT Gazette",
    label: "金融时报晨晚刊",
    tagline: "三文鱼暖纸 · 多栏报刊版式",
    desc: "仿金融时报经典粉棕报纸纸面、双线报头与分栏排版，适合日常晨晚报与周度汇总。",
    layout: "broadsheet",
    fontLabel: "Playfair Display + 思源宋体",
    kickerByKind: {
      morning: "CASY DISPATCH · 法务晨报",
      evening: "CASY DISPATCH · 法务晚刊",
      todo: "CASY DISPATCH · 行动专刊",
      weekly: "CASY DISPATCH · 法务周刊",
    },
    category: "editorial",
    seal: "none",
    tone: "paper",
    themeColor: "#990F3D",
    recommendedFor: ["morning", "evening", "weekly"],
  },
  {
    id: "partner-brief",
    name: "Counsel Memorandum",
    label: "合伙人备忘录",
    tagline: "律所制式 · TO/FROM/RE 网格",
    desc: "参考国际律所备忘录版式，顶部保留收发件与事由四栏索引，正文严肃克制。",
    layout: "memo",
    fontLabel: "EB Garamond + 思源宋体",
    kickerByKind: {
      morning: "INTERNAL MEMORANDUM · 早间简报",
      evening: "INTERNAL MEMORANDUM · 晚间汇总",
      todo: "INTERNAL MEMORANDUM · 待办清单",
      weekly: "INTERNAL MEMORANDUM · 周度备忘",
    },
    category: "firm",
    seal: "gold",
    tone: "paper",
    themeColor: "#14243E",
    recommendedFor: ["morning", "weekly", "evening"],
  },
  {
    id: "redline-brief",
    name: "Redline Dispatch",
    label: "红头法务专报",
    tagline: "居中朱红文头 · 双红通栏线",
    desc: "标准法律工作专报结构，居中朱红刊头、文号栏与双红隔断线，条理清晰便于打印批注。",
    layout: "redline",
    fontLabel: "LXGW Neo ZhiSong / 思源宋体",
    kickerByKind: {
      morning: "法务工作简报 · 晨间版",
      evening: "法务工作简报 · 晚间汇总",
      todo: "法务督办专报 · 待办清单",
      weekly: "法务工作简报 · 周报",
    },
    category: "firm",
    seal: "none",
    tone: "light",
    themeColor: "#C8161D",
    recommendedFor: ["morning", "evening", "weekly"],
  },
  {
    id: "swiss-grid",
    name: "Swiss Grid",
    label: "瑞士国际主义网格",
    tagline: "1px 建筑感框线 · 无衬线高对比",
    desc: "纯粹瑞士平面主义结构，外露细边框单元、紧凑等宽数据指标与明晰红黑重点。",
    layout: "swiss",
    fontLabel: "Plus Jakarta Sans + 思源黑体",
    kickerByKind: {
      morning: "CASE SCHEDULE // MORNING GRID",
      evening: "CASE SCHEDULE // EVENING AUDIT",
      todo: "ACTION MATRIX // PRIORITY QUEUE",
      weekly: "WEEKLY LEDGER // CADENCE GRID",
    },
    category: "editorial",
    seal: "none",
    tone: "light",
    themeColor: "#E03C31",
    recommendedFor: ["morning", "todo"],
  },
  {
    id: "scroll",
    name: "Xuan Scroll",
    label: "宣纸朱批手札",
    tagline: "温润熟宣 · 霞鹜文楷 + 印章",
    desc: "暖黄宣纸基底配霞鹜文楷手写体韵味与朱砂印泥点缀，阅读体验安静舒朗。",
    layout: "literary",
    fontLabel: "EB Garamond + 霞鹜文楷",
    kickerByKind: {
      morning: "案头手札 · 晨间记要",
      evening: "案头手札 · 晚间归档",
      todo: "案头手札 · 待办条陈",
      weekly: "案头手札 · 周度梳理",
    },
    category: "craft",
    seal: "oxblood",
    tone: "paper",
    themeColor: "#9E3B2E",
    recommendedFor: ["evening", "weekly"],
  },
  {
    id: "botanical",
    name: "Botanical Folio",
    label: "林间素笺日志",
    tagline: "鼠尾草绿框 · 楷体低噪排印",
    desc: "低饱和草木灰绿双框与清雅楷体排印，降低多案并发时的视觉疲劳。",
    layout: "literary",
    fontLabel: "Playfair Display + 霞鹜文楷",
    kickerByKind: {
      morning: "QUIET FOLIO · MORNING BRIEF",
      evening: "QUIET FOLIO · EVENING SUMMARY",
      todo: "QUIET FOLIO · TASK SHEET",
      weekly: "QUIET FOLIO · WEEKLY INDEX",
    },
    category: "craft",
    seal: "none",
    tone: "paper",
    themeColor: "#2D4732",
    recommendedFor: ["evening", "morning"],
  },
  {
    id: "dossier",
    name: "Case Dossier",
    label: "牛皮纸立卷归档",
    tagline: "卷宗耳标 · CASE RECORD 戳记",
    desc: "模拟实体牛皮纸案卷袋结构，含左上角立卷标签耳廓与印章式归档核对框。",
    layout: "dossier",
    fontLabel: "JetBrains Mono + 思源黑体",
    kickerByKind: {
      morning: "ARCHIVE DOSSIER · DAILY LOG",
      evening: "ARCHIVE DOSSIER · CLOSING RECORD",
      todo: "ARCHIVE DOSSIER · ACTION DOCKET",
      weekly: "ARCHIVE DOSSIER · WEEKLY FILE",
    },
    category: "archival",
    seal: "none",
    tone: "paper",
    themeColor: "#8F2D22",
    recommendedFor: ["todo", "evening"],
  },
  {
    id: "receipt",
    name: "Thermal Receipt",
    label: "热敏核销凭条",
    tagline: "560px 窄幅锯齿 · 虚线逐项核销",
    desc: "极简窄幅锯齿热敏纸小票排印，突出勾选待办与硬性截止日，适合快速扫码核销。",
    layout: "receipt",
    fontLabel: "JetBrains Mono + 等宽黑体",
    kickerByKind: {
      morning: "MORNING CHECKLIST SLIP",
      evening: "EOD SETTLEMENT SLIP",
      todo: "ACTION CHECKLIST SLIP",
      weekly: "WEEKLY SUMMARY SLIP",
    },
    category: "craft",
    seal: "none",
    tone: "light",
    themeColor: "#1A1A18",
    recommendedFor: ["todo", "evening"],
  },
  {
    id: "magic-prophet",
    name: "Prophet Broadsheet",
    label: "预言家号外",
    tagline: "仿旧报版 · 雕版铭文双栏头版",
    desc: "采用 Cinzel 雕版衬线与古典对开报头设计，去除了多余装饰框与空泛标语。",
    layout: "prophet",
    fontLabel: "Cinzel + 思源宋体",
    kickerByKind: {
      morning: "MORNING EDITION · SPECIAL DISPATCH",
      evening: "EVENING EDITION · FINAL DISPATCH",
      todo: "ACTION GAZETTE · PRIORITY DISPATCH",
      weekly: "WEEKLY CHRONICLE · BROADSHEET",
    },
    category: "archival",
    seal: "oxblood",
    tone: "paper",
    themeColor: "#6E4E1E",
    recommendedFor: ["evening", "weekly"],
  },
  {
    id: "blueprint",
    name: "Engineering Blueprint",
    label: "工程蓝图排期单",
    tagline: "普鲁士蓝底 · CAD 工程图签框",
    desc: "深蓝方格制图纸面搭配右下角标准图签区，适合多节点程序排期与管辖期限总览。",
    layout: "blueprint",
    fontLabel: "JetBrains Mono + Plus Jakarta Sans",
    kickerByKind: {
      morning: "CAD SCHEDULE // DWG REV.A",
      evening: "CAD WORKLOG // DWG REV.E",
      todo: "CAD ACTION PLAN // CRITICAL PATH",
      weekly: "CAD MASTER TIMELINE // WEEKLY",
    },
    category: "archival",
    seal: "none",
    tone: "dark",
    themeColor: "#1E5280",
    recommendedFor: ["todo", "morning"],
  },
  {
    id: "ledger",
    name: "Midnight Ledger",
    label: "深夜账房总账",
    tagline: "墨黑金线 · 表格式晚间复盘",
    desc: "低眩光深灰纸面配烫金细线与等宽数字列，适合夜间整理案卷台账。",
    layout: "ledger",
    fontLabel: "EB Garamond + JetBrains Mono",
    kickerByKind: {
      morning: "GENERAL LEDGER · AM OPENING",
      evening: "GENERAL LEDGER · PM CLOSING",
      todo: "GENERAL LEDGER · OPEN ENTRIES",
      weekly: "GENERAL LEDGER · WEEKLY AUDIT",
    },
    category: "firm",
    seal: "gold",
    tone: "dark",
    themeColor: "#C89D54",
    recommendedFor: ["evening", "weekly"],
  },
  {
    id: "terminal",
    name: "Terminal Dispatch",
    label: "极客终端简报",
    tagline: "等宽命令行 · 荧光绿结构树",
    desc: "高对比深色终端输出格式，等宽字体对齐案号与截止日，信息密度高且零冗余装饰。",
    layout: "terminal",
    fontLabel: "JetBrains Mono",
    kickerByKind: {
      morning: "$ casy brief --mode=morning",
      evening: "$ casy brief --mode=evening",
      todo: "$ casy brief --mode=todo",
      weekly: "$ casy brief --mode=weekly",
    },
    category: "archival",
    seal: "none",
    tone: "dark",
    themeColor: "#10B981",
    recommendedFor: ["todo", "evening"],
  },
];

export const LEGACY_STYLE_FALLBACKS: Record<string, string> = {
  vogue: "gazette",
  chronicle: "scroll",
  typewriter: "partner-brief",
  telegraph: "terminal",
  "classified-file": "dossier",
  bauhaus: "swiss-grid",
  brutalist: "swiss-grid",
  "japanese-editorial": "botanical",
  glassmorphism: "ledger",
  "kinetic-poster": "swiss-grid",
  "newspaper-archive": "magic-prophet",
  letterpress: "redline-brief",
  "warm-editorial": "gazette",
  monograph: "partner-brief",
  notebook: "scroll",
  memoir: "scroll",
  atelier: "botanical",
  "narrative-air": "botanical",
  "editorial-warm": "gazette",
  "nordic-frost": "swiss-grid",
  "forest-folio": "botanical",
  "cyber-hud": "terminal",
  "editorial-noir": "ledger",
  "vintage-journal": "magic-prophet",
  executive: "partner-brief",
  "linen-ledger": "partner-brief",
  "terracotta-folio": "redline-brief",
  herbarium: "botanical",
  "lunar-log": "blueprint",
  airmail: "dossier",
  polaroid: "dossier",
  ticket: "receipt",
  "vinyl-record": "ledger",
  passport: "dossier",
  tarot: "ledger",
  "bank-note": "partner-brief",
  steampunk: "magic-prophet",
  "wax-sealed-parchment": "scroll",
};

export const BRIEFING_STYLE_MAP = Object.fromEntries(
  BRIEFING_STYLES.map((s) => [s.id, s])
) as Record<string, BriefingStyleOption>;

export function resolveBriefingStyle(styleId?: string): BriefingStyleOption {
  if (styleId) {
    if (BRIEFING_STYLE_MAP[styleId]) return BRIEFING_STYLE_MAP[styleId];
    const mapped = LEGACY_STYLE_FALLBACKS[styleId];
    if (mapped && BRIEFING_STYLE_MAP[mapped]) return BRIEFING_STYLE_MAP[mapped];
  }
  return BRIEFING_STYLES[0];
}
