// Local recovery for dictation. Keep the index small: each second writes just
// the new PCM and its sample count, atomically, never the whole recording.
export type Recording = { id: string; started: number; samples: number; persistent: boolean };

const day = 24 * 60 * 60 * 1000;
const memory = new Map<string, { info: Recording; chunks: Uint8Array[] }>();
let onDisk = new Set<string>();
let queue = Promise.resolve();

// Include reads and deletes in the queue: Stop can run before the last save
// finishes, and a late write must never resurrect a deleted recording.
function serial<T>(work: () => Promise<T>): Promise<T> {
  const next = queue.then(work);
  queue = next.then(() => {}, () => {});
  return next;
}

function open(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    const request = indexedDB.open("hive-dictation", 1);
    request.onupgradeneeded = () => {
      request.result.createObjectStore("recordings", { keyPath: "id" });
      request.result.createObjectStore("pcm");
    };
    request.onerror = () => reject(request.error);
    request.onblocked = () => {
      request.onsuccess = () => request.result.close();
      reject(new Error("Recording storage is blocked"));
    };
    request.onsuccess = () => resolve(request.result);
  });
}

// Chunk keys are [recording id, starting sample]. A range gets all of one
// recording in playback order, or removes every last byte of it.
function range(id: string) {
  return IDBKeyRange.bound([id, 0], [id, Infinity]);
}

function retained(records: Recording[]) {
  const cutoff = Date.now() - day;
  return records.filter((r) => r.started > cutoff).sort((a, b) => b.started - a.started).slice(0, 5);
}

type Change = { id: string; started: number; chunk: Uint8Array };

// The tab keeps a copy of captures it made, so even a mid-sentence quota
// failure leaves the entire recording available to retry or download.
type Operation = { change?: Change; remove?: string; read?: string };

async function update({ change, remove, read }: Operation = {}) {
  let rows: Recording[] = [];
  let audio: Uint8Array[] = [];
  let committed = false;
  const local = change && memory.get(change.id);
  let previous = local?.chunks ?? [];
  let samples = local?.info.samples ?? 0;
  try {
    const db = await open();
    const tx = db.transaction(["recordings", "pcm"], "readwrite");
    db.close();
    const index = tx.objectStore("recordings");
    const pcm = tx.objectStore("pcm");
    await new Promise<void>((resolve, reject) => {
      tx.oncomplete = () => resolve();
      tx.onabort = () => reject(tx.error);
      const all = index.getAll();
      all.onsuccess = () => {
        rows = all.result;
        const entries = new Map(rows.map((r) => [r.id, r]));
        for (const { info } of memory.values()) {
          if (!info.persistent) entries.set(info.id, info);
        }
        if (remove !== undefined) entries.delete(remove);
        if (change) {
          const { id, started, chunk } = change;
          const stored = rows.find((r) => r.id === id)?.samples ?? 0;
          if (stored > samples) {
            // Resuming a capture opened before this page loaded.
            const old = pcm.getAll(range(id));
            old.onsuccess = () => {
              previous = old.result;
              samples = stored;
            };
          } else if (stored < samples) {
            // Catch up on chunks which could not be written last time.
            let at = 0;
            for (const bytes of previous) {
              if (at >= stored) pcm.put(bytes, [id, at]);
              at += bytes.length / 2;
            }
          }
          const offset = Math.max(stored, samples);
          pcm.put(chunk, [id, offset]);
          const info = { id, started, samples: offset + chunk.length / 2, persistent: true };
          index.put(info);
          entries.set(id, info);
        }
        rows = retained([...entries.values()]);
        for (const { id } of [...all.result, ...(change ? [change] : [])]) {
          if (!rows.some((r) => r.id === id)) {
            index.delete(id);
            pcm.delete(range(id));
          }
        }
        if (read !== undefined && rows.some((r) => r.id === read && r.persistent)) {
          const chunks = pcm.getAll(range(read));
          chunks.onsuccess = () => { audio = chunks.result; };
        }
      };
    });
    committed = true;
    onDisk = new Set(rows.filter((r) => r.persistent || onDisk.has(r.id)).map((r) => r.id));
  } catch (error) {
    // A failed delete must not claim to have removed a known disk copy.
    if (remove !== undefined && onDisk.has(remove)) throw error;
    // IndexedDB may be disabled, out of space, or unavailable in private mode.
    rows = [...memory.values()].map(({ info }) => info);
  }
  let saved: Recording | undefined;
  if (change) {
    const { id, started, chunk } = change;
    previous.push(chunk);
    samples += chunk.length / 2;
    saved = { id, started, samples, persistent: committed && rows.some((r) => r.id === id) };
    memory.set(id, { info: saved, chunks: previous });
    if (!committed) rows = [saved, ...rows.filter((r) => r.id !== id)];
  }
  rows = retained(rows.filter((r) => r.id !== remove));
  for (const id of memory.keys()) {
    if (!rows.some((r) => r.id === id)) memory.delete(id);
  }
  if (read !== undefined && !audio.length) audio = memory.get(read)?.chunks ?? [];
  return { rows, audio, saved };
}

export function appendRecording(id: string, started: number, pcm: Uint8Array): Promise<Recording> {
  const chunk = new Uint8Array(pcm);
  return serial(async () => {
    const { saved } = await update({ change: { id, started, chunk } });
    return { ...saved! };
  });
}

export function listRecordings(): Promise<Recording[]> {
  return serial(async () => (await update()).rows.map((r) => ({ ...r })));
}

export function readRecording(id: string): Promise<Uint8Array> {
  return serial(async () => {
    const { audio } = await update({ read: id });
    const pcm = new Uint8Array(audio.reduce((n, bytes) => n + bytes.length, 0));
    let offset = 0;
    for (const bytes of audio) {
      pcm.set(bytes, offset);
      offset += bytes.length;
    }
    return pcm;
  });
}

export function deleteRecording(id: string): Promise<void> {
  return serial(async () => { await update({ remove: id }); });
}

export function recordingWav(pcm: Uint8Array): Blob {
  const wav = new Uint8Array(44 + pcm.length);
  const header = new DataView(wav.buffer);
  const tag = (at: number, name: string) => wav.set(new TextEncoder().encode(name), at);
  tag(0, "RIFF");
  header.setUint32(4, 36 + pcm.length, true);
  tag(8, "WAVEfmt ");
  header.setUint32(16, 16, true);
  header.setUint16(20, 1, true); // PCM
  header.setUint16(22, 1, true); // mono
  header.setUint32(24, 16000, true);
  header.setUint32(28, 32000, true);
  header.setUint16(32, 2, true);
  header.setUint16(34, 16, true);
  tag(36, "data");
  header.setUint32(40, pcm.length, true);
  wav.set(pcm, 44);
  return new Blob([wav], { type: "audio/wav" });
}
