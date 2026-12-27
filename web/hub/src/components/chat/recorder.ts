import { pcm16, resample, VOICE_SAMPLE_RATE } from "@/lib/voice";

// The recorder: the microphone through an AudioContext, mono float frames
// delivered as 16 kHz PCM. A ScriptProcessor is used because
// it needs no worklet file to ship with the export; the deprecation is a
// warning, and every browser the hub runs in still has it.
export class Recorder {
  private ctx: AudioContext | null = null;
  private stream: MediaStream | null = null;
  private node: ScriptProcessorNode | null = null;
  private source: MediaStreamAudioSourceNode | null = null;

  async start(onAudio: (pcm: Uint8Array) => void, onEnd: () => void, signal: AbortSignal): Promise<void> {
    if (!navigator.mediaDevices?.getUserMedia) {
      throw new Error(
        "This browser gives pages no microphone. Open the hub on 127.0.0.1 or over https.",
      );
    }
    // Plain `audio: true`: the browser's default microphone with its own
    // echo cancellation and gain, which is what dictation wants, and the
    // request every device answers (constraint sets stall some). The wait
    // is bounded so a prompt left open does not leave the button stuck.
    const asked = navigator.mediaDevices.getUserMedia({ audio: true });
    this.stream = await Promise.race([
      asked,
      new Promise<MediaStream>((_, reject) =>
        setTimeout(
          () =>
            reject(
              new Error(
                "The browser did not open the microphone within 30 seconds. Allow it for this site and try again.",
              ),
            ),
          30_000,
        ),
      ),
    ]).catch((e) => {
      // A late answer must not leave a live track behind.
      void asked.then((s) => s.getTracks().forEach((t) => t.stop())).catch(() => {});
      throw e;
    });
    if (signal.aborted) {
      this.stop();
      return;
    }
    this.stream.getAudioTracks()[0]?.addEventListener("ended", onEnd, { once: true });
    let ctx: AudioContext;
    try {
      ctx = new AudioContext({ sampleRate: VOICE_SAMPLE_RATE });
    } catch {
      ctx = new AudioContext();
    }
    this.ctx = ctx;
    this.source = ctx.createMediaStreamSource(this.stream);
    this.node = ctx.createScriptProcessor(4096, 1, 1);
    this.node.onaudioprocess = (e) => {
      onAudio(pcm16(resample(e.inputBuffer.getChannelData(0), ctx.sampleRate, VOICE_SAMPLE_RATE)));
    };
    this.source.connect(this.node);
    // A processor with no destination never runs in some browsers; a muted
    // gain keeps the graph alive without playing the microphone back.
    const mute = ctx.createGain();
    mute.gain.value = 0;
    this.node.connect(mute);
    mute.connect(ctx.destination);
    if (ctx.state === "suspended") await ctx.resume();
  }

  stop() {
    if (this.node) this.node.onaudioprocess = null;
    this.node?.disconnect();
    this.source?.disconnect();
    this.stream?.getTracks().forEach((track) => track.stop());
    if (this.ctx && this.ctx.state !== "closed") void this.ctx.close().catch(() => {});
  }
}
