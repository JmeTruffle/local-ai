import { Check, Copy } from "lucide-react";
import { memo, useState, type ReactNode } from "react";
import ReactMarkdown, { type Components, type ExtraProps, type Options } from "react-markdown";
import rehypeHighlight from "rehype-highlight";
import remarkGfm from "remark-gfm";

import { cn } from "@/shared/lib/cn";

import { HIGHLIGHT_LANGUAGES } from "./highlightLanguages";

/**
 * Safe Markdown for model output (GFM: tables, lists, task lists, code).
 * Raw HTML is shown as text (no rehype-raw), nothing is executed, images are
 * never loaded and links open only after confirmation, outside the app.
 */

type Node = ExtraProps["node"];
type HastChild = { type: string; value?: string; children?: HastChild[] };

/** Plain text of a hast subtree (code for the copy button). */
function hastText(node: HastChild | undefined): string {
  if (!node) return "";
  if (node.type === "text") return node.value ?? "";
  return (node.children ?? []).map(hastText).join("");
}

function codeLanguage(node: Node): string | null {
  const code = node?.children[0];
  if (code?.type !== "element") return null;
  const classes = code.properties.className;
  const list = Array.isArray(classes) ? classes : [];
  const language = list.find((c): c is string => typeof c === "string" && c.startsWith("language-"));
  return language ? language.slice("language-".length) : null;
}

export function CopyButton({ text, label, className }: { text: string; label: string; className?: string }) {
  const [copied, setCopied] = useState(false);
  return (
    <button
      type="button"
      aria-label={copied ? "Скопировано" : label}
      title={copied ? "Скопировано" : label}
      onClick={() => {
        void navigator.clipboard.writeText(text).then(
          () => {
            setCopied(true);
            setTimeout(() => {
              setCopied(false);
            }, 1500);
          },
          () => {
            setCopied(false);
          },
        );
      }}
      className={cn(
        "flex size-7 items-center justify-center rounded-md text-muted-foreground outline-none hover:bg-muted hover:text-foreground",
        className,
      )}
    >
      {copied ? (
        <Check className="size-3.5" strokeWidth={1.75} aria-hidden />
      ) : (
        <Copy className="size-3.5" strokeWidth={1.75} aria-hidden />
      )}
    </button>
  );
}

function CodeBlock({ node, children }: { node: Node; children?: ReactNode }) {
  const language = codeLanguage(node);
  const text = hastText(node).replace(/\n$/, "");
  return (
    <div className="code-block my-3 overflow-hidden rounded-lg border bg-sidebar">
      <div className="flex h-8 items-center justify-between border-b pr-1 pl-3">
        <span className="font-mono text-meta text-muted-foreground">{language ?? "текст"}</span>
        <CopyButton text={text} label="Копировать код" />
      </div>
      <pre className="overflow-x-auto p-3 font-mono text-meta leading-relaxed select-text">{children}</pre>
    </div>
  );
}

export type OpenLink = (url: string) => void;

function makeComponents(onOpenLink: OpenLink): Components {
  return {
    pre: ({ node, children }) => <CodeBlock node={node}>{children}</CodeBlock>,
    a: ({ href, children }) =>
      href ? (
        <button
          type="button"
          title={href}
          onClick={() => {
            onOpenLink(href);
          }}
          className="text-accent underline underline-offset-2 outline-none hover:no-underline"
        >
          {children}
        </button>
      ) : (
        <span>{children}</span>
      ),
    // Remote images are never fetched.
    img: ({ alt }) => (
      <span className="text-muted-foreground">[Изображение{alt ? `: ${alt}` : ""} — не загружается]</span>
    ),
    table: ({ children }) => (
      <div className="my-3 overflow-x-auto">
        <table>{children}</table>
      </div>
    ),
  };
}

const remarkPlugins = [remarkGfm];
// Only fenced blocks with a language are highlighted: no guessing on every render.
const rehypePlugins: Options["rehypePlugins"] = [
  [rehypeHighlight, { detect: false, languages: HIGHLIGHT_LANGUAGES }],
];

function MarkdownImpl({ text, onOpenLink }: { text: string; onOpenLink: OpenLink }) {
  return (
    <div className="markdown select-text">
      <ReactMarkdown
        remarkPlugins={remarkPlugins}
        rehypePlugins={rehypePlugins}
        components={makeComponents(onOpenLink)}
      >
        {text}
      </ReactMarkdown>
    </div>
  );
}

/** Re-renders only when the text changes: old messages are not re-parsed while a reply streams. */
export const Markdown = memo(MarkdownImpl);
