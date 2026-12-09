"use client";

import { createContext, useContext } from "react";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { isCommand, readBlock } from "@/lib/copy";
import { diagramLabel, isDiagram } from "@/lib/diagram";
import { cn } from "@/lib/utils";
import { CodeCopy, CommandChip, CommandRows } from "./copy";

// The text of a hast node: the characters of a code block, whatever it nests.
type HastNode = { type?: string; value?: string; tagName?: string; properties?: { className?: unknown }; children?: HastNode[] };
function textOf(node: HastNode | undefined): string {
  if (!node) return "";
  if (node.type === "text") return node.value || "";
  return (node.children || []).map(textOf).join("");
}

// True inside a link or a heading: a command there stays plain code. A
// button inside a link is two things to click in one place, and a heading is
// a title, not a step.
const NoCopy = createContext(false);

// Code set inside a sentence. A command (lib/copy.ts isCommand) is its own
// copy button; a name, a path or a value is code as before. The code of a
// block comes through here too: it ends with a line break, and its block
// (`pre`, below) is what gets the buttons.
function InlineCode({ children, className }: { children?: React.ReactNode; className?: string }) {
  const off = useContext(NoCopy);
  const text = typeof children === "string" ? children : "";
  if (!off && !className && text && !text.includes("\n") && isCommand(text)) return <CommandChip text={text} />;
  return <code className={className}>{children}</code>;
}

const HEADINGS = ["h1", "h2", "h3", "h4", "h5", "h6"] as const;
const headings = Object.fromEntries(
  HEADINGS.map((Tag) => [
    Tag,
    ({ children }: { children?: React.ReactNode }) => (
      <Tag>
        <NoCopy.Provider value>{children}</NoCopy.Provider>
      </Tag>
    ),
  ]),
);

// A link: console pages open in the same tab; absolute links, and files the
// hub serves under /api/ (a job's before/after report), open in a new one.
function Anchor({ href, children }: { href?: string; children?: React.ReactNode }) {
  const away = /^https?:\/\//.test(href || "") || /^\/api\//.test(href || "");
  return (
    <a href={href} target={away ? "_blank" : undefined} rel={away ? "noreferrer noopener" : undefined}>
      <NoCopy.Provider value>{children}</NoCopy.Provider>
    </a>
  );
}

// A block of code. One drawn with box-drawing characters is a diagram; a
// block of commands is one row per command; anything else keeps its shape and
// gets a copy button in its corner.
function CodeBlock({ node, children }: { node?: unknown; children?: React.ReactNode }) {
  const code = ((node as HastNode | undefined)?.children || []).find((c) => c.tagName === "code");
  if (!code) return <pre>{children}</pre>;
  const classes = Array.isArray(code.properties?.className) ? code.properties.className.map(String) : [];
  const lang = classes.find((c) => c.startsWith("language-"))?.slice("language-".length) ?? "";
  const text = textOf(code);
  if (isDiagram(text, lang)) {
    return (
      <pre className="diagram" role="img" aria-label={diagramLabel(text)} tabIndex={0}>
        {children}
      </pre>
    );
  }
  const block = readBlock(text, lang);
  if (block.kind === "commands") return <CommandRows block={block} lang={lang} />;
  return (
    <CodeCopy text={block.copy}>
      <pre>{children}</pre>
    </CodeCopy>
  );
}

// One object for every body, made once: a part made anew on each render would
// be a new component to React, which would forget that a button just said
// "Copied" the next time the page polls.
const COMPONENTS = { a: Anchor, ...headings, code: InlineCode, pre: CodeBlock };

// Record bodies, briefs and chat messages are Markdown stored in SQL. Links
// to console pages open in the same tab; absolute links, and files the hub
// serves under /api/ (a job's before/after report), open in a new tab. Raw
// HTML is never rendered. A code block drawn with box-drawing characters is a
// diagram (lib/diagram.ts): its lines are closed up (.prose-hive pre.diagram)
// and a screen reader gets its words.
// Every command can be copied with one click (components/hive/copy.tsx): a
// block of commands is one row per command, each with its own button and
// Copy all above them; any other block has a copy button in its corner; a
// command inside a sentence is itself the button.
// A body shown in a box that scrolls gives `label`: the box then takes the
// keyboard's focus (arrows and Page Down scroll it) and names itself.
// `compact` is for a record shown inside a card: its headings stay smaller
// than the card's own title (TASK-176: 20 and 18 px headings under a 16 px
// card title).
export function Markdown({ source, className, label, compact }: { source: string; className?: string; label?: string; compact?: boolean }) {
  if (!source?.trim()) return <p className={cn("text-sm text-muted-foreground", className)}>No text yet.</p>;
  return (
    <div className={cn("prose-hive", compact && "prose-compact", className)} {...(label ? { tabIndex: 0, role: "group", "aria-label": label } : {})}>
      <ReactMarkdown remarkPlugins={[remarkGfm]} skipHtml components={COMPONENTS}>
        {source}
      </ReactMarkdown>
    </div>
  );
}
