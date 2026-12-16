// "Open in Finder" for the session and project menus: the hub opens the
// folder with the file manager of the machine Hive runs on.
import { toast } from "sonner";
import { showApiError } from "@/components/hive/confirm";

const platform = typeof navigator === "undefined" ? "" : navigator.platform || navigator.userAgent;

export const FOLDER_WORDS = /win/i.test(platform) && !/darwin|mac/i.test(platform)
  ? "Open in Explorer"
  : /mac/i.test(platform)
    ? "Open in Finder"
    : "Open folder";

export async function openFolder(call: () => Promise<{ path: string }>) {
  try {
    const r = await call();
    toast.success("Folder opened", { description: r.path });
  } catch (e) {
    showApiError(e, "Hive could not open that folder.");
  }
}
