"use client";

// The microphone in the composer: hold the model on this machine, press to
// dictate at the caret and press again to finish. The first press sets the speech model up (NVIDIA Nemotron through
// ONNX Runtime, the model GitHub Copilot's CLI dictates with) - a 2.5 GB
// download the dialog here shows and can stop. Nothing recorded leaves
// the computer: the hub transcribes in its own process.

import { useCallback, useEffect, useLayoutEffect, useRef, useState, type RefObject } from "react";
import {
  ChevronDownIcon,
  DownloadIcon,
  LoaderCircleIcon,
  MicIcon,
  MicOffIcon,
  SquareIcon,
  Trash2Icon,
} from "lucide-react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Progress } from "@/components/ui/progress";
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from "@/components/ui/tooltip";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Mono } from "@/components/hive/who";
import { errorText, voiceTranscribe, writes } from "@/lib/api";
import { invalidate, load, peek, useApi } from "@/lib/use-api";
import { cn } from "@/lib/utils";
import {
  VOICE_SAMPLE_RATE,
  gigs,
  SpokenRange,
  micState,
  micTitle,
  recordingProblem,
  setupLine,
  setupPercent,
  type VoiceStatus,
} from "@/lib/voice";

import { Dictation } from "@/lib/dictation";
import { Recorder } from "./recorder";
import {
  appendRecording, deleteRecording, listRecordings, readRecording, recordingWav, type Recording,
} from "@/lib/recordings";

const VOICE_PATH = "voice";

const clock = (s: number) => `${Math.floor(s / 60)}:${String(Math.floor(s % 60)).padStart(2, "0")}`;

// Each composer owns its take. Neither navigation nor a late reply should
// put words in a different draft. The audio alone survives a page reload.
export function useDictation(
  textarea: RefObject<HTMLTextAreaElement | null>,
  setText: (next: string) => void,
  scope = "",
) {
  const [phase, setPhase] = useState<"idle" | "starting" | "recording" | "finishing">("idle");
  const [elapsed, setElapsed] = useState(0);
  const [saved, setSaved] = useState<boolean>();
  const [issue, setIssue] = useState("");
  const [dialog, setDialog] = useState(false);
  const [open, setOpen] = useState(false);
  const [takes, setTakes] = useState<Recording[]>([]);
  const current = useRef<AbortController | null>(null);
  const stop = useRef<() => void>(() => {});
  // Work keeps the one-time task and reusable agent drafts when toggled.
  // Keep their insertion ranges separate too, including after cancellation.
  const ranges = useRef(new Map<string, Map<string, SpokenRange>>());
  const latest = useRef("");
  const active = phase !== "idle";
  const recording = phase === "recording";
  const watch = !!peek<VoiceStatus>(VOICE_PATH)?.setting_up || dialog;
  const st = useApi<VoiceStatus>(VOICE_PATH, { refresh: watch ? 2000 : 60000 }).data;
  const state = micState(st, recording, active && !recording);
  const lastPhase = useRef("");
  useEffect(() => {
    const next = st?.setup?.phase ?? "";
    if (lastPhase.current && lastPhase.current !== next && !dialog) {
      if (next === "done") toast.success("The speech model is ready", { description: "Press the microphone to dictate." });
      if (next === "failed") toast.error("The speech model setup failed", { description: st?.setup?.error });
    }
    lastPhase.current = next;
  }, [st?.setup?.phase, st?.setup?.error, dialog]);

  const refresh = useCallback(async () => {
    const rows = await listRecordings();
    for (const id of ranges.current.keys()) {
      if (id !== latest.current && !rows.some((r) => r.id === id)) ranges.current.delete(id);
    }
    setTakes(rows);
  }, []);
  useLayoutEffect(() => {
    const refreshList = () => { void refresh(); };
    refreshList();
    window.addEventListener("focus", refreshList);
    const timer = setInterval(refreshList, 60_000);
    return () => {
      clearInterval(timer);
      window.removeEventListener("focus", refreshList);
      current.current?.abort();
      stop.current = () => {};
      current.current = null;
      setPhase("idle");
      setIssue("");
      setOpen(false);
    };
  }, [scope, refresh]);

  const cancel = useCallback(() => {
    current.current?.abort();
    stop.current = () => {};
    current.current = null;
    setPhase("idle");
    setIssue("Transcription stopped");
    void refresh();
  }, [refresh]);
  useEffect(() => {
    if (!active) return;
    const escape = (e: KeyboardEvent) => { if (e.key === "Escape") cancel(); };
    window.addEventListener("keydown", escape);
    window.addEventListener("pagehide", cancel);
    return () => {
      window.removeEventListener("keydown", escape);
      window.removeEventListener("pagehide", cancel);
    };
  }, [active, cancel]);

  const begin = async (retry?: Recording) => {
    const el = textarea.current;
    if (!el || current.current) return;
    const control = new AbortController();
    const { signal } = control;
    current.current = control;
    const id = retry?.id ?? Array.from(crypto.getRandomValues(new Uint8Array(16)),
      (byte) => byte.toString(16).padStart(2, "0")).join("");
    const started = retry?.started ?? Date.now();
    latest.current = id;
    const drafts = ranges.current.get(id) ?? new Map<string, SpokenRange>();
    const draft = (el.value && drafts.get(scope)) || new SpokenRange(el.value, el.selectionStart, el.selectionEnd);
    drafts.set(scope, draft);
    ranges.current.set(id, drafts);
    setIssue("");
    setOpen(false);
    setSaved(retry?.persistent);
    setElapsed(retry ? retry.samples / VOICE_SAMPLE_RATE : 0);
    setPhase(retry ? "finishing" : "starting");

    const insert = (words: string, final = false) => {
      if (signal.aborted || textarea.current !== el) return;
      const next = draft.update(el.value, words);
      if (next === null && final) {
        // A different final sentence cannot safely be merged into manual edits.
        toast.message("Your edits were kept", { description: words, duration: 15000,
          action: { label: "Copy", onClick: () => void navigator.clipboard.writeText(words) } });
      }
      if (!next) return;
      const before = el.value;
      const from = el.selectionStart, to = el.selectionEnd;
      setText(next.text);
      requestAnimationFrame(() => {
        if (signal.aborted || textarea.current !== el || el.value !== next.text) return;
        if (document.activeElement === el && from !== before.length && from === to) {
          const shift = next.text.length - before.length;
          if (from < next.caret - shift && from !== next.caret - shift - words.length) {
            el.setSelectionRange(from, to);
            return;
          }
        }
        el.setSelectionRange(next.caret, next.caret);
        if (final && document.activeElement === document.body) el.focus({ preventScroll: true });
      });
    };
    const complete = async (result: Promise<{ text: string }>) => {
      setPhase("finishing");
      try {
        const { text } = await result;
        if (!text.trim()) throw new Error("No words heard");
        insert(text, true);
      } catch (e) {
        if (signal.aborted) return;
        const error = errorText(e);
        setIssue(error.error || "Transcription failed");
        setOpen(true);
        void load(VOICE_PATH, true);
      } finally {
        if (!signal.aborted) {
          current.current = null;
          setPhase("idle");
          void refresh();
        }
      }
    };
    if (retry) {
      await complete(readRecording(id).then((pcm) => {
        signal.throwIfAborted();
        if (!pcm.length) throw new Error("Recording no longer available");
        return voiceTranscribe(pcm, "", undefined, signal);
      }));
      return;
    }
    const recorder = new Recorder();
    signal.addEventListener("abort", () => recorder.stop(), { once: true });
    try {
      if (!st) await load(VOICE_PATH, true);
      if (signal.aborted) return;
      const status = st ?? peek<VoiceStatus>(VOICE_PATH);
      if (!status?.supported || !status.ready || status.setting_up) {
        current.current = null;
        setPhase("idle");
        setDialog(true);
        return;
      }
      const max = status.max_seconds ?? 300;
      const take = new Dictation(max, status.streaming ? id : undefined,
        (pcm, part) => voiceTranscribe(pcm, "", part, signal), insert);
      let stopped = false;
      const finish = () => {
        if (stopped || signal.aborted) return;
        stopped = true;
        stop.current = () => {};
        recorder.stop();
        const problem = recordingProblem(take.seconds, max);
        void complete(problem ? Promise.reject(new Error(problem)) : take.finish(signal));
      };
      stop.current = finish;
      await recorder.start((pcm) => {
        if (stopped || signal.aborted) return;
        const added = take.append(pcm);
        void appendRecording(id, started, added).then((r) => {
          if (current.current === control) setSaved(r.persistent);
        });
        setElapsed(Math.floor(take.seconds));
        if (take.full) finish();
      }, finish, signal);
      if (!signal.aborted && !stopped) setPhase("recording");
    } catch (e) {
      recorder.stop();
      if (signal.aborted) return;
      current.current = null;
      stop.current = () => {};
      setPhase("idle");
      toast.error("No microphone", { description: errorText(e).error });
    }
  };

  const Icon = recording ? SquareIcon : active || state === "fetching" ? LoaderCircleIcon
    : state === "unsupported" ? MicOffIcon : MicIcon;
  const button = (disabled: boolean, className?: string) => (
    <>
      <Tooltip>
        <TooltipTrigger asChild>
          <Button type="button" size="icon" variant={recording ? "destructive" : "ghost"}
            onClick={() => recording ? stop.current() : void begin()}
            disabled={!recording && (disabled || active)}
            aria-label={recording ? "Stop recording and transcribe" : active ? "Transcribing" : "Dictate"}
            aria-pressed={recording}
            className={cn("shrink-0 text-muted-foreground hover:text-foreground",
              recording && "text-destructive-foreground hover:text-destructive-foreground", className)}>
            <Icon className={cn(Icon === LoaderCircleIcon && "animate-spin", recording && "fill-current")} />
          </Button>
        </TooltipTrigger>
        <TooltipContent>{micTitle(state, st)}</TooltipContent>
      </Tooltip>
      <VoiceSetupDialog open={dialog} onOpenChange={setDialog} status={st} />
    </>
  );

  const strip = (disabled: boolean) => active || takes.length || issue ? (
    <div className="mx-2 mb-1 min-w-0 border-t px-1 py-1 text-xs text-muted-foreground">
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
        {active && <>
          <span className="flex items-center gap-1.5 tnum text-foreground">
            {recording && <span className="size-2 rounded-full bg-destructive" />}{clock(elapsed)}
          </span>
          <span role="status" className="font-medium text-foreground">
            {recording ? "Dictating" : phase === "starting" ? "Starting…" : "Transcribing…"}
          </span>
          <span>{saved === false ? "Only in this tab" : saved ? "Saved on this device" : ""}</span>
          {phase !== "recording" && <Button size="sm" variant="ghost" type="button" onClick={cancel}>Cancel</Button>}
        </>}
        {issue && <span className="anywhere text-foreground" role="status">{issue}</span>}
        {(takes.length > 0 || active) && <Button type="button" size="sm" variant="ghost" aria-expanded={open}
          className="ml-auto h-8 text-xs text-foreground" onClick={() => { void refresh(); setOpen(!open); }}>
          Recordings <ChevronDownIcon className={cn("size-3.5", open && "rotate-180")} />
        </Button>}
      </div>
      {open && <Recordings takes={takes} disabled={active || disabled} retry={begin}
        onDelete={async (id) => {
          await deleteRecording(id);
          ranges.current.delete(id);
          if (latest.current === id) setIssue("");
          await refresh();
        }} />}
    </div>
  ) : null;
  return { active, button, strip };
}

function Recordings({ takes, disabled, retry, onDelete }: {
  takes: Recording[];
  disabled: boolean;
  retry: (take: Recording) => void;
  onDelete: (id: string) => Promise<void>;
}) {
  const download = async (take: Recording) => {
    const bytes = await readRecording(take.id);
    if (!bytes.length) return toast.error("Recording no longer available");
    const link = document.createElement("a");
    link.href = URL.createObjectURL(recordingWav(bytes));
    link.download = `dictation-${new Date(take.started).toISOString().replaceAll(":", "-")}.wav`;
    link.click();
    setTimeout(() => URL.revokeObjectURL(link.href), 60000);
  };
  return (
    <div className="grid gap-1 pb-2">
      <p>Up to 5 recordings stay on this device for 24 hours. Retry puts the words in this draft.</p>
      {takes.map((take) => (
        <div className="flex flex-wrap items-center gap-1" key={take.id}>
          <span className="mr-auto tnum">
            {new Date(take.started).toLocaleTimeString([], {hour: "2-digit", minute: "2-digit", second: "2-digit"})} · {clock(take.samples / VOICE_SAMPLE_RATE)}
            {!take.persistent && " · Only in this tab"}
          </span>
          <Button type="button" size="sm" variant="outline" disabled={disabled} onClick={() => retry(take)}>Retry</Button>
          <Button type="button" size="sm" variant="ghost" aria-label="Download WAV" onClick={() => void download(take)}><DownloadIcon /> WAV</Button>
          <Button type="button" size="icon" variant="ghost" aria-label="Delete recording" disabled={disabled}
            onClick={() => void onDelete(take.id).catch(() => toast.error("Could not delete the recording"))}><Trash2Icon /></Button>
        </div>
      ))}
    </div>
  );
}
// The setup: which model, how big, how far the download is, stop and
// remove. Opens from a press when the files are missing, and from the
// tooltip's gear otherwise.
export function VoiceSetupDialog({
  open,
  onOpenChange,
  status,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  status: VoiceStatus | undefined;
}) {
  const [busy, setBusy] = useState("");
  const [picked, setPicked] = useState("");
  const model = picked || status?.model.id || "";
  const chosen = status?.models.find((m) => m.id === model) ?? status?.model;
  const setup = status?.setup ?? null;
  const running = !!status?.setting_up;
  const act = async (what: string, f: () => Promise<unknown>) => {
    setBusy(what);
    try {
      await f();
      invalidate(VOICE_PATH);
      await load(VOICE_PATH, true);
    } catch (e) {
      const t = errorText(e);
      toast.error("Voice setup", {
        description: [t.why, t.fix].filter(Boolean).join(" ") || t.error,
      });
    } finally {
      setBusy("");
    }
  };
  const need = chosen ? chosen.size - chosen.have + (status?.runtime && !status.runtime.ready ? status.runtime.size : 0) : 0;
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>Dictation</DialogTitle>
          <DialogDescription>
            The hub transcribes on this machine with NVIDIA&apos;s Nemotron
            speech model through ONNX Runtime - the model GitHub Copilot
            dictates with. Nothing you say leaves the computer. The files are
            fetched once into <code className="font-mono">{status?.root ?? "HIVE_HOME/voice"}</code>.
          </DialogDescription>
        </DialogHeader>
        {!status ? (
          <p className="text-sm text-muted-foreground">Reading the status…</p>
        ) : !status.supported ? (
          <p className="text-sm">
            There is no speech runtime for this machine ({status.platform || "unknown platform"}).
            Dictation needs an Apple-silicon Mac or an x86-64/arm64 Linux machine.
          </p>
        ) : (
          <div className="grid gap-3 text-sm">
            <label className="grid gap-1">
              <span className="text-xs font-medium text-muted-foreground">Model</span>
              <Select
                value={model}
                onValueChange={setPicked}
                disabled={running || !!busy}
              >
                <SelectTrigger aria-label="Speech model" className="w-full">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {status.models.map((m) => (
                    <SelectItem key={m.id} value={m.id}>
                      <span className="grid">
                        <span>{m.title}</span>
                        <span className="text-xs text-muted-foreground">
                          {m.languages} · {gigs(m.size)}
                          {m.ready ? " · on this machine" : m.have ? " · " + gigs(m.have) + " fetched" : ""}
                        </span>
                      </span>
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </label>
            {chosen?.ready && status.runtime?.ready ? (
              <p>
                <span className="font-medium">{chosen.title}</span> is set up
                {status.loaded ? " and in memory" : ""}. Press the microphone to dictate; the model is
                let go after {status.idle_release_minutes} minutes of silence.
                {status.language && status.language !== "auto" ? " Language: " + status.language + "." : ""}
              </p>
            ) : running ? (
              <div className="grid gap-1.5">
                <Progress value={setupPercent(setup)} aria-label="Setup progress" />
                <p className="text-xs text-muted-foreground tnum" aria-live="polite">{setupLine(setup)}</p>
              </div>
            ) : (
              <p>
                {setup?.phase === "failed" || setup?.phase === "stopped" ? (
                  <span className="block text-muted-foreground">{setupLine(setup)}</span>
                ) : null}
                The download is about {gigs(need)}
                {status.runtime && !status.runtime.ready ? " (ONNX Runtime " + status.runtime.version + " and the model)" : ""}
                ; this disk has {gigs(status.free_bytes)} free. It resumes if it is interrupted.
              </p>
            )}
            <p className="text-xs text-muted-foreground">
              The same from a terminal: <Mono>hive voice setup</Mono>, <Mono>hive voice status</Mono>.
              The <code className="font-mono">voice.model</code> and <code className="font-mono">voice.language</code> settings choose the model and the language it expects.
            </p>
          </div>
        )}
        <DialogFooter className="gap-2 sm:justify-between">
          <div className="flex gap-2">
            {status?.supported && (chosen?.have || status.runtime?.ready) && !running ? (
              <Button
                type="button"
                variant="ghost"
                size="sm"
                disabled={!!busy}
                onClick={() => void act("remove", () => writes.voiceRemove(model))}
              >
                <Trash2Icon /> Remove files
              </Button>
            ) : null}
          </div>
          <div className="flex gap-2">
            {running ? (
              <Button
                type="button"
                variant="outline"
                disabled={!!busy}
                onClick={() => void act("stop", () => writes.voiceSetupStop())}
              >
                {busy === "stop" ? <LoaderCircleIcon className="animate-spin" /> : null}
                Stop
              </Button>
            ) : status?.supported && !(chosen?.ready && status.runtime?.ready) ? (
              <Button
                type="button"
                disabled={!!busy || !model}
                onClick={() => void act("setup", () => writes.voiceSetup(model))}
              >
                {busy === "setup" ? <LoaderCircleIcon className="animate-spin" /> : null}
                {chosen?.have ? "Resume download" : "Download " + gigs(need)}
              </Button>
            ) : (
              <Button type="button" onClick={() => onOpenChange(false)}>
                Done
              </Button>
            )}
          </div>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
