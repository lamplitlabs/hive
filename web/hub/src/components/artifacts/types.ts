export type Item = {
  title: string;
  detail: string;
  url: string;
  status: "new" | "applied" | "interview" | "offer" | "closed";
  done: boolean;
};

export type Draft = {
  title: string;
  kind: "tracker" | "checklist" | "app";
  items: Item[];
  html: string;
  files?: Record<string, string>;
};

export type Artifact = Draft & { id: string; revision: number; updated_at: string };
export type Summary = Omit<Artifact, "items" | "html" | "files"> & { count: number; total: number };
export type Report = {
  kind: "report";
  id: string;
  title: string;
  updated_at: string;
  source: "chat" | "jobs";
  project: string;
  schedule?: string;
};
export type ReportPage = { reports: Report[]; more: boolean };
