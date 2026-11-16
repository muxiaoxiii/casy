import { runSessionOperation } from '../../stores/sessionOperations'
import { tauriCallSafe } from "../../core/tauriBridge";
import { htmlToMd } from "../markdown/mdBridge";
import { documentFromContent } from "./schema";
import type { RichTextDocument } from "../../core/services/docs";
export type DocumentExportFormat = "md" | "pdf" | "docx";
export async function exportDocument(input: {
  content: string;
  contentFormat: "markdown" | "html";
  title: string;
  format: DocumentExportFormat;
  document?: RichTextDocument | null;
  layout?: import('../../core/services/docs').DocumentLayout;
}): Promise<string | null> {
  const { save } = await import("@tauri-apps/plugin-dialog");
  const name =
    input.title.replace(/[\\/:*?"<>|]/g, "_").slice(0, 120) || "未命名文档";
  const outputPath = await save({
    title: "导出文档",
    defaultPath: `${name}.${input.format}`,
    filters: [
      {
        name: { md: "Markdown", pdf: "PDF", docx: "Word" }[input.format],
        extensions: [input.format],
      },
    ],
  });
  if (!outputPath) return null;
  return runSessionOperation(`导出 ${input.title || "未命名文档"}（${input.format.toUpperCase()}）`, async () => {
  const document = (input.document ||
    documentFromContent(
      input.content,
      input.contentFormat,
    )) as RichTextDocument;
  const markdown =
    input.contentFormat === "markdown"
      ? input.content
      : htmlToMd(input.content);
  let result = await tauriCallSafe("export_editor_document", {
    document,
    markdown,
    title: input.title,
    format: input.format,
    outputPath,
    ...(input.layout ? {layout:input.layout} : {}),
  });
  if (!result.ok && input.format==='docx' && /图片|DOCX 导出尚不支持|暂不支持节点/.test(result.error || '')) {
    // element-plus 在这个文件里是动态引入的（只在真正要弹框时才拉），
    // isUserDismissed 跟着一起动态引入，别把 composable 变成静态依赖。
    const {ElMessageBox}=await import('element-plus')
    const {isUserDismissed}=await import('../composables/useConfirmAction')
    try {
      await ElMessageBox.confirm(`标准 Word 导出未生成文件：${result.error}。可生成带标注的兼容副本：公式和脚注保留源码，图表保留代码，无法嵌入的图片保留来源标记。需要精确排版请取消并导出 PDF。`, 'Word 兼容副本', {confirmButtonText:'生成带标注的 Word',cancelButtonText:'取消',type:'warning'})
    } catch (error) {
      // 原来是 catch { return null }。返回 null 对调用方的含义是
      // "用户在保存对话框里取消了"（三个调用点都写的是 `if (path) 提示已保存`），
      // 于是确认框没能打开时也一样静默——用户选好了保存位置，然后什么都没有。
      // 用户取消仍然静默（提示文案让他自己去导 PDF）；框没打开必须抛出去。
      if (isUserDismissed(error)) return null
      throw new Error('Word 兼容副本的确认框未能打开，请重试')
    }
    result=await tauriCallSafe('export_editor_document',{document,markdown,title:input.title,format:'docx-annotated',outputPath})
  }
  if (!result.ok || !result.data) throw new Error(result.error || "导出失败");
  return result.data.outputPath;
  }, () => exportDocument(input));
}
