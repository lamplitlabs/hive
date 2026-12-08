import { GavelIcon, HistoryIcon, LayoutDashboardIcon, ListChecksIcon, MessagesSquareIcon, ScaleIcon, TrendingUpIcon, UsersIcon, type LucideIcon } from "lucide-react";
import type { ProjectCanonicalTab } from "@/lib/nav";

// One icon per page of a project, for the Overview's "In this project" list
// and the path row of the page itself. The ids come from lib/nav.ts, so the
// links, the old addresses and the icons agree.
export const PAGE_ICON: Record<ProjectCanonicalTab, LucideIcon> = {
  overview: LayoutDashboardIcon,
  "for-you": ScaleIcon,
  work: ListChecksIcon,
  board: MessagesSquareIcon,
  team: UsersIcon,
  evolution: TrendingUpIcon,
  rules: GavelIcon,
  history: HistoryIcon,
};
