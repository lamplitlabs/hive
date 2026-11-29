import { titleToRestore } from "./crumbs-state";

// Name the browser tab and keep it named: set document.title to `wanted`
// and put it back whenever something else writes the bare "Hive" (Next
// writes the layout's metadata title into <title> after a fresh load's
// first effects ran) or one of `stale`. Returns the stop function for an
// effect's cleanup.
export function holdTitle(wanted: string, stale: readonly string[] = []): () => void {
  if (typeof document === "undefined") return () => {};
  document.title = wanted;
  const restore = () => {
    const again = titleToRestore(document.title, wanted, stale);
    if (again !== null) document.title = again;
  };
  const watch = new MutationObserver(restore);
  watch.observe(document.head, { childList: true, subtree: true, characterData: true });
  return () => watch.disconnect();
}
