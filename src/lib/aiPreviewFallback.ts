import type {
  DossierEvidenceAiInput,
  DossierEvidenceAiPreview,
  EventAiDraftInput,
  EventAiDraftPreview,
  JournalDraftAiInput,
  JournalDraftAiPreview,
  Matter,
  NodeItem,
  ProcessEvent,
  StageSummaryAiInput,
  StageSummaryAiPreview,
} from "./types.ts";
import { isNodeClosed } from "./nodeSemantics.ts";

function fileStem(filePath: string, existingName?: string): string {
  const base =
    (existingName && existingName.trim()) ||
    filePath.split(/[/\\]/).filter(Boolean).pop() ||
    "未命名文件";
  return base.replace(/\.[^.]+$/, "").trim() || base;
}

function containsAny(haystack: string, needles: string[]): boolean {
  return needles.some((n) => haystack.includes(n));
}

export function buildFallbackEvidencePreview(
  input: DossierEvidenceAiInput
): DossierEvidenceAiPreview {
  const stem = fileStem(input.filePath, input.existingName);
  const combined = `${stem} ${input.filePath} ${input.hint ?? ""}`.trim();

  let stageFolder = "03 证据材料";
  if (containsAny(combined, ["传票", "裁定", "判决", "决定书", "通知书", "受理", "送达"])) {
    stageFolder = "01 官方文书";
  } else if (containsAny(combined, ["起诉状", "答辩状", "代理词", "陈述意见", "上诉状", "申请书", "无效请求"])) {
    stageFolder = "02 代理文书";
  } else if (containsAny(combined, ["公证书", "公证", "取证", "购买记录", "发票", "收据"])) {
    stageFolder = "03 证据材料";
  } else if (containsAny(combined, ["检测", "鉴定", "实验", "比对", "测试", "谱图", "分析报告"])) {
    stageFolder = "04 检测与技术分析";
  } else if (containsAny(combined, ["合同", "协议", "委托", "授权", "报价"])) {
    stageFolder = "05 合同与委托手续";
  } else if (containsAny(combined, ["函", "邮件", "记录", "底稿", "纪要"])) {
    stageFolder = "06 往来函件与底稿";
  }

  let partyRole = "我方";
  if (containsAny(combined, ["被告", "被上诉人", "请求人", "对方"])) {
    partyRole = "对方";
  } else if (containsAny(combined, ["法院", "国知局", "合议组", "专利局", "仲裁", "裁判"])) {
    partyRole = "官方";
  } else if (containsAny(combined, ["公证", "鉴定", "检测中心", "第三方"])) {
    partyRole = "第三方";
  }

  let sourceLabel = "原件核对";
  if (containsAny(combined, ["公证", "公证书", "时间戳"])) {
    sourceLabel = "公证取证原件";
  } else if (containsAny(combined, ["复印件", "扫描件"])) {
    sourceLabel = "复印件（核对原件）";
  } else if (containsAny(combined, ["电子", "邮件", "网页", "微信", "截图"])) {
    sourceLabel = "电子数据 / 截屏";
  } else if (containsAny(combined, ["检测", "鉴定", "实验"])) {
    sourceLabel = "检测机构出具";
  } else if (stageFolder === "01 官方文书") {
    sourceLabel = "官方送达文书";
  }

  let evidenceContent = stem;
  let proofPurpose = `证明${input.matterCode ? ` ${input.matterCode} 案` : ""}相关事实及主张依据。`;

  if (containsAny(combined, ["公证", "公证书", "购买", "取证"])) {
    evidenceContent = `${stem}（含公证取证过程及封存实物/网页记录）`;
    proofPurpose = "证明被诉侵权产品的购买/取证过程合法真实，且产品技术特征或销售行为客观存在。";
  } else if (containsAny(combined, ["合同", "协议", "订单"])) {
    evidenceContent = `${stem}（双方签署文本及履行约定条款）`;
    proofPurpose = "证明双方合作/交易关系、权利义务约定及实际履行情况。";
  } else if (containsAny(combined, ["发票", "收据", "付款", "转账", "报价"])) {
    evidenceContent = `${stem}（交易票据及金额明细）`;
    proofPurpose = "证明相关交易金额、费用支出或损害赔偿/维权合理开支数额。";
  } else if (containsAny(combined, ["判决", "裁定", "决定书"])) {
    evidenceContent = `${stem}（生效/在先裁判或审查决定文书）`;
    proofPurpose = "证明在先程序事实、权利效力状态或相关法律认定依据。";
  } else if (containsAny(combined, ["检测", "鉴定", "比对", "测试"])) {
    evidenceContent = `${stem}（技术检测数据及对比分析结果）`;
    proofPurpose = "证明涉案产品或方法的技术特征及其与权利要求/对比文件的异同。";
  } else if (containsAny(combined, ["专利", "证书", "登记簿", "授权"])) {
    evidenceContent = `${stem}（权利权属及法律状态证明文件）`;
    proofPurpose = "证明我方享有合法有效的知识产权权利基础及权利要求保护范围。";
  } else if (containsAny(combined, ["邮件", "微信", "沟通", "函"])) {
    evidenceContent = `${stem}（往来沟通记录及时间线）`;
    proofPurpose = "证明各方沟通协商过程、意思表示及通知送达情况。";
  }

  if (input.hint && input.hint.trim()) {
    proofPurpose = `${proofPurpose}（补充要点：${input.hint.trim()}）`;
  }

  const abstractText = `${evidenceContent}；${proofPurpose}`;

  return {
    evidenceContent,
    proofPurpose,
    sourceLabel,
    stageFolder,
    partyRole,
    abstractText,
    aiUsed: false,
  };
}

export function buildFallbackStageSummaryPreview(
  input: StageSummaryAiInput & {
    matter?: Matter;
    openNodes?: NodeItem[];
    recentEvents?: ProcessEvent[];
  }
): StageSummaryAiPreview {
  const openNodes = (input.openNodes ?? [])
    .filter((n) => n.matterCode === input.matterCode && !isNodeClosed(n.status))
    .slice()
    .sort((a, b) => (a.dueDate || "9999-12-31").localeCompare(b.dueDate || "9999-12-31"));

  const recentEvents = (input.recentEvents ?? [])
    .filter((e) => e.matterCode === input.matterCode)
    .slice()
    .sort((a, b) => b.eventDate.localeCompare(a.eventDate));

  const latestEvent = recentEvents[0];
  const nextNode = openNodes[0];

  const parts: string[] = [];
  if (input.shortNote && input.shortNote.trim()) {
    parts.push(input.shortNote.trim().replace(/[。；;]+$/, ""));
  }
  if (latestEvent) {
    parts.push(`${latestEvent.eventDate.slice(5)} 已记录「${latestEvent.title}」`);
  }
  if (nextNode) {
    const dueLabel = nextNode.dueDate ? `${nextNode.dueDate.slice(5)} 截止` : nextNode.windowLabel || "待定";
    parts.push(`下一步：${nextNode.title}（${dueLabel}）`);
  } else if (input.matter?.healthStatus) {
    parts.push(`当前状态：${input.matter.healthStatus}`);
  }

  const stageSummary =
    parts.length > 0
      ? `${parts.join("；")}。`
      : input.currentStage?.trim() || input.matter?.stageSummary?.trim() || "案件推进中，暂无新增待办节点。";

  const suggestedNextStep = nextNode
    ? `${nextNode.title}${nextNode.dueDate ? `（${nextNode.dueDate}）` : ""}`
    : null;

  return {
    currentStage: input.currentStage?.trim() || input.matter?.stageSummary?.trim() || stageSummary,
    stageSummary,
    suggestedNextStep,
    referencedCount: openNodes.length + recentEvents.length,
    aiUsed: false,
  };
}

export function buildFallbackJournalDraftPreview(
  input: JournalDraftAiInput
): JournalDraftAiPreview {
  const dateLabel = input.date || new Date().toISOString().slice(0, 10);
  const completed = input.completedTitles.map((s) => s.trim()).filter(Boolean);
  const events = input.eventTitles.map((s) => s.trim()).filter(Boolean);
  const pending = input.pendingTitles.map((s) => s.trim()).filter(Boolean);
  const shortNote = input.shortNote?.trim() ?? "";

  const kindLabel =
    input.kind === "morning"
      ? "晨间计划"
      : input.kind === "weekly"
      ? "本周工作汇总"
      : "晚间工作小结";

  const title = `${dateLabel} ${kindLabel}`;
  const lines: string[] = [`### ${title}`];

  if (shortNote) {
    lines.push("", `**工作备注**：${shortNote}`);
  }
  if (completed.length > 0) {
    lines.push("", "**已完成事项**：");
    for (const item of completed.slice(0, 12)) {
      lines.push(`- ${item}`);
    }
  }
  if (events.length > 0) {
    lines.push("", "**新增过程记录**：");
    for (const ev of events.slice(0, 10)) {
      lines.push(`- ${ev}`);
    }
  }
  if (pending.length > 0) {
    lines.push("", input.kind === "morning" ? "**今日重点关注**：" : "**后续待办衔接**：");
    for (const p of pending.slice(0, 10)) {
      lines.push(`- ${p}`);
    }
  }
  if (completed.length === 0 && events.length === 0 && pending.length === 0 && !shortNote) {
    lines.push("", "- 今日暂无已登记节点或过程记录，可先添加核心关注事项。");
  }

  const highlights = [
    ...completed.slice(0, 3).map((t) => `完成：${t}`),
    ...events.slice(0, 3).map((t) => `记录：${t}`),
  ];
  const nextFocus = pending.slice(0, 4);

  return {
    title,
    draftMarkdown: lines.join("\n"),
    highlights,
    nextFocus,
    aiUsed: false,
  };
}

export function buildFallbackEventDraftPreview(
  input: EventAiDraftInput & { matterTitle?: string }
): EventAiDraftPreview {
  const raw = input.rawText.trim();
  const today = new Date().toISOString().slice(0, 10);
  const eventDate = input.eventDate?.trim() || today;
  const firstFile = input.filePaths?.[0]?.trim() ?? "";

  let category = "沟通记录";
  if (containsAny(raw, ["收到", "送达", "传票", "通知书", "裁定", "判决", "决定书"])) {
    category = "送达/官文";
  } else if (containsAny(raw, ["开庭", "口审", "听证", "庭审", "质证"])) {
    category = "庭审纪要";
  } else if (containsAny(raw, ["客户", "委托人", "法务", "确认", "指示"])) {
    category = "客户指示";
  } else if (containsAny(raw, ["提交", "递交", "寄出", "上传", "答辩状", "代理词"])) {
    category = "文书递交";
  } else if (containsAny(raw, ["公证", "取证", "检测", "鉴定", "封存"])) {
    category = "证据/鉴定";
  }

  const importance: "key" | "normal" =
    category === "送达/官文" ||
    category === "庭审纪要" ||
    containsAny(raw, ["绝限", "紧急", "撤诉", "和解", "驳回"])
      ? "key"
      : "normal";

  const firstLine = raw.split(/\r?\n/)[0]?.trim() || "";
  const title =
    firstLine.length > 34
      ? `${firstLine.slice(0, 32)}…`
      : firstLine || (firstFile ? `收到文书：${fileStem(firstFile)}` : "案件进展记录");

  const detailLines: string[] = [];
  if (raw) detailLines.push(`【事件记录】${raw}`);
  if (input.matterCode) {
    detailLines.push(
      `【所属案件】${input.matterCode}${input.matterTitle ? ` ${input.matterTitle}` : ""}`
    );
  }
  if (firstFile) {
    detailLines.push(`【关联文件】${firstFile.split(/[/\\]/).pop() ?? firstFile}`);
  }

  return {
    matterCode: input.matterCode,
    matterTitle: input.matterTitle ?? "",
    eventDate,
    category,
    importance,
    title,
    detail: detailLines.join("\n"),
    localFilePath: firstFile,
    aiUsed: false,
    suggestedTodoTitle: containsAny(raw, ["跟进", "回复", "提醒", "核实", "联系"])
      ? `跟进：${title}`
      : null,
    suggestedNodeTitle: containsAny(raw, ["答辩", "举证", "起诉", "上诉", "开庭", "口审", "听证"])
      ? `跟进：${title}`
      : null,
    suggestedDueDate: null,
  };
}
