"use client";

// The card a session shows while its agent asks the owner for a place macOS
// keeps from it (Downloads, Desktop, Documents, another disk) or for
// 1Password. A folder is answered one of two ways, side by side: hand over
// copies of the files it needs, or open the whole folder in macOS settings
// and say so. Every word and rule is in access-state.ts, which has the test.
import { useRef, useState } from "react";
import {
  CheckIcon,
  CircleAlertIcon,
  FolderLockIcon,
  FolderUpIcon,
  KeyRoundIcon,
  LoaderCircleIcon,
  SettingsIcon,
  XIcon,
} from "lucide-react";

import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import {
  chatUpload,
  errorText,
  writes,
  type ChatAccessAnswer,
  type ChatAccessDecision,
  type ChatPendingAccess,
  type Conversation,
} from "@/lib/api";
import {
  ACCESS_WORDS,
  accessWords,
  copyFailed,
  copying,
  isOnePassword,
  notOpened,
  openBody,
  pickedRefusal,
  stillRefused,
} from "@/components/chat/access-state";

// The cards whose "Open macOS settings" was pressed in this page, so the
// "I switched it on" button is still there when the owner comes back from
// another session. Gone with a reload: pressing Open again brings it back.
const OPENED = new Set<string>();

const BOX =
  "flex min-w-0 flex-col gap-2 rounded-lg border border-border bg-background/60 px-3 py-2.5";

export function AccessCard({
  id,
  pending,
  busy,
  act,
}: {
  id: string;
  pending: ChatPendingAccess;
  busy: string;
  act: (
    what: string,
    run: () => Promise<{ conversation: Conversation }>,
    done?: string,
  ) => Promise<void>;
}) {
  const key = id + ":" + pending.id;
  const input = useRef<HTMLInputElement>(null);
  const [reason, setReason] = useState("");
  const [denying, setDenying] = useState(false);
  // Which button is at work, for its spinner: a decision, or "".
  const [doing, setDoing] = useState<ChatAccessDecision | "">("");
  // Copies on their way up: which one, of how many.
  const [copy, setCopy] = useState<{ at: number; total: number } | null>(null);
  // What stopped the files: a pick that cannot go, or a copy that failed.
  const [problem, setProblem] = useState("");
  const [opened, setOpened] = useState(() => OPENED.has(key));
  // What the open box has to say: settings did not open, or macOS still refuses.
  const [notice, setNotice] = useState("");

  const w = accessWords(pending);
  const key1p = isOnePassword(pending);
  const off = !!busy || !!doing || !!copy;

  // One call to the hub. `act` applies the conversation it answers with and
  // shows a failure; what else the answer says comes back from here.
  const say = async (
    decision: ChatAccessDecision,
    extra?: { files?: string[]; reason?: string },
  ): Promise<ChatAccessAnswer | null> => {
    const got: { answer: ChatAccessAnswer | null } = { answer: null };
    setDoing(decision);
    try {
      await act("access", async () => {
        got.answer = await writes.chatAccess(id, pending.id, decision, extra);
        return got.answer;
      });
    } finally {
      setDoing("");
    }
    return got.answer;
  };

  const handOver = async (list: FileList | null) => {
    const files = Array.from(list ?? []);
    if (!files.length) return;
    const refusal = pickedRefusal(files);
    setProblem(refusal);
    if (refusal) return;
    const names: string[] = [];
    for (const [i, file] of files.entries()) {
      setCopy({ at: i + 1, total: files.length });
      try {
        names.push((await chatUpload(id, file)).name);
      } catch (e) {
        const t = errorText(e);
        setProblem(
          copyFailed(file.name, [t.why, t.fix].filter(Boolean).join(" ") || t.error),
        );
        setCopy(null);
        return;
      }
    }
    setCopy(null);
    await say("files", { files: names });
  };

  const openSettings = async () => {
    setNotice("");
    const r = await say("open");
    if (!r) return;
    OPENED.add(key);
    setOpened(true);
    if (!r.opened) setNotice(notOpened(pending));
  };

  const check = async () => {
    setNotice("");
    const r = await say("check");
    if (!r) return;
    if (r.granted) OPENED.delete(key);
    else setNotice(stillRefused(pending));
  };

  const Icon = key1p ? KeyRoundIcon : FolderLockIcon;
  // Small on both cards: beside "Allow in this session" it then fits on one
  // line of a phone.
  const notNow = (
    <Button
      type="button"
      variant="ghost"
      size="sm"
      disabled={off}
      onClick={() => setDenying(true)}
      className="text-bad hover:text-bad"
    >
      <XIcon /> {ACCESS_WORDS.deny.button}
    </Button>
  );
  const denyForm = (
    <form
      className="flex min-w-0 flex-wrap gap-2"
      onSubmit={(e) => {
        e.preventDefault();
        void say("deny", { reason: reason.trim() });
      }}
    >
      <Input
        value={reason}
        onChange={(e) => setReason(e.target.value)}
        placeholder={ACCESS_WORDS.deny.placeholder}
        aria-label={ACCESS_WORDS.deny.label}
        className="basis-full @md/access:min-w-40 @md/access:flex-1"
        autoFocus
      />
      <Button type="submit" variant="destructive" disabled={off}>
        {doing === "deny" ? <Spinner /> : null}
        {ACCESS_WORDS.deny.button}
      </Button>
      <Button type="button" variant="ghost" onClick={() => setDenying(false)}>
        {ACCESS_WORDS.deny.back}
      </Button>
    </form>
  );

  return (
    <div className="mx-auto mt-4 w-full max-w-3xl min-w-0" data-access-card>
      <div
        className="pop surface-you @container/access grid min-w-0 gap-3 rounded-lg border-2 px-4 py-3 shadow-card"
        role="group"
        aria-label={w.group}
      >
        <div className="flex items-start gap-2">
          <Icon className="mt-0.5 size-4 shrink-0 text-you-ink" />
          <div className="grid min-w-0 gap-1">
            {w.lead ? (
              <p className="text-[13px] leading-snug text-muted-foreground">
                {w.lead}
              </p>
            ) : null}
            <p className="text-sm leading-relaxed font-medium text-foreground anywhere">
              {w.name}
            </p>
            {w.path ? (
              <p className="min-w-0 anywhere">
                <code className="rounded bg-muted px-1 font-mono text-xs">
                  {w.path}
                </code>
              </p>
            ) : null}
            {w.why ? (
              <p className="text-[13px] text-muted-foreground anywhere">
                {w.why}
              </p>
            ) : null}
            {w.about ? (
              <p className="mt-1 max-w-[72ch] text-[13px] leading-relaxed text-muted-foreground">
                {w.about}
              </p>
            ) : null}
          </div>
        </div>
        {w.elsewhere ? (
          <div
            className="grid min-w-0 gap-1 rounded-lg border border-border bg-background/60 px-3 py-2.5"
            role="note"
            data-local-only
          >
            <p className="text-sm font-medium text-foreground">
              {w.elsewhere.title}
            </p>
            <p className="text-[13px] leading-relaxed text-muted-foreground">
              {w.elsewhere.body}
            </p>
          </div>
        ) : key1p ? (
          denying ? (
            denyForm
          ) : (
            <div className="flex flex-wrap items-center gap-2">
              <Button
                type="button"
                disabled={off}
                onClick={() => void say("allow")}
              >
                {doing === "allow" ? <Spinner /> : <CheckIcon />}
                {ACCESS_WORDS.allow}
              </Button>
              {notNow}
            </div>
          )
        ) : (
          <>
            <div className="grid min-w-0 gap-2.5 @md/access:grid-cols-2">
              <div className={BOX} data-access-files>
                <p className="text-sm font-medium text-foreground">
                  {ACCESS_WORDS.files.title}
                </p>
                <p className="text-[13px] leading-relaxed text-muted-foreground">
                  {ACCESS_WORDS.files.body}
                </p>
                {problem ? <Notice tone="bad">{problem}</Notice> : null}
                <input
                  ref={input}
                  type="file"
                  multiple
                  className="sr-only"
                  tabIndex={-1}
                  aria-label={ACCESS_WORDS.files.input}
                  onChange={(e) => {
                    const list = e.target.files;
                    void handOver(list).finally(() => {
                      if (input.current) input.current.value = "";
                    });
                  }}
                />
                <Button
                  type="button"
                  size="sm"
                  className="mt-auto w-full"
                  disabled={off}
                  aria-busy={!!copy}
                  onClick={() => input.current?.click()}
                >
                  {copy || doing === "files" ? <Spinner /> : <FolderUpIcon />}
                  {copy
                    ? copying(copy.at, copy.total)
                    : ACCESS_WORDS.files.button}
                </Button>
              </div>
              <div className={BOX} data-access-open>
                <p className="text-sm font-medium text-foreground">
                  {ACCESS_WORDS.open.title}
                </p>
                <p className="text-[13px] leading-relaxed text-muted-foreground">
                  {openBody(pending)}
                </p>
                {notice ? <Notice tone="warn">{notice}</Notice> : null}
                <div className="mt-auto grid min-w-0 gap-2">
                  <Button
                    type="button"
                    size="sm"
                    variant="outline"
                    className="w-full"
                    disabled={off}
                    onClick={() => void openSettings()}
                  >
                    {doing === "open" ? <Spinner /> : <SettingsIcon />}
                    {ACCESS_WORDS.open.button}
                  </Button>
                  {opened ? (
                    <Button
                      type="button"
                      size="sm"
                      variant="outline"
                      className="w-full"
                      disabled={off}
                      onClick={() => void check()}
                    >
                      {doing === "check" ? <Spinner /> : <CheckIcon />}
                      {ACCESS_WORDS.open.again}
                    </Button>
                  ) : null}
                </div>
              </div>
            </div>
            {denying ? denyForm : <div>{notNow}</div>}
          </>
        )}
      </div>
    </div>
  );
}

function Spinner() {
  return (
    <LoaderCircleIcon
      className="animate-spin motion-reduce:animate-none"
      aria-hidden
    />
  );
}

// Something the card has to say about what was just tried, where it was tried.
function Notice({
  tone,
  children,
}: {
  tone: "bad" | "warn";
  children: string;
}) {
  return (
    <p
      className="flex min-w-0 items-start gap-1.5 text-[13px] leading-relaxed text-foreground"
      role={tone === "bad" ? "alert" : "status"}
      data-access-notice={tone}
    >
      <CircleAlertIcon
        className={
          "mt-0.5 size-3.5 shrink-0 " + (tone === "bad" ? "text-bad" : "text-warn")
        }
        aria-hidden
      />
      <span className="min-w-0 anywhere">{children}</span>
    </p>
  );
}
