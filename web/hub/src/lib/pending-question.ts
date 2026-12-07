// How the console offers a session's pending question (TASK-149 item 13):
// the `question` tool now requires two to six choices and a recommended one,
// so the user answers with one pick, the recommended one first and marked,
// and there is no box to type into. A question asked before choices were
// required (a conversation still waiting from an older build) names none:
// only then is the answer typed. Pure, so node --test can check it.
//
// A question whose choices are looks carries one picture per choice (a file
// of the session's artifacts, "" for a choice with nothing to show), in the
// order of the choices: each choice keeps its picture when the recommended
// one moves first. A list that does not match the choices one to one is
// dropped whole, so no choice ever shows another choice's picture.

export interface PendingChoice {
  // What is sent back as the answer: the choice as the agent wrote it.
  answer: string;
  // The label on the button (the text before ` - `) and what picking it does.
  label: string;
  effect: string;
  recommended: boolean;
  // The file of the session's artifacts that shows what picking it gives;
  // empty when the choice has none.
  picture: string;
}

export interface PendingQuestionLike {
  choices?: readonly string[] | null;
  recommended?: string | null;
  pictures?: readonly string[] | null;
}

export interface PendingAsked {
  choices: PendingChoice[];
  // No choices were named (an older build's question): the answer is typed.
  typed: boolean;
  // At least one choice has a picture: the choices are shown, not listed.
  shown: boolean;
}

// A picture the console can show: one plain file name of a kind a browser
// draws. The hub checks the same before the question is asked; a name that
// fails here (an older row, a hand-made one) shows no picture.
export function pictureName(name: unknown): string {
  if (typeof name !== "string") return "";
  const n = name.trim();
  if (!n || n.startsWith(".") || /[\\/\u0000-\u001f]/.test(n)) return "";
  return /\.(png|jpe?g|webp)$/i.test(n) ? n : "";
}

export function pendingChoices(q: PendingQuestionLike): PendingAsked {
  const given = [...(q.choices ?? [])];
  const files = [...(q.pictures ?? [])];
  const paired = files.length === given.length;
  const want = (q.recommended ?? "").trim().toLowerCase();
  const choices = given
    .map((answer, i) => ({ answer, picture: paired ? pictureName(files[i]) : "" }))
    .filter((c) => c.answer.trim())
    .map(({ answer, picture }) => {
      const cut = answer.indexOf(" - ");
      const label = (cut >= 0 ? answer.slice(0, cut) : answer).trim();
      const effect = cut >= 0 ? answer.slice(cut + 3).trim() : "";
      return { answer, label, effect, recommended: false, picture };
    });
  const i = want ? choices.findIndex((c) => c.answer.trim().toLowerCase() === want || c.label.toLowerCase() === want) : -1;
  if (i >= 0) {
    const [pick] = choices.splice(i, 1);
    pick.recommended = true;
    choices.unshift(pick);
  }
  return { choices, typed: choices.length === 0, shown: choices.some((c) => c.picture) };
}

// The answer a question got, for its row in the transcript: the next row
// when that is an answer, as it was sent. A question still waiting, one the
// owner answered by writing a message instead, and any other row have none.
export function answerAfter(rows: readonly { role: string; content: string }[], i: number): string {
  const q = rows[i];
  const next = rows[i + 1];
  return q?.role === "question" && next?.role === "answer" ? next.content : "";
}
