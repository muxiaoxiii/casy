import React, { useMemo, useState } from "react";
import { Check, Copy } from "lucide-react";
import {
  parseMarkdownBlocks,
  tokenizeInlineSegments,
} from "../../lib/richMarkdownCore";

interface Props {
  content: string;
  matterCodes?: Iterable<string>;
  nodeCodes?: Iterable<string>;
  onOpenMatter?: (matterCode: string) => void;
  onInspectNode?: (nodeCode: string) => void;
}

const CodeFenceBlock: React.FC<{ lang: string; code: string }> = ({ lang, code }) => {
  const [copied, setCopied] = useState(false);

  const handleCopy = async () => {
    try {
      await navigator.clipboard.writeText(code);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1500);
    } catch {
      // ignore clipboard errors
    }
  };

  return (
    <div
      style={{
        margin: "7px 0",
        borderRadius: 8,
        border: "1px solid var(--c-border-light)",
        background: "var(--c-bg-subtle)",
        overflow: "hidden",
      }}
    >
      <div
        style={{
          display: "flex",
          justifyContent: "space-between",
          alignItems: "center",
          padding: "4px 9px",
          borderBottom: "1px solid var(--c-border-light)",
          fontSize: 10.5,
          color: "var(--c-text-secondary)",
        }}
      >
        <span className="font-mono-code">{lang || "text"}</span>
        <button
          type="button"
          className="btn-ghost"
          style={{ fontSize: 10.5, padding: "1px 5px" }}
          onClick={() => void handleCopy()}
        >
          {copied ? (
            <>
              <Check size={10} style={{ color: "var(--c-success)" }} /> 已复制
            </>
          ) : (
            <>
              <Copy size={10} /> 复制
            </>
          )}
        </button>
      </div>
      <pre
        className="font-mono-code"
        style={{
          margin: 0,
          padding: "8px 10px",
          fontSize: 11.5,
          lineHeight: 1.5,
          whiteSpace: "pre-wrap",
          overflowX: "auto",
        }}
      >
        {code}
      </pre>
    </div>
  );
};

export const RichMarkdown: React.FC<Props> = ({
  content,
  matterCodes,
  nodeCodes,
  onOpenMatter,
  onInspectNode,
}) => {
  const matterSet = useMemo(() => new Set(matterCodes ?? []), [matterCodes]);
  const nodeSet = useMemo(() => new Set(nodeCodes ?? []), [nodeCodes]);
  const blocks = useMemo(() => parseMarkdownBlocks(content), [content]);

  const renderInline = (line: string) => {
    const segs = tokenizeInlineSegments(line, matterSet, nodeSet);
    return segs.map((seg, idx) => {
      if (seg.kind === "bold") return <strong key={idx}>{seg.text}</strong>;
      if (seg.kind === "code") {
        return (
          <code
            key={idx}
            className="font-mono-code"
            style={{
              background: "var(--c-bg-subtle)",
              padding: "1px 5px",
              borderRadius: 4,
              fontSize: "0.9em",
            }}
          >
            {seg.text}
          </code>
        );
      }
      if (seg.kind === "link") {
        return (
          <a
            key={idx}
            href={seg.href}
            target="_blank"
            rel="noopener noreferrer"
            style={{ color: "var(--c-primary)", textDecoration: "underline" }}
          >
            {seg.label}
          </a>
        );
      }
      if (seg.kind === "matter") {
        return (
          <button
            key={idx}
            type="button"
            className="dl-chip dl-chip--r2 font-mono-code"
            style={{
              fontSize: "0.86em",
              padding: "0 5px",
              margin: "0 2px",
              cursor: onOpenMatter ? "pointer" : "default",
              border: 0,
            }}
            onClick={() => onOpenMatter?.(seg.code)}
            title={`打开案件 ${seg.code}`}
          >
            {seg.code}
          </button>
        );
      }
      if (seg.kind === "node") {
        return (
          <button
            key={idx}
            type="button"
            className="dl-chip dl-chip--r3 font-mono-code"
            style={{
              fontSize: "0.86em",
              padding: "0 5px",
              margin: "0 2px",
              cursor: onInspectNode ? "pointer" : "default",
              border: 0,
            }}
            onClick={() => onInspectNode?.(seg.code)}
            title={`展开节点 ${seg.code}`}
          >
            {seg.code}
          </button>
        );
      }
      return <React.Fragment key={idx}>{seg.text}</React.Fragment>;
    });
  };

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 4 }}>
      {blocks.map((b, idx) => {
        if (b.kind === "spacer") return <div key={idx} style={{ height: 4 }} />;
        if (b.kind === "hr") {
          return <hr key={idx} style={{ border: 0, borderTop: "1px solid var(--c-border-light)", margin: "6px 0" }} />;
        }
        if (b.kind === "code") {
          return <CodeFenceBlock key={idx} lang={b.lang} code={b.code} />;
        }
        if (b.kind === "heading") {
          return (
            <div
              key={idx}
              style={{
                fontWeight: 700,
                fontSize: b.level === 1 ? 15.5 : b.level === 2 ? 14 : 13,
                color: b.level === 3 ? "var(--c-primary)" : "var(--c-text-heading)",
                marginTop: 6,
              }}
            >
              {renderInline(b.text)}
            </div>
          );
        }
        if (b.kind === "blockquote") {
          return (
            <div
              key={idx}
              style={{
                margin: "4px 0",
                padding: "5px 10px",
                borderLeft: "3px solid var(--c-primary)",
                background: "var(--c-bg-subtle)",
                borderRadius: "0 6px 6px 0",
                color: "var(--c-text-secondary)",
                fontSize: 12.5,
              }}
            >
              {b.lines.map((ln, li) => (
                <div key={li}>{renderInline(ln)}</div>
              ))}
            </div>
          );
        }
        if (b.kind === "table") {
          return (
            <div
              key={idx}
              style={{
                margin: "6px 0",
                overflowX: "auto",
                border: "1px solid var(--c-border-light)",
                borderRadius: 7,
                background: "var(--c-bg-card)",
              }}
            >
              <table style={{ width: "100%", borderCollapse: "collapse", fontSize: 12 }}>
                <thead>
                  <tr style={{ background: "var(--c-bg-subtle)", borderBottom: "1px solid var(--c-border)" }}>
                    {b.headers.map((h, hi) => (
                      <th key={hi} style={{ textAlign: "left", padding: "6px 8px", fontWeight: 700 }}>
                        {renderInline(h)}
                      </th>
                    ))}
                  </tr>
                </thead>
                <tbody>
                  {b.rows.map((row, ri) => (
                    <tr key={ri} style={{ borderBottom: ri < b.rows.length - 1 ? "1px solid var(--c-border-light)" : undefined }}>
                      {row.map((cell, ci) => (
                        <td key={ci} className="tabular-nums" style={{ padding: "5px 8px", verticalAlign: "top" }}>
                          {renderInline(cell)}
                        </td>
                      ))}
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          );
        }
        if (b.kind === "ul") {
          return (
            <div key={idx} style={{ display: "flex", flexDirection: "column", gap: 2 }}>
              {b.items.map((it, li) => (
                <div key={li} style={{ paddingLeft: 14, position: "relative" }}>
                  <span style={{ position: "absolute", left: 3, color: "var(--c-primary)" }}>•</span>
                  <span>{renderInline(it)}</span>
                </div>
              ))}
            </div>
          );
        }
        if (b.kind === "ol") {
          return (
            <div key={idx} style={{ display: "flex", flexDirection: "column", gap: 2 }}>
              {b.items.map((it, li) => (
                <div key={li} style={{ paddingLeft: 18, position: "relative" }}>
                  <span className="font-mono-code tabular-nums" style={{ position: "absolute", left: 0, fontSize: 11.5, color: "var(--c-primary)", fontWeight: 700 }}>
                    {it.num}.
                  </span>
                  <span>{renderInline(it.text)}</span>
                </div>
              ))}
            </div>
          );
        }
        return (
          <div key={idx} style={{ lineHeight: 1.6 }}>
            {b.lines.map((ln, li) => (
              <React.Fragment key={li}>
                {li > 0 && <br />}
                {renderInline(ln)}
              </React.Fragment>
            ))}
          </div>
        );
      })}
    </div>
  );
};
