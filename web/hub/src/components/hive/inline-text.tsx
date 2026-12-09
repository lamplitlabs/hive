"use client";

import { isCommand } from "@/lib/copy";
import { CommandChip } from "./copy";

// A line an agent wrote, with its `code` spans as code and its **bold**
// markers dropped: agents write Markdown, and raw backticks read as noise.
// Memory entries and work reports both show agent lines this way (TASK-176).
// A span that is a command is its own copy button, as in a Markdown body.
export function InlineText({ text }: { text: string }) {
  const parts = text.split(/(`[^`\n]+`)/g);
  return (
    <>
      {parts.map((p, i) => {
        if (!(p.length > 2 && p.startsWith("`") && p.endsWith("`"))) return p.replace(/\*\*([^*]+)\*\*/g, "$1");
        const code = p.slice(1, -1);
        if (isCommand(code)) return <CommandChip key={i} text={code} className="rounded-sm px-1 py-px text-xs" />;
        return (
          <code key={i} className="rounded-sm bg-muted px-1 py-px font-mono text-xs">
            {code}
          </code>
        );
      })}
    </>
  );
}
