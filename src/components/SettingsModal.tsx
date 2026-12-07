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
  Globe,
  KeyRound,
  Lock,
  Mail,
  Palette,
  Pause,
  Play,
  Plus,
  RefreshCw,
  RotateCcw,
  Search,
  Settings,
  Sparkles,
  Square,
  Trash2,
  UploadCloud,
  UserCheck,
  Volume2,
  VolumeX,
  X,
} from "lucide-react";
import "../dadaduck/dadaduck.css";
import { QueueItemCard } from "../dadaduck/components/QueueItemCard";
import type {
  AppSettings as DadaAppSettings,
  FallbackSessionSnapshot as DadaFallbackSessionSnapshot,
  QueueSnapshot as DadaQueueSnapshot,
  ReceiptPreference as DadaReceiptPreference,
  RenameTemplate as DadaRenameTemplate,
  SubdirMode as DadaSubdirMode,
} from "../dadaduck/types";
import {
  buildFilenamePreview,
  PLACEHOLDER_TOKENS,
  RENAME_PRESETS,
  SUBDIR_OPTIONS,
} from "../dadaduck/utils/format";
import { validatePositiveCustomAmount } from "./agent/copilotHelpers";
import { CustomSelect } from "./ui/Primitives";
import { api, localTodayYmd, subscribeEvent } from "../lib/ipc";
import { isImeComposing, useOverlayEscape } from "../lib/keyboard";
import { useAnimatedPresence } from "../lib/motion";
import { isSoundEnabled, setSoundEnabled } from "../lib/sound";
import { APP_IDENTIFIER, APP_VERSION } from "../lib/version";
import {
  CASY_THEMES,
  type AiConfigStatus,
  type AiTestResult,
  type AppUpdateStatus,
  type DeadlineResult,
  type DossierRoot,
  type FederationConfigStatus,
  type FederationTestResult,
  type FeishuConfigStatus,
  type LegalPlaybook,
  type Matter,
  type PocketRuleConfig,
  type SandboxStatus,
  type StatutoryRuleMeta,
  type ThemeId,
  type UpdateProgressEvent,
  type UpdaterConfig,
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
  | "federation"
  | "feishu"
  | "webdav"
  | "pocket"
  | "playbooks"
  | "dadaduck"
  | "deadlines_mail"
  | "update";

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
  updateStatus?: AppUpdateStatus | null;
  updateProgress?: UpdateProgressEvent | null;
  updateInstalling?: boolean;
  onCheckUpdate?: () => Promise<AppUpdateStatus | null>;
  onInstallUpdate?: () => Promise<void> | void;
  onUpdateStatusChange?: (next: AppUpdateStatus | null) => void;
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
  updateStatus,
  updateProgress,
  updateInstalling,
  onCheckUpdate,
  onInstallUpdate,
  onUpdateStatusChange,
}) => {
  const [tab, setTab] = useState<SettingsTab>(initialTab ?? "appearance");
  const [soundOn, setSoundOn] = useState(() => isSoundEnabled());
  const [localSandbox, setLocalSandbox] = useState<SandboxStatus | null>(sandboxStatus ?? null);
  const [sandboxBusy, setSandboxBusy] = useState(false);
  const [sandboxMsg, setSandboxMsg] = useState<string | null>(null);
  const { shouldRender, state } = useAnimatedPresence(open, 170);

  // Feishu bidirectional sync local config
  const [feishuStatus, setFeishuStatus] = useState<FeishuConfigStatus | null>(null);
  const [fsAppId, setFsAppId] = useState("");
  const [fsAppSecret, setFsAppSecret] = useState("");
  const [fsShowSecret, setFsShowSecret] = useState(false);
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
  const [wdRootDrafts, setWdRootDrafts] = useState<Record<number, { syncKey: string; cloudProvider: string }>>({});
  const [wdBusy, setWdBusy] = useState<"save" | "test" | "push" | "pull" | "root" | null>(null);
  const [wdError, setWdError] = useState<string | null>(null);
  const [wdTestRes, setWdTestRes] = useState<WebDavTestResult | null>(null);
  const [wdSyncMsg, setWdSyncMsg] = useState<string | null>(null);

  // Federation (Maiia / Myna local + external :44 / 302)
  const [fedStatus, setFedStatus] = useState<FederationConfigStatus | null>(null);
  const [fedMode, setFedMode] = useState("auto");
  const [fedLocalMaiia, setFedLocalMaiia] = useState("http://127.0.0.1:8788");
  const [fedLocalMyna, setFedLocalMyna] = useState("http://127.0.0.1:18600");
  const [fedExtPort, setFedExtPort] = useState("44");
  const [fedRemoteMaiia, setFedRemoteMaiia] = useState("https://maiia4.muxiaoxi.top:44");
  const [fedRemoteMyna, setFedRemoteMyna] = useState("https://myna4.muxiaoxi.top:44");
  const [fedTenant, setFedTenant] = useState("jade");
  const [fedToken, setFedToken] = useState("");
  const [fedShowToken, setFedShowToken] = useState(false);
  const [fedClearToken, setFedClearToken] = useState(false);
  const [fedLoginPasscode, setFedLoginPasscode] = useState("");
  const [fedBusy, setFedBusy] = useState<"save" | "test" | "login" | null>(null);
  const [fedError, setFedError] = useState<string | null>(null);
  const [fedTestRes, setFedTestRes] = useState<FederationTestResult | null>(null);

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
  const [customAmountError, setCustomAmountError] = useState<string | null>(null);
  const [deadlineRes, setDeadlineRes] = useState<DeadlineResult | null>(null);
  const [targetMatter, setTargetMatter] = useState(matters[0]?.matterCode || "");
  const [mails, setMails] = useState<MailItem[]>([]);
  const [mailOnline, setMailOnline] = useState(false);
  const [loadingMail, setLoadingMail] = useState(false);
  const [mailQuery, setMailQuery] = useState("");
  const [mailError, setMailError] = useState<string | null>(null);
  const [readingMail, setReadingMail] = useState(false);
  const [selectedMailDetail, setSelectedMailDetail] = useState<Record<string, unknown> | null>(null);

  // DadaDuck 12368 live queue & archive settings
  const [duckSettingsDraft, setDuckSettingsDraft] = useState<DadaAppSettings | null>(null);
  const [duckSnapshot, setDuckSnapshot] = useState<DadaQueueSnapshot | null>(null);
  const [duckSupportsFallback, setDuckSupportsFallback] = useState(false);
  const [duckFallbackSession, setDuckFallbackSession] = useState<DadaFallbackSessionSnapshot | null>(null);
  const [duckArchivePreview, setDuckArchivePreview] = useState("");
  const [duckBusy, setDuckBusy] = useState(false);
  const [duckError, setDuckError] = useState<string | null>(null);
  const [duckEditingCaseId, setDuckEditingCaseId] = useState<string | null>(null);
  const [duckEditingCaseValue, setDuckEditingCaseValue] = useState("");
  const [duckExpandedDocs, setDuckExpandedDocs] = useState<Record<string, boolean>>({});
  const [duckConfirmDeleteKey, setDuckConfirmDeleteKey] = useState<string | null>(null);

  // App Auto-Updater state
  const [localUpdateStatus, setLocalUpdateStatus] = useState<AppUpdateStatus | null>(updateStatus ?? null);
  const [updaterCfg, setUpdaterCfg] = useState<UpdaterConfig | null>(null);
  const [upMirrorDraft, setUpMirrorDraft] = useState("");
  const [upAutoCheck, setUpAutoCheck] = useState(true);
  const [upChecking, setUpChecking] = useState(false);
  const [upSaving, setUpSaving] = useState(false);
  const [upError, setUpError] = useState<string | null>(null);

  useEffect(() => {
    if (updateStatus !== undefined) setLocalUpdateStatus(updateStatus);
  }, [updateStatus]);

  useOverlayEscape(open && !duckEditingCaseId, onClose);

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

  const syncWdRoots = (roots: DossierRoot[]) => {
    setWdRoots(roots);
    setWdRootDrafts(() => {
      const next: Record<number, { syncKey: string; cloudProvider: string }> = {};
      for (const rt of roots) {
        next[rt.id] = { syncKey: rt.syncKey || "", cloudProvider: rt.cloudProvider || "" };
      }
      return next;
    });
  };

  const refreshDadaDuckState = () => {
    api
      .dadaduckGetSettings()
      .then((s) => setDuckSettingsDraft(s))
      .catch((e) => setDuckError(String(e)));
    api
      .dadaduckGetQueueSnapshot()
      .then(setDuckSnapshot)
      .catch((e) => setDuckError(String(e)));
    api
      .dadaduckSupportsEmbeddedFallback()
      .then(setDuckSupportsFallback)
      .catch(() => {});
    api
      .dadaduckGetFallbackSession()
      .then(setDuckFallbackSession)
      .catch(() => {});
  };

  useEffect(() => {
    if (!open) return;
    setTab(initialTab ?? "appearance");
    setFsError(null);
    setFsShowSecret(false);
    setSandboxMsg(null);
    setAiError(null);
    setAiTestResult(null);
    setAiShowKey(false);
    setMailError(null);
    setDuckError(null);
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
    setFedError(null);
    setFedTestRes(null);
    setFedShowToken(false);
    setFedLoginPasscode("");
    api
      .federationGetStatus()
      .then((st) => {
        setFedStatus(st);
        setFedMode(st.mode || "auto");
        setFedLocalMaiia(st.localMaiiaUrl || "http://127.0.0.1:8788");
        setFedLocalMyna(st.localMynaUrl || "http://127.0.0.1:18600");
        setFedExtPort(st.externalPort ?? "44");
        setFedRemoteMaiia(st.remoteMaiiaUrl || "https://maiia4.muxiaoxi.top:44");
        setFedRemoteMyna(st.remoteMynaUrl || "https://myna4.muxiaoxi.top:44");
        setFedTenant(st.tenant || "jade");
        setFedToken("");
        setFedClearToken(false);
      })
      .catch(() => {});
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
      .then((s) => syncWdRoots(s.roots || []))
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
    setUpError(null);
    api
      .appGetUpdateConfig()
      .then((ucfg) => {
        setUpdaterCfg(ucfg);
        setUpMirrorDraft(ucfg.mirrorPrefix || "");
        setUpAutoCheck(ucfg.autoCheck);
      })
      .catch(() => {});
    refreshDadaDuckState();
  }, [open, initialTab]);

  useEffect(() => {
    if (!open) return;
    const unsubQueue = subscribeEvent<DadaQueueSnapshot>("dadaduck-queue-updated", (snap) => {
      setDuckSnapshot(snap);
    });
    const unsubFallback = subscribeEvent<DadaFallbackSessionSnapshot | null>(
      "dadaduck-fallback-updated",
      (fb) => {
        setDuckFallbackSession(fb);
      }
    );
    return () => {
      unsubQueue.then((fn) => fn()).catch(() => {});
      unsubFallback.then((fn) => fn()).catch(() => {});
    };
  }, [open]);

  useEffect(() => {
    if (!open || tab !== "dadaduck" || !duckSettingsDraft) return;
    api
      .dadaduckPreviewArchivePath({
        subdirMode: duckSettingsDraft.subdirMode,
        renameTemplate: duckSettingsDraft.renameTemplate,
        customTemplate: duckSettingsDraft.customTemplate,
        prefixIndex: duckSettingsDraft.prefixIndex,
        outputDir: duckSettingsDraft.outputDir,
        androidStorageMode: duckSettingsDraft.androidStorageMode ?? null,
        androidTreeLabel: duckSettingsDraft.androidTreeLabel ?? null,
      })
      .then(setDuckArchivePreview)
      .catch(() => setDuckArchivePreview(buildFilenamePreview(duckSettingsDraft)));
  }, [open, tab, duckSettingsDraft]);

  useEffect(() => {
    if (!targetMatter && matters[0]?.matterCode) {
      setTargetMatter(matters[0].matterCode);
    }
  }, [matters, targetMatter]);

  useEffect(() => {
    if (!open || !baseDate) return;
    const validation = validatePositiveCustomAmount(customAmount);
    if (!validation.valid) {
      setCustomAmountError(validation.error ?? "自定义天数必须大于 0");
      return;
    }
    setCustomAmountError(null);
    api.calculateDeadline(ruleId, baseDate, validation.value).then(setDeadlineRes).catch(() => {});
  }, [open, ruleId, baseDate, customAmount]);

  if (!shouldRender) return null;

  const loadMail = async () => {
    setLoadingMail(true);
    setMailError(null);
    try {
      const res = await api.maiiaDigest(15, false);
      const online = Boolean(res.online);
      setMailOnline(online);
      setMails(Array.isArray(res.items) ? (res.items as MailItem[]) : []);
      if (!online && res.error) {
        setMailError(String(res.error));
      } else if (!online) {
        setMailError("Maiia 邮件服务当前离线或未启动，仅展示本机已缓存/只读摘要。");
      }
    } catch (e) {
      setMailOnline(false);
      setMailError(`拉取 Maiia 邮件失败：${String(e)}`);
    } finally {
      setLoadingMail(false);
    }
  };

  const handleSearchMail = async () => {
    const q = mailQuery.trim();
    if (!q) {
      await loadMail();
      return;
    }
    setLoadingMail(true);
    setMailError(null);
    try {
      const res = await api.maiiaSearch(q, 20);
      const online = res.online === undefined ? true : Boolean(res.online);
      setMailOnline(online);
      setMails(Array.isArray(res.items) ? (res.items as MailItem[]) : []);
      if (res.error) {
        setMailError(String(res.error));
      }
    } catch (e) {
      setMailError(`搜索 Maiia 邮件失败：${String(e)}`);
    } finally {
      setLoadingMail(false);
    }
  };

  const handleReadMail = async (folderPath?: string) => {
    if (!folderPath) {
      setMailError("该邮件条目缺少 folder_path，无法读取正文。");
      return;
    }
    setReadingMail(true);
    setMailError(null);
    try {
      const detail = await api.maiiaReadEmail(folderPath);
      setSelectedMailDetail(detail);
    } catch (e) {
      setMailError(`读取邮件正文失败：${String(e)}`);
    } finally {
      setReadingMail(false);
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

  const buildFedSaveInput = () => ({
    mode: fedMode,
    localMaiiaUrl: fedLocalMaiia.trim(),
    localMynaUrl: fedLocalMyna.trim(),
    externalPort: fedExtPort.trim(),
    remoteMaiiaUrl: fedRemoteMaiia.trim(),
    remoteMynaUrl: fedRemoteMyna.trim(),
    tenant: fedTenant.trim() || "jade",
    authToken: fedToken.trim() ? fedToken.trim() : undefined,
    clearAuthToken: fedClearToken || undefined,
  });

  const handleApplyExternalPort = () => {
    const digits = fedExtPort.trim().replace(/[^\d]/g, "");
    const suffix = !digits || digits === "443" ? "" : `:${digits}`;
    setFedExtPort(digits);
    setFedRemoteMaiia(`https://maiia4.muxiaoxi.top${suffix}`);
    setFedRemoteMyna(`https://myna4.muxiaoxi.top${suffix}`);
  };

  const handleSaveFederation = async () => {
    setFedError(null);
    setFedBusy("save");
    try {
      const updated = await api.federationSaveConfig(buildFedSaveInput());
      setFedStatus(updated);
      setFedToken("");
      setFedClearToken(false);
      onRefreshWorkbench?.();
      onTriggerSeal("联邦服务与外网配置已保存", `${updated.mode} · ${updated.remoteMaiiaUrl}`, "gold");
    } catch (e) {
      setFedError(String(e));
    } finally {
      setFedBusy(null);
    }
  };

  const handleTestFederation = async () => {
    setFedError(null);
    setFedTestRes(null);
    setFedBusy("test");
    try {
      const res = await api.federationTestConnection(buildFedSaveInput());
      setFedTestRes(res);
    } catch (e) {
      setFedError(String(e));
    } finally {
      setFedBusy(null);
    }
  };

  const handleFederationLogin = async () => {
    if (!fedLoginPasscode.trim()) {
      setFedError("请输入统一工作区访问密码");
      return;
    }
    setFedError(null);
    setFedBusy("login");
    try {
      await api.federationSaveConfig(buildFedSaveInput());
      const updated = await api.federationLogin({
        tenantId: fedTenant.trim() || "jade",
        passcode: fedLoginPasscode,
      });
      setFedStatus(updated);
      setFedLoginPasscode("");
      setFedToken("");
      setFedClearToken(false);
      const probe = await api.federationTestConnection().catch(() => null);
      if (probe) setFedTestRes(probe);
      onRefreshWorkbench?.();
      onTriggerSeal("统一登录成功，已写入 30 天凭证", `账号 ${updated.tenant} · Maiia × Myna 互通`, "gold");
    } catch (e) {
      setFedError(String(e));
    } finally {
      setFedBusy(null);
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
      if (rootsSum) syncWdRoots(rootsSum.roots);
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
            <button
              type="button"
              className="dl-chip font-mono-code"
              style={{
                fontSize: 10.5,
                cursor: "pointer",
                border: localUpdateStatus?.hasUpdate
                  ? "1px solid var(--c-primary)"
                  : "1px solid var(--c-border-light)",
              }}
              title={`${APP_IDENTIFIER} · 点击查看版本与自动更新`}
              onClick={() => setTab("update")}
            >
              v{APP_VERSION}
              {localUpdateStatus?.hasUpdate ? ` → v${localUpdateStatus.latestVersion}` : ""}
            </button>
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
                { id: "federation", label: "联邦服务与外网", icon: Globe },
                { id: "feishu", label: "飞书多维表同步", icon: Cloud },
                { id: "webdav", label: "WebDAV 与网盘同步", icon: UploadCloud },
                { id: "pocket", label: "大口袋归档公式", icon: FolderCog },
                { id: "playbooks", label: "法律程序剧本库", icon: BookOpen },
                { id: "dadaduck", label: "12368 电子送达", icon: UserCheck },
                { id: "deadlines_mail", label: "期限算表与邮件", icon: CalendarClock },
                { id: "update", label: "版本与自动更新", icon: DownloadCloud },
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
                  <span style={{ flex: 1 }}>{item.label}</span>
                  {item.id === "update" && localUpdateStatus?.hasUpdate && (
                    <span
                      style={{
                        fontSize: 9.5,
                        padding: "1px 5px",
                        borderRadius: 99,
                        background: "var(--c-primary)",
                        color: "var(--c-on-solid)",
                        fontWeight: 700,
                      }}
                    >
                      新
                    </span>
                  )}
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

                {localSandbox?.sandboxMode && (
                  <div
                    style={{
                      padding: "9px 12px",
                      borderRadius: 8,
                      background: "var(--c-warning-light)",
                      border: "1px solid var(--c-warning)",
                      color: "var(--c-warning)",
                      fontSize: 12,
                      display: "flex",
                      alignItems: "center",
                      gap: 7,
                    }}
                  >
                    <AlertTriangle size={14} style={{ flexShrink: 0 }} />
                    <span>
                      当前处于<strong>沙盒隔离模式</strong>：AI 接口与模型配置将写入沙盒目录（~/.casy-next/sandbox/ai_config.json），不会修改真实生产环境的 AI 配置。
                    </span>
                  </div>
                )}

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
                    <h3 style={{ margin: 0, fontSize: 15 }}>界面主题</h3>
                    <div style={{ fontSize: 12, color: "var(--c-text-secondary)", marginTop: 2 }}>
                      选择界面配色与纸张纹理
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
                      <Sparkles size={14} /> 预览送达完成提示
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
                    <h3 style={{ margin: 0, fontSize: 15 }}>数据存储与沙盒演练</h3>
                    <div style={{ fontSize: 12, color: "var(--c-text-secondary)", marginTop: 2 }}>
                      沙盒模式与真实台账及远端同步隔离，用于演示与测试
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
                      {localSandbox?.feishuIsolated ? "已停用飞书远程同步（仅本地保存）" : "可用（手动触发）"}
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

            {/* Federation Routing & Unified Auth (Maiia / Myna Local + :44 / 302) */}
            {tab === "federation" && (
              <div style={{ display: "flex", flexDirection: "column", gap: 14 }}>
                <div>
                  <h3 style={{ margin: 0, fontSize: 15 }}>联邦服务与外网直连（Maiia × Myna）</h3>
                  <div style={{ fontSize: 12, color: "var(--c-text-secondary)", marginTop: 2 }}>
                    支持内网优先自动切换外网 HTTPS（自动处理 VPS Caddy 302 跳转并保持 POST 与统一鉴权头）。Pepin 已由 Casy 内核直连本地 SQLite，无需开启 Pepin Web 端口。
                  </div>
                </div>

                <div className="ui-panel-subtle" style={{ padding: 14, display: "flex", flexDirection: "column", gap: 11 }}>
                  <div style={{ display: "grid", gridTemplateColumns: "1fr 140px auto", gap: 10, alignItems: "end" }}>
                    <div>
                      <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", marginBottom: 4 }}>
                        连接路由模式
                      </div>
                      <CustomSelect
                        width="100%"
                        value={fedMode}
                        onChange={setFedMode}
                        options={[
                          { value: "auto", label: "智能自动（先内网 900ms 探测，外出自动切外网 HTTPS）" },
                          { value: "local", label: "仅本机 / 局域网直连" },
                          { value: "remote", label: "强制外网 HTTPS（外出办公测试用）" },
                        ]}
                      />
                    </div>
                    <div>
                      <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", marginBottom: 4 }}>
                        外网直连端口
                      </div>
                      <input
                        className="input-token font-mono-code"
                        placeholder="44"
                        value={fedExtPort}
                        onChange={(e) => setFedExtPort(e.target.value)}
                      />
                    </div>
                    <button
                      type="button"
                      className="btn-secondary"
                      style={{ fontSize: 12, whiteSpace: "nowrap" }}
                      onClick={handleApplyExternalPort}
                      title="按当前端口号生成 *4.muxiaoxi.top:<端口> 直连地址"
                    >
                      套用 *4.muxiaoxi.top:{fedExtPort.trim() || "443"}
                    </button>
                  </div>

                  <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 10 }}>
                    <div>
                      <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", marginBottom: 4 }}>
                        内网 Maiia 地址
                      </div>
                      <input
                        className="input-token font-mono-code"
                        value={fedLocalMaiia}
                        onChange={(e) => setFedLocalMaiia(e.target.value)}
                      />
                    </div>
                    <div>
                      <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", marginBottom: 4 }}>
                        内网 Myna 地址
                      </div>
                      <input
                        className="input-token font-mono-code"
                        value={fedLocalMyna}
                        onChange={(e) => setFedLocalMyna(e.target.value)}
                      />
                    </div>
                    <div>
                      <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", marginBottom: 4 }}>
                        外网 Maiia 地址（直连 :44 或无后缀 302 入口均可）
                      </div>
                      <input
                        className="input-token font-mono-code"
                        value={fedRemoteMaiia}
                        onChange={(e) => setFedRemoteMaiia(e.target.value)}
                      />
                    </div>
                    <div>
                      <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", marginBottom: 4 }}>
                        外网 Myna 地址（直连 :44 或无后缀 302 入口均可）
                      </div>
                      <input
                        className="input-token font-mono-code"
                        value={fedRemoteMyna}
                        onChange={(e) => setFedRemoteMyna(e.target.value)}
                      />
                    </div>
                  </div>
                </div>

                <div className="ui-panel-subtle" style={{ padding: 14, display: "flex", flexDirection: "column", gap: 10 }}>
                  <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                    <strong style={{ fontSize: 13 }}>方式 A：统一工作区账号一键登录（外网设备推荐）</strong>
                    <span className="dl-chip font-mono-code" style={{ fontSize: 10.5 }}>
                      凭证来源：{fedStatus?.tokenSource || "none"} {fedStatus?.hasAuthToken ? `(${fedStatus.authTokenMasked})` : "(未配置)"}
                    </span>
                  </div>
                  <div style={{ display: "grid", gridTemplateColumns: "150px 1fr auto", gap: 8, alignItems: "end" }}>
                    <div>
                      <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", marginBottom: 4 }}>工作区账号</div>
                      <CustomSelect
                        width="100%"
                        value={fedTenant}
                        onChange={setFedTenant}
                        options={[
                          { value: "jade", label: "jade（主工作区）" },
                          { value: "morrie", label: "morrie" },
                        ]}
                      />
                    </div>
                    <div>
                      <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", marginBottom: 4 }}>统一访问密码</div>
                      <input
                        type="password"
                        className="input-token"
                        placeholder="输入 Maiia / Myna 统一密码获取 30 天凭证"
                        value={fedLoginPasscode}
                        onChange={(e) => setFedLoginPasscode(e.target.value)}
                        onKeyDown={(e) => {
                          if (isImeComposing(e)) return;
                          if (e.key === "Enter" && fedLoginPasscode.trim()) {
                            e.preventDefault();
                            void handleFederationLogin();
                          }
                        }}
                      />
                    </div>
                    <button
                      type="button"
                      className="btn-primary"
                      disabled={fedBusy !== null}
                      onClick={() => void handleFederationLogin()}
                    >
                      <Lock size={13} /> {fedBusy === "login" ? "登录中..." : "登录并保存凭证"}
                    </button>
                  </div>

                  <div style={{ borderTop: "1px solid var(--c-border-light)", paddingTop: 10 }}>
                    <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", marginBottom: 4 }}>
                      方式 B：手动填写统一 API Token（留空则在本机自动读取 Myna / Maiia 密钥或保留当前凭证）
                    </div>
                    <div style={{ display: "flex", gap: 6, alignItems: "center" }}>
                      <input
                        type={fedShowToken ? "text" : "password"}
                        className="input-token font-mono-code"
                        style={{ flex: 1 }}
                        placeholder={fedStatus?.hasAuthToken ? `当前已就绪 (${fedStatus.authTokenMasked})` : "粘贴统一 Bearer / Casy Token"}
                        value={fedToken}
                        onChange={(e) => {
                          setFedToken(e.target.value);
                          setFedClearToken(false);
                        }}
                      />
                      <button
                        type="button"
                        className="btn-secondary"
                        style={{ padding: "5px 8px" }}
                        onClick={() => setFedShowToken((v) => !v)}
                        title={fedShowToken ? "隐藏凭证" : "预览凭证"}
                      >
                        {fedShowToken ? <EyeOff size={13} /> : <Eye size={13} />}
                      </button>
                      {fedStatus?.hasAuthToken && (
                        <button
                          type="button"
                          className="btn-ghost"
                          style={{ fontSize: 11.5, color: "var(--c-danger)" }}
                          onClick={() => {
                            setFedToken("");
                            setFedClearToken(true);
                          }}
                        >
                          清除已存
                        </button>
                      )}
                    </div>
                  </div>
                </div>

                {fedError && (
                  <div
                    style={{
                      padding: "8px 10px",
                      borderRadius: 8,
                      background: "var(--c-danger-light)",
                      color: "var(--c-danger)",
                      fontSize: 12,
                    }}
                  >
                    {fedError}
                  </div>
                )}

                {fedTestRes && (
                  <div className="ui-panel-subtle" style={{ padding: 12, display: "grid", gridTemplateColumns: "1fr 1fr", gap: 10, fontSize: 12 }}>
                    {[
                      { name: "Maiia 邮件侧车", probe: fedTestRes.maiia },
                      { name: "Myna 文档引擎", probe: fedTestRes.myna },
                    ].map(({ name, probe }) => (
                      <div key={name} style={{ display: "flex", flexDirection: "column", gap: 3 }}>
                        <div style={{ display: "flex", alignItems: "center", gap: 6, fontWeight: 600 }}>
                          <span style={{ width: 7, height: 7, borderRadius: "50%", background: probe.ok ? "var(--c-success)" : "var(--c-danger)" }} />
                          <span>{name}</span>
                          <span className="dl-chip" style={{ fontSize: 10 }}>
                            {probe.route === "remote" ? "外网 HTTPS" : probe.route === "local" ? "内网直连" : "离线"}
                          </span>
                          <span className="font-mono-code" style={{ fontSize: 10.5, color: "var(--c-text-secondary)" }}>
                            {probe.latencyMs}ms
                          </span>
                        </div>
                        <div className="font-mono-code" style={{ fontSize: 11, color: "var(--c-text-secondary)", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                          {probe.resolvedUrl || "—"} {probe.principal ? `(${probe.principal})` : ""}
                        </div>
                        {probe.error && (
                          <div style={{ fontSize: 11, color: "var(--c-danger)" }}>{probe.error}</div>
                        )}
                      </div>
                    ))}
                  </div>
                )}

                <div style={{ display: "flex", gap: 8, flexWrap: "wrap" }}>
                  <button
                    type="button"
                    className="btn-secondary"
                    disabled={fedBusy !== null}
                    onClick={() => void handleTestFederation()}
                  >
                    <RefreshCw size={13} className={fedBusy === "test" ? "spin-slow" : ""} />{" "}
                    {fedBusy === "test" ? "探测中..." : "测试双端连接"}
                  </button>
                  <button
                    type="button"
                    className="btn-primary"
                    disabled={fedBusy !== null}
                    onClick={() => void handleSaveFederation()}
                  >
                    <Check size={13} /> {fedBusy === "save" ? "保存中..." : "保存配置"}
                  </button>
                </div>
              </div>
            )}

            {/* Feishu Bidirectional Sync Local Config */}
            {tab === "feishu" && (
              <div style={{ display: "flex", flexDirection: "column", gap: 14 }}>
                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 8 }}>
                  <div>
                    <h3 style={{ margin: 0, fontSize: 15 }}>飞书多维表同步</h3>
                    <div style={{ fontSize: 12, color: "var(--c-text-secondary)", marginTop: 2 }}>
                      凭据仅保存在当前设备（~/.casy-next/feishu_config.json）。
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

                {localSandbox?.sandboxMode && (
                  <div
                    style={{
                      padding: "9px 12px",
                      borderRadius: 8,
                      background: "var(--c-warning-light)",
                      border: "1px solid var(--c-warning)",
                      color: "var(--c-warning)",
                      fontSize: 12,
                      display: "flex",
                      alignItems: "center",
                      gap: 7,
                    }}
                  >
                    <AlertTriangle size={14} style={{ flexShrink: 0 }} />
                    <span>
                      当前处于<strong>沙盒隔离模式</strong>：已停用飞书远程拉取、推送与覆盖写入，仅保存在本地。
                    </span>
                  </div>
                )}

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
                      <div style={{ display: "flex", gap: 4 }}>
                        <input
                          type={fsShowSecret ? "text" : "password"}
                          className="input-token font-mono-code"
                          style={{ flex: 1 }}
                          placeholder={feishuStatus?.hasAppSecret ? "留空则保留当前已存 Secret" : "粘贴 App Secret"}
                          value={fsAppSecret}
                          onChange={(e) => setFsAppSecret(e.target.value)}
                        />
                        <button
                          type="button"
                          className="btn-secondary"
                          style={{ padding: "5px 8px" }}
                          onClick={() => setFsShowSecret((v) => !v)}
                          title={fsShowSecret ? "隐藏 App Secret" : "明文预览 App Secret"}
                        >
                          {fsShowSecret ? <EyeOff size={13} /> : <Eye size={13} />}
                        </button>
                      </div>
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
                  <h3 style={{ margin: 0, fontSize: 15 }}>WebDAV 跨设备同步与目录映射</h3>
                  <div style={{ fontSize: 12, color: "var(--c-text-secondary)", marginTop: 2 }}>
                    同步本地数据库快照并在 Pull 前自动备份，附件目录通过网盘映射。
                  </div>
                </div>

                {localSandbox?.sandboxMode && (
                  <div
                    style={{
                      padding: "9px 12px",
                      borderRadius: 8,
                      background: "var(--c-warning-light)",
                      border: "1px solid var(--c-warning)",
                      color: "var(--c-warning)",
                      fontSize: 12,
                      display: "flex",
                      alignItems: "center",
                      gap: 7,
                    }}
                  >
                    <AlertTriangle size={14} style={{ flexShrink: 0 }} />
                    <span>
                      当前处于<strong>沙盒隔离模式</strong>：WebDAV 同步与网盘映射仅作用于沙盒目录，不会影响真实工作台库或生产网盘映射。
                    </span>
                  </div>
                )}

                {/* Preset Servers */}
                <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
                  {[
                    { label: "家宽直连 (whale:44)", endpoint: "https://whale.muxiaoxi.top:44", dir: "CasySync" },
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
                        placeholder="https://whale.muxiaoxi.top:44"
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
                      {wdRoots.map((rt) => {
                        const draft = wdRootDrafts[rt.id] ?? {
                          syncKey: rt.syncKey || "",
                          cloudProvider: rt.cloudProvider || "",
                        };
                        return (
                          <div
                            key={rt.id}
                            style={{
                              padding: "8px 10px",
                              borderRadius: 8,
                              border: "1px solid var(--c-border-light)",
                              background: "var(--c-bg-page)",
                              display: "grid",
                              gridTemplateColumns: "minmax(120px, 1.1fr) 120px 128px auto",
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
                              value={draft.syncKey}
                              onChange={(e) =>
                                setWdRootDrafts((prev) => ({
                                  ...prev,
                                  [rt.id]: { ...draft, syncKey: e.target.value },
                                }))
                              }
                            />
                            <CustomSelect
                              compact
                              width="100%"
                              value={draft.cloudProvider}
                              onChange={(val) =>
                                setWdRootDrafts((prev) => ({
                                  ...prev,
                                  [rt.id]: { ...draft, cloudProvider: val },
                                }))
                              }
                              options={[
                                { value: "", label: "本地磁盘" },
                                { value: "icloud", label: "iCloud 云盘" },
                                { value: "nutstore", label: "坚果云" },
                                { value: "onedrive", label: "OneDrive" },
                                { value: "baidupan", label: "百度网盘" },
                                { value: "synology", label: "群晖 Drive" },
                              ]}
                            />
                            <button
                              type="button"
                              className="btn-secondary"
                              style={{ fontSize: 11, padding: "4px 8px" }}
                              disabled={wdBusy !== null}
                              onClick={async () => {
                                const syncKeyVal = draft.syncKey.trim();
                                const provVal = draft.cloudProvider.trim();
                                setWdBusy("root");
                                setWdError(null);
                                try {
                                  const updatedRoot = await api.dossierConfigureCloudRoot(
                                    rt.id,
                                    syncKeyVal,
                                    provVal
                                  );
                                  setWdRoots((prev) => prev.map((x) => (x.id === rt.id ? updatedRoot : x)));
                                  setWdRootDrafts((prev) => ({
                                    ...prev,
                                    [rt.id]: {
                                      syncKey: updatedRoot.syncKey || "",
                                      cloudProvider: updatedRoot.cloudProvider || "",
                                    },
                                  }));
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
                        );
                      })}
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
                              try {
                                const picked = await api.pickLocalPaths(true, false);
                                if (picked[0]) {
                                  setWdMappings((prev) => ({ ...prev, [cr.syncKey]: picked[0] }));
                                }
                              } catch (e) {
                                setWdError(`选择本地映射目录失败：${String(e)}`);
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
                  <h3 style={{ margin: 0, fontSize: 15 }}>大口袋归档规则</h3>
                  <div style={{ fontSize: 12, color: "var(--c-text-secondary)", marginTop: 2 }}>
                    按以下规则自动生成归档目录与安全文件名（不覆盖原文件）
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
                          try {
                            const picked = await api.pickLocalPaths(true, false);
                            if (picked[0]) setRules({ ...rules, archiveRoot: picked[0] });
                          } catch (e) {
                            onTriggerSeal("选择归档根目录失败", String(e), "oxblood");
                          }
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
                        } catch (e) {
                          onTriggerSeal("保存归档公式失败", String(e), "oxblood");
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
                          try {
                            const list = await api.resetPlaybooks();
                            setPlaybooks(list);
                            if (list[0]) {
                              setSelectedPbId(list[0].id);
                              setPbDraft(JSON.parse(JSON.stringify(list[0])) as LegalPlaybook);
                            }
                            onTriggerSeal("已恢复内置法律剧本库", "~/.casy-next/legal_playbooks.json", "gold");
                          } catch (e) {
                            onTriggerSeal("恢复内置剧本失败", String(e), "oxblood");
                          }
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
                              try {
                                const list = await api.deletePlaybook(pbDraft.id);
                                setPlaybooks(list);
                                if (list[0]) {
                                  setSelectedPbId(list[0].id);
                                  setPbDraft(JSON.parse(JSON.stringify(list[0])) as LegalPlaybook);
                                } else {
                                  setSelectedPbId("");
                                  setPbDraft(null);
                                }
                                onTriggerSeal("剧本已删除", pbDraft.name, "gold");
                              } catch (e) {
                                onTriggerSeal("删除剧本失败", String(e), "oxblood");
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
                              } catch (e) {
                                onTriggerSeal("保存剧本失败", String(e), "oxblood");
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
                      <div style={{ display: "flex", gap: 14, flexWrap: "wrap", padding: "4px 2px", fontSize: 12 }}>
                        <label style={{ display: "inline-flex", alignItems: "center", gap: 5, cursor: "pointer" }}>
                          <input
                            type="checkbox"
                            checked={pbDraft.requiresServiceGate}
                            onChange={(e) =>
                              setPbDraft({ ...pbDraft, requiresServiceGate: e.target.checked })
                            }
                          />
                          <span>需先核对送达日 (requiresServiceGate)</span>
                        </label>
                        <label style={{ display: "inline-flex", alignItems: "center", gap: 5, cursor: "pointer" }}>
                          <input
                            type="checkbox"
                            checked={pbDraft.allowForeignExtension}
                            onChange={(e) =>
                              setPbDraft({ ...pbDraft, allowForeignExtension: e.target.checked })
                            }
                          />
                          <span>涉外无住所顺延 (allowForeignExtension)</span>
                        </label>
                        <label style={{ display: "inline-flex", alignItems: "center", gap: 5, cursor: "pointer" }}>
                          <input
                            type="checkbox"
                            checked={pbDraft.allowPostalGrace}
                            onChange={(e) =>
                              setPbDraft({ ...pbDraft, allowPostalGrace: e.target.checked })
                            }
                          />
                          <span>邮路 15 日推定送达 (allowPostalGrace)</span>
                        </label>
                      </div>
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
                              <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 6, alignItems: "center", paddingLeft: 28 }}>
                                <CustomSelect
                                  compact
                                  width="100%"
                                  value={step.statutoryRuleId ?? ""}
                                  onChange={(v) =>
                                    updateStep({ statutoryRuleId: v || null })
                                  }
                                  options={[
                                    { value: "", label: "不绑定法定顺延规则" },
                                    ...deadlineRules.map((r) => ({ value: r.id, label: r.label })),
                                  ]}
                                />
                                <input
                                  className="input-token"
                                  style={{ fontSize: 11.5, padding: "3px 6px" }}
                                  value={(step.dedupKeywords || []).join(", ")}
                                  onChange={(e) =>
                                    updateStep({
                                      dedupKeywords: e.target.value
                                        .split(",")
                                        .map((x) => x.trim())
                                        .filter(Boolean),
                                    })
                                  }
                                  placeholder="去重关键词（逗号分隔）"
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
                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 8 }}>
                  <div>
                    <h3 style={{ margin: 0, fontSize: 15 }}>12368 电子送达取件队列</h3>
                    <div style={{ fontSize: 12, color: "var(--c-text-secondary)", marginTop: 2 }}>
                      管理 12368 取件队列、重试失败项及归档命名规则。
                    </div>
                  </div>
                  <button
                    type="button"
                    className="btn-ghost"
                    style={{ fontSize: 11.5 }}
                    onClick={refreshDadaDuckState}
                    disabled={duckBusy}
                    title="刷新小达鸭队列与设置"
                  >
                    <RefreshCw size={13} /> 刷新状态
                  </button>
                </div>

                <div className="ui-panel-subtle" style={{ padding: 12, display: "flex", flexDirection: "column", gap: 10 }}>
                  <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 8, fontSize: 12 }}>
                    <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                      <strong>
                        队列状态：
                        {duckSnapshot?.isRunning
                          ? duckSnapshot.isPaused
                            ? "已暂停"
                            : "运行中"
                          : "空闲"}
                      </strong>
                      <span className="font-mono-code" style={{ color: "var(--c-text-secondary)" }}>
                        共 {duckSnapshot?.totalCount ?? 0} 项 · 完成 {duckSnapshot?.completedCount ?? 0} · 失败 {duckSnapshot?.failedCount ?? 0} · 待核验 {duckSnapshot?.needsIdentityCount ?? 0}
                      </span>
                    </div>
                    <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
                      <button
                        type="button"
                        className="btn-primary"
                        style={{ fontSize: 11.5, padding: "4px 9px" }}
                        onClick={onOpenDuckProfiles}
                      >
                        <UserCheck size={13} /> 主办律师尾号预设
                      </button>
                      <button
                        type="button"
                        className="btn-secondary"
                        style={{ fontSize: 11.5, padding: "4px 9px" }}
                        onClick={() => void api.dadaduckOpenOutputDir().catch((e) => setDuckError(String(e)))}
                      >
                        <FolderOpen size={13} /> 打开下载目录
                      </button>
                    </div>
                  </div>

                  <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
                    {!duckSnapshot?.isRunning ? (
                      <button
                        type="button"
                        className="btn-secondary"
                        style={{ fontSize: 11.5 }}
                        disabled={duckBusy || (duckSnapshot?.pendingCount ?? 0) === 0}
                        onClick={async () => {
                          setDuckBusy(true);
                          setDuckError(null);
                          try {
                            await api.dadaduckStartQueue();
                            refreshDadaDuckState();
                          } catch (e) {
                            setDuckError(String(e));
                          } finally {
                            setDuckBusy(false);
                          }
                        }}
                      >
                        <Play size={12} /> 启动队列
                      </button>
                    ) : duckSnapshot.isPaused ? (
                      <button
                        type="button"
                        className="btn-secondary"
                        style={{ fontSize: 11.5 }}
                        disabled={duckBusy}
                        onClick={async () => {
                          setDuckBusy(true);
                          setDuckError(null);
                          try {
                            await api.dadaduckResumeQueue();
                            refreshDadaDuckState();
                          } catch (e) {
                            setDuckError(String(e));
                          } finally {
                            setDuckBusy(false);
                          }
                        }}
                      >
                        <Play size={12} /> 继续队列
                      </button>
                    ) : (
                      <button
                        type="button"
                        className="btn-secondary"
                        style={{ fontSize: 11.5 }}
                        disabled={duckBusy}
                        onClick={async () => {
                          setDuckBusy(true);
                          setDuckError(null);
                          try {
                            await api.dadaduckPauseQueue();
                            refreshDadaDuckState();
                          } catch (e) {
                            setDuckError(String(e));
                          } finally {
                            setDuckBusy(false);
                          }
                        }}
                      >
                        <Pause size={12} /> 暂停
                      </button>
                    )}
                    <button
                      type="button"
                      className="btn-secondary"
                      style={{ fontSize: 11.5, color: "var(--c-danger)" }}
                      disabled={duckBusy || !duckSnapshot?.isRunning}
                      onClick={async () => {
                        setDuckBusy(true);
                        setDuckError(null);
                        try {
                          await api.dadaduckCancelQueue();
                          refreshDadaDuckState();
                        } catch (e) {
                          setDuckError(String(e));
                        } finally {
                          setDuckBusy(false);
                        }
                      }}
                    >
                      <Square size={12} /> 取消队列
                    </button>
                    <button
                      type="button"
                      className="btn-secondary"
                      style={{ fontSize: 11.5 }}
                      disabled={duckBusy || (duckSnapshot?.failedCount ?? 0) === 0}
                      onClick={async () => {
                        setDuckBusy(true);
                        setDuckError(null);
                        try {
                          await api.dadaduckRetryFailed();
                          refreshDadaDuckState();
                          onTriggerSeal("已重新排队失败项", "小达鸭正在后台重试", "gold");
                        } catch (e) {
                          setDuckError(String(e));
                        } finally {
                          setDuckBusy(false);
                        }
                      }}
                    >
                      <RotateCcw size={12} /> 重试失败项
                    </button>
                    <button
                      type="button"
                      className="btn-secondary"
                      style={{ fontSize: 11.5 }}
                      disabled={duckBusy || (duckSnapshot?.items.length ?? 0) === 0}
                      onClick={async () => {
                        setDuckBusy(true);
                        setDuckError(null);
                        try {
                          await api.dadaduckClearFinished();
                          refreshDadaDuckState();
                        } catch (e) {
                          setDuckError(String(e));
                        } finally {
                          setDuckBusy(false);
                        }
                      }}
                    >
                      <Trash2 size={12} /> 清理已结束
                    </button>
                    <button
                      type="button"
                      className="btn-secondary"
                      style={{ fontSize: 11.5 }}
                      disabled={duckBusy}
                      onClick={async () => {
                        setDuckBusy(true);
                        setDuckError(null);
                        try {
                          const doc = await api.dadaduckArchiveDemoDocument();
                          refreshDadaDuckState();
                          onTriggerSeal("离线演示送达文书已归档", doc.fileName || doc.savedPath, "gold");
                        } catch (e) {
                          setDuckError(String(e));
                        } finally {
                          setDuckBusy(false);
                        }
                      }}
                    >
                      <FlaskConical size={12} /> 离线演示归档
                    </button>
                  </div>

                  {duckError && (
                    <div style={{ padding: "7px 10px", borderRadius: 7, background: "var(--c-danger-light)", color: "var(--c-danger)", fontSize: 12 }}>
                      {duckError}
                    </div>
                  )}

                  {/* Live Queue Items */}
                  {duckSnapshot && duckSnapshot.items.length > 0 ? (
                    <div className="dadaduck-scope" style={{ display: "flex", flexDirection: "column", gap: 8, maxHeight: 260, overflowY: "auto" }}>
                      {duckSnapshot.items.map((item, idx) => (
                        <QueueItemCard
                          key={item.id}
                          item={item}
                          index={idx}
                          isMobile={false}
                          supportsEmbeddedFallback={duckSupportsFallback}
                          activeFallbackTaskId={duckFallbackSession?.taskId ?? null}
                          isEditingCase={duckEditingCaseId === item.id}
                          editingCaseValue={duckEditingCaseValue}
                          onStartEditCase={(taskId, cur) => {
                            setDuckEditingCaseId(taskId);
                            setDuckEditingCaseValue(cur);
                          }}
                          onChangeEditCase={setDuckEditingCaseValue}
                          onSaveEditCase={async (taskId) => {
                            try {
                              await api.dadaduckUpdateItemCaseNumber(taskId, duckEditingCaseValue.trim() || null);
                              setDuckEditingCaseId(null);
                              refreshDadaDuckState();
                            } catch (e) {
                              setDuckError(String(e));
                            }
                          }}
                          onCancelEditCase={() => setDuckEditingCaseId(null)}
                          expandedDocs={duckExpandedDocs}
                          onToggleExpandDoc={(key) =>
                            setDuckExpandedDocs((prev) => ({ ...prev, [key]: !prev[key] }))
                          }
                          docActionErrors={{}}
                          confirmDeleteKey={duckConfirmDeleteKey}
                          onSetConfirmDeleteKey={setDuckConfirmDeleteKey}
                          onCopySmsCode={async (code) => {
                            try {
                              await navigator.clipboard.writeText(code);
                              onTriggerSeal("已复制短信提取码", code, "gold");
                            } catch (e) {
                              setDuckError(String(e));
                            }
                          }}
                          onOpenVerify={() => {
                            onTriggerSeal("请在弹出的身份核验卡片输入尾号", "若已关闭弹窗可先点预设补充律师尾号", "gold");
                            onOpenDuckProfiles();
                          }}
                          onOpenFallback={(taskId) =>
                            void api.dadaduckOpenFallbackBrowser(taskId).catch((e) => setDuckError(String(e)))
                          }
                          onImportLocalDocs={async (taskId) => {
                            try {
                              const picked = await api.pickLocalPaths(false, true);
                              if (picked.length > 0) {
                                const res = await api.dadaduckImportTaskDocuments(taskId, picked);
                                refreshDadaDuckState();
                                onTriggerSeal("已导入本地文书", `成功 ${res.imported} 份`, "gold");
                              }
                            } catch (e) {
                              setDuckError(String(e));
                            }
                          }}
                          onOpenBrowser={(url) =>
                            void api.dadaduckOpenExternalUrl(url).catch((e) => setDuckError(String(e)))
                          }
                          onRequestSigning={() => {
                            if (item.url) {
                              void api.dadaduckOpenExternalUrl(item.url).catch((e) => setDuckError(String(e)));
                            }
                          }}
                          onRemoveItem={async (taskId) => {
                            try {
                              await api.dadaduckRemoveQueueItem(taskId);
                              refreshDadaDuckState();
                            } catch (e) {
                              setDuckError(String(e));
                            }
                          }}
                          onOpenDoc={(taskId, docIdx, reveal) =>
                            void api.dadaduckOpenDownload(taskId, docIdx, reveal).catch((e) => setDuckError(String(e)))
                          }
                          onShareDoc={() => {}}
                          onRetrySaveDoc={async (taskId, docIdx) => {
                            try {
                              await api.dadaduckRetrySaveDocument(taskId, docIdx);
                              refreshDadaDuckState();
                            } catch (e) {
                              setDuckError(String(e));
                            }
                          }}
                          onConfirmDeleteDocFile={async (taskId, docIdx) => {
                            try {
                              await api.dadaduckRemoveDownloadedFile(taskId, docIdx);
                              setDuckConfirmDeleteKey(null);
                              refreshDadaDuckState();
                            } catch (e) {
                              setDuckError(String(e));
                            }
                          }}
                        />
                      ))}
                    </div>
                  ) : (
                    <div style={{ fontSize: 12, color: "var(--c-text-secondary)", padding: "6px 2px" }}>
                      当前 12368 队列为空。可粘贴法院短信至万能输入栏，或点击上方「离线演示归档」测试流程。
                    </div>
                  )}
                </div>

                {/* Inline Archive Naming & Storage Settings */}
                {duckSettingsDraft && (
                  <div className="ui-panel-subtle" style={{ padding: 14, display: "flex", flexDirection: "column", gap: 10 }}>
                    <div style={{ fontWeight: 700, fontSize: 13 }}>12368 送达文书归档命名与目录设置</div>
                    <div style={{ display: "flex", gap: 6, alignItems: "center" }}>
                      <input
                        className="input-token font-mono-code"
                        style={{ flex: 1, fontSize: 12 }}
                        value={duckSettingsDraft.outputDir}
                        onChange={(e) =>
                          setDuckSettingsDraft({ ...duckSettingsDraft, outputDir: e.target.value })
                        }
                        placeholder="默认保存目录"
                      />
                      <button
                        type="button"
                        className="btn-secondary"
                        onClick={async () => {
                          try {
                            const picked = await api.pickLocalPaths(true, false);
                            if (picked[0]) {
                              setDuckSettingsDraft({ ...duckSettingsDraft, outputDir: picked[0] });
                            }
                          } catch (e) {
                            setDuckError(String(e));
                          }
                        }}
                      >
                        <FolderOpen size={13} /> 选择目录
                      </button>
                    </div>

                    <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr 1fr", gap: 8 }}>
                      <div>
                        <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginBottom: 4 }}>目录归类</div>
                        <CustomSelect
                          compact
                          width="100%"
                          value={duckSettingsDraft.subdirMode}
                          onChange={(val) =>
                            setDuckSettingsDraft({
                              ...duckSettingsDraft,
                              subdirMode: val as DadaSubdirMode,
                              createCaseSubdir: val !== "none",
                            })
                          }
                          options={SUBDIR_OPTIONS.map((o) => ({ value: o.value, label: o.label }))}
                        />
                      </div>
                      <div>
                        <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginBottom: 4 }}>命名格式</div>
                        <CustomSelect
                          compact
                          width="100%"
                          value={duckSettingsDraft.renameTemplate}
                          onChange={(val) =>
                            setDuckSettingsDraft({
                              ...duckSettingsDraft,
                              renameTemplate: val as DadaRenameTemplate,
                            })
                          }
                          options={RENAME_PRESETS.map((p) => ({ value: p.value, label: p.label }))}
                        />
                      </div>
                      <div>
                        <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginBottom: 4 }}>统一送达签收回执</div>
                        <CustomSelect
                          compact
                          width="100%"
                          value={duckSettingsDraft.receiptPreference}
                          onChange={(val) =>
                            setDuckSettingsDraft({
                              ...duckSettingsDraft,
                              receiptPreference: val as DadaReceiptPreference,
                            })
                          }
                          options={[
                            { value: "ask", label: "下载前询问" },
                            { value: "download_only", label: "仅下载" },
                            { value: "submit", label: "自动提交回执" },
                          ]}
                        />
                      </div>
                    </div>

                    {duckSettingsDraft.renameTemplate === "custom" && (
                      <div style={{ display: "flex", flexDirection: "column", gap: 6 }}>
                        <input
                          className="input-token font-mono-code"
                          style={{ fontSize: 12 }}
                          value={duckSettingsDraft.customTemplate}
                          placeholder="{case_no}_{title}_{date}"
                          onChange={(e) =>
                            setDuckSettingsDraft({ ...duckSettingsDraft, customTemplate: e.target.value })
                          }
                        />
                        <div style={{ display: "flex", gap: 4, flexWrap: "wrap" }}>
                          {PLACEHOLDER_TOKENS.map((t) => (
                            <button
                              key={t.token}
                              type="button"
                              className="pill-btn"
                              style={{ fontSize: 10.5, padding: "2px 6px" }}
                              onClick={() =>
                                setDuckSettingsDraft({
                                  ...duckSettingsDraft,
                                  customTemplate: `${duckSettingsDraft.customTemplate}${
                                    duckSettingsDraft.customTemplate &&
                                    !duckSettingsDraft.customTemplate.endsWith("_")
                                      ? "_"
                                      : ""
                                  }${t.token}`,
                                })
                              }
                            >
                              {t.label}
                            </button>
                          ))}
                        </div>
                      </div>
                    )}

                    <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 8 }}>
                      {duckSettingsDraft.renameTemplate !== "index_title" ? (
                        <label style={{ display: "inline-flex", alignItems: "center", gap: 6, fontSize: 12, cursor: "pointer" }}>
                          <input
                            type="checkbox"
                            checked={duckSettingsDraft.prefixIndex}
                            onChange={(e) =>
                              setDuckSettingsDraft({ ...duckSettingsDraft, prefixIndex: e.target.checked })
                            }
                          />
                          多份文书自动加两位序号前缀（01_、02_）
                        </label>
                      ) : (
                        <span />
                      )}
                      <button
                        type="button"
                        className="btn-primary"
                        style={{ fontSize: 12 }}
                        disabled={duckBusy}
                        onClick={async () => {
                          setDuckBusy(true);
                          setDuckError(null);
                          try {
                            const updated = await api.dadaduckUpdateSettings(duckSettingsDraft);
                            setDuckSettingsDraft(updated);
                            onTriggerSeal("12368 归档设置已保存", updated.outputDir, "gold");
                          } catch (e) {
                            setDuckError(String(e));
                          } finally {
                            setDuckBusy(false);
                          }
                        }}
                      >
                        <Check size={13} /> 保存 12368 归档设置
                      </button>
                    </div>

                    <div className="font-mono-code" style={{ fontSize: 11, color: "var(--c-text-secondary)", background: "var(--c-bg-page)", padding: "6px 9px", borderRadius: 6, border: "1px solid var(--c-border-light)", wordBreak: "break-all" }}>
                      路径预览：{duckArchivePreview || buildFilenamePreview(duckSettingsDraft)}
                    </div>
                  </div>
                )}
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
                      min={1}
                      className="input-token"
                      placeholder="天数"
                      value={customAmount}
                      onChange={(e) => setCustomAmount(e.target.value)}
                    />
                  </div>
                  {customAmountError && (
                    <div style={{ fontSize: 11.5, color: "var(--c-danger)", display: "flex", alignItems: "center", gap: 5 }}>
                      <AlertTriangle size={12} /> {customAmountError}
                    </div>
                  )}
                  {deadlineRes && !customAmountError && (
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
                              try {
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
                              } catch (e) {
                                onTriggerSeal("写入排期节点失败", String(e), "oxblood");
                              }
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
                  <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                    <div style={{ fontWeight: 700, fontSize: 13.5, display: "flex", alignItems: "center", gap: 6 }}>
                      <Mail size={14} style={{ color: "var(--c-primary)" }} />
                      Maiia 邮件巡检 ({mailOnline ? "在线" : "离线/本地只读"})
                    </div>
                    <div style={{ display: "flex", gap: 6, alignItems: "center" }}>
                      <input
                        className="input-token"
                        style={{ width: 170, fontSize: 11.5, padding: "4px 8px" }}
                        placeholder="搜索主题/发件人/案号…"
                        value={mailQuery}
                        onChange={(e) => setMailQuery(e.target.value)}
                        onKeyDown={(e) => {
                          if (isImeComposing(e)) return;
                          if (e.key === "Enter") {
                            e.preventDefault();
                            void handleSearchMail();
                          }
                        }}
                      />
                      <button
                        type="button"
                        className="btn-secondary"
                        style={{ fontSize: 11.5 }}
                        disabled={loadingMail}
                        onClick={() => void handleSearchMail()}
                      >
                        <Search size={12} /> 搜索
                      </button>
                      <button
                        type="button"
                        className="btn-secondary"
                        style={{ fontSize: 11.5 }}
                        disabled={loadingMail}
                        onClick={() => {
                          setMailQuery("");
                          void loadMail();
                        }}
                      >
                        <RefreshCw size={12} /> {loadingMail ? "刷新中…" : "拉取近期往来邮件"}
                      </button>
                    </div>
                  </div>
                  {mailError && (
                    <div
                      style={{
                        padding: "7px 10px",
                        borderRadius: 7,
                        background: "var(--c-danger-light)",
                        color: "var(--c-danger)",
                        fontSize: 12,
                        display: "flex",
                        alignItems: "center",
                        gap: 6,
                      }}
                    >
                      <AlertTriangle size={13} /> <span>{mailError}</span>
                    </div>
                  )}
                  {mails.length === 0 ? (
                    <div style={{ fontSize: 12, color: "var(--c-text-secondary)" }}>暂无读取的本地 Maiia 邮件摘要</div>
                  ) : (
                    <div style={{ display: "flex", flexDirection: "column", gap: 4, maxHeight: 190, overflowY: "auto" }}>
                      {mails.slice(0, 12).map((m, i) => (
                        <button
                          key={`${m.folder_path || i}`}
                          type="button"
                          onClick={() => void handleReadMail(m.folder_path)}
                          style={{
                            textAlign: "left",
                            padding: "7px 9px",
                            border: 0,
                            borderBottom: "1px solid var(--c-border-light)",
                            borderRadius: 6,
                            background:
                              selectedMailDetail && selectedMailDetail.folder_path === m.folder_path
                                ? "var(--c-bg-selected)"
                                : "transparent",
                            cursor: m.folder_path ? "pointer" : "default",
                            fontSize: 12,
                          }}
                        >
                          <div style={{ fontWeight: 600, color: "var(--c-text-heading)" }}>{m.subject || "(无主题)"}</div>
                          <div style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>
                            {m.sender} · {m.date} {m.case_tag ? `· [${m.case_tag}]` : ""}
                          </div>
                          {m.snippet && (
                            <div style={{ fontSize: 11, color: "var(--c-text-muted)", marginTop: 2, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                              {m.snippet}
                            </div>
                          )}
                        </button>
                      ))}
                    </div>
                  )}
                  {(readingMail || selectedMailDetail) && (
                    <div
                      style={{
                        marginTop: 4,
                        padding: 10,
                        borderRadius: 8,
                        background: "var(--c-bg-card)",
                        border: "1px solid var(--c-border)",
                        display: "flex",
                        flexDirection: "column",
                        gap: 6,
                      }}
                    >
                      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                        <strong style={{ fontSize: 12.5 }}>
                          {readingMail
                            ? "正在读取邮件正文…"
                            : String(selectedMailDetail?.subject || "(无主题)")}
                        </strong>
                        <button
                          type="button"
                          className="btn-ghost"
                          style={{ padding: 2 }}
                          onClick={() => setSelectedMailDetail(null)}
                        >
                          <X size={13} />
                        </button>
                      </div>
                      {!readingMail && selectedMailDetail && (
                        <>
                          <div style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>
                            {String(selectedMailDetail.sender || "")} · {String(selectedMailDetail.date || "")}
                            {selectedMailDetail.case_tag ? ` · [${String(selectedMailDetail.case_tag)}]` : ""}
                          </div>
                          <pre
                            style={{
                              margin: 0,
                              whiteSpace: "pre-wrap",
                              wordBreak: "break-word",
                              fontSize: 12,
                              lineHeight: 1.55,
                              maxHeight: 180,
                              overflowY: "auto",
                              fontFamily: "inherit",
                            }}
                          >
                            {String(
                              selectedMailDetail.body ||
                                selectedMailDetail.text ||
                                selectedMailDetail.content ||
                                selectedMailDetail.snippet ||
                                JSON.stringify(selectedMailDetail, null, 2)
                            )}
                          </pre>
                        </>
                      )}
                    </div>
                  )}
                </div>
              </div>
            )}

            {/* Version & Auto-Update */}
            {tab === "update" && (
              <div style={{ display: "flex", flexDirection: "column", gap: 14 }}>
                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 8 }}>
                  <div>
                    <h3 style={{ margin: 0, fontSize: 15 }}>版本与自动更新</h3>
                    <div style={{ fontSize: 12, color: "var(--c-text-secondary)", marginTop: 2 }}>
                      从 GitHub Releases 自动检测、校验 SHA-256 并原子替换本机应用，无需再跨设备手动传包。
                    </div>
                  </div>
                  <button
                    type="button"
                    className="btn-secondary"
                    style={{ fontSize: 12 }}
                    disabled={upChecking || updateInstalling}
                    onClick={async () => {
                      setUpChecking(true);
                      setUpError(null);
                      try {
                        const res = onCheckUpdate
                          ? await onCheckUpdate()
                          : await api.appCheckUpdate();
                        if (res) {
                          setLocalUpdateStatus(res);
                          onUpdateStatusChange?.(res);
                        }
                      } catch (e) {
                        setUpError(String(e));
                      } finally {
                        setUpChecking(false);
                      }
                    }}
                  >
                    <RefreshCw size={13} className={upChecking ? "icon-spin" : undefined} />
                    {upChecking ? "检查中…" : "立即检查更新"}
                  </button>
                </div>

                {upError && (
                  <div
                    style={{
                      padding: "8px 12px",
                      borderRadius: 8,
                      border: "1px solid var(--c-danger)",
                      background: "var(--c-danger-light)",
                      color: "var(--c-danger)",
                      fontSize: 12,
                    }}
                  >
                    {upError}
                  </div>
                )}

                <div
                  className="ui-panel-subtle"
                  style={{ padding: "12px 14px", display: "grid", gridTemplateColumns: "repeat(auto-fit, minmax(180px, 1fr))", gap: 10, fontSize: 12 }}
                >
                  <div>
                    <div style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>当前版本</div>
                    <strong className="font-mono-code" style={{ fontSize: 14 }}>
                      v{localUpdateStatus?.currentVersion || APP_VERSION}
                    </strong>
                  </div>
                  <div>
                    <div style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>目标应用位置</div>
                    <div className="font-mono-code" style={{ fontSize: 11.5, wordBreak: "break-all" }}>
                      {localUpdateStatus?.targetPath || "开发运行模式"}
                    </div>
                  </div>
                  <div>
                    <div style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>上次检查</div>
                    <div className="font-mono-code" style={{ fontSize: 11.5 }}>
                      {localUpdateStatus?.lastCheckedAt || updaterCfg?.lastCheckedAt || "尚未检查"}
                    </div>
                  </div>
                </div>

                {localUpdateStatus?.hasUpdate ? (
                  <div
                    style={{
                      padding: 14,
                      borderRadius: 10,
                      border: "1.5px solid var(--c-primary)",
                      background: "color-mix(in srgb, var(--c-primary) 5%, var(--c-bg-card))",
                      display: "flex",
                      flexDirection: "column",
                      gap: 10,
                    }}
                  >
                    <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                      <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
                        <strong style={{ fontSize: 14, color: "var(--c-primary)" }}>
                          发现新版本：v{localUpdateStatus.latestVersion}
                        </strong>
                        {localUpdateStatus.assetSha256 && (
                          <span className="dl-chip" style={{ fontSize: 10.5 }}>
                            SHA-256 校验已就绪
                          </span>
                        )}
                      </div>
                      <span className="font-mono-code" style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>
                        {localUpdateStatus.assetName}
                        {localUpdateStatus.assetSize > 0
                          ? ` · ${(localUpdateStatus.assetSize / 1_048_576).toFixed(1)} MB`
                          : ""}
                      </span>
                    </div>

                    {localUpdateStatus.releaseNotes && (
                      <pre
                        style={{
                          margin: 0,
                          padding: "8px 10px",
                          borderRadius: 7,
                          background: "var(--c-bg-page)",
                          border: "1px solid var(--c-border-light)",
                          fontSize: 12,
                          lineHeight: 1.55,
                          maxHeight: 150,
                          overflowY: "auto",
                          whiteSpace: "pre-wrap",
                          fontFamily: "inherit",
                        }}
                      >
                        {localUpdateStatus.releaseNotes}
                      </pre>
                    )}

                    {updateInstalling && updateProgress && (
                      <div style={{ display: "flex", flexDirection: "column", gap: 5 }}>
                        <div style={{ display: "flex", justifyContent: "space-between", fontSize: 11.5 }}>
                          <span>{updateProgress.message}</span>
                          <span className="font-mono-code">{updateProgress.percent}%</span>
                        </div>
                        <div style={{ height: 6, borderRadius: 99, background: "var(--c-border-light)", overflow: "hidden" }}>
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
                    )}

                    <div style={{ display: "flex", gap: 8, flexWrap: "wrap" }}>
                      {localUpdateStatus.canAutoInstall && (
                        <button
                          type="button"
                          className="btn-primary"
                          style={{ fontSize: 12 }}
                          disabled={updateInstalling}
                          onClick={async () => {
                            setUpError(null);
                            if (onInstallUpdate) {
                              await onInstallUpdate();
                            } else {
                              try {
                                const res = await api.appInstallUpdate(true);
                                if (!res.willRelaunch) {
                                  onTriggerSeal(`已更新至 v${res.installedVersion}`, res.message, "gold");
                                }
                              } catch (e) {
                                setUpError(String(e));
                              }
                            }
                          }}
                        >
                          <DownloadCloud size={13} />
                          {updateInstalling ? "正在下载与安装…" : "一键下载更新并重启"}
                        </button>
                      )}
                      {localUpdateStatus.releaseUrl && (
                        <button
                          type="button"
                          className="btn-secondary"
                          style={{ fontSize: 12 }}
                          onClick={() =>
                            void api
                              .openLocalPath(localUpdateStatus.releaseUrl, false)
                              .catch((e) => setUpError(String(e)))
                          }
                        >
                          <ExternalLink size={13} /> 打开发布页下载
                        </button>
                      )}
                      <button
                        type="button"
                        className="btn-ghost"
                        style={{ fontSize: 12, marginLeft: "auto" }}
                        disabled={updateInstalling || upSaving}
                        onClick={async () => {
                          setUpSaving(true);
                          try {
                            const saved = await api.appSaveUpdateConfig({
                              skippedVersion: localUpdateStatus.latestVersion,
                            });
                            setUpdaterCfg(saved);
                            const next = { ...localUpdateStatus, skippedVersion: saved.skippedVersion };
                            setLocalUpdateStatus(next);
                            onUpdateStatusChange?.(next);
                          } finally {
                            setUpSaving(false);
                          }
                        }}
                      >
                        忽略 v{localUpdateStatus.latestVersion}
                      </button>
                    </div>
                  </div>
                ) : (
                  <div
                    className="ui-panel-subtle"
                    style={{ padding: "12px 14px", display: "flex", alignItems: "center", justifyContent: "space-between", gap: 10 }}
                  >
                    <span style={{ fontSize: 12.5 }}>
                      <CheckCircle2 size={14} style={{ color: "var(--c-success)", verticalAlign: "middle", marginRight: 6 }} />
                      {localUpdateStatus
                        ? `当前 v${localUpdateStatus.currentVersion} 已是最新正式版本（最新标签 v${localUpdateStatus.latestVersion}）。`
                        : "点击右上角「立即检查更新」可向 GitHub Releases 查询最新版本。"}
                    </span>
                    <button
                      type="button"
                      className="btn-ghost"
                      style={{ fontSize: 11.5 }}
                      onClick={() =>
                        void api
                          .openLocalPath("https://github.com/muxiaoxiii/casy/releases", false)
                          .catch((e) => setUpError(String(e)))
                      }
                    >
                      <ExternalLink size={12} /> Releases
                    </button>
                  </div>
                )}

                <div
                  style={{
                    padding: 12,
                    borderRadius: 10,
                    border: "1px solid var(--c-border-light)",
                    background: "var(--c-bg-page)",
                    display: "flex",
                    flexDirection: "column",
                    gap: 10,
                  }}
                >
                  <strong style={{ fontSize: 13 }}>更新策略与网络选项</strong>
                  <label style={{ display: "flex", alignItems: "center", gap: 8, fontSize: 12.5, cursor: "pointer" }}>
                    <input
                      type="checkbox"
                      checked={upAutoCheck}
                      onChange={async (e) => {
                        const checked = e.target.checked;
                        setUpAutoCheck(checked);
                        try {
                          const saved = await api.appSaveUpdateConfig({ autoCheck: checked });
                          setUpdaterCfg(saved);
                        } catch (err) {
                          setUpError(String(err));
                        }
                      }}
                    />
                    启动后及后台定时自动检查新版本（检测到仅徽标提示，点击后才下载安装）
                  </label>
                  <div style={{ display: "flex", flexDirection: "column", gap: 4 }}>
                    <label style={{ fontSize: 11.5, fontWeight: 600, color: "var(--c-text-secondary)" }}>
                      GitHub 下载加速前缀（可选）
                    </label>
                    <div style={{ display: "flex", gap: 8 }}>
                      <input
                        className="input-token font-mono-code"
                        style={{ flex: 1, fontSize: 12 }}
                        placeholder="留空则直连 github.com；例如 https://ghfast.top/"
                        value={upMirrorDraft}
                        onKeyDown={(e) => {
                          if (isImeComposing(e)) return;
                          if (e.key === "Escape") (e.currentTarget as HTMLInputElement).blur();
                        }}
                        onChange={(e) => setUpMirrorDraft(e.target.value)}
                      />
                      <button
                        type="button"
                        className="btn-secondary"
                        style={{ fontSize: 12 }}
                        disabled={upSaving}
                        onClick={async () => {
                          setUpSaving(true);
                          setUpError(null);
                          try {
                            const saved = await api.appSaveUpdateConfig({
                              mirrorPrefix: upMirrorDraft,
                              autoCheck: upAutoCheck,
                            });
                            setUpdaterCfg(saved);
                            setUpMirrorDraft(saved.mirrorPrefix);
                            onTriggerSeal("更新设置已保存", saved.mirrorPrefix || "直连 GitHub", "gold");
                          } catch (err) {
                            setUpError(String(err));
                          } finally {
                            setUpSaving(false);
                          }
                        }}
                      >
                        保存设置
                      </button>
                    </div>
                    <span style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>
                      若填写镜像前缀遇到超时或校验异常，下载器会自动回退至直连 GitHub 官方源。
                    </span>
                  </div>
                </div>
              </div>
            )}
          </div>
        </div>
      </div>
    </div>
  );
};
