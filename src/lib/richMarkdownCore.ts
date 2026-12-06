export type MdBlock =
  | { kind: "heading"; level: 1 | 2 | 3; text: string }
  | { kind: "code"; lang: string; code: string }
  | { kind: "blockquote"; lines: string[] }
  | { kind: "hr" }
  | { kind: "ul"; items: string[] }
  | { kind: "ol"; items: Array<{ num: string; text: string }> }
  | { kind: "table"; headers: string[]; rows: string[][] }
  | { kind: "paragraph"; lines: string[] }
  | { kind: "spacer" };

export type InlineSegment =
  | { kind: "text"; text: string }
  | { kind: "bold"; text: string }
  | { kind: "code"; text: string }
  | { kind: "link"; label: string; href: string }
  | { kind: "matter"; code: string }
  | { kind: "node"; code: string };

function isTableSeparatorRow(line: string): boolean {
  const t = line.trim();
  if (!t.includes("|") || !t.includes("-")) return false;
  const cells = t
    .replace(/^\|/, "")
    .replace(/\|$/, "")
    .split("|")
    .map((c) => c.trim());
  return cells.length >= 2 && cells.every((c) => /^:?-{2,}:?$/.test(c));
}

function splitTableCells(line: string): string[] {
  const t = line.trim().replace(/^\|/, "").replace(/\|$/, "");
  return t.split("|").map((c) => c.trim());
}

export function parseMarkdownBlocks(input: string): MdBlock[] {
  const lines = input.replace(/\r\n/g, "\n").split("\n");
  const blocks: MdBlock[] = [];
  let i = 0;

  while (i < lines.length) {
    const raw = lines[i];
    const trimmed = raw.trim();

    // Fenced code block
    if (trimmed.startsWith("```")) {
      const lang = trimmed.slice(3).trim();
      const codeLines: string[] = [];
      i++;
      while (i < lines.length && !lines[i].trim().startsWith("```")) {
        codeLines.push(lines[i]);
        i++;
      }
      if (i < lines.length && lines[i].trim().startsWith("```")) i++;
      blocks.push({ kind: "code", lang, code: codeLines.join("\n") });
      continue;
    }

    // Empty line
    if (trimmed === "") {
      if (blocks.length > 0 && blocks[blocks.length - 1].kind !== "spacer") {
        blocks.push({ kind: "spacer" });
      }
      i++;
      continue;
    }

    // Horizontal rule
    if (/^(-{3,}|\*{3,}|_{3,})$/.test(trimmed)) {
      blocks.push({ kind: "hr" });
      i++;
      continue;
    }

    // GFM Pipe Table
    if (trimmed.includes("|") && i + 1 < lines.length && isTableSeparatorRow(lines[i + 1])) {
      const headers = splitTableCells(trimmed);
      i += 2;
      const rows: string[][] = [];
      while (i < lines.length && lines[i].trim().includes("|") && !lines[i].trim().startsWith("```")) {
        const rowCells = splitTableCells(lines[i]);
        while (rowCells.length < headers.length) rowCells.push("");
        rows.push(rowCells.slice(0, headers.length));
        i++;
      }
      blocks.push({ kind: "table", headers, rows });
      continue;
    }

    // Headings
    if (trimmed.startsWith("### ")) {
      blocks.push({ kind: "heading", level: 3, text: trimmed.slice(4) });
      i++;
      continue;
    }
    if (trimmed.startsWith("## ")) {
      blocks.push({ kind: "heading", level: 2, text: trimmed.slice(3) });
      i++;
      continue;
    }
    if (trimmed.startsWith("# ")) {
      blocks.push({ kind: "heading", level: 1, text: trimmed.slice(2) });
      i++;
      continue;
    }

    // Blockquote
    if (trimmed.startsWith(">")) {
      const qLines: string[] = [];
      while (i < lines.length && lines[i].trim().startsWith(">")) {
        qLines.push(lines[i].trim().replace(/^>\s?/, ""));
        i++;
      }
      blocks.push({ kind: "blockquote", lines: qLines });
      continue;
    }

    // Unordered list
    if (/^[-*+]\s+/.test(trimmed)) {
      const items: string[] = [];
      while (i < lines.length && /^[-*+]\s+/.test(lines[i].trim())) {
        items.push(lines[i].trim().replace(/^[-*+]\s+/, ""));
        i++;
      }
      blocks.push({ kind: "ul", items });
      continue;
    }

    // Ordered list
    if (/^\d+\.\s+/.test(trimmed)) {
      const items: Array<{ num: string; text: string }> = [];
      while (i < lines.length && /^\d+\.\s+/.test(lines[i].trim())) {
        const m = lines[i].trim().match(/^(\d+)\.\s+(.*)$/);
        if (m) items.push({ num: m[1], text: m[2] });
        i++;
      }
      blocks.push({ kind: "ol", items });
      continue;
    }

    // Paragraph (gather contiguous normal lines)
    const pLines: string[] = [raw];
    i++;
    while (
      i < lines.length &&
      lines[i].trim() !== "" &&
      !lines[i].trim().startsWith("```") &&
      !lines[i].trim().startsWith("#") &&
      !lines[i].trim().startsWith(">") &&
      !/^[-*+]\s+/.test(lines[i].trim()) &&
      !/^\d+\.\s+/.test(lines[i].trim()) &&
      !(lines[i].trim().includes("|") && i + 1 < lines.length && isTableSeparatorRow(lines[i + 1]))
    ) {
      pLines.push(lines[i]);
      i++;
    }
    blocks.push({ kind: "paragraph", lines: pLines });
  }

  return blocks;
}

export function tokenizeInlineSegments(
  text: string,
  matterCodes: ReadonlySet<string>,
  nodeCodes: ReadonlySet<string>
): InlineSegment[] {
  const segments: InlineSegment[] = [];
  const markdownParts = text.split(/(\*\*[^*]+\*\*|`[^`]+`|\[[^\]]+\]\([^)]+\))/g);

  const pushTextWithEntities = (chunk: string) => {
    if (!chunk) return;
    if (matterCodes.size === 0 && nodeCodes.size === 0) {
      segments.push({ kind: "text", text: chunk });
      return;
    }
    // Match plausible Pepin matter/node tokens like P-123, L-2, P-404-01, C-01-W1
    const tokenRegex = /([A-Z]{1,4}-[A-Za-z0-9]{1,16}(?:-[A-Za-z0-9]{1,10})?)/g;
    let last = 0;
    let m: RegExpExecArray | null;
    while ((m = tokenRegex.exec(chunk)) !== null) {
      if (m.index > last) {
        segments.push({ kind: "text", text: chunk.slice(last, m.index) });
      }
      const tok = m[1];
      if (nodeCodes.has(tok)) {
        segments.push({ kind: "node", code: tok });
      } else if (matterCodes.has(tok)) {
        segments.push({ kind: "matter", code: tok });
      } else {
        segments.push({ kind: "text", text: tok });
      }
      last = m.index + tok.length;
    }
    if (last < chunk.length) {
      segments.push({ kind: "text", text: chunk.slice(last) });
    }
  };

  for (const part of markdownParts) {
    if (!part) continue;
    if (part.startsWith("**") && part.endsWith("**") && part.length > 4) {
      segments.push({ kind: "bold", text: part.slice(2, -2) });
    } else if (part.startsWith("`") && part.endsWith("`") && part.length > 2) {
      const inner = part.slice(1, -1);
      if (nodeCodes.has(inner)) {
        segments.push({ kind: "node", code: inner });
      } else if (matterCodes.has(inner)) {
        segments.push({ kind: "matter", code: inner });
      } else {
        segments.push({ kind: "code", text: inner });
      }
    } else if (part.startsWith("[") && part.includes("](") && part.endsWith(")")) {
      const match = part.match(/^\[([^\]]+)\]\(([^)]+)\)$/);
      if (match && /^https?:\/\//i.test(match[2].trim())) {
        segments.push({ kind: "link", label: match[1], href: match[2].trim() });
      } else {
        pushTextWithEntities(match ? match[1] : part);
      }
    } else {
      pushTextWithEntities(part);
    }
  }
  return segments;
}
