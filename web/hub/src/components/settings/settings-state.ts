// Pure helpers of the Settings page (spec "Settings"): the lucide icon name
// of each group's heading, a model's family badge and its context-window
// chip. No React, no "@/" imports, so settings-state.test.mjs can drive it
// under node --test.

// The icon on each group's SectionHeading, by group id. The page maps the
// name to the lucide component; unknown ids get the generic sliders.
export type GroupIcon = "Settings2" | "Palette" | "Cpu" | "Play" | "Bell" | "KeyRound" | "Cloud" | "ShieldAlert" | "Gauge" | "GitBranch" | "Server" | "Sparkles" | "Plug" | "SlidersHorizontal" | "UserRound" | "MousePointerClick";

const GROUP_ICON: Record<string, GroupIcon> = {
  general: "Settings2",
  owner: "UserRound",
  appearance: "Palette",
  harness: "Cpu",
  daemon: "Play",
  running: "Play",
  notify: "Bell",
  notifications: "Bell",
  credential: "KeyRound",
  credentials: "KeyRound",
  secrets: "KeyRound",
  computer: "MousePointerClick",
  cloud: "Cloud",
  compute: "Cloud",
  stop: "ShieldAlert",
  danger: "ShieldAlert",
  runner: "Gauge",
  git: "GitBranch",
  evolve: "Sparkles",
  provider: "Plug",
  other: "SlidersHorizontal",
};

export function groupIcon(id: string): GroupIcon {
  return GROUP_ICON[id] ?? "SlidersHorizontal";
}

// The words of a choice setting's values, where the catalogue's own words
// ("last", "code", "work") are not what a person would pick from. The page
// may pass its own (SETTING_LABELS); these stand in when it passes none.
const CHOICE_WORDS: Record<string, Record<string, string>> = {
  // Which mode the console opens in from its start address (lib/mode.ts
  // startMode): the one this browser was left in, or always one of the two.
  "owner.mode": { last: "Where I left off", code: "Code", work: "Work" },
};

export function choiceWords(name: string): Record<string, string> | undefined {
  return CHOICE_WORDS[name];
}

// The on/off switches of the Harness card, in the order it shows them:
// what an agent may use while it works. `work.learn` (Hive keeps what Work
// sessions learn) sits right after the memory switch it depends on, and
// `harness.browser` (a session's shared browser) among the tools.
export const HARNESS_TOGGLES = ["harness.instructions", "harness.mcp_tools", "harness.skills", "harness.hooks", "harness.subagents", "harness.browser", "harness.memory", "work.learn", "harness.tasks", "harness.teach"];

// The settings among `names` that one of the lists carries, in the order of
// `names`; an earlier list wins. The Harness card reads its own list first
// (GET harness) and the whole catalogue (GET settings) for a setting the
// harness list does not carry, so a row shows whichever of the two has it.
export function settingsNamed<T extends { name: string }>(names: string[], ...lists: (T[] | null | undefined)[]): T[] {
  const out: T[] = [];
  for (const name of names) {
    for (const list of lists) {
      const s = list?.find((x) => x.name === name);
      if (s) {
        out.push(s);
        break;
      }
    }
  }
  return out;
}

// The family badge of a model picker: the word people know the model by.
export type ModelFamily = "Opus" | "Sonnet" | "Haiku" | "GPT" | "Gemini" | "Llama" | "Other";

export function modelFamily(modelId: string | null | undefined): ModelFamily {
  const id = (modelId || "").toLowerCase();
  if (!id) return "Other";
  if (id.includes("opus")) return "Opus";
  if (id.includes("sonnet")) return "Sonnet";
  if (id.includes("haiku")) return "Haiku";
  if (/(^|[^a-z])(gpt|o[1-9](-|$))/.test(id)) return "GPT";
  if (id.includes("gemini")) return "Gemini";
  if (id.includes("llama")) return "Llama";
  return "Other";
}

// The context-window chip: tokens as "200k" or "1M"; nothing for 0/unknown.
export function contextChip(tokens: number | null | undefined): string {
  if (!tokens || tokens <= 0 || !Number.isFinite(tokens)) return "";
  if (tokens >= 1_000_000) {
    const m = tokens / 1_000_000;
    return (Number.isInteger(m) ? m : Number(m.toFixed(1))) + "M";
  }
  if (tokens >= 1000) return Math.round(tokens / 1000) + "k";
  return String(tokens);
}
