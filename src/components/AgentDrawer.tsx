import React, { useEffect, useMemo, useRef, useState } from "react";
import {
  AlertTriangle,
  AtSign,
  Bot,
  Brain,
  Check,
  ChevronDown,
  ChevronUp,
  Copy,
  FileDown,
  ListOrdered,
  Minimize2,
  Maximize2,
  Pencil,
  Plus,
  RotateCcw,
  Send,
  Settings,
  Slash,
  Sparkles,
  Square,
  Trash2,
  Wrench,
  X,
  Zap,
} from "lucide-react";
import { api, subscribeEvent } from "../lib/ipc";
import { isImeComposing, useOverlayEscape } from "../lib/keyboard";
import { useAnimatedPresence } from "../lib/motion";
import { isNodeClosed } from "../lib/nodeSemantics";
import type { ReportsOpenPreset } from "../views/TodayView";
import { ApprovalDiffCard } from "./agent/ApprovalDiffCard";
import { wrapPopoverIndex } from "./agent/copilotHelpers";
import { RichMarkdown } from "./agent/RichMarkdown";
import type { TaskCreatePreset } from "./TaskCreateModal";
import { CustomSelect } from "./ui/Primitives";
import type {
  AgentQueueItem,
  AgentSessionMeta,
  AiConfigStatus,
  ApprovalRequestEvent,
  DossierEntry,
  Matter,
  NodeItem,
  SessionMessage,
} from "../lib/types";

interface Props {
  open: boolean;
  expanded: boolean;
  onToggleExpand: () => void;
  onClose: () => void;
  activeMatterContext?: string | null;
  pendingPrompt?: { text: string; matterCode?: string } | null;
  onConsumePendingPrompt: () => void;
  onWorkbenchMutated: () => void;
  onOpenAiSettings?: () => void;
  matters?: Matter[];
  nodes?: NodeItem[];
  dossierEntries?: DossierEntry[];
  onOpenMatter?: (matterCode: string) => void;
  onInspectNode?: (nodeCode: string) => void;
  onOpenTaskCreate?: (preset?: TaskCreatePreset) => void;
  onOpenReports?: (preset: ReportsOpenPreset) => void;
}

interface AttachedRef {
  kind: "matter" | "node" | "doc";
  id: string;
  label: string;
  contextLine: string;
}

interface SlashSkill {
  cmd: string;
  title: string;
  desc: string;
}

const SLASH_SKILLS: SlashSkill[] = [
  { cmd: "/期限精算", title: "/期限精算", desc: "按法定节假日+邮路宽限期精算并校验顺延截止日" },
  { cmd: "/套用程序", title: "/套用程序", desc: "为当前案件预览并推荐全流程节点模板" },
  { cmd: "/拆解任务", title: "/拆解任务", desc: "打开多任务批量拆解弹窗（或粘贴文书直提节点）" },
  { cmd: "/待核对巡检", title: "/待核对巡检", desc: "全面排查 [待核对] 事项与 2027+ 年待校验绝限" },
  { cmd: "/生成晨晚报", title: "/生成晨晚报", desc: "提炼今日重点事项并生成工作汇报" },
];

interface LiveToolChip {
  toolCallId: string;
  toolName: string;
  args: string;
  status: "running" | "done" | "rejected";
  resultPreview?: string;
}

const QUICK_PROMPTS = [
  "盘点未来14天硬期限和待办清单",
  "检索当前案件卷宗里的检测报告与公证书",
  "查一下目前待人工核对的事项",
  "生成今日办案晨报并提炼今日最重要的3件事",
];

function hasUnfulfilledWritePromise(content: string): boolean {
  if (!content) return false;
  return (
    content.includes("确认卡片") ||
    content.includes("确认卡") ||
    content.includes("修改卡片") ||
    content.includes("点击批准") ||
    content.includes("拟写入") ||
    content.includes("拟修改") ||
    content.includes("拟更新") ||
    content.includes("拟调整") ||
    content.includes("修改方案如下") ||
    content.includes("变更如下") ||
    content.includes("更新如下") ||
    content.includes("请确认是否修改") ||
    content.includes("是否确认修改") ||
    content.includes("批量写入") ||
    content.includes("现在写入") ||
    content.includes("pepin_update_node") ||
    content.includes("pepin_add_node") ||
    content.includes("pepin_done_nodes") ||
    (content.includes("排期节点") && /\d{1,2}\/\d{1,2}|\d{4}-\d{2}-\d{2}/.test(content))
  );
}

export const AgentDrawer: React.FC<Props> = ({
  open,
  expanded,
  onToggleExpand,
  onClose,
  activeMatterContext,
  pendingPrompt,
  onConsumePendingPrompt,
  onWorkbenchMutated,
  onOpenAiSettings,
  matters = [],
  nodes = [],
  dossierEntries = [],
  onOpenMatter,
  onInspectNode,
  onOpenTaskCreate,
  onOpenReports,
}) => {
  const [sessions, setSessions] = useState<AgentSessionMeta[]>([]);
  const [activeSessionId, setActiveSessionId] = useState<string>("");
  const [messages, setMessages] = useState<SessionMessage[]>([]);
  const [model, setModel] = useState<string>("");
  const [aiStatus, setAiStatus] = useState<AiConfigStatus | null>(null);
  const [input, setInput] = useState<string>("");
  const [running, setRunning] = useState<boolean>(false);
  const [streamingText, setStreamingText] = useState<string>("");
  const [streamingReasoning, setStreamingReasoning] = useState<string>("");
  const [showLiveReasoning, setShowLiveReasoning] = useState<boolean>(true);
  const [expandedReasoningIds, setExpandedReasoningIds] = useState<Record<string, boolean>>({});
  const [queuedItems, setQueuedItems] = useState<AgentQueueItem[]>([]);
  const [liveTools, setLiveTools] = useState<LiveToolChip[]>([]);
  const [expandedToolIds, setExpandedToolIds] = useState<Record<string, boolean>>({});
  const [approvals, setApprovals] = useState<ApprovalRequestEvent[]>([]);
  const [resolvingApprovalIds, setResolvingApprovalIds] = useState<Record<string, boolean>>({});
  const [resolvingAllApprovals, setResolvingAllApprovals] = useState(false);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [confirmDeleteId, setConfirmDeleteId] = useState<string | null>(null);
  const [renamingSessionId, setRenamingSessionId] = useState<string | null>(null);
  const [renameDraft, setRenameDraft] = useState<string>("");
  const [copiedMsgId, setCopiedMsgId] = useState<string | null>(null);
  const [diagBanner, setDiagBanner] = useState<string | null>(null);
  const [exportingDiag, setExportingDiag] = useState(false);
  const [userScrolledUp, setUserScrolledUp] = useState(false);
  const [attachedRefs, setAttachedRefs] = useState<AttachedRef[]>([]);
  const [mentionOpen, setMentionOpen] = useState(false);
  const [mentionQuery, setMentionQuery] = useState("");
  const [mentionIndex, setMentionIndex] = useState(0);
  const [slashOpen, setSlashOpen] = useState(false);
  const [slashQuery, setSlashQuery] = useState("");
  const [slashIndex, setSlashIndex] = useState(0);
  const scrollRef = useRef<HTMLDivElement | null>(null);
  const approvalsAnchorRef = useRef<HTMLDivElement | null>(null);
  const textareaRef = useRef<HTMLTextAreaElement | null>(null);
  const stickToBottomRef = useRef(true);
  const activeSessionRef = useRef<string>("");
  const { shouldRender, state } = useAnimatedPresence(open, 200);

  useOverlayEscape(open && !mentionOpen && !slashOpen && !renamingSessionId, onClose);

  const matterCodeSet = useMemo(() => new Set(matters.map((m) => m.matterCode)), [matters]);
  const nodeCodeSet = useMemo(() => new Set(nodes.map((n) => n.nodeCode)), [nodes]);

  const mentionCandidates = useMemo(() => {
    const q = mentionQuery.trim().toLowerCase();
    const matterHits = matters
      .filter((m) => !q || `${m.matterCode} ${m.title} ${m.clientGroup}`.toLowerCase().includes(q))
      .slice(0, 6);
    const openFirst = [...nodes].sort((a, b) => Number(isNodeClosed(a.status)) - Number(isNodeClosed(b.status)));
    const nodeHits = openFirst
      .filter((n) => !q || `${n.nodeCode} ${n.matterCode} ${n.title}`.toLowerCase().includes(q))
      .slice(0, 6);
    const docHits = dossierEntries
      .filter((d) => !q || `${d.originalName} ${d.matterCode} ${d.evidenceNo}`.toLowerCase().includes(q))
      .slice(0, 6);
    return { matterHits, nodeHits, docHits };
  }, [mentionQuery, matters, nodes, dossierEntries]);

  const flatMentionRefs = useMemo<AttachedRef[]>(() => {
    const items: AttachedRef[] = [];
    for (const m of mentionCandidates.matterHits) {
      items.push({
        kind: "matter",
        id: m.matterCode,
        label: `案件 ${m.matterCode}`,
        contextLine: `案件 ${m.matterCode}（${m.title}，健康度：${m.healthStatus}）`,
      });
    }
    for (const n of mentionCandidates.nodeHits) {
      items.push({
        kind: "node",
        id: n.nodeCode,
        label: `节点 ${n.nodeCode}`,
        contextLine: `节点 ${n.nodeCode} [${n.matterCode}]：${n.title}（截止：${n.dueDate || "待定"}，状态：${n.status}）`,
      });
    }
    for (const d of mentionCandidates.docHits) {
      items.push({
        kind: "doc",
        id: String(d.id),
        label: `卷宗 ${d.originalName.slice(0, 14)}`,
        contextLine: `卷宗文件 #${d.id} [${d.matterCode || "未归案"}]：${d.originalName}（路径：${d.fullPath}）`,
      });
    }
    return items;
  }, [mentionCandidates]);

  const filteredSlashSkills = useMemo(() => {
    const q = slashQuery.trim().toLowerCase();
    if (!q) return SLASH_SKILLS;
    return SLASH_SKILLS.filter(
      (s) => s.cmd.toLowerCase().includes(q) || s.desc.toLowerCase().includes(q)
    );
  }, [slashQuery]);

  useEffect(() => {
    setMentionIndex(0);
  }, [mentionOpen, mentionQuery]);

  useEffect(() => {
    setSlashIndex(0);
  }, [slashOpen, slashQuery]);

  useEffect(() => {
    activeSessionRef.current = activeSessionId;
  }, [activeSessionId]);

  const resolveModelForStatus = (candidateModel: string | undefined, st: AiConfigStatus | null) => {
    const allowed = st?.availableModels ?? [];
    if (candidateModel) {
      if (allowed.length === 0 || allowed.includes(candidateModel)) {
        return candidateModel;
      }
      return st?.defaultModel || allowed[0] || candidateModel;
    }
    return st?.defaultModel || allowed[0] || "mimo-v2.6-pro";
  };

  const refreshSessionsAndLoad = async (preferId?: string, statusOverride?: AiConfigStatus | null) => {
    const effectiveStatus = statusOverride !== undefined ? statusOverride : aiStatus;
    const list = await api.agentListSessions();
    if (list.length === 0) {
      const initialModel = resolveModelForStatus(model || undefined, effectiveStatus);
      const created = await api.agentCreateSession("今日法务协作", initialModel);
      activeSessionRef.current = created.id;
      setSessions([created]);
      setActiveSessionId(created.id);
      setMessages([]);
      setApprovals([]);
      setQueuedItems([]);
      setModel(resolveModelForStatus(created.model, effectiveStatus));
      return created.id;
    }
    setSessions(list);
    const chosen = preferId && list.some((s) => s.id === preferId) ? preferId : list[0].id;
    activeSessionRef.current = chosen;
    setActiveSessionId(chosen);
    const [loaded, pending, queueList] = await Promise.all([
      api.agentLoadSession(chosen),
      api.agentListApprovals(chosen).catch(() => [] as ApprovalRequestEvent[]),
      api.agentManageQueue(chosen, "list").catch(() => [] as AgentQueueItem[]),
    ]);
    setMessages(loaded.messages);
    setApprovals(pending);
    setQueuedItems(queueList);
    setModel(resolveModelForStatus(loaded.meta.model, effectiveStatus));
    return chosen;
  };

  useEffect(() => {
    let cancelled = false;
    (async () => {
      try {
        const st = await api.aiGetConfigStatus().catch(() => null);
        if (cancelled) return;
        if (st) {
          setAiStatus(st);
          setModel((prev) => resolveModelForStatus(prev || undefined, st));
        }
        await refreshSessionsAndLoad(undefined, st);
      } catch (e) {
        if (!cancelled) {
          setErrorMsg(String(e));
        }
      }
    })();
    return () => {
      cancelled = true;
    };
  }, []);

  useEffect(() => {
    const unsubs: Array<Promise<() => void>> = [];
    unsubs.push(
      subscribeEvent<{ sessionId: string; delta: string }>("agent:delta", (p) => {
        if (p.sessionId === activeSessionRef.current) {
          setStreamingText((prev) => prev + p.delta);
        }
      })
    );
    unsubs.push(
      subscribeEvent<{ sessionId: string; delta: string }>("agent:reasoning_delta", (p) => {
        if (p.sessionId === activeSessionRef.current) {
          setStreamingReasoning((prev) => prev + p.delta);
        }
      })
    );
    unsubs.push(
      subscribeEvent<{ sessionId: string; items: AgentQueueItem[] }>("agent:queue_updated", (p) => {
        if (p.sessionId === activeSessionRef.current) {
          setQueuedItems(p.items ?? []);
        }
      })
    );
    unsubs.push(
      subscribeEvent<{ sessionId: string; message?: SessionMessage }>("agent:user_injected", async (p) => {
        if (p.sessionId === activeSessionRef.current) {
          setStreamingText("");
          setStreamingReasoning("");
          setLiveTools([]);
          setApprovals([]);
          const loaded = await api.agentLoadSession(p.sessionId);
          setMessages(loaded.messages);
        }
      })
    );
    unsubs.push(
      subscribeEvent<{ sessionId: string }>("agent:step_steered", async (p) => {
        if (p.sessionId === activeSessionRef.current) {
          setStreamingText("");
          setStreamingReasoning("");
          setLiveTools([]);
          setApprovals([]);
          const loaded = await api.agentLoadSession(p.sessionId);
          setMessages(loaded.messages);
        }
      })
    );
    unsubs.push(
      subscribeEvent<{ sessionId: string; toolCallId: string; toolName: string; args: unknown }>(
        "agent:tool_start",
        (p) => {
          if (p.sessionId === activeSessionRef.current) {
            setLiveTools((prev) => [
              ...prev,
              {
                toolCallId: p.toolCallId,
                toolName: p.toolName,
                args: JSON.stringify(p.args, null, 2),
                status: "running",
              },
            ]);
          }
        }
      )
    );
    unsubs.push(
      subscribeEvent<{
        sessionId: string;
        toolCallId: string;
        toolName: string;
        approved: boolean;
        resultPreview: string;
      }>("agent:tool_result", (p) => {
        if (p.sessionId === activeSessionRef.current) {
          setLiveTools((prev) => {
            const exists = prev.some((t) => t.toolCallId === p.toolCallId);
            if (!exists) {
              return [
                ...prev,
                {
                  toolCallId: p.toolCallId,
                  toolName: p.toolName,
                  args: "{}",
                  status: p.approved ? "done" : "rejected",
                  resultPreview: p.resultPreview,
                },
              ];
            }
            return prev.map((t) =>
              t.toolCallId === p.toolCallId
                ? { ...t, status: p.approved ? "done" : "rejected", resultPreview: p.resultPreview }
                : t
            );
          });
        }
      })
    );
    unsubs.push(
      subscribeEvent<ApprovalRequestEvent>("agent:approval_request", (p) => {
        if (p.sessionId === activeSessionRef.current) {
          stickToBottomRef.current = true;
          setApprovals((prev) =>
            prev.some((a) => a.approvalId === p.approvalId) ? prev : [...prev, p]
          );
          window.requestAnimationFrame(() => {
            approvalsAnchorRef.current?.scrollIntoView({ behavior: "smooth", block: "nearest" });
          });
        }
      })
    );
    unsubs.push(
      subscribeEvent<{ sessionId: string }>("agent:turn_committed", async (p) => {
        if (p.sessionId === activeSessionRef.current) {
          setStreamingText("");
          setStreamingReasoning("");
          const [loaded, pending] = await Promise.all([
            api.agentLoadSession(p.sessionId),
            api.agentListApprovals(p.sessionId).catch(() => [] as ApprovalRequestEvent[]),
          ]);
          setMessages(loaded.messages);
          setApprovals(pending);
        }
      })
    );
    unsubs.push(
      subscribeEvent<{ sessionId: string }>("agent:done", async (p) => {
        if (p.sessionId === activeSessionRef.current) {
          setRunning(false);
          setStreamingText("");
          setStreamingReasoning("");
          setLiveTools([]);
          setQueuedItems([]);
          const [loaded, pending, list] = await Promise.all([
            api.agentLoadSession(p.sessionId),
            api.agentListApprovals(p.sessionId).catch(() => [] as ApprovalRequestEvent[]),
            api.agentListSessions(),
          ]);
          setMessages(loaded.messages);
          setApprovals(pending);
          setSessions(list);
        }
      })
    );
    unsubs.push(
      subscribeEvent<{ sessionId: string; error: string }>("agent:error", async (p) => {
        if (p.sessionId === activeSessionRef.current) {
          setRunning(false);
          setStreamingText("");
          setStreamingReasoning("");
          setErrorMsg(p.error);
          const loaded = await api.agentLoadSession(p.sessionId);
          setMessages(loaded.messages);
        }
      })
    );
    unsubs.push(
      subscribeEvent<{ source: string }>("workbench:refresh", () => {
        onWorkbenchMutated();
      })
    );

    return () => {
      unsubs.forEach((u) => u.then((fn) => fn()));
    };
  }, []);

  useEffect(() => {
    const syncAiStatus = () => {
      api
        .aiGetConfigStatus()
        .then((st) => {
          setAiStatus(st);
          setModel((prev) => {
            if (st.availableModels.length > 0 && !st.availableModels.includes(prev)) {
              return st.defaultModel || st.availableModels[0];
            }
            return prev || st.defaultModel || "mimo-v2.6-pro";
          });
        })
        .catch(() => {});
    };
    if (open) {
      syncAiStatus();
      if (activeSessionRef.current) {
        api
          .agentListApprovals(activeSessionRef.current)
          .then(setApprovals)
          .catch(() => {});
      }
    }
    window.addEventListener("casy:ai-config-updated", syncAiStatus);
    return () => {
      window.removeEventListener("casy:ai-config-updated", syncAiStatus);
    };
  }, [open]);

  useEffect(() => {
    if (scrollRef.current && stickToBottomRef.current) {
      scrollRef.current.scrollTop = scrollRef.current.scrollHeight;
    }
  }, [messages, streamingText, streamingReasoning, liveTools, approvals, queuedItems]);

  const sendText = async (
    text: string,
    overrideMatter?: string,
    mode: "steer" | "queue" = "steer"
  ) => {
    const clean = text.trim();
    if (!clean) return;
    const refsPrefix =
      attachedRefs.length > 0
        ? `[引用上下文]\n${attachedRefs.map((r) => `- ${r.contextLine}`).join("\n")}\n\n`
        : "";
    const composed = `${refsPrefix}${clean}`;
    if (attachedRefs.length > 0) setAttachedRefs([]);
    setMentionOpen(false);
    setSlashOpen(false);
    setErrorMsg(null);
    let sid = activeSessionId;
    if (!sid) {
      sid = await refreshSessionsAndLoad();
    }
    const matterCtx = overrideMatter ?? activeMatterContext ?? undefined;
    if (running) {
      try {
        const items = await api.agentEnqueueMessage(sid, composed, mode, model, matterCtx);
        setQueuedItems(items);
      } catch (e) {
        setErrorMsg(String(e));
      }
      return;
    }

    const optimisticUser: SessionMessage = {
      id: `local-${Date.now()}`,
      timestamp: new Date().toISOString(),
      role: "user",
      content: composed,
      toolCalls: [],
    };
    setMessages((prev) => [...prev, optimisticUser]);
    setStreamingText("");
    setStreamingReasoning("");
    setLiveTools([]);
    setRunning(true);
    try {
      await api.agentSendMessage(sid, composed, model, matterCtx);
    } catch (e) {
      setRunning(false);
      setErrorMsg(String(e));
    }
  };

  const attachContextRef = (ref: AttachedRef) => {
    setAttachedRefs((prev) =>
      prev.some((x) => x.kind === ref.kind && x.id === ref.id) ? prev : [...prev, ref]
    );
    setInput((prev) => prev.replace(/@[^\s@]*$/, ""));
    setMentionOpen(false);
    setMentionQuery("");
    textareaRef.current?.focus();
  };

  const triggerSlashSkill = (skill: SlashSkill) => {
    setSlashOpen(false);
    setSlashQuery("");
    setInput("");
    if (skill.cmd === "/期限精算") {
      setInput("请使用法定顺延引擎精算期限（写明节假日与邮路依据）：");
      textareaRef.current?.focus();
      return;
    }
    if (skill.cmd === "/套用程序") {
      const target = activeMatterContext ? `案件 ${activeMatterContext}` : "当前主办案件";
      void sendText(`请查看程序模板库，为${target}预览并推荐可套用的程序剧本与节点日期。`);
      return;
    }
    if (skill.cmd === "/拆解任务") {
      if (onOpenTaskCreate) {
        onOpenTaskCreate({
          mode: "extract",
          matterCodes: activeMatterContext ? [activeMatterContext] : undefined,
        });
      } else {
        setInput("请将以下文书/邮件文本拆解为可落库的多条排期节点：\n");
        textareaRef.current?.focus();
      }
      return;
    }
    if (skill.cmd === "/待核对巡检") {
      void sendText("请全面巡检当前所有处于 [待核对] 状态及 2027 年后的日历期限节点，逐一列出核对建议。");
      return;
    }
    if (skill.cmd === "/生成晨晚报") {
      void sendText("生成今日办案晨报并提炼今日最重要的3件事");
    }
  };

  useEffect(() => {
    if (open && pendingPrompt && !running) {
      const p = pendingPrompt;
      onConsumePendingPrompt();
      sendText(p.text, p.matterCode);
    }
  }, [open, pendingPrompt, running]);

  const lastUserMessage = useMemo(() => {
    for (let i = messages.length - 1; i >= 0; i -= 1) {
      if (messages[i].role === "user" && messages[i].content.trim()) {
        return messages[i].content;
      }
    }
    return null;
  }, [messages]);

  const handleSelectSession = async (id: string) => {
    if (running) return;
    activeSessionRef.current = id;
    setActiveSessionId(id);
    setErrorMsg(null);
    setLiveTools([]);
    setStreamingText("");
    setStreamingReasoning("");
    setQueuedItems([]);
    setConfirmDeleteId(null);
    setRenamingSessionId(null);
    try {
      const [loaded, pending, queueList] = await Promise.all([
        api.agentLoadSession(id),
        api.agentListApprovals(id).catch(() => [] as ApprovalRequestEvent[]),
        api.agentManageQueue(id, "list").catch(() => [] as AgentQueueItem[]),
      ]);
      setMessages(loaded.messages);
      setApprovals(pending);
      setQueuedItems(queueList);
      setModel(resolveModelForStatus(loaded.meta.model, aiStatus));
    } catch (e) {
      setErrorMsg(`切换会话失败：${String(e)}`);
    }
  };

  const handleNewSession = async () => {
    if (running) return;
    setErrorMsg(null);
    try {
      const targetModel = resolveModelForStatus(model || undefined, aiStatus);
      const created = await api.agentCreateSession("新法务协作对话", targetModel);
      activeSessionRef.current = created.id;
      await refreshSessionsAndLoad(created.id);
      setApprovals([]);
      setQueuedItems([]);
      setStreamingReasoning("");
      setLiveTools([]);
    } catch (e) {
      setErrorMsg(`新建会话失败：${String(e)}`);
    }
  };

  const handleDeleteSession = async (id: string) => {
    if (running) return;
    setConfirmDeleteId(null);
    setErrorMsg(null);
    try {
      await api.agentDeleteSession(id);
      await refreshSessionsAndLoad();
    } catch (e) {
      setErrorMsg(`删除会话失败：${String(e)}`);
    }
  };

  const handleCompact = async () => {
    if (running || !activeSessionId) return;
    setErrorMsg(null);
    try {
      const compacted = await api.agentCompactSession(activeSessionId);
      setMessages(compacted.messages);
    } catch (e) {
      setErrorMsg(`压缩上下文失败：${String(e)}`);
    }
  };

  const startRenameSession = () => {
    if (running || !activeSessionId) return;
    const current = sessions.find((s) => s.id === activeSessionId);
    setRenamingSessionId(activeSessionId);
    setRenameDraft(current?.title ?? "");
  };

  const commitRenameSession = async () => {
    const sid = renamingSessionId;
    if (!sid) return;
    const trimmed = renameDraft.trim();
    if (!trimmed) {
      setRenamingSessionId(null);
      return;
    }
    setErrorMsg(null);
    try {
      const updated = await api.agentRenameSession(sid, trimmed);
      setSessions((prev) => prev.map((s) => (s.id === sid ? updated : s)));
      setRenamingSessionId(null);
    } catch (e) {
      setErrorMsg(`重命名会话失败：${String(e)}`);
    }
  };

  const handleApprovalDecision = async (approvalId: string, approved: boolean) => {
    if (resolvingApprovalIds[approvalId]) return;
    setErrorMsg(null);
    setResolvingApprovalIds((prev) => ({ ...prev, [approvalId]: true }));
    try {
      await api.agentResolveApproval(approvalId, approved);
      setApprovals((prev) => prev.filter((a) => a.approvalId !== approvalId));
    } catch (e) {
      setErrorMsg(`提交审批决定失败：${String(e)}`);
    } finally {
      setResolvingApprovalIds((prev) => {
        const next = { ...prev };
        delete next[approvalId];
        return next;
      });
    }
  };

  const handleResolveAllApprovals = async (approved: boolean) => {
    if (resolvingAllApprovals || approvals.length === 0) return;
    setErrorMsg(null);
    setResolvingAllApprovals(true);
    try {
      await api.agentResolveAllApprovals(activeSessionId || undefined, approved);
      setApprovals([]);
    } catch (e) {
      setErrorMsg(`批量审批失败：${String(e)}`);
    } finally {
      setResolvingAllApprovals(false);
    }
  };

  const handleCopyMessage = async (msgId: string, content: string) => {
    try {
      await navigator.clipboard.writeText(content);
      setCopiedMsgId(msgId);
      window.setTimeout(() => {
        setCopiedMsgId((cur) => (cur === msgId ? null : cur));
      }, 1500);
    } catch (e) {
      setErrorMsg(`复制回复失败：${String(e)}`);
    }
  };

  const handleRetryLastTurn = () => {
    if (running || !lastUserMessage) return;
    setErrorMsg(null);
    void sendText(lastUserMessage, undefined, "steer");
  };

  const handleExportDiagnostics = async () => {
    if (exportingDiag) return;
    setExportingDiag(true);
    setErrorMsg(null);
    try {
      const res = await api.agentExportDiagnostics();
      setDiagBanner(res.path);
    } catch (e) {
      setErrorMsg(`导出诊断包失败：${String(e)}`);
    } finally {
      setExportingDiag(false);
    }
  };

  if (!shouldRender) return null;

  return (
    <aside
      className="paper-grain-surface casy-drawer-panel"
      data-state={state}
      style={{
        width: expanded ? 620 : 420,
        maxWidth: "48vw",
        flexShrink: 0,
        borderLeft: "1px solid var(--c-border)",
        background: "var(--c-bg-page)",
        display: "flex",
        flexDirection: "column",
        height: "100%",
        position: "relative",
        transition: "width var(--motion-base) var(--ease-out), transform 220ms var(--ease-out-expo), opacity 180ms var(--ease-out)",
      }}
    >
      {/* Header */}
      <div
        style={{
          padding: "12px 14px",
          borderBottom: "1px solid var(--c-border)",
          background: "var(--c-bg-card)",
          display: "flex",
          justifyContent: "space-between",
          alignItems: "center",
          gap: 8,
        }}
      >
        <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
          <div
            style={{
              width: 28,
              height: 28,
              borderRadius: 8,
              background: "var(--c-primary-light)",
              color: "var(--c-primary)",
              display: "grid",
              placeItems: "center",
            }}
          >
            <Bot size={16} />
          </div>
          <div>
            <div style={{ fontSize: 13.5, fontWeight: 700, color: "var(--c-text-heading)" }}>
              Rust AI 副驾
            </div>
            <div style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>
              {aiStatus
                ? `${aiStatus.configured ? aiStatus.providerLabel : "未配置 AI 接口"} · 写入需确认`
                : "AI 接口 · 写入需确认"}
            </div>
          </div>
        </div>

        <div style={{ display: "flex", alignItems: "center", gap: 6 }}>
          <CustomSelect
            compact
            value={model}
            onChange={(v) => !running && setModel(v)}
            options={(
              aiStatus?.availableModels?.length
                ? aiStatus.availableModels.includes(model) || !model
                  ? aiStatus.availableModels
                  : [model, ...aiStatus.availableModels]
                : ["mimo-v2.6-pro", "mimo-v2.6-flash"]
            ).map((m) => ({
              value: m,
              label:
                m === "mimo-v2.6-pro"
                  ? "MiMo v2.6 Pro"
                  : m === "mimo-v2.6-flash"
                  ? "MiMo v2.6 Flash"
                  : m === aiStatus?.defaultModel
                  ? `${m} (主)`
                  : m === aiStatus?.fastModel
                  ? `${m} (快)`
                  : m,
            }))}
          />
          {onOpenAiSettings && (
            <button
              type="button"
              className="btn-secondary"
              style={{ padding: "4px 7px", fontSize: 11.5, display: "flex", alignItems: "center", gap: 4 }}
              onClick={onOpenAiSettings}
              title="配置 AI 模型、接口地址与 API Key"
            >
              <Settings size={12} /> 配置 AI
            </button>
          )}
          <button
            type="button"
            className="btn-secondary"
            style={{ padding: "4px 6px" }}
            onClick={onToggleExpand}
            title={expanded ? "还原宽度" : "加宽协作区"}
          >
            {expanded ? <Minimize2 size={13} /> : <Maximize2 size={13} />}
          </button>
          <button
            type="button"
            className="btn-secondary"
            style={{ padding: "4px 6px" }}
            onClick={onClose}
            title="收起 (⌘J)"
          >
            <X size={13} />
          </button>
        </div>
      </div>

      {/* Session Strip */}
      <div
        style={{
          padding: "8px 12px",
          borderBottom: "1px solid var(--c-border-light)",
          background: "var(--c-bg-sidebar)",
          display: "flex",
          alignItems: "center",
          gap: 6,
        }}
      >
        {renamingSessionId === activeSessionId ? (
          <div style={{ flex: 1, minWidth: 0, display: "flex", alignItems: "center", gap: 4 }}>
            <input
              autoFocus
              className="input-token"
              style={{ flex: 1, minWidth: 0, padding: "4px 8px", fontSize: 12 }}
              value={renameDraft}
              onChange={(e) => setRenameDraft(e.target.value)}
              onKeyDown={(e) => {
                if (isImeComposing(e)) return;
                if (e.key === "Enter") {
                  e.preventDefault();
                  void commitRenameSession();
                } else if (e.key === "Escape") {
                  e.preventDefault();
                  e.stopPropagation();
                  setRenamingSessionId(null);
                }
              }}
              placeholder="输入会话标题…"
            />
            <button
              type="button"
              className="btn-primary"
              style={{ padding: "4px 7px", fontSize: 11 }}
              onClick={() => void commitRenameSession()}
              title="保存会话标题"
            >
              <Check size={12} />
            </button>
            <button
              type="button"
              className="btn-ghost"
              style={{ padding: "4px 6px", fontSize: 11 }}
              onClick={() => setRenamingSessionId(null)}
              title="取消重命名"
            >
              <X size={12} />
            </button>
          </div>
        ) : (
          <>
            <div
              style={{ flex: 1, minWidth: 0 }}
              onDoubleClick={startRenameSession}
              title="双击或点击右侧铅笔按钮重命名当前会话"
            >
              <CustomSelect
                compact
                width="100%"
                value={activeSessionId}
                onChange={handleSelectSession}
                options={sessions.map((s) => ({ value: s.id, label: `${s.title} (${s.messageCount})` }))}
              />
            </div>
            <button
              type="button"
              className="btn-secondary"
              style={{ padding: "4px 7px", fontSize: 11.5 }}
              onClick={startRenameSession}
              disabled={running || !activeSessionId}
              title="重命名当前会话"
            >
              <Pencil size={12} />
            </button>
          </>
        )}
        <button
          type="button"
          className="btn-secondary"
          style={{ padding: "4px 8px", fontSize: 11.5 }}
          onClick={handleNewSession}
          disabled={running}
          title="新建 JSONL 对话"
        >
          <Plus size={13} />
        </button>
        <button
          type="button"
          className="btn-secondary"
          style={{ padding: "4px 8px", fontSize: 11.5 }}
          onClick={handleCompact}
          disabled={running || messages.length <= 6}
          title="压缩早期上下文"
        >
          压缩
        </button>
        <button
          type="button"
          className="btn-secondary"
          style={{ padding: "4px 7px", fontSize: 11.5, display: "inline-flex", alignItems: "center", gap: 3 }}
          onClick={() => void handleExportDiagnostics()}
          disabled={exportingDiag}
          title="导出 AI 会话与运行诊断包 (.zip，不含 API Key)"
        >
          <FileDown size={12} /> {exportingDiag ? "打包中" : "诊断"}
        </button>
        {sessions.length > 1 && (
          confirmDeleteId === activeSessionId ? (
            <div style={{ display: "inline-flex", gap: 4 }}>
              <button
                type="button"
                className="btn-primary"
                style={{ padding: "3px 7px", fontSize: 11, background: "var(--c-danger)" }}
                onClick={() => void handleDeleteSession(activeSessionId)}
                disabled={running}
              >
                确认删除
              </button>
              <button
                type="button"
                className="btn-ghost"
                style={{ padding: "3px 6px", fontSize: 11 }}
                onClick={() => setConfirmDeleteId(null)}
              >
                取消
              </button>
            </div>
          ) : (
            <button
              type="button"
              className="btn-secondary"
              style={{ padding: "4px 7px", color: "var(--c-danger)" }}
              onClick={() => setConfirmDeleteId(activeSessionId)}
              disabled={running}
              title="删除当前对话"
            >
              <Trash2 size={12} />
            </button>
          )
        )}
      </div>

      {diagBanner && (
        <div
          style={{
            padding: "6px 12px",
            background: "var(--c-success-light)",
            borderBottom: "1px solid var(--c-border-light)",
            display: "flex",
            alignItems: "center",
            justifyContent: "space-between",
            gap: 8,
            fontSize: 11.5,
          }}
        >
          <span style={{ color: "var(--c-success)", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
            已导出诊断包：{diagBanner}
          </span>
          <div style={{ display: "flex", gap: 4, flexShrink: 0 }}>
            <button
              type="button"
              className="btn-ghost"
              style={{ fontSize: 11, padding: "2px 6px" }}
              onClick={() => void api.openLocalPath(diagBanner, true)}
            >
              打开位置
            </button>
            <button
              type="button"
              className="btn-ghost"
              style={{ padding: "2px 4px" }}
              onClick={() => setDiagBanner(null)}
            >
              <X size={11} />
            </button>
          </div>
        </div>
      )}

      {/* Message Feed */}
      <div
        ref={scrollRef}
        onScroll={(e) => {
          const el = e.currentTarget;
          const nearBottom = el.scrollHeight - el.scrollTop - el.clientHeight < 72;
          stickToBottomRef.current = nearBottom;
          setUserScrolledUp(!nearBottom);
        }}
        style={{
          flex: 1,
          overflowY: "auto",
          padding: 14,
          display: "flex",
          flexDirection: "column",
          gap: 12,
        }}
      >
        {messages.length === 0 && !streamingText && (
          <div className="surface-card" style={{ padding: 14 }}>
            <div style={{ display: "flex", alignItems: "center", gap: 6, fontWeight: 600, fontSize: 13, color: "var(--c-primary)" }}>
              <Sparkles size={14} /> 可以这样差遣我
            </div>
            <p style={{ margin: "6px 0 10px", fontSize: 12.5, color: "var(--c-text-secondary)", lineHeight: 1.5 }}>
              我可以随时读取 Pepin 台账、核验法定顺延期限、检索 MynaLibrary OCR 与本地案卷；输入 <span className="kbd-cap">@</span> 引用案件/节点/卷宗，输入 <span className="kbd-cap">/</span> 唤起快捷技能；任何写库前均会弹卡由你拍板。
            </p>
            <div style={{ display: "flex", flexDirection: "column", gap: 6 }}>
              {QUICK_PROMPTS.map((qp) => (
                <button
                  key={qp}
                  type="button"
                  className="btn-secondary"
                  style={{ textAlign: "left", fontSize: 12, padding: "7px 10px" }}
                  onClick={() => sendText(qp)}
                >
                  {qp}
                </button>
              ))}
            </div>
          </div>
        )}

        {messages
          .filter((m) => m.role !== "tool")
          .map((m, idx, visibleList) => {
            const isUser = m.role === "user";
            const isSystem = m.role === "system";
            const isLastVisible = idx === visibleList.length - 1;
            const showRecoveryButton =
              !isUser &&
              !isSystem &&
              isLastVisible &&
              !running &&
              approvals.length === 0 &&
              (!m.toolCalls || m.toolCalls.length === 0) &&
              hasUnfulfilledWritePromise(m.content);
            return (
              <div
                key={m.id}
                style={{
                  alignSelf: isUser ? "flex-end" : "stretch",
                  maxWidth: isUser ? "88%" : "100%",
                }}
              >
                {isUser ? (
                  <div
                    style={{
                      background: "var(--c-primary)",
                      color: "var(--c-primary-contrast)",
                      padding: "9px 12px",
                      borderRadius: "12px 12px 2px 12px",
                      fontSize: 13,
                      lineHeight: 1.55,
                      whiteSpace: "pre-wrap",
                    }}
                  >
                    {m.content}
                  </div>
                ) : isSystem ? (
                  <div
                    style={{
                      background: "var(--c-bg-subtle)",
                      border: "1px dashed var(--c-border-strong)",
                      padding: "8px 10px",
                      borderRadius: 8,
                      fontSize: 12,
                      color: "var(--c-text-secondary)",
                    }}
                  >
                    {m.content}
                  </div>
                ) : (
                  <div className="surface-card" style={{ padding: "10px 12px", fontSize: 13, lineHeight: 1.6 }}>
                    {m.reasoningContent && m.reasoningContent.trim().length > 0 && (
                      <div
                        style={{
                          marginBottom: 8,
                          padding: "6px 8px",
                          borderRadius: 6,
                          background: "var(--c-bg-subtle)",
                          border: "1px solid var(--c-border-light)",
                          fontSize: 11.5,
                        }}
                      >
                        <div
                          style={{
                            display: "flex",
                            justifyContent: "space-between",
                            alignItems: "center",
                            cursor: "pointer",
                            color: "var(--c-text-secondary)",
                            fontWeight: 600,
                          }}
                          onClick={() =>
                            setExpandedReasoningIds((prev) => ({ ...prev, [m.id]: !prev[m.id] }))
                          }
                        >
                          <span style={{ display: "inline-flex", alignItems: "center", gap: 5 }}>
                            <Brain size={12} /> 思考过程
                          </span>
                          {expandedReasoningIds[m.id] ? <ChevronUp size={12} /> : <ChevronDown size={12} />}
                        </div>
                        {expandedReasoningIds[m.id] && (
                          <div style={{ marginTop: 5, whiteSpace: "pre-wrap", color: "var(--c-text-secondary)", fontSize: 11.5 }}>
                            {m.reasoningContent}
                          </div>
                        )}
                      </div>
                    )}
                    {m.toolCalls && m.toolCalls.length > 0 && (
                      <div style={{ display: "flex", flexDirection: "column", gap: 4, marginBottom: m.content ? 8 : 0 }}>
                        {m.toolCalls.map((tc) => {
                          const isExp = Boolean(expandedToolIds[tc.id]);
                          return (
                            <div
                              key={tc.id}
                              style={{
                                background: "var(--c-bg-subtle)",
                                borderRadius: 6,
                                padding: "5px 8px",
                                fontSize: 11.5,
                              }}
                            >
                              <div
                                style={{ display: "flex", alignItems: "center", justifyContent: "space-between", cursor: "pointer" }}
                                onClick={() =>
                                  setExpandedToolIds((prev) => ({ ...prev, [tc.id]: !prev[tc.id] }))
                                }
                              >
                                <span style={{ display: "flex", alignItems: "center", gap: 5, fontWeight: 600 }}>
                                  <Wrench size={11} /> {tc.name}
                                </span>
                                {isExp ? <ChevronUp size={12} /> : <ChevronDown size={12} />}
                              </div>
                              {isExp && (
                                <pre
                                  className="font-mono-code"
                                  style={{
                                    margin: "4px 0 0",
                                    fontSize: 11,
                                    whiteSpace: "pre-wrap",
                                    color: "var(--c-text-secondary)",
                                  }}
                                >
                                  {tc.arguments}
                                </pre>
                              )}
                            </div>
                          );
                        })}
                      </div>
                    )}
                    {m.content && (
                      <RichMarkdown
                        content={m.content}
                        matterCodes={matterCodeSet}
                        nodeCodes={nodeCodeSet}
                        onOpenMatter={onOpenMatter}
                        onInspectNode={onInspectNode}
                      />
                    )}
                    {m.interrupted && (
                      <div style={{ marginTop: 6, fontSize: 11, color: "var(--c-warning)", fontWeight: 600 }}>
                        ⚡ 已于此停顿并接收插队引导
                      </div>
                    )}
                    {(m.content.trim().length > 0 || (isLastVisible && (m.interrupted || Boolean(errorMsg)) && lastUserMessage)) && (
                      <div
                        style={{
                          marginTop: 7,
                          display: "flex",
                          justifyContent: "flex-end",
                          alignItems: "center",
                          gap: 6,
                        }}
                      >
                        {isLastVisible && (m.interrupted || Boolean(errorMsg)) && lastUserMessage && !running && (
                          <button
                            type="button"
                            className="btn-ghost"
                            style={{ fontSize: 11, padding: "2px 7px", color: "var(--c-warning)" }}
                            onClick={handleRetryLastTurn}
                            title="重新发送上一条提问"
                          >
                            <RotateCcw size={11} /> 重试
                          </button>
                        )}
                        {m.content.trim().length > 0 && (
                          <button
                            type="button"
                            className="btn-ghost"
                            style={{ fontSize: 11, padding: "2px 7px", color: copiedMsgId === m.id ? "var(--c-success)" : "var(--c-text-secondary)" }}
                            onClick={() => void handleCopyMessage(m.id, m.content)}
                            title="复制本条 Markdown 回复"
                          >
                            {copiedMsgId === m.id ? <Check size={11} /> : <Copy size={11} />}
                            {copiedMsgId === m.id ? "已复制" : "复制回复"}
                          </button>
                        )}
                      </div>
                    )}
                    {showRecoveryButton && (
                      <div
                        style={{
                          marginTop: 8,
                          paddingTop: 8,
                          borderTop: "1px dashed var(--c-border-light)",
                          display: "flex",
                          justifyContent: "space-between",
                          alignItems: "center",
                          gap: 8,
                          flexWrap: "wrap",
                        }}
                      >
                        <span style={{ fontSize: 11, color: "var(--c-warning)", fontWeight: 600 }}>
                          以上分析尚未触发写入确认卡片
                        </span>
                        <button
                          type="button"
                          className="btn-primary"
                          style={{ fontSize: 11.5, padding: "4px 10px" }}
                          onClick={() =>
                            void sendText(
                              "请直接根据以上内容立即调用对应写入工具（pepin_update_node / pepin_done_nodes / pepin_add_node / pepin_add_nodes_batch）弹出确认卡片，不要重复输出说明文字。",
                              undefined,
                              "steer"
                            )
                          }
                        >
                          <Zap size={12} /> 根据以上分析立即生成确认卡片
                        </button>
                      </div>
                    )}
                  </div>
                )}
              </div>
            );
          })}

        {/* Live Tool Trace Chips */}
        {liveTools.length > 0 && (
          <div style={{ display: "flex", flexDirection: "column", gap: 6 }}>
            {liveTools.map((lt) => (
              <div
                key={lt.toolCallId}
                className="surface-card"
                style={{ padding: "8px 10px", fontSize: 12, background: "var(--c-bg-subtle)" }}
              >
                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                  <span style={{ display: "flex", alignItems: "center", gap: 6, fontWeight: 600 }}>
                    <Wrench size={12} /> {lt.toolName}
                  </span>
                  <span style={{ fontSize: 11, color: lt.status === "rejected" ? "var(--c-danger)" : "var(--c-success)" }}>
                    {lt.status === "running" ? "执行中..." : lt.status === "rejected" ? "已拒绝" : "✓ 完成"}
                  </span>
                </div>
                {lt.resultPreview && (
                  <div className="font-mono-code" style={{ fontSize: 11, color: "var(--c-text-secondary)", marginTop: 4, maxHeight: 72, overflow: "hidden" }}>
                    {lt.resultPreview}
                  </div>
                )}
              </div>
            ))}
          </div>
        )}

        {/* Batch approval bar when multiple write cards are pending */}
        {approvals.length > 1 && (
          <div
            className="ui-card"
            style={{
              padding: "8px 10px",
              border: "1.5px solid var(--c-warning)",
              background: "var(--c-warning-light)",
              display: "flex",
              justifyContent: "space-between",
              alignItems: "center",
              gap: 8,
            }}
          >
            <span style={{ fontSize: 12, fontWeight: 700, color: "var(--c-warning)" }}>
              待确认写入共 {approvals.length} 项
            </span>
            <div style={{ display: "flex", gap: 6 }}>
              <button
                type="button"
                className="btn-primary"
                disabled={resolvingAllApprovals}
                style={{ fontSize: 11.5, padding: "4px 9px" }}
                onClick={() => void handleResolveAllApprovals(true)}
              >
                {resolvingAllApprovals ? "处理中..." : "✓ 一键批准全部"}
              </button>
              <button
                type="button"
                className="btn-secondary"
                disabled={resolvingAllApprovals}
                style={{ fontSize: 11.5, padding: "4px 9px", color: "var(--c-danger)" }}
                onClick={() => void handleResolveAllApprovals(false)}
              >
                全部拒绝
              </button>
            </div>
          </div>
        )}

        {/* Inline Approval Diff Cards */}
        {approvals.map((apr) => (
          <ApprovalDiffCard
            key={apr.approvalId}
            approval={apr}
            busy={Boolean(resolvingApprovalIds[apr.approvalId]) || resolvingAllApprovals}
            onApprove={() => void handleApprovalDecision(apr.approvalId, true)}
            onReject={() => void handleApprovalDecision(apr.approvalId, false)}
            onOpenMatter={onOpenMatter}
            onInspectNode={onInspectNode}
          />
        ))}
        <div ref={approvalsAnchorRef} />

        {/* Streaming Markdown */}
        {running && (
          <div className="surface-card" style={{ padding: "10px 12px", fontSize: 13, lineHeight: 1.6 }}>
            {streamingReasoning && (
              <div
                style={{
                  marginBottom: 8,
                  padding: "6px 8px",
                  borderRadius: 6,
                  background: "var(--c-bg-subtle)",
                  border: "1px solid var(--c-border-light)",
                  fontSize: 11.5,
                }}
              >
                <div
                  style={{
                    display: "flex",
                    justifyContent: "space-between",
                    alignItems: "center",
                    cursor: "pointer",
                    color: "var(--c-primary)",
                    fontWeight: 600,
                  }}
                  onClick={() => setShowLiveReasoning((v) => !v)}
                >
                  <span style={{ display: "inline-flex", alignItems: "center", gap: 5 }}>
                    <Brain size={12} /> 实时思考中...
                  </span>
                  {showLiveReasoning ? <ChevronUp size={12} /> : <ChevronDown size={12} />}
                </div>
                {showLiveReasoning && (
                  <div style={{ marginTop: 4, whiteSpace: "pre-wrap", color: "var(--c-text-secondary)", fontSize: 11.5 }}>
                    {streamingReasoning}
                  </div>
                )}
              </div>
            )}
            {streamingText ? (
              <RichMarkdown
                content={streamingText}
                matterCodes={matterCodeSet}
                nodeCodes={nodeCodeSet}
                onOpenMatter={onOpenMatter}
                onInspectNode={onInspectNode}
              />
            ) : !streamingReasoning ? (
              <span style={{ color: "var(--c-text-secondary)" }}>
                正在调用 {model || aiStatus?.defaultModel || "AI"} 思考与检索...
              </span>
            ) : null}
          </div>
        )}

        {errorMsg && (
          <div
            style={{
              background: "var(--c-danger-light)",
              color: "var(--c-danger)",
              borderRadius: 8,
              padding: "9px 11px",
              fontSize: 12.5,
              display: "flex",
              alignItems: "flex-start",
              justifyContent: "space-between",
              gap: 8,
            }}
          >
            <div style={{ display: "flex", alignItems: "flex-start", gap: 6 }}>
              <AlertTriangle size={14} style={{ flexShrink: 0, marginTop: 2 }} />
              <span>{errorMsg}</span>
            </div>
            <div style={{ display: "flex", alignItems: "center", gap: 4, flexShrink: 0 }}>
              {lastUserMessage && !running && (
                <button
                  type="button"
                  className="btn-secondary"
                  style={{ padding: "2px 8px", fontSize: 11, display: "inline-flex", alignItems: "center", gap: 3 }}
                  onClick={handleRetryLastTurn}
                  title="重新发送上一条提问"
                >
                  <RotateCcw size={11} /> 重试
                </button>
              )}
              {onOpenAiSettings && (
                <button
                  type="button"
                  className="btn-secondary"
                  style={{ padding: "2px 8px", fontSize: 11 }}
                  onClick={onOpenAiSettings}
                >
                  配置 AI
                </button>
              )}
            </div>
          </div>
        )}
      </div>

      {/* Scroll-to-bottom floating pill when user scrolled up */}
      {userScrolledUp && (
        <button
          type="button"
          className="pill-btn"
          style={{
            position: "absolute",
            right: 18,
            bottom: 112,
            zIndex: 5,
            boxShadow: "var(--c-shadow-card)",
          }}
          onClick={() => {
            stickToBottomRef.current = true;
            setUserScrolledUp(false);
            if (scrollRef.current) {
              scrollRef.current.scrollTo({ top: scrollRef.current.scrollHeight, behavior: "smooth" });
            }
          }}
        >
          ↓ 回到底部
        </button>
      )}

      {/* Input Area with @ Mentions, / Skills & Drag/Drop capture */}
      <div
        style={{
          position: "relative",
          padding: 12,
          borderTop: "1px solid var(--c-border)",
          background: "var(--c-bg-card)",
        }}
        onDragOver={(e) => e.preventDefault()}
        onDrop={(e) => {
          e.preventDefault();
          const dropped = e.dataTransfer.getData("text/plain");
          if (dropped) {
            setInput((prev) => (prev ? `${prev}\n${dropped}` : dropped));
          }
        }}
      >
        {/* @ Mention Context Picker Popover */}
        {mentionOpen && (
          <div
            className="ui-card"
            style={{
              position: "absolute",
              left: 12,
              right: 12,
              bottom: "calc(100% + 6px)",
              maxHeight: 270,
              overflowY: "auto",
              padding: 8,
              zIndex: 25,
              background: "var(--c-bg-elevated)",
              boxShadow: "var(--c-shadow-pop)",
              border: "1px solid var(--c-border-strong)",
              display: "flex",
              flexDirection: "column",
              gap: 6,
            }}
          >
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 6 }}>
              <span style={{ fontSize: 11, fontWeight: 700, color: "var(--c-primary)" }}>
                @ 引用案件 / 排期节点 / 案卷材料（↑↓选择 · Enter/Tab插入）
              </span>
              <input
                className="input-token"
                style={{ width: 150, padding: "2px 7px", fontSize: 11 }}
                placeholder="筛选编码或文件名…"
                value={mentionQuery}
                onChange={(e) => setMentionQuery(e.target.value)}
                onKeyDown={(e) => {
                  if (isImeComposing(e)) return;
                  if (e.key === "ArrowDown" || e.key === "ArrowUp") {
                    if (flatMentionRefs.length > 0) {
                      e.preventDefault();
                      setMentionIndex((prev) =>
                        wrapPopoverIndex(prev, e.key === "ArrowDown" ? 1 : -1, flatMentionRefs.length)
                      );
                    }
                  } else if ((e.key === "Enter" || e.key === "Tab") && flatMentionRefs.length > 0) {
                    e.preventDefault();
                    const picked = flatMentionRefs[Math.min(mentionIndex, flatMentionRefs.length - 1)];
                    if (picked) attachContextRef(picked);
                  } else if (e.key === "Escape") {
                    e.preventDefault();
                    e.stopPropagation();
                    setMentionOpen(false);
                    textareaRef.current?.focus();
                  }
                }}
              />
              <button
                type="button"
                className="btn-ghost"
                style={{ padding: 2 }}
                onClick={() => setMentionOpen(false)}
              >
                <X size={12} />
              </button>
            </div>
            {flatMentionRefs.length === 0 && (
              <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", padding: "4px 6px" }}>
                未找到匹配的案件、节点或案卷
              </div>
            )}
            {mentionCandidates.matterHits.length > 0 && (
              <div>
                <div style={{ fontSize: 10.5, fontWeight: 700, color: "var(--c-text-muted)", marginBottom: 3 }}>案件</div>
                <div style={{ display: "flex", flexDirection: "column", gap: 2 }}>
                  {mentionCandidates.matterHits.map((m, idx) => {
                    const flatIdx = idx;
                    const active = flatIdx === mentionIndex;
                    return (
                      <button
                        key={m.matterCode}
                        type="button"
                        className="btn-ghost"
                        style={{
                          justifyContent: "flex-start",
                          fontSize: 11.5,
                          padding: "3px 6px",
                          background: active ? "var(--c-bg-selected)" : undefined,
                        }}
                        onMouseEnter={() => setMentionIndex(flatIdx)}
                        onClick={() => attachContextRef(flatMentionRefs[flatIdx])}
                      >
                        <span className="font-mono-code" style={{ color: "var(--c-primary)", fontWeight: 700 }}>{m.matterCode}</span>
                        <span style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>{m.title}</span>
                      </button>
                    );
                  })}
                </div>
              </div>
            )}
            {mentionCandidates.nodeHits.length > 0 && (
              <div>
                <div style={{ fontSize: 10.5, fontWeight: 700, color: "var(--c-text-muted)", marginBottom: 3 }}>排期节点</div>
                <div style={{ display: "flex", flexDirection: "column", gap: 2 }}>
                  {mentionCandidates.nodeHits.map((n, idx) => {
                    const flatIdx = mentionCandidates.matterHits.length + idx;
                    const active = flatIdx === mentionIndex;
                    return (
                      <button
                        key={n.nodeCode}
                        type="button"
                        className="btn-ghost"
                        style={{
                          justifyContent: "flex-start",
                          fontSize: 11.5,
                          padding: "3px 6px",
                          background: active ? "var(--c-bg-selected)" : undefined,
                        }}
                        onMouseEnter={() => setMentionIndex(flatIdx)}
                        onClick={() => attachContextRef(flatMentionRefs[flatIdx])}
                      >
                        <span className="font-mono-code" style={{ color: "var(--c-primary)", fontWeight: 700 }}>{n.nodeCode}</span>
                        <span style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>{n.title}</span>
                      </button>
                    );
                  })}
                </div>
              </div>
            )}
            {mentionCandidates.docHits.length > 0 && (
              <div>
                <div style={{ fontSize: 10.5, fontWeight: 700, color: "var(--c-text-muted)", marginBottom: 3 }}>案卷材料</div>
                <div style={{ display: "flex", flexDirection: "column", gap: 2 }}>
                  {mentionCandidates.docHits.map((d, idx) => {
                    const flatIdx =
                      mentionCandidates.matterHits.length + mentionCandidates.nodeHits.length + idx;
                    const active = flatIdx === mentionIndex;
                    return (
                      <button
                        key={d.id}
                        type="button"
                        className="btn-ghost"
                        style={{
                          justifyContent: "flex-start",
                          fontSize: 11.5,
                          padding: "3px 6px",
                          background: active ? "var(--c-bg-selected)" : undefined,
                        }}
                        onMouseEnter={() => setMentionIndex(flatIdx)}
                        onClick={() => attachContextRef(flatMentionRefs[flatIdx])}
                      >
                        <span className="font-mono-code" style={{ color: "var(--c-text-secondary)" }}>#{d.id}</span>
                        <span style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>{d.originalName}</span>
                      </button>
                    );
                  })}
                </div>
              </div>
            )}
          </div>
        )}

        {/* / Deterministic Slash Skills Popover */}
        {slashOpen && (
          <div
            className="ui-card"
            style={{
              position: "absolute",
              left: 12,
              right: 12,
              bottom: "calc(100% + 6px)",
              padding: 8,
              zIndex: 25,
              background: "var(--c-bg-elevated)",
              boxShadow: "var(--c-shadow-pop)",
              border: "1px solid var(--c-border-strong)",
              display: "flex",
              flexDirection: "column",
              gap: 4,
            }}
          >
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", marginBottom: 2 }}>
              <span style={{ fontSize: 11, fontWeight: 700, color: "var(--c-primary)" }}>
                / 确定性快捷技能（↑↓选择 · Enter/Tab触发）
              </span>
              <button
                type="button"
                className="btn-ghost"
                style={{ padding: 2 }}
                onClick={() => setSlashOpen(false)}
              >
                <X size={12} />
              </button>
            </div>
            {filteredSlashSkills.map((sk, idx) => {
              const active = idx === slashIndex;
              return (
                <div key={sk.cmd} style={{ display: "flex", alignItems: "center", gap: 6 }}>
                  <button
                    type="button"
                    className="btn-ghost"
                    style={{
                      flex: 1,
                      justifyContent: "flex-start",
                      fontSize: 12,
                      padding: "5px 8px",
                      background: active ? "var(--c-bg-selected)" : undefined,
                    }}
                    onMouseEnter={() => setSlashIndex(idx)}
                    onClick={() => triggerSlashSkill(sk)}
                  >
                    <span className="font-mono-code" style={{ color: "var(--c-primary)", fontWeight: 700, minWidth: 88, textAlign: "left" }}>
                      {sk.title}
                    </span>
                    <span style={{ fontSize: 11.5, color: "var(--c-text-secondary)" }}>{sk.desc}</span>
                  </button>
                  {sk.cmd === "/生成晨晚报" && onOpenReports && (
                    <button
                      type="button"
                      className="btn-secondary"
                      style={{ fontSize: 10.5, padding: "3px 7px", flexShrink: 0 }}
                      onClick={() => {
                        setSlashOpen(false);
                        onOpenReports({ tab: "keepsake" });
                      }}
                    >
                      打开汇报页
                    </button>
                  )}
                </div>
              );
            })}
          </div>
        )}

        {/* Toolbar strip: active matter + @ + / + attached chips */}
        <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap", marginBottom: 6 }}>
          <button
            type="button"
            className={mentionOpen ? "pill-btn is-active" : "pill-btn"}
            style={{ fontSize: 11, padding: "2px 7px", display: "inline-flex", alignItems: "center", gap: 3 }}
            onClick={() => {
              setSlashOpen(false);
              setMentionQuery("");
              setMentionOpen((v) => !v);
            }}
            title="引用案件、节点或卷宗作为 AI 上下文"
          >
            <AtSign size={11} /> 引用上下文
          </button>
          <button
            type="button"
            className={slashOpen ? "pill-btn is-active" : "pill-btn"}
            style={{ fontSize: 11, padding: "2px 7px", display: "inline-flex", alignItems: "center", gap: 3 }}
            onClick={() => {
              setMentionOpen(false);
              setSlashQuery("");
              setSlashOpen((v) => !v);
            }}
            title="调用内置快捷技能 (/期限精算 /拆解任务 /待核对巡检 等)"
          >
            <Slash size={11} /> 技能
          </button>
          {activeMatterContext && (
            <span className="dl-chip" style={{ fontSize: 10.5, padding: "1px 6px" }}>
              当前焦点：{activeMatterContext}
            </span>
          )}
          {attachedRefs.map((r) => (
            <span
              key={`${r.kind}-${r.id}`}
              className="dl-chip dl-chip--r2"
              style={{ fontSize: 10.5, padding: "1px 6px", display: "inline-flex", alignItems: "center", gap: 4 }}
            >
              <span>📌 {r.label}</span>
              <button
                type="button"
                style={{ border: 0, background: "transparent", cursor: "pointer", padding: 0, color: "inherit" }}
                onClick={() =>
                  setAttachedRefs((prev) => prev.filter((x) => !(x.kind === r.kind && x.id === r.id)))
                }
              >
                <X size={10} />
              </button>
            </span>
          ))}
        </div>
        {queuedItems.length > 0 && (
          <div style={{ display: "flex", flexDirection: "column", gap: 4, marginBottom: 8 }}>
            {queuedItems.map((qi) => (
              <div
                key={qi.id}
                style={{
                  display: "flex",
                  alignItems: "center",
                  justifyContent: "space-between",
                  gap: 6,
                  padding: "4px 8px",
                  borderRadius: 7,
                  background: "var(--c-bg-subtle)",
                  border: "1px solid var(--c-border-light)",
                  fontSize: 11.5,
                }}
              >
                <span style={{ display: "flex", alignItems: "center", gap: 5, minWidth: 0, flex: 1 }}>
                  <span
                    className="dl-chip"
                    style={{
                      fontSize: 10,
                      padding: "0 5px",
                      color: qi.mode === "steer" ? "var(--c-warning)" : "var(--c-primary)",
                    }}
                  >
                    {qi.mode === "steer" ? "⚡ 插队" : "📥 排队"}
                  </span>
                  <span style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                    {qi.text}
                  </span>
                </span>
                <div style={{ display: "flex", alignItems: "center", gap: 4, flexShrink: 0 }}>
                  {qi.mode !== "steer" && (
                    <button
                      type="button"
                      className="btn-ghost"
                      style={{ fontSize: 10.5, padding: "1px 5px", color: "var(--c-warning)" }}
                      onClick={() => {
                        if (activeSessionId) {
                          void api
                            .agentManageQueue(activeSessionId, "promote_to_steer", qi.id)
                            .then(setQueuedItems)
                            .catch((err) => setErrorMsg(`队列插队失败：${String(err)}`));
                        }
                      }}
                      title="立即中断当前步骤优先执行"
                    >
                      ⚡ 立即插队
                    </button>
                  )}
                  <button
                    type="button"
                    className="btn-ghost"
                    style={{ fontSize: 10.5, padding: "1px 4px", color: "var(--c-danger)" }}
                    onClick={() => {
                      if (activeSessionId) {
                        void api
                          .agentManageQueue(activeSessionId, "remove", qi.id)
                          .then(setQueuedItems)
                          .catch((err) => setErrorMsg(`撤回排队消息失败：${String(err)}`));
                      }
                    }}
                    title="撤回该消息"
                  >
                    <X size={11} />
                  </button>
                </div>
              </div>
            ))}
          </div>
        )}
        <textarea
          ref={textareaRef}
          className="input-token"
          rows={3}
          style={{ width: "100%", resize: "none", fontSize: 13 }}
          placeholder={
            running
              ? "运行中可继续输入：⌘+Enter 立即插队纠正，或点「排队」待本轮完成后执行..."
              : "输入问题，或键入 @ 引用案件/卷宗、/ 唤起技能（⌘+Enter 发送）..."
          }
          value={input}
          onChange={(e) => {
            const val = e.target.value;
            setInput(val);
            const atMatch = val.match(/(?:^|\s)@([^\s@]*)$/);
            if (atMatch) {
              setMentionQuery(atMatch[1]);
              setMentionOpen(true);
              setSlashOpen(false);
            } else if (mentionOpen && !val.includes("@")) {
              setMentionOpen(false);
            }
            if (val.startsWith("/")) {
              setSlashQuery(val);
              setSlashOpen(true);
              setMentionOpen(false);
            } else if (slashOpen && !val.startsWith("/")) {
              setSlashOpen(false);
            }
          }}
          onKeyDown={(e) => {
            if (isImeComposing(e)) return;
            if (e.key === "Escape" && (mentionOpen || slashOpen)) {
              e.preventDefault();
              e.stopPropagation();
              setMentionOpen(false);
              setSlashOpen(false);
              return;
            }
            if (mentionOpen && flatMentionRefs.length > 0 && !e.metaKey && !e.ctrlKey && !e.altKey) {
              if (e.key === "ArrowDown" || e.key === "ArrowUp") {
                e.preventDefault();
                setMentionIndex((prev) =>
                  wrapPopoverIndex(prev, e.key === "ArrowDown" ? 1 : -1, flatMentionRefs.length)
                );
                return;
              }
              if (e.key === "Tab" || (e.key === "Enter" && !e.shiftKey)) {
                e.preventDefault();
                const picked = flatMentionRefs[Math.min(mentionIndex, flatMentionRefs.length - 1)];
                if (picked) attachContextRef(picked);
                return;
              }
            }
            if (slashOpen && filteredSlashSkills.length > 0 && !e.metaKey && !e.ctrlKey && !e.altKey) {
              if (e.key === "ArrowDown" || e.key === "ArrowUp") {
                e.preventDefault();
                setSlashIndex((prev) =>
                  wrapPopoverIndex(prev, e.key === "ArrowDown" ? 1 : -1, filteredSlashSkills.length)
                );
                return;
              }
              if (e.key === "Tab" || (e.key === "Enter" && !e.shiftKey)) {
                e.preventDefault();
                const skill = filteredSlashSkills[Math.min(slashIndex, filteredSlashSkills.length - 1)];
                if (skill) triggerSlashSkill(skill);
                return;
              }
            }
            if ((e.metaKey || e.ctrlKey) && e.key === "Enter") {
              e.preventDefault();
              stickToBottomRef.current = true;
              setUserScrolledUp(false);
              const text = input;
              setInput("");
              void sendText(text, undefined, "steer");
            }
          }}
        />
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", marginTop: 8, gap: 6 }}>
          <span style={{ fontSize: 11, color: "var(--c-text-secondary)" }}>
            会话持久化至 ~/.casy-next/sessions
          </span>
          {running ? (
            <div style={{ display: "flex", alignItems: "center", gap: 6 }}>
              <button
                type="button"
                className="btn-secondary"
                disabled={!input.trim()}
                onClick={() => {
                  const text = input;
                  setInput("");
                  void sendText(text, undefined, "queue");
                }}
                style={{ fontSize: 12, padding: "5px 9px", display: "flex", alignItems: "center", gap: 4 }}
                title="等待当前轮次完成后自动发送"
              >
                <ListOrdered size={12} /> 排队
              </button>
              <button
                type="button"
                className="btn-primary"
                disabled={!input.trim()}
                onClick={() => {
                  const text = input;
                  setInput("");
                  void sendText(text, undefined, "steer");
                }}
                style={{ fontSize: 12, padding: "5px 9px", display: "flex", alignItems: "center", gap: 4 }}
                title="中断当前流式/审批步骤，立即插队调整方向"
              >
                <Zap size={12} /> 插队
              </button>
              <button
                type="button"
                className="btn-secondary"
                style={{ color: "var(--c-danger)", fontSize: 12, padding: "5px 9px", display: "flex", alignItems: "center", gap: 4 }}
                onClick={() => {
                  if (activeSessionId) {
                    void api
                      .agentCancelRun(activeSessionId)
                      .catch((err) => setErrorMsg(`停止运行失败：${String(err)}`));
                  }
                }}
              >
                <Square size={12} /> 停止
              </button>
            </div>
          ) : (
            <button
              type="button"
              className="btn-primary"
              disabled={!input.trim()}
              onClick={() => {
                const text = input;
                setInput("");
                void sendText(text, undefined, "steer");
              }}
              style={{ display: "flex", alignItems: "center", gap: 5 }}
            >
              <Send size={13} /> 发送
            </button>
          )}
        </div>
      </div>
    </aside>
  );
};
