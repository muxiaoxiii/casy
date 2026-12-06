import React, { useEffect, useState } from "react";
import {
  AlertTriangle,
  ArrowDown,
  ArrowUp,
  BookOpen,
  CalendarClock,
  Check,
  CheckCircle2,
  Cloud,
  DownloadCloud,
  ExternalLink,
  Eye,
  EyeOff,
  FlaskConical,
  FolderCog,
  FolderOpen,
  KeyRound,
  Lock,
  Mail,
  Palette,
  Plus,
  RefreshCw,
  RotateCcw,
  Settings,
  Sparkles,
  Trash2,
  UploadCloud,
  UserCheck,
  Volume2,
  VolumeX,
  X,
} from "lucide-react";
import { CustomSelect } from "./ui/Primitives";
import { api, localTodayYmd } from "../lib/ipc";
import { useOverlayEscape } from "../lib/keyboard";
import { useAnimatedPresence } from "../lib/motion";
import { isSoundEnabled, setSoundEnabled } from "../lib/sound";
import { APP_IDENTIFIER, APP_VERSION } from "../lib/version";
import {
  CASY_THEMES,
  type AiConfigStatus,
  type AiTestResult,
  type DeadlineResult,
  type DossierRoot,
  type FeishuConfigStatus,
  type LegalPlaybook,
  type Matter,
  type PocketRuleConfig,
  type SandboxStatus,
  type StatutoryRuleMeta,
  type ThemeId,
  type WebDavConfigStatus,
  type WebDavTestResult,
} from "../lib/types";

interface MailItem {
  subject?: string;
  sender?: string;
  date?: string;
  snippet?: string;
  folder_path?: string;
  case_tag?: string;
}

const AI_PRESETS = [
  {
    id: "mimo",
    label: "小米 MiMo",
    providerLabel: "小米 MiMo",
    baseUrl: "https://api.xiaomimimo.com/v1",
    defaultModel: "mimo-v2.6-pro",
    fastModel: "mimo-v2.6-flash",
    extraModels: [] as string[],
    hint: "兼容现有 MiMo 旗舰 Pro / 极速 Flash 模型",
  },
  {
    id: "deepseek",
    label: "DeepSeek",
    providerLabel: "DeepSeek",
    baseUrl: "https://api.deepseek.com/v1",
    defaultModel: "deepseek-chat",
    fastModel: "deepseek-chat",
    extraModels: ["deepseek-reasoner"],
    hint: "支持 deepseek-chat (V3) 与 deepseek-reasoner (R1)",
  },
  {
    id: "openai",
    label: "OpenAI",
    providerLabel: "OpenAI",
    baseUrl: "https://api.openai.com/v1",
    defaultModel: "gpt-4o",
    fastModel: "gpt-4o-mini",
    extraModels: ["o3-mini"],
    hint: "官方 OpenAI 接口或兼容中转网关",
  },
  {
    id: "qwen",
    label: "通义千问 Qwen",
    providerLabel: "通义千问 Qwen",
    baseUrl: "https://dashscope.aliyuncs.com/compatible-mode/v1",
    defaultModel: "qwen-plus",
    fastModel: "qwen-turbo",
    extraModels: ["qwen-max"],
    hint: "阿里云百炼 OpenAI 兼容模式",
  },
  {
    id: "glm",
    label: "智谱 GLM",
    providerLabel: "智谱 GLM",
    baseUrl: "https://open.bigmodel.cn/api/paas/v4",
    defaultModel: "glm-4-plus",
    fastModel: "glm-4-flash",
    extraModels: [],
    hint: "智谱 BigModel 开放平台 v4",
  },
  {
    id: "kimi",
    label: "Kimi / Moonshot",
    providerLabel: "Kimi / Moonshot",
    baseUrl: "https://api.moonshot.cn/v1",
    defaultModel: "moonshot-v1-32k",
    fastModel: "moonshot-v1-8k",
    extraModels: ["moonshot-v1-128k"],
    hint: "月之暗面长上下文模型",
  },
  {
    id: "ollama",
    label: "Ollama 本地",
    providerLabel: "Ollama 本地",
    baseUrl: "http://127.0.0.1:11434/v1",
    defaultModel: "qwen2.5:14b",
    fastModel: "qwen2.5:7b",
    extraModels: ["llama3.1:8b"],
    hint: "本机离线大模型，无需 API Key，资料不出本机",
  },
  {
    id: "custom",
    label: "自定义兼容接口",
    providerLabel: "自定义 AI 接口",
    baseUrl: "",
    defaultModel: "",
    fastModel: "",
    extraModels: [],
    hint: "填写任意 OpenAI Chat Completions 兼容端点（OneAPI / vLLM / OpenRouter）",
  },
] as const;

export type SettingsTab =
  | "appearance"
  | "ai"
  | "sandbox"
  | "feishu"
  | "webdav"
  | "pocket"
  | "playbooks"
  | "dadaduck"
  | "deadlines_mail";

interface Props {
  open: boolean;
  initialTab?: SettingsTab;
  onClose: () => void;
  matters: Matter[];
  theme: ThemeId;
  onChangeTheme: (t: ThemeId) => void;
  sandboxStatus?: SandboxStatus | null;
  seedingDemo?: boolean;
  onSeedDemoData?: () => void;
  onSeedMegaDossier?: () => Promise<void> | void;
  onMutated: () => void;
  onRefreshWorkbench?: () => void;
  onOpenDuckProfiles: () => void;
  onPreviewDuckEgg: () => void;
  onTriggerSeal: (title: string, subtitle?: string, tone?: "oxblood" | "gold") => void;
}

export const SettingsModal: React.FC<Props> = ({
  open,
  initialTab,
  onClose,
  matters,
  theme,
  onChangeTheme,
  sandboxStatus,
  seedingDemo,
  onSeedDemoData,
  onSeedMegaDossier,
  onMutated,
  onRefreshWorkbench,
  onOpenDuckProfiles,
  onPreviewDuckEgg,
  onTriggerSeal,
}) => {
  const [tab, setTab] = useState<SettingsTab>(initialTab ?? "appearance");
  const [soundOn, setSoundOn] = useState(() => isSoundEnabled());
  const [localSandbox, setLocalSandbox] = useState<SandboxStatus | null>(sandboxStatus ?? null);
  const [sandboxBusy, setSandboxBusy] = useState(false);
  const [sandboxMsg, setSandboxMsg] = useState<string | null>(null);
  const { shouldRender, state } = useAnimatedPresence(open, 170);

  useOverlayEscape(open, onClose);

  // Feishu bidirectional sync local config
  const [feishuStatus, setFeishuStatus] = useState<FeishuConfigStatus | null>(null);
  const [fsAppId, setFsAppId] = useState("");
  const [fsAppSecret, setFsAppSecret] = useState("");
  const [fsTokenOrUrl, setFsTokenOrUrl] = useState("");
  const [fsBusy, setFsBusy] = useState<"save" | "pull" | "push" | null>(null);
  const [fsError, setFsError] = useState<string | null>(null);

  // WebDAV database sync & cloud root mapping
  const [wdStatus, setWdStatus] = useState<WebDavConfigStatus | null>(null);
  const [wdEndpoint, setWdEndpoint] = useState("");
  const [wdUsername, setWdUsername] = useState("");
  const [wdPassword, setWdPassword] = useState("");
  const [wdShowPw, setWdShowPw] = useState(false);
  const [wdRemoteDir, setWdRemoteDir] = useState("CasySync");
  const [wdDeviceLabel, setWdDeviceLabel] = useState("");
  const [wdAutoAudit, setWdAutoAudit] = useState(true);
  const [wdMappings, setWdMappings] = useState<Record<string, string>>({});
  const [wdRoots, setWdRoots] = useState<DossierRoot[]>([]);
  const [wdBusy, setWdBusy] = useState<"save" | "test" | "push" | "pull" | "root" | null>(null);
  const [wdError, setWdError] = useState<string | null>(null);
  const [wdTestRes, setWdTestRes] = useState<WebDavTestResult | null>(null);
  const [wdSyncMsg, setWdSyncMsg] = useState<string | null>(null);

  // Pocket 3-formula rules
  const [rules, setRules] = useState<PocketRuleConfig | null>(null);
  const [savingRules, setSavingRules] = useState(false);

  // Legal Playbooks (~/.casy-next/legal_playbooks.json)
  const [playbooks, setPlaybooks] = useState<LegalPlaybook[]>([]);
  const [selectedPbId, setSelectedPbId] = useState("");
  const [pbDraft, setPbDraft] = useState<LegalPlaybook | null>(null);
  const [pbSaving, setPbSaving] = useState(false);

  // Deadlines calculator + Maiia check
  const [deadlineRules, setDeadlineRules] = useState<StatutoryRuleMeta[]>([]);
  const [ruleId, setRuleId] = useState("patent_invalid_response_1m");
  const [baseDate, setBaseDate] = useState(() => localTodayYmd());
  const [customAmount, setCustomAmount] = useState("");
  const [deadlineRes, setDeadlineRes] = useState<DeadlineResult | null>(null);
  const [targetMatter, setTargetMatter] = useState(matters[0]?.matterCode || "");
  const [mails, setMails] = useState<MailItem[]>([]);
  const [mailOnline, setMailOnline] = useState(false);
  const [loadingMail, setLoadingMail] = useState(false);

  useEffect(() => {
    if (sandboxStatus) setLocalSandbox(sandboxStatus);
  }, [sandboxStatus]);

  const [aiStatus, setAiStatus] = useState<AiConfigStatus | null>(null);
  const [aiProviderLabel, setAiProviderLabel] = useState("小米 MiMo");
  const [aiBaseUrl, setAiBaseUrl] = useState("");
  const [aiApiKey, setAiApiKey] = useState("");
  const [aiShowKey, setAiShowKey] = useState(false);
  const [aiClearKey, setAiClearKey] = useState(false);
  const [aiDefaultModel, setAiDefaultModel] = useState("mimo-v2.6-pro");
  const [aiFastModel, setAiFastModel] = useState("mimo-v2.6-flash");
  const [aiExtraModelsText, setAiExtraModelsText] = useState("");
  const [aiBusy, setAiBusy] = useState<"save" | "test" | null>(null);
  const [aiError, setAiError] = useState<string | null>(null);
  const [aiTestResult, setAiTestResult] = useState<AiTestResult | null>(null);

  useEffect(() => {
    if (!open) return;
    setTab(initialTab ?? "appearance");
    setFsError(null);
    setSandboxMsg(null);
    setAiError(null);
    setAiTestResult(null);
    setAiShowKey(false);
    api
      .aiGetConfigStatus()
      .then((st) => {
        setAiStatus(st);
        setAiProviderLabel(st.providerLabel || "小米 MiMo");
        setAiBaseUrl(st.baseUrl || "");
        setAiApiKey("");
        setAiClearKey(false);
        setAiDefaultModel(st.defaultModel || "");
        setAiFastModel(st.fastModel || "");
        setAiExtraModelsText((st.extraModels || []).join(", "));
      })
      .catch(() => {});
    api.getSandboxStatus().then(setLocalSandbox).catch(() => {});
    api
      .feishuGetStatus()
      .then((st) => {
        setFeishuStatus(st);
        setFsAppId(st.appId || "");
        setFsAppSecret("");
        setFsTokenOrUrl(st.appUrl || st.appToken || "");
      })
      .catch(() => {});
    setWdError(null);
    setWdTestRes(null);
    setWdSyncMsg(null);
    api
      .webdavGetStatus()
      .then((st) => {
        setWdStatus(st);
        setWdEndpoint(st.endpoint || "");
        setWdUsername(st.username || "");
        setWdPassword("");
        setWdRemoteDir(st.remoteDir || "CasySync");
        setWdDeviceLabel(st.deviceLabel || "");
        setWdAutoAudit(st.autoAuditCloudRoots);
        setWdMappings(st.localRootMappings || {});
      })
      .catch(() => {});
    api
      .dossierSummary()
      .then((s) => setWdRoots(s.roots || []))
      .catch(() => {});
    api.pocketGetRules().then(setRules).catch(() => {});
    api
      .listPlaybooks()
      .then((list) => {
        setPlaybooks(list);
        if (list[0]) {
          setSelectedPbId(list[0].id);
          setPbDraft(JSON.parse(JSON.stringify(list[0])) as LegalPlaybook);
        }
      })
      .catch(() => {});
    api.listDeadlineRules().then(setDeadlineRules).catch(() => {});
  }, [open, initialTab]);

  useEffect(() => {
    if (!targetMatter && matters[0]?.matterCode) {
      setTargetMatter(matters[0].matterCode);
    }
  }, [matters, targetMatter]);

  useEffect(() => {
    if (!open || !baseDate) return;
    const customNum = customAmount.trim() ? Number(customAmount) : undefined;
    api.calculateDeadline(ruleId, baseDate, customNum).then(setDeadlineRes).catch(() => {});
  }, [open, ruleId, baseDate, customAmount]);

  if (!shouldRender) return null;

  const loadMail = async () => {
    setLoadingMail(true);
    try {
      const res = await api.maiiaDigest(15, false);
      setMailOnline(Boolean(res.online));
      setMails(Array.isArray(res.items) ? (res.items as MailItem[]) : []);
    } finally {
      setLoadingMail(false);
    }
  };

  const parseExtraModels = (raw: string) =>
    raw
      .split(/[,，\n\r]+/)
      .map((s) => s.trim())
      .filter(Boolean);

  const buildAiSaveInput = () => ({
    providerLabel: aiProviderLabel.trim() || "自定义 AI 接口",
    baseUrl: aiBaseUrl.trim(),
    apiKey: aiApiKey.trim() ? aiApiKey.trim() : undefined,
    clearApiKey: aiClearKey || undefined,
    defaultModel: aiDefaultModel.trim(),
    fastModel: aiFastModel.trim(),
    extraModels: parseExtraModels(aiExtraModelsText),
  });

  const handleTestAi = async () => {
    setAiError(null);
    setAiTestResult(null);
    setAiBusy("test");
    try {
      const res = await api.aiTestConnection(buildAiSaveInput());
      setAiTestResult(res);
      if (!res.ok && res.error) {
        setAiError(res.error);
      }
    } catch (e) {
      setAiError(String(e));
    } finally {
      setAiBusy(null);
    }
  };

  const handleSaveAi = async () => {
    setAiError(null);
    setAiTestResult(null);
    setAiBusy("save");
    try {
      const updated = await api.aiSaveConfig(buildAiSaveInput());
      setAiStatus(updated);
      setAiProviderLabel(updated.providerLabel);
      setAiBaseUrl(updated.baseUrl);
      setAiApiKey("");
      setAiClearKey(false);
      setAiDefaultModel(updated.defaultModel);
      setAiFastModel(updated.fastModel);
      setAiExtraModelsText((updated.extraModels || []).join(", "));
      window.dispatchEvent(new Event("casy:ai-config-updated"));
      onRefreshWorkbench?.();
      onTriggerSeal(
        "AI 模型与接口配置已保存",
        `${updated.providerLabel} · 主模型 ${updated.defaultModel || "未指定"}`,
        "gold"
      );
    } catch (e) {
      setAiError(String(e));
    } finally {
      setAiBusy(null);
    }
  };

  const saveFeishuConfigOnly = async () => {
    setFsError(null);
    setFsBusy("save");
    try {
      const updated = await api.feishuSaveConfig({
        appId: fsAppId.trim(),
        appSecret: fsAppSecret.trim() ? fsAppSecret.trim() : undefined,
        appTokenOrUrl: fsTokenOrUrl.trim(),
      });
      setFeishuStatus(updated);
      setFsAppSecret("");
      if (updated.appUrl) setFsTokenOrUrl(updated.appUrl);
      onRefreshWorkbench?.();
      onTriggerSeal("飞书连接配置已保存", "密钥仅保存在本机 ~/.casy-next/feishu_config.json", "gold");
    } catch (e) {
      setFsError(String(e));
    } finally {
      setFsBusy(null);
    }
  };

  const handleFeishuAction = async (mode: "pull" | "push") => {
    setFsError(null);
    setFsBusy(mode);
    try {
      const updated = await api.feishuSaveConfig({
        appId: fsAppId.trim(),
        appSecret: fsAppSecret.trim() ? fsAppSecret.trim() : undefined,
        appTokenOrUrl: fsTokenOrUrl.trim(),
      });
      setFeishuStatus(updated);
      setFsAppSecret("");
      const res = mode === "pull" ? await api.syncFeishuPull() : await api.syncFeishuPush();
      const refreshed = await api.feishuGetStatus().catch(() => updated);
      setFeishuStatus(refreshed);
      if (res.appUrl) setFsTokenOrUrl(res.appUrl);
      onRefreshWorkbench?.();
      onTriggerSeal(
        mode === "pull" ? "已从飞书拉取最新台账" : "飞书台账已推送同步",
        `同步案件 ${res.mattersCount} 宗 · 排期节点 ${res.nodesCount} 项`,
        "gold"
      );
    } catch (e) {
      setFsError(String(e));
    } finally {
      setFsBusy(null);
    }
  };

  const buildWebDavSaveInput = () => ({
    endpoint: wdEndpoint.trim(),
    username: wdUsername.trim(),
    password: wdPassword.trim() ? wdPassword.trim() : undefined,
    remoteDir: wdRemoteDir.trim() || "CasySync",
    deviceLabel: wdDeviceLabel.trim() || undefined,
    autoAuditCloudRoots: wdAutoAudit,
    localRootMappings: wdMappings,
  });

  const handleWebDavSave = async (silent = false) => {
    setWdError(null);
    setWdBusy("save");
    try {
      const st = await api.webdavSaveConfig(buildWebDavSaveInput());
      setWdStatus(st);
      setWdPassword("");
      setWdMappings(st.localRootMappings || {});
      if (!silent) {
        onTriggerSeal("WebDAV 同步配置已保存", `${st.remoteDir} · ${st.deviceLabel}`, "gold");
      }
      return st;
    } catch (e) {
      setWdError(String(e));
      return null;
    } finally {
      setWdBusy(null);
    }
  };

  const handleWebDavTest = async () => {
    setWdError(null);
    setWdTestRes(null);
    setWdBusy("test");
    try {
      const saved = await api.webdavSaveConfig(buildWebDavSaveInput());
      setWdStatus(saved);
      setWdPassword("");
      const res = await api.webdavTestConnection();
      setWdTestRes(res);
      if (res.remoteManifest) {
        setWdStatus((prev) => (prev ? { ...prev, lastRemoteManifest: res.remoteManifest } : prev));
      }
    } catch (e) {
      setWdError(String(e));
    } finally {
      setWdBusy(null);
    }
  };

  const handleWebDavSync = async (dir: "push" | "pull") => {
    setWdError(null);
    setWdSyncMsg(null);
    setWdBusy(dir);
    try {
      const saved = await api.webdavSaveConfig(buildWebDavSaveInput());
      setWdStatus(saved);
      setWdPassword("");
      const res = dir === "push" ? await api.webdavSyncPush() : await api.webdavSyncPull();
      const refreshed = await api.webdavGetStatus().catch(() => saved);
      setWdStatus(refreshed);
      const rootsSum = await api.dossierSummary().catch(() => null);
      if (rootsSum) setWdRoots(rootsSum.roots);
      setWdSyncMsg(
        dir === "push"
          ? `推送成功：${res.manifest.mattersCount} 宗案件 · ${res.manifest.nodesCount} 项节点 (${Math.round(res.bytes / 1024)} KB)`
          : `拉取替换成功：自动重映射 ${res.rebasedRoots} 个网盘目录${res.cloudAudit ? ` · 巡检新增 ${res.cloudAudit.addedCount} 份 / 待下载占位 ${res.cloudAudit.pendingCloudCount} 份` : ""}`
      );
      onRefreshWorkbench?.();
      onMutated();
      onTriggerSeal(
        dir === "push" ? "本地全库已推送至 WebDAV" : "已从云端安全拉取并重定位网盘",
        `${res.manifest.mattersCount} 宗案件 · ${res.manifest.dossierCount} 份卷宗`,
        "gold"
      );
    } catch (e) {
      setWdError(String(e));
    } finally {
      setWdBusy(null);
    }
  };

  return (
    <div
      className="casy-backdrop"
      data-state={state}
      style={{
        position: "fixed",
        inset: 0,
        zIndex: 84,
        background: "var(--c-overlay)",
        display: "grid",
        placeItems: "center",
        padding: 18,
      }}
      onClick={onClose}
    >
      <div
        className="ui-card casy-dialog"
        data-state={state}
        style={{
          width: "min(920px, 95vw)",
          height: "min(650px, 88vh)",
          display: "flex",
          flexDirection: "column",
          overflow: "hidden",
          boxShadow: "var(--c-shadow-pop)",
        }}
        onClick={(e) => e.stopPropagation()}
      >
        {/* Header */}
        <div
          style={{
            padding: "12px 18px",
            borderBottom: "1px solid var(--c-border-light)",
            display: "flex",
            justifyContent: "space-between",
            alignItems: "center",
          }}
        >
          <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
            <Settings size={16} style={{ color: "var(--c-primary)" }} />
            <strong className="font-serif-sc" style={{ fontSize: 16 }}>
              Casy 偏好设置与规则中心
            </strong>
            <span className="dl-chip font-mono-code" style={{ fontSize: 10.5 }} title={APP_IDENTIFIER}>
              v{APP_VERSION}
            </span>
            <span className="kbd-cap">⌘,</span>
          </div>
          <button type="button" className="btn-ghost" onClick={onClose}>
            <X size={16} />
          </button>
        </div>

        {/* Left Rail + Right Content */}
        <div style={{ flex: 1, minHeight: 0, display: "grid", gridTemplateColumns: "200px 1fr" }}>
          <div
            style={{
              borderRight: "1px solid var(--c-border-light)",
              padding: "12px 10px",
              display: "flex",
              flexDirection: "column",
              gap: 4,
              background: "var(--c-bg-sidebar)",
            }}
          >
            {(
              [
                { id: "appearance", label: "外观皮肤与声效", icon: Palette },
                { id: "ai", label: "AI 模型与接口", icon: Sparkles },
                { id: "sandbox", label: "数据与沙盒", icon: FlaskConical },
                { id: "feishu", label: "飞书多维表同步", icon: Cloud },
                { id: "webdav", label: "WebDAV 与网盘同步", icon: UploadCloud },
                { id: "pocket", label: "大口袋归档公式", icon: FolderCog },
                { id: "playbooks", label: "法律程序剧本库", icon: BookOpen },
                { id: "dadaduck", label: "12368 电子送达", icon: UserCheck },
                { id: "deadlines_mail", label: "期限算表与邮件", icon: CalendarClock },
              ] as const
            ).map((item) => {
              const Icon = item.icon;
              const active = tab === item.id;
              return (
                <button
                  key={item.id}
                  type="button"
                  onClick={() => {
                    setTab(item.id);
                    if (item.id === "deadlines_mail" && mails.length === 0) {
                      void loadMail();
                    }
                  }}
                  style={{
                    display: "flex",
                    alignItems: "center",
                    gap: 8,
                    padding: "9px 10px",
                    borderRadius: 8,
                    border: 0,
                    cursor: "pointer",
                    background: active ? "var(--c-bg-selected)" : "transparent",
                    color: active ? "var(--c-primary)" : "var(--c-text-regular)",
                    fontWeight: active ? 600 : 500,
                    fontSize: 13,
                    textAlign: "left",
                  }}
                >
                  <Icon size={14} />
                  <span>{item.label}</span>
                </button>
              );
            })}
          </div>

          <div style={{ padding: 18, overflowY: "auto" }}>
            {/* AI Provider, Endpoint, API Key & Models */}
            {tab === "ai" && (
              <div style={{ display: "flex", flexDirection: "column", gap: 14 }}>
                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 8 }}>
                  <div>
                    <h3 style={{ margin: 0, fontSize: 15 }}>AI 模型与接口（OpenAI 兼容）</h3>
                    <div style={{ fontSize: 12, color: "var(--c-text-secondary)", marginTop: 2 }}>
                      统一驱动右侧 AI 副驾、大口袋智能识别、新案收案解析、会话压缩与日报润色。密钥仅保存在本机配置（0600 权限），不上传云端。
                    </div>
                  </div>
                </div>

                {/* Live status strip */}
                <div
                  className="ui-panel-subtle"
                  style={{
                    padding: "10px 14px",
                    display: "flex",
                    justifyContent: "space-between",
                    alignItems: "center",
                    flexWrap: "wrap",
                    gap: 8,
                    fontSize: 12,
                  }}
                >
                  <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
                    <span
                      style={{
                        width: 8,
                        height: 8,
                        borderRadius: "50%",
                        background: aiStatus?.configured ? "var(--c-success)" : "var(--c-warning)",
                      }}
                    />
                    <strong>
                      {aiStatus?.configured
                        ? `已就绪 · ${aiStatus.providerLabel || "自定义接口"}`
                        : "尚未配置 AI 接口"}
                    </strong>
                    <span style={{ color: "var(--c-text-secondary)" }}>
                      · 来源：
                      {aiStatus?.source === "local_ui"
                        ? "本机独立配置（优先生效）"
                        : aiStatus?.source === "env"
                        ? "自动继承环境变量 / .env"
                        : aiStatus?.source === "myna"
                        ? "自动继承 Myna 配置"
                        : "待填写"}
                    </span>
                  </div>
                  <div className="font-mono-code" style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>
                    {aiStatus?.sandboxMode ? "沙盒隔离 ~/.casy-next/sandbox/ai_config.json" : "~/.casy-next/ai_config.json"}
                  </div>
                </div>

                {/* Provider Presets */}
                <div className="ui-panel-subtle" style={{ padding: 12, display: "flex", flexDirection: "column", gap: 8 }}>
                  <div style={{ fontSize: 12, fontWeight: 600, color: "var(--c-text-heading)" }}>
                    快速预设（一键填充接口地址与常用模型）
                  </div>
                  <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
                    {AI_PRESETS.map((preset) => {
                      const active =
                        preset.baseUrl !== "" &&
                        aiBaseUrl.trim().replace(/\/+$/, "") === preset.baseUrl.replace(/\/+$/, "");
                      return (
                        <button
                          key={preset.id}
                          type="button"
                          className={active ? "btn-primary" : "btn-secondary"}
                          style={{ padding: "5px 10px", fontSize: 12 }}
                          title={preset.hint}
                          onClick={() => {
                            setAiProviderLabel(preset.providerLabel);
                            if (preset.id !== "custom") {
                              setAiBaseUrl(preset.baseUrl);
                              setAiDefaultModel(preset.defaultModel);
                              setAiFastModel(preset.fastModel);
                              setAiExtraModelsText(preset.extraModels.join(", "));
                            }
                            setAiError(null);
                            setAiTestResult(null);
                          }}
                        >
                          {preset.label}
                        </button>
                      );
                    })}
                  </div>
                </div>

                {/* Form */}
                <div className="ui-panel-subtle" style={{ padding: 14, display: "flex", flexDirection: "column", gap: 11 }}>
                  <div style={{ display: "grid", gridTemplateColumns: "1fr 1.6fr", gap: 10 }}>
                    <div>
                      <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", marginBottom: 4 }}>
                        服务商显示名称
                      </div>
                      <input
                        className="input-token"
                        placeholder="如 DeepSeek / OpenAI / 小米 MiMo"
                        value={aiProviderLabel}
                        onChange={(e) => setAiProviderLabel(e.target.value)}
                      />
                    </div>
                    <div>
                      <div style={{ display: "flex", justifyContent: "space-between", fontSize: 11.5, color: "var(--c-text-secondary)", marginBottom: 4 }}>
                        <span>API Base URL（OpenAI 兼容根路径）</span>
                        {/^https?:\/\/(127\.0\.0\.1|localhost|0\.0\.0\.0|\[::1\])(:|\/|$)/i.test(aiBaseUrl.trim()) && (
                          <span style={{ color: "var(--c-success)", fontWeight: 600 }}>本机接口 · 免 Key</span>
                        )}
                      </div>
                      <input
                        className="input-token font-mono-code"
                        placeholder="https://api.deepseek.com/v1"
                        value={aiBaseUrl}
                        onChange={(e) => setAiBaseUrl(e.target.value)}
                      />
                    </div>
                  </div>

                  <div>
                    <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", fontSize: 11.5, color: "var(--c-text-secondary)", marginBottom: 4 }}>
                      <span>
                        API Key{" "}
                        {aiStatus?.hasApiKey && !aiClearKey
                          ? `（当前已存：${aiStatus.apiKeyMasked}）`
                          : aiClearKey
                          ? "（将在保存后清除已存 Key）"
                          : ""}
                      </span>
                      {aiStatus?.hasApiKey && (
                        <button
                          type="button"
                          className="btn-ghost"
                          style={{ padding: "1px 6px", fontSize: 11, color: aiClearKey ? "var(--c-primary)" : "var(--c-danger)" }}
                          onClick={() => {
                            setAiClearKey((v) => !v);
                            setAiApiKey("");
                          }}
                        >
                          {aiClearKey ? "撤销清除" : "清除已存 Key"}
                        </button>
                      )}
                    </div>
                    <div style={{ display: "flex", gap: 6, alignItems: "center" }}>
                      <input
                        type={aiShowKey ? "text" : "password"}
                        className="input-token font-mono-code"
                        style={{ flex: 1 }}
                        placeholder={
                          aiStatus?.hasApiKey && !aiClearKey
                            ? "留空则保留当前已存 API Key；填入新值即覆盖"
                            : "粘贴 API Key（本地 Ollama 可留空）"
                        }
                        value={aiApiKey}
                        onChange={(e) => {
                          setAiApiKey(e.target.value);
                          if (e.target.value.trim()) setAiClearKey(false);
                        }}
                      />
                      <button
                        type="button"
                        className="btn-secondary"
                        style={{ padding: "6px 9px" }}
                        onClick={() => setAiShowKey((v) => !v)}
                        title={aiShowKey ? "隐藏 API Key" : "明文预览输入"}
                      >
                        {aiShowKey ? <EyeOff size={14} /> : <Eye size={14} />}
                      </button>
                    </div>
                  </div>

                  <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 10 }}>
                    <div>
                      <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", marginBottom: 4 }}>
                        主推理模型（副驾默认选中）
                      </div>
                      <input
                        className="input-token font-mono-code"
                        placeholder="如 deepseek-chat / gpt-4o / mimo-v2.6-pro"
                        value={aiDefaultModel}
                        onChange={(e) => setAiDefaultModel(e.target.value)}
                      />
                    </div>
                    <div>
                      <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", marginBottom: 4 }}>
                        快速轻量模型（归档/收案/摘要/润色）
                      </div>
                      <input
                        className="input-token font-mono-code"
                        placeholder="留空默认复用主推理模型"
                        value={aiFastModel}
                        onChange={(e) => setAiFastModel(e.target.value)}
                      />
                    </div>
                  </div>

                  <div>
                    <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", marginBottom: 4 }}>
                      备选扩展模型（逗号分隔，供副驾右上角下拉切换）
                    </div>
                    <input
                      className="input-token font-mono-code"
                      placeholder="如 deepseek-reasoner, qwen2.5:14b"
                      value={aiExtraModelsText}
                      onChange={(e) => setAiExtraModelsText(e.target.value)}
                    />
                  </div>

                  <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", lineHeight: 1.5 }}>
                    <Lock size={12} style={{ verticalAlign: "-2px", marginRight: 4 }} />
                    保存后会立即热更新副驾与全站 AI 工具，无需重启应用；切换不同服务商接口时会自动清空旧 Key 防止串用，请填写对应平台 API Key（本地 Ollama 除外）。
                  </div>

                  {aiError && (
                    <div
                      style={{
                        padding: "8px 10px",
                        borderRadius: 8,
                        background: "var(--c-danger-light)",
                        color: "var(--c-danger)",
                        fontSize: 12,
                        display: "flex",
                        alignItems: "flex-start",
                        gap: 6,
                      }}
                    >
                      <AlertTriangle size={14} style={{ flexShrink: 0, marginTop: 2 }} />
                      <span style={{ wordBreak: "break-word" }}>{aiError}</span>
                    </div>
                  )}

                  {aiTestResult?.ok && (
                    <div
                      style={{
                        padding: "8px 10px",
                        borderRadius: 8,
                        background: "var(--c-success-light, rgba(34,197,94,0.12))",
                        color: "var(--c-success)",
                        fontSize: 12,
                        display: "flex",
                        alignItems: "flex-start",
                        gap: 6,
                      }}
                    >
                      <CheckCircle2 size={14} style={{ flexShrink: 0, marginTop: 2 }} />
                      <div>
                        <strong>连接成功</strong> · 模型 <span className="font-mono-code">{aiTestResult.model}</span> · 耗时{" "}
                        {aiTestResult.latencyMs} ms
                        {aiTestResult.replyPreview ? ` · 返回「${aiTestResult.replyPreview}」` : ""}
                      </div>
                    </div>
                  )}

                  <div style={{ display: "flex", gap: 8, flexWrap: "wrap", paddingTop: 4 }}>
                    <button
                      type="button"
                      className="btn-secondary"
                      disabled={aiBusy !== null || !aiBaseUrl.trim()}
                      onClick={() => void handleTestAi()}
                    >
                      <RefreshCw size={13} className={aiBusy === "test" ? "spin" : undefined} />
                      {aiBusy === "test" ? "探测连接中..." : "测试连接"}
                    </button>
                    <button
                      type="button"
                      className="btn-primary"
                      disabled={aiBusy !== null || !aiBaseUrl.trim() || (!aiDefaultModel.trim() && !aiFastModel.trim())}
                      onClick={() => void handleSaveAi()}
                    >
                      <Check size={13} /> {aiBusy === "save" ? "保存中..." : "保存并立即生效"}
                    </button>
                  </div>
                </div>
              </div>
            )}

            {/* 1. Appearance & Sound & DadaDuck Easter Egg preview */}
            {tab === "appearance" && (
              <div style={{ display: "flex", flexDirection: "column", gap: 16 }}>
                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 10 }}>
                  <div>
                    <h3 style={{ margin: 0, fontSize: 15 }}>6 套法律执业主题皮肤</h3>
                    <div style={{ fontSize: 12, color: "var(--c-text-secondary)", marginTop: 2 }}>
                      含手工宣纸纹理与黑金夜间法官室，全局即时生效
                    </div>
                  </div>
                  <div style={{ display: "flex", gap: 8 }}>
                    <button
                      type="button"
                      className="btn-secondary"
                      onClick={() => {
                        const next = !soundOn;
                        setSoundOn(next);
                        setSoundEnabled(next);
                      }}
                    >
                      {soundOn ? <Volume2 size={14} /> : <VolumeX size={14} />}
                      {soundOn ? "轻盈音效开启" : "音效已静音"}
                    </button>
                    <button
                      type="button"
                      className="btn-secondary"
                      onClick={() => {
                        onPreviewDuckEgg();
                      }}
                    >
                      <Sparkles size={14} /> 预览小达鸭送达彩蛋
                    </button>
                  </div>
                </div>

                <div style={{ display: "grid", gridTemplateColumns: "repeat(3, minmax(0, 1fr))", gap: 10 }}>
                  {CASY_THEMES.map((t) => {
                    const active = theme === t.id;
                    return (
                      <button
                        key={t.id}
                        type="button"
                        onClick={() => {
                          onChangeTheme(t.id);
                          onTriggerSeal(`已切换「${t.label}」主题`, t.subtitle, "gold");
                        }}
                        style={{
                          textAlign: "left",
                          padding: 12,
                          borderRadius: 10,
                          border: `2px solid ${active ? "var(--c-primary)" : "var(--c-border)"}`,
                          background: t.swatchCard,
                          color: t.isDark ? "#f0ece1" : "#221e1a",
                          cursor: "pointer",
                        }}
                      >
                        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", marginBottom: 8 }}>
                          <strong style={{ fontSize: 13.5 }}>{t.label}</strong>
                          <span
                            style={{
                              width: 14,
                              height: 14,
                              borderRadius: "50%",
                              background: t.swatchAccent,
                              border: "2px solid rgba(255,255,255,0.7)",
                            }}
                          />
                        </div>
                        <div style={{ fontSize: 11, opacity: 0.78 }}>{t.subtitle}</div>
                      </button>
                    );
                  })}
                </div>
              </div>
            )}

            {/* 1.5 Data & Sandbox Mode */}
            {tab === "sandbox" && (
              <div style={{ display: "flex", flexDirection: "column", gap: 14 }}>
                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 10 }}>
                  <div>
                    <h3 style={{ margin: 0, fontSize: 15 }}>数据存储与四轨沙盒演练模式</h3>
                    <div style={{ fontSize: 12, color: "var(--c-text-secondary)", marginTop: 2 }}>
                      沙盒模式彻底隔离真实台账与远端飞书多维表，适合演示、压测与全流程演练
                    </div>
                  </div>
                  <span className={localSandbox?.sandboxMode ? "dl-chip dl-chip--r2" : "dl-chip dl-chip--r4"}>
                    <Lock size={11} />
                    {localSandbox?.sandboxMode ? "🧪 沙盒隔离已开启" : "🛡 真实本地库模式"}
                  </span>
                </div>

                <div className="ui-panel-subtle" style={{ padding: 14, display: "flex", flexDirection: "column", gap: 10 }}>
                  <div style={{ display: "grid", gridTemplateColumns: "110px 1fr", gap: 6, fontSize: 12 }}>
                    <span style={{ color: "var(--c-text-secondary)" }}>数据根目录</span>
                    <span className="font-mono-code" style={{ wordBreak: "break-all" }}>{localSandbox?.casyDataDir || "加载中…"}</span>
                    <span style={{ color: "var(--c-text-secondary)" }}>Pepin 台账库</span>
                    <span className="font-mono-code" style={{ wordBreak: "break-all" }}>{localSandbox?.dbPath || "-"}</span>
                    <span style={{ color: "var(--c-text-secondary)" }}>工作台副库</span>
                    <span className="font-mono-code" style={{ wordBreak: "break-all" }}>{localSandbox?.workbenchDbPath || "-"}</span>
                    <span style={{ color: "var(--c-text-secondary)" }}>飞书远程读写</span>
                    <span style={{ color: localSandbox?.feishuIsolated ? "var(--c-success)" : "var(--c-text)" }}>
                      {localSandbox?.feishuIsolated ? "已物理阻断（禁止拉取、推送与覆盖配置）" : "受控可用（显式按钮触发）"}
                    </span>
                    <span style={{ color: "var(--c-text-secondary)" }}>当前体量</span>
                    <span className="font-mono-code">
                      案件 {localSandbox?.mattersCount ?? 0} 宗 · 节点 {localSandbox?.nodesCount ?? 0} 项 · 案卷 {localSandbox?.dossierCount ?? 0} 份
                    </span>
                  </div>

                  {sandboxMsg && (
                    <div style={{ padding: "8px 10px", borderRadius: 8, background: "var(--c-warning-light)", color: "var(--c-warning)", fontSize: 12 }}>
                      {sandboxMsg}
                    </div>
                  )}

                  <div style={{ display: "flex", gap: 8, flexWrap: "wrap", paddingTop: 4 }}>
                    <button
                      type="button"
                      className="btn-secondary"
                      disabled={sandboxBusy}
                      onClick={async () => {
                        setSandboxBusy(true);
                        setSandboxMsg(null);
                        try {
                          const next = await api.setSandboxMode(!localSandbox?.sandboxMode);
                          setLocalSandbox(next);
                          onRefreshWorkbench?.();
                          onTriggerSeal(
                            next.sandboxMode ? "已切换至沙盒演练模式" : "已切回真实本地库",
                            next.dbPath,
                            "gold"
                          );
                        } catch (e) {
                          setSandboxMsg(String(e));
                        } finally {
                          setSandboxBusy(false);
                        }
                      }}
                    >
                      {localSandbox?.sandboxMode ? "切回真实本地库" : "启用沙盒隔离模式"}
                    </button>

                    <button
                      type="button"
                      className="btn-primary"
                      disabled={sandboxBusy || seedingDemo}
                      onClick={() => {
                        onSeedDemoData?.();
                        window.setTimeout(() => {
                          api.getSandboxStatus().then(setLocalSandbox).catch(() => {});
                        }, 450);
                      }}
                    >
                      <FlaskConical size={13} className={seedingDemo ? "icon-spin" : undefined} />
                      {seedingDemo ? "正在生成演示数据…" : "一键载入 / 重置四轨演示台账"}
                    </button>

                    {onSeedMegaDossier && (
                      <button
                        type="button"
                        className="btn-secondary"
                        disabled={sandboxBusy || seedingDemo}
                        onClick={() => {
                          Promise.resolve(onSeedMegaDossier()).finally(() => {
                            window.setTimeout(() => {
                              api.getSandboxStatus().then(setLocalSandbox).catch(() => {});
                            }, 350);
                          });
                        }}
                      >
                        <FlaskConical size={13} className={seedingDemo ? "icon-spin" : undefined} />
                        {seedingDemo ? "正在注入大卷宗…" : "📚 注入 1,200 份超大卷宗压测"}
                      </button>
                    )}

                    <button
                      type="button"
                      className="btn-ghost"
                      style={{ color: "var(--c-danger)" }}
                      disabled={sandboxBusy || !localSandbox?.sandboxMode}
                      onClick={async () => {
                        setSandboxBusy(true);
                        setSandboxMsg(null);
                        try {
                          const cleared = await api.clearSandboxData();
                          setLocalSandbox(cleared);
                          onRefreshWorkbench?.();
                          onTriggerSeal("已清空沙盒演练数据", cleared.dbPath, "oxblood");
                        } catch (e) {
                          setSandboxMsg(String(e));
                        } finally {
                          setSandboxBusy(false);
                        }
                      }}
                    >
                      <Trash2 size={13} /> 清空沙盒库
                    </button>
                  </div>
                </div>
              </div>
            )}

            {/* Feishu Bidirectional Sync Local Config */}
            {tab === "feishu" && (
              <div style={{ display: "flex", flexDirection: "column", gap: 14 }}>
                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 8 }}>
                  <div>
                    <h3 style={{ margin: 0, fontSize: 15 }}>飞书多维表 · 原生双向同步</h3>
                    <div style={{ fontSize: 12, color: "var(--c-text-secondary)", marginTop: 2 }}>
                      零 Python 依赖直连飞书开放平台。凭据仅保存在当前设备（~/.casy-next/feishu_config.json）。
                    </div>
                  </div>
                  {feishuStatus?.appUrl && (
                    <button
                      type="button"
                      className="btn-secondary"
                      style={{ fontSize: 12 }}
                      onClick={() =>
                        void api.dadaduckOpenExternalUrl(feishuStatus.appUrl).catch(() => {})
                      }
                    >
                      <ExternalLink size={13} /> 打开飞书多维表
                    </button>
                  )}
                </div>

                <div
                  className="ui-panel-subtle"
                  style={{
                    padding: "10px 14px",
                    display: "flex",
                    justifyContent: "space-between",
                    alignItems: "center",
                    flexWrap: "wrap",
                    gap: 8,
                    fontSize: 12,
                  }}
                >
                  <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
                    <span
                      style={{
                        width: 8,
                        height: 8,
                        borderRadius: "50%",
                        background: feishuStatus?.configured ? "var(--c-success)" : "var(--c-warning)",
                      }}
                    />
                    <strong>{feishuStatus?.configured ? "已配置凭据" : "未配置飞书应用"}</strong>
                    <span style={{ color: "var(--c-text-secondary)" }}>
                      · 来源：
                      {feishuStatus?.source === "casy_local"
                        ? "本机独立配置"
                        : feishuStatus?.source === "pepin_env"
                        ? "自动继承本地 Pepin 环境"
                        : "待填写"}
                    </span>
                  </div>
                  <div style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>
                    {feishuStatus?.lastPullAt ? `上次拉取：${feishuStatus.lastPullAt.slice(0, 16).replace("T", " ")}` : "尚未拉取"}
                    {" · "}
                    {feishuStatus?.lastPushAt ? `上次推送：${feishuStatus.lastPushAt.slice(0, 16).replace("T", " ")}` : "尚未推送"}
                  </div>
                </div>

                <div className="ui-panel-subtle" style={{ padding: 14, display: "flex", flexDirection: "column", gap: 10 }}>
                  <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 10 }}>
                    <div>
                      <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", marginBottom: 4 }}>
                        飞书自建应用 App ID
                      </div>
                      <input
                        className="input-token font-mono-code"
                        placeholder="如 cli_xxxxxxxxxxxxxxxx"
                        value={fsAppId}
                        onChange={(e) => setFsAppId(e.target.value)}
                      />
                    </div>
                    <div>
                      <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", marginBottom: 4 }}>
                        App Secret {feishuStatus?.hasAppSecret ? `（已存：${feishuStatus.maskedSecret}）` : ""}
                      </div>
                      <input
                        type="password"
                        className="input-token font-mono-code"
                        placeholder={feishuStatus?.hasAppSecret ? "留空则保留当前已存 Secret" : "粘贴 App Secret"}
                        value={fsAppSecret}
                        onChange={(e) => setFsAppSecret(e.target.value)}
                      />
                    </div>
                  </div>

                  <div>
                    <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", marginBottom: 4 }}>
                      目标多维表格链接或 App Token（Pull 必填；Push 留空可自动新建）
                    </div>
                    <input
                      className="input-token font-mono-code"
                      placeholder="粘贴完整 URL（https://xxx.feishu.cn/base/...）或 App Token"
                      value={fsTokenOrUrl}
                      onChange={(e) => setFsTokenOrUrl(e.target.value)}
                    />
                  </div>

                  <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", lineHeight: 1.55 }}>
                    <KeyRound size={12} style={{ verticalAlign: "-2px", marginRight: 4 }} />
                    权限检查：① 飞书开放平台需开通 <span className="font-mono-code">bitable:app</span>；② 打开目标多维表右上角「... → 更多 → 添加文档应用」授权该应用「可编辑」权限。
                  </div>

                  {fsError && (
                    <div
                      style={{
                        padding: "8px 10px",
                        borderRadius: 8,
                        background: "var(--c-danger-light)",
                        color: "var(--c-danger)",
                        fontSize: 12,
                      }}
                    >
                      {fsError}
                    </div>
                  )}

                  <div style={{ display: "flex", gap: 8, flexWrap: "wrap", paddingTop: 4 }}>
                    <button
                      type="button"
                      className="btn-secondary"
                      disabled={fsBusy !== null}
                      onClick={() => void saveFeishuConfigOnly()}
                    >
                      <Check size={13} /> {fsBusy === "save" ? "保存中..." : "仅保存配置"}
                    </button>
                    <button
                      type="button"
                      className="btn-primary"
                      disabled={fsBusy !== null}
                      onClick={() => void handleFeishuAction("pull")}
                    >
                      <DownloadCloud size={13} /> {fsBusy === "pull" ? "拉取中..." : "保存并从飞书拉取台账"}
                    </button>
                    <button
                      type="button"
                      className="btn-secondary"
                      disabled={fsBusy !== null}
                      onClick={() => void handleFeishuAction("push")}
                    >
                      <UploadCloud size={13} /> {fsBusy === "push" ? "推送中..." : "推送本机台账至飞书"}
                    </button>
                  </div>
                </div>
              </div>
            )}

            {/* WebDAV Multi-Device SQLite Sync & Cloud Root Rebase */}
            {tab === "webdav" && (
              <div style={{ display: "flex", flexDirection: "column", gap: 14 }}>
                <div>
                  <h3 style={{ margin: 0, fontSize: 15 }}>WebDAV 跨设备全库同步与网盘根目录映射</h3>
                  <div style={{ fontSize: 12, color: "var(--c-text-secondary)", marginTop: 2 }}>
                    通过 WebDAV 同步 Pepin + Workbench 完整 SQLite 状态快照（含 VACUUM 零锁快照、Pull 前自动备份与完整性校验），大附件由 iCloud / 坚果云 / OneDrive 网盘直接承接。
                  </div>
                </div>

                {/* Preset Servers */}
                <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
                  {[
                    { label: "坚果云 Nutstore", endpoint: "https://dav.jianguoyun.com/dav/", dir: "CasySync" },
                    { label: "Nextcloud / OwnCloud", endpoint: "https://cloud.example.com/remote.php/dav/files/username/", dir: "CasySync" },
                    { label: "群晖 Synology / OpenList", endpoint: "http://nas.local:5005/", dir: "CasySync" },
                  ].map((p) => (
                    <button
                      key={p.label}
                      type="button"
                      className="pill-btn"
                      style={{ fontSize: 11.5 }}
                      onClick={() => {
                        setWdEndpoint(p.endpoint);
                        if (!wdRemoteDir.trim()) setWdRemoteDir(p.dir);
                      }}
                    >
                      {p.label}
                    </button>
                  ))}
                </div>

                {/* Status Bar */}
                <div
                  className="ui-panel-subtle"
                  style={{
                    padding: "10px 14px",
                    display: "flex",
                    justifyContent: "space-between",
                    alignItems: "center",
                    flexWrap: "wrap",
                    gap: 8,
                    fontSize: 12,
                  }}
                >
                  <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
                    <span
                      style={{
                        width: 8,
                        height: 8,
                        borderRadius: "50%",
                        background: wdStatus?.configured ? "var(--c-success)" : "var(--c-warning)",
                      }}
                    />
                    <strong>{wdStatus?.configured ? "已配置 WebDAV 同步点" : "未配置 WebDAV"}</strong>
                    {wdStatus?.lastRemoteManifest && (
                      <span style={{ color: "var(--c-text-secondary)" }}>
                        · 云端快照：{wdStatus.lastRemoteManifest.deviceLabel}（{wdStatus.lastRemoteManifest.mattersCount} 宗案件 / {wdStatus.lastRemoteManifest.dossierCount} 份卷宗）
                      </span>
                    )}
                  </div>
                  <div style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>
                    {wdStatus?.lastPushAt ? `推送：${wdStatus.lastPushAt.slice(0, 16).replace("T", " ")}` : "未推送"}
                    {" · "}
                    {wdStatus?.lastPullAt ? `拉取：${wdStatus.lastPullAt.slice(0, 16).replace("T", " ")}` : "未拉取"}
                  </div>
                </div>

                {/* Credentials Form */}
                <div className="ui-panel-subtle" style={{ padding: 14, display: "flex", flexDirection: "column", gap: 10 }}>
                  <div style={{ display: "grid", gridTemplateColumns: "2fr 1fr", gap: 10 }}>
                    <div>
                      <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", marginBottom: 4 }}>WebDAV 服务器地址 (URL)</div>
                      <input
                        className="input-token font-mono-code"
                        placeholder="https://dav.jianguoyun.com/dav/"
                        value={wdEndpoint}
                        onChange={(e) => setWdEndpoint(e.target.value)}
                      />
                    </div>
                    <div>
                      <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", marginBottom: 4 }}>远端同步子目录</div>
                      <input
                        className="input-token font-mono-code"
                        placeholder="CasySync"
                        value={wdRemoteDir}
                        onChange={(e) => setWdRemoteDir(e.target.value)}
                      />
                    </div>
                  </div>

                  <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr 1fr", gap: 10 }}>
                    <div>
                      <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", marginBottom: 4 }}>账号 / 用户名</div>
                      <input
                        className="input-token font-mono-code"
                        placeholder="name@example.com"
                        value={wdUsername}
                        onChange={(e) => setWdUsername(e.target.value)}
                      />
                    </div>
                    <div>
                      <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", marginBottom: 4 }}>
                        应用密码 {wdStatus?.hasPassword ? "（已存，留空保持）" : ""}
                      </div>
                      <div style={{ display: "flex", gap: 4 }}>
                        <input
                          type={wdShowPw ? "text" : "password"}
                          className="input-token font-mono-code"
                          style={{ flex: 1 }}
                          placeholder={wdStatus?.hasPassword ? "••••••••" : "填入 WebDAV 应用专用密码"}
                          value={wdPassword}
                          onChange={(e) => setWdPassword(e.target.value)}
                        />
                        <button
                          type="button"
                          className="btn-secondary"
                          style={{ padding: "5px 8px" }}
                          onClick={() => setWdShowPw((v) => !v)}
                        >
                          {wdShowPw ? <EyeOff size={13} /> : <Eye size={13} />}
                        </button>
                      </div>
                    </div>
                    <div>
                      <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", marginBottom: 4 }}>本机设备标识</div>
                      <input
                        className="input-token font-mono-code"
                        placeholder="MacBook-Pro"
                        value={wdDeviceLabel}
                        onChange={(e) => setWdDeviceLabel(e.target.value)}
                      />
                    </div>
                  </div>

                  <label style={{ display: "flex", alignItems: "center", gap: 7, fontSize: 12, cursor: "pointer" }}>
                    <input
                      type="checkbox"
                      checked={wdAutoAudit}
                      onChange={(e) => setWdAutoAudit(e.target.checked)}
                    />
                    Pull 拉取覆盖完成后自动巡检网盘变更（检测同事新增材料及 `.icloud`/0字节云端占位）
                  </label>

                  {wdError && (
                    <div style={{ padding: "8px 10px", borderRadius: 8, background: "var(--c-danger-light)", color: "var(--c-danger)", fontSize: 12, display: "flex", gap: 6, alignItems: "center" }}>
                      <AlertTriangle size={14} /> <span>{wdError}</span>
                    </div>
                  )}

                  {wdTestRes?.ok && (
                    <div style={{ padding: "8px 10px", borderRadius: 8, background: "var(--c-success-light, rgba(34,197,94,0.12))", color: "var(--c-success)", fontSize: 12 }}>
                      ✓ {wdTestRes.message}（{wdTestRes.latencyMs} ms · HTTP {wdTestRes.statusCode}）
                    </div>
                  )}

                  {wdSyncMsg && (
                    <div style={{ padding: "8px 10px", borderRadius: 8, background: "color-mix(in srgb, var(--c-primary) 10%, transparent)", color: "var(--c-primary)", fontSize: 12, fontWeight: 600 }}>
                      {wdSyncMsg}
                    </div>
                  )}

                  <div style={{ display: "flex", gap: 8, flexWrap: "wrap", paddingTop: 2 }}>
                    <button type="button" className="btn-secondary" disabled={wdBusy !== null} onClick={() => void handleWebDavSave(false)}>
                      <Check size={13} /> {wdBusy === "save" ? "保存中…" : "保存配置"}
                    </button>
                    <button type="button" className="btn-secondary" disabled={wdBusy !== null || !wdEndpoint.trim()} onClick={() => void handleWebDavTest()}>
                      <RefreshCw size={13} className={wdBusy === "test" ? "spin" : undefined} /> 测试连接
                    </button>
                    <button type="button" className="btn-primary" disabled={wdBusy !== null || !wdEndpoint.trim()} onClick={() => void handleWebDavSync("push")}>
                      <UploadCloud size={13} /> {wdBusy === "push" ? "推送快照中…" : "立即推送本地库 (Push)"}
                    </button>
                    <button type="button" className="btn-secondary" disabled={wdBusy !== null || !wdEndpoint.trim()} onClick={() => void handleWebDavSync("pull")}>
                      <DownloadCloud size={13} /> {wdBusy === "pull" ? "拉取校验中…" : "安全拉取云端库 (Pull)"}
                    </button>
                  </div>
                </div>

                {/* Cross-device Cloud Dossier Root Mapping */}
                <div className="ui-panel-subtle" style={{ padding: 14, display: "flex", flexDirection: "column", gap: 8 }}>
                  <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8 }}>
                    <strong style={{ fontSize: 13 }}>网盘卷宗根目录跨机映射 (`syncKey` ↔ 本机挂载路径)</strong>
                    <span style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>
                      不同电脑挂载路径不同（如 Mac `/Users/a/iCloud` vs Win `D:\Nutstore`）时自动重映射
                    </span>
                  </div>
                  {wdRoots.length === 0 ? (
                    <div style={{ fontSize: 12, color: "var(--c-text-secondary)" }}>暂无已挂载卷宗目录，请在案卷库挂载后配置。</div>
                  ) : (
                    <div style={{ display: "flex", flexDirection: "column", gap: 6 }}>
                      {wdRoots.map((rt) => (
                        <div
                          key={rt.id}
                          style={{
                            padding: "8px 10px",
                            borderRadius: 8,
                            border: "1px solid var(--c-border-light)",
                            background: "var(--c-bg-page)",
                            display: "grid",
                            gridTemplateColumns: "minmax(120px, 1.1fr) 120px 110px auto",
                            gap: 6,
                            alignItems: "center",
                          }}
                        >
                          <div style={{ minWidth: 0 }}>
                            <div style={{ fontSize: 12, fontWeight: 700, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                              {rt.label}
                            </div>
                            <div className="font-mono-code" style={{ fontSize: 10.5, color: "var(--c-text-secondary)", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }} title={rt.rootPath}>
                              {rt.rootPath}
                            </div>
                          </div>
                          <input
                            className="input-token font-mono-code"
                            style={{ fontSize: 11 }}
                            placeholder="syncKey 如 team-ip"
                            defaultValue={rt.syncKey || ""}
                            id={`wd-key-${rt.id}`}
                          />
                          <select
                            className="input-token"
                            style={{ fontSize: 11 }}
                            defaultValue={rt.cloudProvider || ""}
                            id={`wd-prov-${rt.id}`}
                          >
                            <option value="">本地磁盘</option>
                            <option value="icloud">iCloud 云盘</option>
                            <option value="nutstore">坚果云</option>
                            <option value="onedrive">OneDrive</option>
                            <option value="baidupan">百度网盘</option>
                            <option value="synology">群晖 Drive</option>
                          </select>
                          <button
                            type="button"
                            className="btn-secondary"
                            style={{ fontSize: 11, padding: "4px 8px" }}
                            disabled={wdBusy !== null}
                            onClick={async () => {
                              const keyEl = document.getElementById(`wd-key-${rt.id}`) as HTMLInputElement | null;
                              const provEl = document.getElementById(`wd-prov-${rt.id}`) as HTMLSelectElement | null;
                              const syncKeyVal = keyEl?.value.trim() || "";
                              const provVal = provEl?.value.trim() || "";
                              setWdBusy("root");
                              try {
                                const updatedRoot = await api.dossierConfigureCloudRoot(rt.id, syncKeyVal, provVal);
                                setWdRoots((prev) => prev.map((x) => (x.id === rt.id ? updatedRoot : x)));
                                if (syncKeyVal) {
                                  setWdMappings((prev) => ({ ...prev, [syncKeyVal]: updatedRoot.rootPath }));
                                }
                                onTriggerSeal("网盘同步键已绑定", `${updatedRoot.label} · ${syncKeyVal || "本地"}`, "gold");
                              } catch (e) {
                                setWdError(String(e));
                              } finally {
                                setWdBusy(null);
                              }
                            }}
                          >
                            绑定
                          </button>
                        </div>
                      ))}
                    </div>
                  )}

                  {/* Remote-known keys mapped to local folders (useful on second machine before/after Pull) */}
                  {(wdStatus?.lastRemoteManifest?.cloudRoots ?? []).length > 0 && (
                    <div style={{ display: "flex", flexDirection: "column", gap: 6, marginTop: 4 }}>
                      <div style={{ fontSize: 11.5, fontWeight: 600, color: "var(--c-text-secondary)" }}>
                        云端记录的同期团队目录映射（Pull 时自动重定位至本机以下目录）：
                      </div>
                      {(wdStatus?.lastRemoteManifest?.cloudRoots ?? []).map((cr) => (
                        <div key={cr.syncKey} style={{ display: "flex", gap: 6, alignItems: "center" }}>
                          <span className="dl-chip font-mono-code" style={{ fontSize: 11 }}>
                            {cr.syncKey} ({cr.cloudProvider || "cloud"})
                          </span>
                          <input
                            className="input-token font-mono-code"
                            style={{ flex: 1, fontSize: 11.5 }}
                            placeholder={`本机对应的「${cr.label}」目录路径…`}
                            value={wdMappings[cr.syncKey] ?? ""}
                            onChange={(e) =>
                              setWdMappings((prev) => ({ ...prev, [cr.syncKey]: e.target.value }))
                            }
                          />
                          <button
                            type="button"
                            className="btn-secondary"
                            style={{ fontSize: 11 }}
                            onClick={async () => {
                              const picked = await api.pickLocalPaths(true, false);
                              if (picked[0]) {
                                setWdMappings((prev) => ({ ...prev, [cr.syncKey]: picked[0] }));
                              }
                            }}
                          >
                            选择
                          </button>
                        </div>
                      ))}
                    </div>
                  )}
                </div>
              </div>
            )}

            {/* 2. Omni-Pocket 3 Formulas */}
            {tab === "pocket" && rules && (
              <div style={{ display: "flex", flexDirection: "column", gap: 14 }}>
                <div>
                  <h3 style={{ margin: 0, fontSize: 15 }}>万能大口袋三公式归档规范</h3>
                  <div style={{ fontSize: 12, color: "var(--c-text-secondary)", marginTop: 2 }}>
                    无论拖入扫描件、微信截图或 Word 草稿，大口袋均按此规则确定落盘目录与防重名文件名
                  </div>
                </div>
                <div className="ui-panel-subtle" style={{ padding: 14, display: "flex", flexDirection: "column", gap: 10 }}>
                  <div>
                    <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", marginBottom: 4 }}>案件归档根目录 (archiveRoot)</div>
                    <div style={{ display: "flex", gap: 6 }}>
                      <input
                        className="input-token font-mono-code"
                        value={rules.archiveRoot}
                        onChange={(e) => setRules({ ...rules, archiveRoot: e.target.value })}
                      />
                      <button
                        type="button"
                        className="btn-secondary"
                        onClick={async () => {
                          const picked = await api.pickLocalPaths(true, false);
                          if (picked[0]) setRules({ ...rules, archiveRoot: picked[0] });
                        }}
                      >
                        选择目录
                      </button>
                    </div>
                  </div>
                  <div>
                    <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", marginBottom: 4 }}>目录公式 (folderTemplate)</div>
                    <input
                      className="input-token font-mono-code"
                      value={rules.folderTemplate}
                      onChange={(e) => setRules({ ...rules, folderTemplate: e.target.value })}
                    />
                  </div>
                  <div>
                    <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", marginBottom: 4 }}>命名公式 (fileNameTemplate)</div>
                    <input
                      className="input-token font-mono-code"
                      value={rules.fileNameTemplate}
                      onChange={(e) => setRules({ ...rules, fileNameTemplate: e.target.value })}
                    />
                  </div>
                  <div>
                    <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", marginBottom: 4 }}>默认动作</div>
                    <CustomSelect
                      width="100%"
                      value={rules.defaultAction}
                      onChange={(v) => setRules({ ...rules, defaultAction: v })}
                      options={[
                        { value: "copy", label: "复制归档（保留原件最安全）" },
                        { value: "move", label: "移动整理" },
                        { value: "index_only", label: "仅原地索引登记" },
                      ]}
                    />
                  </div>
                  <div style={{ display: "flex", justifyContent: "flex-end" }}>
                    <button
                      type="button"
                      className="btn-primary"
                      disabled={savingRules}
                      onClick={async () => {
                        setSavingRules(true);
                        try {
                          const saved = await api.pocketSaveRules(rules);
                          setRules(saved);
                          onTriggerSeal("大口袋归档公式已更新", saved.archiveRoot, "gold");
                        } finally {
                          setSavingRules(false);
                        }
                      }}
                    >
                      <Check size={14} /> 保存归档公式
                    </button>
                  </div>
                </div>
              </div>
            )}

            {/* 3. Playbook Rules Studio */}
            {tab === "playbooks" && (
              <div style={{ display: "grid", gridTemplateColumns: "230px 1fr", gap: 12, height: "100%" }}>
                <div className="ui-panel-subtle" style={{ padding: 10, display: "flex", flexDirection: "column", gap: 8, overflowY: "auto" }}>
                  <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                    <strong style={{ fontSize: 12.5 }}>剧本列表 ({playbooks.length})</strong>
                    <div style={{ display: "flex", gap: 4 }}>
                      <button
                        type="button"
                        className="btn-secondary"
                        style={{ fontSize: 11, padding: "2px 6px" }}
                        onClick={() => {
                          const id = `pb_custom_${Date.now().toString(36)}`;
                          const blank: LegalPlaybook = {
                            id,
                            name: "新建自定义法律剧本",
                            caseTypes: ["民事诉讼"],
                            partyRoles: ["原告", "被告"],
                            docKeywords: ["通知书"],
                            stageFolders: ["01 官方文书"],
                            priority: 75,
                            summary: "当检测到大口袋新官文命中关键词时自动推演后续排期。",
                            legalBasis: "依据诉讼程序及实务要求配置",
                            requiresServiceGate: true,
                            allowForeignExtension: false,
                            allowPostalGrace: false,
                            crossTrackAlert: "",
                            steps: [
                              {
                                stepKey: "step_review",
                                titleTemplate: "审阅官文并汇报客户",
                                nodeKind: "客户汇报",
                                priority: "中",
                                anchorMode: "days_after_anchor",
                                offsetValue: 3,
                                defaultStatus: "未开始",
                                ownerHint: "主办律师",
                                sourceHint: "自定义剧本",
                                notesTemplate: "",
                                dedupKeywords: ["汇报"],
                                selectedByDefault: true,
                              },
                            ],
                          };
                          setSelectedPbId(id);
                          setPbDraft(blank);
                        }}
                      >
                        <Plus size={11} /> 新建
                      </button>
                      <button
                        type="button"
                        className="btn-ghost"
                        style={{ padding: 4 }}
                        title="恢复内置剧本"
                        onClick={async () => {
                          const list = await api.resetPlaybooks();
                          setPlaybooks(list);
                          if (list[0]) {
                            setSelectedPbId(list[0].id);
                            setPbDraft(JSON.parse(JSON.stringify(list[0])) as LegalPlaybook);
                          }
                          onTriggerSeal("已恢复内置法律剧本库", "~/.casy-next/legal_playbooks.json", "gold");
                        }}
                      >
                        <RotateCcw size={12} />
                      </button>
                    </div>
                  </div>
                  <div style={{ display: "flex", flexDirection: "column", gap: 4 }}>
                    {playbooks.map((pb) => (
                      <button
                        key={pb.id}
                        type="button"
                        onClick={() => {
                          setSelectedPbId(pb.id);
                          setPbDraft(JSON.parse(JSON.stringify(pb)) as LegalPlaybook);
                        }}
                        style={{
                          textAlign: "left",
                          padding: "7px 8px",
                          borderRadius: 7,
                          border: 0,
                          cursor: "pointer",
                          background: selectedPbId === pb.id ? "var(--c-bg-selected)" : "transparent",
                          color: "var(--c-text)",
                        }}
                      >
                        <div style={{ fontSize: 12.5, fontWeight: 600 }}>{pb.name}</div>
                        <div style={{ fontSize: 10.5, color: "var(--c-text-secondary)" }}>
                          权重 {pb.priority} · {pb.steps.length} 步
                        </div>
                      </button>
                    ))}
                  </div>
                </div>

                <div className="ui-panel-subtle" style={{ padding: 12, overflowY: "auto" }}>
                  {!pbDraft ? (
                    <div style={{ fontSize: 12.5, color: "var(--c-text-secondary)" }}>请在左侧选择一个剧本查看或微调</div>
                  ) : (
                    <div style={{ display: "flex", flexDirection: "column", gap: 10 }}>
                      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8 }}>
                        <strong style={{ fontSize: 14 }}>{pbDraft.name}</strong>
                        <div style={{ display: "flex", gap: 6 }}>
                          <button
                            type="button"
                            className="btn-ghost"
                            style={{ color: "var(--c-danger)", fontSize: 11.5 }}
                            onClick={async () => {
                              const list = await api.deletePlaybook(pbDraft.id);
                              setPlaybooks(list);
                              if (list[0]) {
                                setSelectedPbId(list[0].id);
                                setPbDraft(JSON.parse(JSON.stringify(list[0])) as LegalPlaybook);
                              }
                            }}
                          >
                            <Trash2 size={12} /> 删除
                          </button>
                          <button
                            type="button"
                            className="btn-primary"
                            style={{ fontSize: 12 }}
                            disabled={pbSaving}
                            onClick={async () => {
                              setPbSaving(true);
                              try {
                                const list = await api.upsertPlaybook(pbDraft);
                                setPlaybooks(list);
                                onTriggerSeal("剧本规则已保存", pbDraft.name, "gold");
                              } finally {
                                setPbSaving(false);
                              }
                            }}
                          >
                            <Check size={12} /> 保存生效
                          </button>
                        </div>
                      </div>
                      <input
                        className="input-token"
                        value={pbDraft.name}
                        onChange={(e) => setPbDraft({ ...pbDraft, name: e.target.value })}
                        placeholder="剧本名称"
                      />
                      <input
                        className="input-token"
                        value={pbDraft.docKeywords.join(", ")}
                        onChange={(e) =>
                          setPbDraft({
                            ...pbDraft,
                            docKeywords: e.target.value
                              .split(",")
                              .map((s) => s.trim())
                              .filter(Boolean),
                          })
                        }
                        placeholder="触发关键词，逗号分隔"
                      />
                      <textarea
                        className="input-token"
                        rows={2}
                        value={pbDraft.legalBasis}
                        onChange={(e) => setPbDraft({ ...pbDraft, legalBasis: e.target.value })}
                        placeholder="法律依据"
                      />
                      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", marginTop: 4 }}>
                        <span style={{ fontSize: 11.5, fontWeight: 700, color: "var(--c-text-secondary)" }}>
                          剧本推演步骤（共 {pbDraft.steps.length} 步，可增删改序）
                        </span>
                        <button
                          type="button"
                          className="btn-secondary"
                          style={{ fontSize: 11, padding: "2px 8px" }}
                          onClick={() => {
                            const nextIdx = pbDraft.steps.length + 1;
                            setPbDraft({
                              ...pbDraft,
                              steps: [
                                ...pbDraft.steps,
                                {
                                  stepKey: `step_${Date.now().toString(36)}_${nextIdx}`,
                                  titleTemplate: "新推演步骤",
                                  nodeKind: "内部任务",
                                  priority: "中",
                                  anchorMode: "days_after_anchor",
                                  offsetValue: 7,
                                  defaultStatus: "未开始",
                                  ownerHint: "主办律师",
                                  sourceHint: pbDraft.name,
                                  notesTemplate: "",
                                  dedupKeywords: [],
                                  selectedByDefault: true,
                                },
                              ],
                            });
                          }}
                        >
                          <Plus size={11} /> 添加步骤
                        </button>
                      </div>

                      <div style={{ display: "flex", flexDirection: "column", gap: 6 }}>
                        {pbDraft.steps.map((step, sIdx) => {
                          const updateStep = (patch: Partial<typeof step>) => {
                            const nextSteps = pbDraft.steps.map((it, i) => (i === sIdx ? { ...it, ...patch } : it));
                            setPbDraft({ ...pbDraft, steps: nextSteps });
                          };
                          const moveStep = (dir: -1 | 1) => {
                            const targetIdx = sIdx + dir;
                            if (targetIdx < 0 || targetIdx >= pbDraft.steps.length) return;
                            const copy = [...pbDraft.steps];
                            const [picked] = copy.splice(sIdx, 1);
                            copy.splice(targetIdx, 0, picked);
                            setPbDraft({ ...pbDraft, steps: copy });
                          };
                          return (
                            <div
                              key={step.stepKey}
                              style={{
                                padding: 8,
                                borderRadius: 8,
                                background: "var(--c-bg-card)",
                                border: "1px solid var(--c-border-light)",
                                display: "flex",
                                flexDirection: "column",
                                gap: 6,
                              }}
                            >
                              <div style={{ display: "grid", gridTemplateColumns: "22px 1fr 112px auto", gap: 6, alignItems: "center" }}>
                                <span className="font-mono-code" style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>
                                  #{sIdx + 1}
                                </span>
                                <input
                                  className="input-token"
                                  style={{ fontSize: 12, padding: "4px 7px" }}
                                  value={step.titleTemplate}
                                  onChange={(e) => updateStep({ titleTemplate: e.target.value })}
                                  placeholder="步骤标题"
                                />
                                <CustomSelect
                                  compact
                                  width="100%"
                                  value={step.nodeKind}
                                  onChange={(v) => updateStep({ nodeKind: v })}
                                  options={[
                                    { value: "法定期限", label: "法定期限" },
                                    { value: "开庭/口审", label: "开庭/口审" },
                                    { value: "内部任务", label: "内部任务" },
                                    { value: "客户汇报", label: "客户汇报" },
                                    { value: "待客户决策", label: "待客户决策" },
                                  ]}
                                />
                                <div style={{ display: "inline-flex", gap: 2 }}>
                                  <button
                                    type="button"
                                    className="btn-ghost"
                                    style={{ padding: 3 }}
                                    disabled={sIdx === 0}
                                    onClick={() => moveStep(-1)}
                                    title="上移"
                                  >
                                    <ArrowUp size={12} />
                                  </button>
                                  <button
                                    type="button"
                                    className="btn-ghost"
                                    style={{ padding: 3 }}
                                    disabled={sIdx === pbDraft.steps.length - 1}
                                    onClick={() => moveStep(1)}
                                    title="下移"
                                  >
                                    <ArrowDown size={12} />
                                  </button>
                                  <button
                                    type="button"
                                    className="btn-ghost"
                                    style={{ padding: 3, color: "var(--c-danger)" }}
                                    disabled={pbDraft.steps.length <= 1}
                                    onClick={() =>
                                      setPbDraft({
                                        ...pbDraft,
                                        steps: pbDraft.steps.filter((_, i) => i !== sIdx),
                                      })
                                    }
                                    title="删除此步"
                                  >
                                    <Trash2 size={12} />
                                  </button>
                                </div>
                              </div>
                              <div style={{ display: "grid", gridTemplateColumns: "1fr 78px 96px", gap: 6, alignItems: "center", paddingLeft: 28 }}>
                                <CustomSelect
                                  compact
                                  width="100%"
                                  value={step.anchorMode}
                                  onChange={(v) => updateStep({ anchorMode: v })}
                                  options={[
                                    { value: "days_after_anchor", label: "基准日后 +N 自然日" },
                                    { value: "months_after_anchor", label: "基准日后 +N 月" },
                                    { value: "workdays_after_anchor", label: "基准日后 +N 工作日" },
                                    { value: "days_before_anchor", label: "庭审/绝限前 -N 日" },
                                    { value: "civil_defense", label: "民诉法定答辩期 (15/30日)" },
                                    { value: "admin_sue_3m", label: "行诉起诉期 3 个月" },
                                    { value: "admin_sue_15d", label: "行政裁决起诉期 15 日" },
                                  ]}
                                />
                                <input
                                  type="number"
                                  className="input-token font-mono-code"
                                  style={{ fontSize: 11.5, padding: "3px 6px" }}
                                  value={step.offsetValue}
                                  onChange={(e) => updateStep({ offsetValue: Number(e.target.value) || 0 })}
                                  placeholder="数值"
                                />
                                <input
                                  className="input-token"
                                  style={{ fontSize: 11.5, padding: "3px 6px" }}
                                  value={step.ownerHint}
                                  onChange={(e) => updateStep({ ownerHint: e.target.value })}
                                  placeholder="承办角色"
                                />
                              </div>
                            </div>
                          );
                        })}
                      </div>
                    </div>
                  )}
                </div>
              </div>
            )}

            {/* 4. DadaDuck 12368 */}
            {tab === "dadaduck" && (
              <div style={{ display: "flex", flexDirection: "column", gap: 14 }}>
                <h3 style={{ margin: 0, fontSize: 15 }}>12368 电子送达静默引擎（小达鸭后台守护）</h3>
                <div className="ui-panel-subtle" style={{ padding: 14, display: "flex", flexDirection: "column", gap: 10 }}>
                  <div style={{ fontSize: 12.5, lineHeight: 1.7 }}>
                    只需把法院/最高院电子送达短信直接粘贴到工作台<strong>万能输入栏</strong>，Casy 会在后台自动完成最高法
                    <code style={{ margin: "0 4px" }}>zxfw</code> 与湖北移动微法院静默下载、PDF/OFD 校验；遇到身份验证自动尝试已配置主办律师手机号/证件尾号，下载完毕后弹出小达鸭送达彩蛋并一键转入大口袋归档。
                  </div>
                  <div style={{ display: "flex", gap: 8, flexWrap: "wrap" }}>
                    <button
                      type="button"
                      className="btn-primary"
                      onClick={() => {
                        onOpenDuckProfiles();
                      }}
                    >
                      <UserCheck size={14} /> 管理主办律师尾号预设
                    </button>
                    <button
                      type="button"
                      className="btn-secondary"
                      onClick={() => void api.dadaduckOpenOutputDir().catch(() => {})}
                    >
                      <FolderOpen size={14} /> 打开 12368 默认下载目录
                    </button>
                  </div>
                </div>
              </div>
            )}

            {/* 5. Statutory Deadlines Calculator + Maiia */}
            {tab === "deadlines_mail" && (
              <div style={{ display: "flex", flexDirection: "column", gap: 14 }}>
                <div className="ui-panel-subtle" style={{ padding: 14, display: "flex", flexDirection: "column", gap: 10 }}>
                  <div style={{ fontWeight: 700, fontSize: 13.5, display: "flex", alignItems: "center", gap: 6 }}>
                    <CalendarClock size={14} style={{ color: "var(--c-primary)" }} /> 中国法律法定期限速算器（含 2025/2026 国务院调休顺延）
                  </div>
                  <div style={{ display: "grid", gridTemplateColumns: "1fr 140px 90px", gap: 8 }}>
                    <CustomSelect
                      width="100%"
                      value={ruleId}
                      onChange={setRuleId}
                      options={deadlineRules.map((r) => ({ value: r.id, label: r.label }))}
                    />
                    <input
                      type="date"
                      className="input-token"
                      value={baseDate}
                      onChange={(e) => setBaseDate(e.target.value)}
                    />
                    <input
                      type="number"
                      className="input-token"
                      placeholder="天数"
                      value={customAmount}
                      onChange={(e) => setCustomAmount(e.target.value)}
                    />
                  </div>
                  {deadlineRes && (
                    <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 8 }}>
                      <div>
                        <div style={{ fontSize: 13 }}>
                          法定届满日：<strong className="font-mono-code" style={{ color: "var(--c-primary)", fontSize: 15 }}>{deadlineRes.finalDueDate}</strong>
                          {deadlineRes.extendedReasons.length > 0 && (
                            <span style={{ fontSize: 11.5, color: "var(--c-text-secondary)", marginLeft: 8 }}>
                              ({deadlineRes.extendedReasons.join(" / ")})
                            </span>
                          )}
                        </div>
                        <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginTop: 2 }}>{deadlineRes.basis}</div>
                      </div>
                      {targetMatter && (
                        <div style={{ display: "flex", gap: 6, alignItems: "center" }}>
                          <CustomSelect
                            compact
                            width={145}
                            value={targetMatter}
                            onChange={setTargetMatter}
                            options={matters.map((m) => ({ value: m.matterCode, label: m.matterCode }))}
                          />
                          <button
                            type="button"
                            className="btn-primary"
                            style={{ fontSize: 12 }}
                            onClick={async () => {
                              const title = deadlineRes.ruleLabel.split("｜")[1] || deadlineRes.ruleLabel;
                              await api.createNode({
                                matterCode: targetMatter,
                                title,
                                nodeKind: deadlineRes.defaultNodeKind,
                                dateCertainty: "正式日期",
                                dueDate: deadlineRes.finalDueDate,
                                sourceRef: deadlineRes.basis.slice(0, 60),
                                status: "未开始",
                                reviewStatus: "✅ 已核对",
                              });
                              onMutated();
                              onTriggerSeal("已写入法定排期节点", `${targetMatter} · ${deadlineRes.finalDueDate}`, "gold");
                            }}
                          >
                            <Plus size={12} /> 建入排期
                          </button>
                        </div>
                      )}
                    </div>
                  )}
                </div>

                <div className="ui-panel-subtle" style={{ padding: 14, display: "flex", flexDirection: "column", gap: 8 }}>
                  <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                    <div style={{ fontWeight: 700, fontSize: 13.5, display: "flex", alignItems: "center", gap: 6 }}>
                      <Mail size={14} style={{ color: "var(--c-primary)" }} />
                      Maiia 邮件巡检 ({mailOnline ? "在线" : "本地只读"})
                    </div>
                    <button type="button" className="btn-secondary" style={{ fontSize: 11.5 }} onClick={() => void loadMail()}>
                      <RefreshCw size={12} /> {loadingMail ? "刷新中…" : "拉取近期往来邮件"}
                    </button>
                  </div>
                  {mails.length === 0 ? (
                    <div style={{ fontSize: 12, color: "var(--c-text-secondary)" }}>暂无读取的本地 Maiia 邮件摘要</div>
                  ) : (
                    <div style={{ display: "flex", flexDirection: "column", gap: 6, maxHeight: 190, overflowY: "auto" }}>
                      {mails.slice(0, 8).map((m, i) => (
                        <div key={`${m.folder_path || i}`} style={{ padding: "6px 8px", borderBottom: "1px solid var(--c-border-light)", fontSize: 12 }}>
                          <div style={{ fontWeight: 600 }}>{m.subject || "(无主题)"}</div>
                          <div style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>
                            {m.sender} · {m.date} {m.case_tag ? `· [${m.case_tag}]` : ""}
                          </div>
                        </div>
                      ))}
                    </div>
                  )}
                </div>
              </div>
            )}
          </div>
        </div>
      </div>
    </div>
  );
};
