"use client";

// The model and the reasoning effort a session runs on: the two pickers the
// new-session box and an open session's composer share. Out of chat.tsx so
// Work's new-session box (work-box.tsx) can use them too.

import { BrainIcon, CpuIcon } from "lucide-react";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { BrandLogo } from "@/components/hive/logo";
import type { HarnessModel } from "@/lib/api";
import { num } from "@/lib/format";
import { logoFor } from "@/lib/logos";
import { cn } from "@/lib/utils";

// ----- the model ------------------------------------------------------------

const PROVIDER_DEFAULT = "__default__";

// Models an agent can run on: ones that chat and call tools. The provider's
// own default stays first so a conversation that never chose keeps working
// after a sign-in to a different provider.
function agentModels(models: HarnessModel[]): HarnessModel[] {
  return models.filter((m) => m.chat !== false && m.tool_calls !== false);
}

function modelWords(m: HarnessModel): string {
  const bits = [
    m.vendor,
    m.premium
      ? m.premium === 1
        ? "1 premium request"
        : num(m.premium) + " premium requests"
      : "no premium requests",
    m.preview ? "preview" : "",
  ].filter(Boolean);
  return bits.join(" · ");
}

// The provider's mark before a model name: its brand logo when lib/logos
// knows the vendor, a plain chip icon when it does not.
function ModelLogo({
  vendor,
  className,
}: {
  vendor: string | null | undefined;
  className?: string;
}) {
  const id = logoFor(vendor);
  return id ? (
    <BrandLogo id={id} size={16} className={className} />
  ) : (
    <CpuIcon className={cn("size-4", className)} aria-hidden />
  );
}

export function ModelPicker({
  value,
  onChange,
  models,
  disabled,
  compact,
  label,
}: {
  value: string;
  onChange: (model: string) => void;
  models: HarnessModel[];
  disabled?: boolean;
  compact?: boolean;
  label: string;
}) {
  const rows = agentModels(models);
  const known = !value || rows.some((m) => m.id === value);
  const def = rows.find((m) => m.default);
  const picked = value ? rows.find((m) => m.id === value) : def;
  const current = value ? picked?.name || value : "Provider default";
  return (
    <Select
      value={value || PROVIDER_DEFAULT}
      onValueChange={(v) => onChange(v === PROVIDER_DEFAULT ? "" : v)}
      disabled={disabled}
    >
      <SelectTrigger
        size={compact ? "sm" : "default"}
        className={cn(compact ? "min-w-0 max-w-56 gap-1 px-2.5" : "w-60")}
        aria-label={label}
        title={label}
      >
        {/* The trigger shows the name alone; the items below carry a second
            line. The logo rides inside the value: Radix drops a className
            on SelectValue, so a value beside it would float to the middle
            of the trigger's justify-between row. */}
        <SelectValue placeholder="Model">
          <span className="flex min-w-0 items-center gap-2">
            <ModelLogo
              vendor={picked?.vendor}
              className="shrink-0 text-muted-foreground"
            />
            <span className="truncate">{current}</span>
          </span>
        </SelectValue>
      </SelectTrigger>
      <SelectContent
        position="popper"
        align={compact ? "end" : "start"}
        className="max-h-80 w-72"
      >
        <SelectItem value={PROVIDER_DEFAULT}>
          <span className="grid">
            <span>
              Provider default{def ? " · " + (def.name || def.id) : ""}
            </span>
            <span className="text-xs text-muted-foreground">
              Whatever the sign-in picks; changes with it.
            </span>
          </span>
        </SelectItem>
        {!known ? <SelectItem value={value}>{value}</SelectItem> : null}
        {rows.map((m) => (
          <SelectItem key={m.id} value={m.id}>
            <span className="flex min-w-0 items-start gap-2">
              <ModelLogo
                vendor={m.vendor}
                className="mt-0.5 text-muted-foreground"
              />
              <span className="grid min-w-0">
                <span className="flex items-center gap-1.5">
                  {m.name || m.id}
                  {m.default ? (
                    <span className="rounded-full bg-primary/10 px-1.5 text-xs font-medium text-primary">
                      default
                    </span>
                  ) : null}
                  {m.premium ? (
                    <span className="rounded-full bg-you-soft px-1.5 text-xs font-medium text-you-ink">
                      {m.premium === 1 ? "premium" : m.premium + "× premium"}
                    </span>
                  ) : null}
                </span>
                {!compact ? (
                  <span className="text-xs text-muted-foreground">
                    {modelWords(m)}
                  </span>
                ) : null}
              </span>
            </span>
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  );
}

// ----- the effort -----------------------------------------------------------

const SETTING_EFFORT = "__setting__";

// The reasoning efforts a conversation can ask of its model, in the order
// the providers rank them; "" leaves the harness setting in charge.
const EFFORTS: { id: string; name: string; words: string }[] = [
  {
    id: "default",
    name: "Model default",
    words: "Sends nothing; the model thinks as much as it does on its own.",
  },
  {
    id: "minimal",
    name: "Minimal",
    words: "The quickest answers; for small, clear asks.",
  },
  { id: "low", name: "Low", words: "Little thinking; fast and cheap." },
  { id: "medium", name: "Medium", words: "A balance of speed and care." },
  {
    id: "high",
    name: "High",
    words: "Longer thinking for hard, many-step work.",
  },
  {
    id: "xhigh",
    name: "Extra high",
    words: "The most thinking the model offers; slow and dear.",
  },
];

export function effortName(id: string): string {
  return EFFORTS.find((e) => e.id === id)?.name || id;
}

export function EffortPicker({
  value,
  onChange,
  disabled,
  compact,
  label,
}: {
  value: string;
  onChange: (effort: string) => void;
  disabled?: boolean;
  compact?: boolean;
  label: string;
}) {
  const current = value ? effortName(value) : "Effort from Settings";
  return (
    <Select
      value={value || SETTING_EFFORT}
      onValueChange={(v) => onChange(v === SETTING_EFFORT ? "" : v)}
      disabled={disabled}
    >
      <SelectTrigger
        size={compact ? "sm" : "default"}
        className={cn(compact ? "min-w-0 max-w-52 gap-1 px-2.5" : "w-52")}
        aria-label={label}
        title={label}
      >
        {/* The icon rides inside the value, as in the model picker. */}
        <SelectValue placeholder="Effort">
          <span className="flex min-w-0 items-center gap-2">
            <BrainIcon className="size-4 shrink-0 text-muted-foreground" aria-hidden />
            <span className="truncate">{current}</span>
          </span>
        </SelectValue>
      </SelectTrigger>
      <SelectContent
        position="popper"
        align={compact ? "end" : "start"}
        className="max-h-80 w-72"
      >
        <SelectItem value={SETTING_EFFORT}>
          <span className="grid">
            <span>Effort from Settings</span>
            <span className="text-xs text-muted-foreground">
              The reasoning effort set in Settings; changes with it.
            </span>
          </span>
        </SelectItem>
        {EFFORTS.map((e) => (
          <SelectItem key={e.id} value={e.id}>
            <span className="grid">
              <span>{e.name}</span>
              {!compact ? (
                <span className="text-xs text-muted-foreground">
                  {e.words}
                </span>
              ) : null}
            </span>
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  );
}
