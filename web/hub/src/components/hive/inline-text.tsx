// A line an agent wrote, with its `code` spans as code and its **bold**
// markers dropped: agents write Markdown, and raw backticks read as noise.
// Memory entries and work reports both show agent lines this way (TASK-176).
export function InlineText({ text }: { text: string }) {
  const parts = text.split(/(`[^`\n]+`)/g);
  return (
    <>
      {parts.map((p, i) =>
        p.length > 2 && p.startsWith("`") && p.endsWith("`") ? (
          <code key={i} className="rounded-sm bg-muted px-1 py-px font-mono text-xs">
            {p.slice(1, -1)}
          </code>
        ) : (
          p.replace(/\*\*([^*]+)\*\*/g, "$1")
        ),
      )}
    </>
  );
}
