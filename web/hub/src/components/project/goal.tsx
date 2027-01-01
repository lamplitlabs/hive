"use client";

import { useId, useState } from "react";
import { Loader2Icon, TargetIcon } from "lucide-react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Label } from "@/components/ui/label";
import { Textarea } from "@/components/ui/textarea";
import { showApiError } from "@/components/hive/confirm";
import { MAX_PROJECT_GOAL_CHARS, writes, type ProjectGoal } from "@/lib/api";
import { num } from "@/lib/format";
import { invalidate } from "@/lib/use-api";

const goalViews = (path: string) => path === "org" || path === "projects" || path.startsWith("projects/") || path.startsWith("events");

// The id a link to the project's goal panel lands on (project/?slug=x#goal).
export const GOAL_ANCHOR = "goal";

// The goal's editor dialog; the Overview's Goal panel opens it too.
export function GoalEditor({ slug, goal, onClose }: { slug: string; goal: ProjectGoal; onClose: () => void }) {
  const id = useId();
  const [text, setText] = useState(goal.text);
  const [busy, setBusy] = useState(false);
  const trimmed = text.trim();
  const count = Array.from(trimmed).length;
  const tooLong = count > MAX_PROJECT_GOAL_CHARS;

  const save = async () => {
    if (!trimmed || tooLong) {
      toast.error("Write a goal with 1 to " + num(MAX_PROJECT_GOAL_CHARS) + " characters.");
      return;
    }
    setBusy(true);
    const notice = toast.loading("Saving the goal…");
    try {
      await writes.setProjectGoal(slug, trimmed);
      invalidate(goalViews);
      toast.success("Goal saved. Agents read it from their next run.", { id: notice });
      onClose();
    } catch (error) {
      toast.dismiss(notice);
      showApiError(error, "The goal wasn't saved");
    } finally {
      setBusy(false);
    }
  };

  return (
    <Dialog open onOpenChange={(open) => !open && !busy && onClose()}>
      <DialogContent size="run">
        <form onSubmit={(event) => { event.preventDefault(); if (!busy) void save(); }} className="grid gap-4">
          <DialogHeader>
            <DialogTitle>Edit the project goal</DialogTitle>
            <DialogDescription>
              One outcome every agent on {slug} works toward. Say what should get better and how you would see the progress. Leave out passwords, keys and private details.
            </DialogDescription>
          </DialogHeader>
          <div className="grid gap-2">
            <Label htmlFor={id}>Goal</Label>
            <Textarea
              id={id}
              value={text}
              onChange={(event) => setText(event.target.value)}
              className="max-h-64 resize-y"
              rows={6}
              autoFocus
              disabled={busy}
              aria-invalid={tooLong}
              aria-describedby={id + "-count"}
              placeholder="Improve the project's most important user outcome, while keeping existing behavior reliable."
            />
            <p id={id + "-count"} className={"text-xs " + (tooLong ? "text-bad" : "text-muted-foreground")}>
              {num(count)} of {num(MAX_PROJECT_GOAL_CHARS)} characters. Agents already at work finish with the old goal; their next run reads this one.
            </p>
          </div>
          <DialogFooter>
            <Button type="button" variant="outline" disabled={busy} onClick={onClose}>Cancel</Button>
            <Button type="submit" disabled={busy || !trimmed || tooLong}>
              {busy ? <Loader2Icon className="animate-spin" /> : <TargetIcon />} Save goal
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
