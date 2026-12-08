"use client";

// The Work tools Hive knows how to start (lib/mcp-presets.ts, mode "work"),
// as cards with one click to add: the tool is saved as it is listed and
// Hive checks it at once, so the owner sees it answer. Shown on the Tools
// page in Work: in the place of the list while no Work tool is connected,
// and under it for the ones still missing.

import { useState } from "react";
import { Loader2Icon, PlusIcon } from "lucide-react";
import { Button } from "@/components/ui/button";
import { showApiError } from "@/components/hive/confirm";
import { SectionHeading } from "@/components/hive/section-heading";
import { UvNote, refreshMcp } from "@/components/connections/mcp-dialogs";
import { ToolMark } from "@/components/connections/tool-mark";
import { writes, type McpServer } from "@/lib/api";
import { EMPTY_MCP_FORM, mcpInput } from "@/lib/mcp";
import { formFromPreset, toolChoices, type McpPreset } from "@/lib/mcp-presets";

// The Work presets no connected tool covers yet; `taken` names every tool
// there is, whatever it is used in (a name is used once).
export function missingWorkPresets(taken: string[]): McpPreset[] {
  return toolChoices([], taken, "work").popular;
}

export function WorkPresets({ presets, heading, onAdded }: { presets: McpPreset[]; heading?: string; onAdded: (s: McpServer) => void }) {
  const [adding, setAdding] = useState("");
  if (!presets.length) return null;
  const add = async (p: McpPreset) => {
    setAdding(p.name);
    try {
      const r = await writes.addMcp(mcpInput({ ...EMPTY_MCP_FORM, ...formFromPreset(p) }));
      refreshMcp();
      // Saved: the check that starts it and lists what it offers comes next.
      onAdded(r.server);
    } catch (e) {
      showApiError(e, p.title + " wasn't added");
    } finally {
      setAdding("");
    }
  };
  return (
    <section aria-label={heading ?? "Tools for your files"} className="min-w-0" data-testid="work-presets">
      {heading ? (
        <SectionHeading as="h3" count={presets.length} note="One click adds it and checks that it starts.">
          {heading}
        </SectionHeading>
      ) : null}
      {/* auto-fill, so one card left keeps a card's width instead of the row's */}
      <div className="stagger grid min-w-0 grid-cols-[repeat(auto-fill,minmax(min(100%,18rem),1fr))] gap-3">
        {presets.map((p) => (
          <article key={p.name} className="flex min-w-0 flex-col gap-2.5 rounded-lg border border-dashed bg-card/60 p-4" aria-label={p.title} data-testid="work-preset">
            <div className="flex min-w-0 items-center gap-3">
              <ToolMark name={p.name} size={40} title={p.title} />
              <h3 className="min-w-0 flex-1 text-sm font-semibold leading-5 anywhere">{p.title}</h3>
              <Button size="sm" variant="outline" className="shrink-0" disabled={!!adding} onClick={() => void add(p)} aria-label={"Add " + p.title}>
                {adding === p.name ? <Loader2Icon className="animate-spin" /> : <PlusIcon />} Add
              </Button>
            </div>
            <p className="text-[13px] leading-5 text-muted-foreground anywhere">{p.about}</p>
            {p.docs ? (
              <a href={p.docs} target="_blank" rel="noreferrer" className="mt-auto self-start text-xs text-link underline-offset-4 hover:underline">
                About this tool
              </a>
            ) : null}
          </article>
        ))}
      </div>
      <UvNote className="mt-3" />
    </section>
  );
}
