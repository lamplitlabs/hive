// The lucide glyph for each nav icon name (nav-items.ts keeps names so the
// model stays pure). One place to change a page's icon.

import {
  BookOpenIcon,
  BrainIcon,
  ClipboardCheckIcon,
  CalendarClockIcon,
  FilesIcon,
  ChartLineIcon,
  ListTodoIcon,
  PanelsTopLeftIcon,
  type LucideIcon,
  MessageSquareIcon,
  PlugIcon,
  RocketIcon,
  ScrollTextIcon,
  ServerIcon,
  SettingsIcon,
  VoteIcon,
} from "lucide-react";
import type { NavIcon } from "./nav-items";

export const NAV_ICON: Record<NavIcon, LucideIcon> = {
  start: RocketIcon,
  sessions: MessageSquareIcon,
  tasks: ListTodoIcon,
  artifacts: PanelsTopLeftIcon,
  files: FilesIcon,
  records: BookOpenIcon,
  reports: ClipboardCheckIcon,
  votes: VoteIcon,
  memory: BrainIcon,
  runs: ScrollTextIcon,
  machines: ServerIcon,
  connections: PlugIcon,
  automations: CalendarClockIcon,
  insights: ChartLineIcon,
  settings: SettingsIcon,
};
