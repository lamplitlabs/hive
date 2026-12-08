"use client";

// A tool's mark: its brand logo when Hive has one, else - for a tool that
// works on files (Excel, a document reader, a data tool) - the icon of that kind of file,
// else the MCP mark every other tool wears (spec "Logos").

import { DatabaseIcon, FileSpreadsheetIcon, FileTextIcon, PresentationIcon, type LucideIcon } from "lucide-react";
import { BrandLogo, LogoTile } from "@/components/hive/logo";
import { toolFileKind, type ToolFileKind } from "@/lib/work";

const KIND_ICON: Record<ToolFileKind, LucideIcon> = {
  sheet: FileSpreadsheetIcon,
  doc: FileTextIcon,
  slides: PresentationIcon,
  data: DatabaseIcon,
};

export function ToolMark({ name, size = 40, title, className }: { name: string; size?: 28 | 40; title?: string; className?: string }) {
  const kind = toolFileKind(name);
  const Icon = kind ? KIND_ICON[kind] : null;
  const fallback = Icon ? <Icon aria-hidden className={size === 40 ? "size-5" : "size-4"} strokeWidth={1.75} /> : <BrandLogo id="modelcontextprotocol" size={size === 40 ? 20 : 16} title="MCP server" />;
  return <LogoTile name={name} size={size} title={title} fallback={fallback} className={className} />;
}
