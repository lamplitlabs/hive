// One continuous recording, one decoder, at most one request in flight.
// A slow hub gets the entire backlog on its next turn, not a queue of
// speculative requests or a fresh transcription of the same words.
export type Part = { stream: string; offset: number; final: number };
type Recognize = (pcm: Uint8Array, part?: Part) => Promise<{ text: string }>;

export class Dictation {
  private audio: Uint8Array;
  private used = 0;
  private sent = 0;
  private pending?: Promise<void>;
  private stopped = false;
  private stream?: string;
  private recognize: Recognize;
  private preview: (words: string) => void;

  constructor(limit: number, stream: string | undefined, recognize: Recognize, preview: (words: string) => void) {
    this.audio = new Uint8Array(limit * 32000);
    this.stream = stream;
    this.recognize = recognize;
    this.preview = preview;
  }

  append(pcm: Uint8Array) {
    const added = pcm.subarray(0, this.audio.length - this.used);
    this.audio.set(added, this.used);
    this.used += added.length;
    this.pump();
    return added;
  }

  get seconds() { return this.used / 32000; }
  get full() { return this.used === this.audio.length; }

  private pump() {
    if (this.pending || this.stopped || !this.stream || this.used - this.sent < 24000) return;
    const end = this.used;
    const part = { stream: this.stream, offset: this.sent / 2, final: 0 };
    this.pending = this.recognize(this.audio.subarray(this.sent, end), part).then(({ text }) => {
      this.sent = end;
      if (text) this.preview(text);
    }).catch(() => {
      // Never resend an uncertain offset. Stop can still decode from byte 0.
      this.stream = undefined;
    }).finally(() => {
      this.pending = undefined;
      this.pump();
    });
  }

  async finish(signal: AbortSignal) {
    this.stopped = true;
    await this.pending;
    signal.throwIfAborted();
    if (this.stream && this.sent) {
      try {
        return await this.recognize(this.audio.subarray(this.sent, this.used), {
          stream: this.stream, offset: this.sent / 2, final: 1,
        });
      } catch {
        signal.throwIfAborted();
      }
    }
    return this.recognize(this.audio.subarray(0, this.used));
  }
}
