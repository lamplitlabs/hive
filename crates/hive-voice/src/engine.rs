//! The recognizer in memory: ONNX Runtime loaded from the downloaded
//! library (once per process - the runtime allows one environment), the
//! model's sessions built on the first request and dropped again after a
//! while idle. Even the compact 0.6B model holds hundreds of MB.

use crate::audio;
use crate::catalogue::{self, ModelSpec};
use crate::paths::Paths;
use anyhow::{Context as _, Result, anyhow, bail};
use parakeet_rs::{ExecutionConfig, Nemotron, NemotronHandle, NemotronMode};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// What one transcription came back with.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Transcript {
    pub text: String,
    pub model: String,
    /// The language tag the model was told, `auto` when it chose, empty for
    /// the English model.
    pub language: String,
    pub seconds: f32,
    pub took_ms: u64,
}

struct Loaded {
    spec: &'static ModelSpec,
    handle: NemotronHandle,
    last_used: Instant,
    // A decoder shares the model's ONNX sessions. Keep it under the same
    // lock and drop all decoders with their model on unload or a switch.
    streams: HashMap<u128, Stream>,
}

/// `offset` counts microphone samples only, never silence or padding.
#[derive(Clone, Copy)]
pub struct StreamChunk {
    pub id: u128,
    pub offset: usize,
    pub is_final: bool,
}

const MAX_STREAMS: usize = 4;
const STREAM_IDLE: Duration = Duration::from_secs(60);

struct Stream {
    decoder: Nemotron,
    language: &'static str,
    received: usize,
    pending: Vec<f32>,
    last_used: Instant,
}

impl Loaded {
    fn language(&self, language: &str) -> Result<&'static str> {
        match self.handle.mode() {
            NemotronMode::EnglishOnly => Ok(""),
            NemotronMode::Multilingual if language.trim().is_empty() => Ok("auto"),
            NemotronMode::Multilingual => catalogue::language_tag(language).ok_or_else(|| {
                anyhow!(
                    "voice.language is {:?}, which the model has no prompt for; pick a tag such as en-US or auto",
                    language.trim()
                )
            }),
        }
    }

    fn decoder(&self, language: &str) -> Result<Nemotron> {
        let mut decoder = Nemotron::from_shared(&self.handle);
        if !language.is_empty() {
            decoder
                .set_target_lang(language)
                .map_err(|e| anyhow!("setting the language to {language}: {e}"))?;
        }
        Ok(decoder)
    }

    fn expire_streams(&mut self) {
        self.streams
            .retain(|_, s| s.last_used.elapsed() < STREAM_IDLE);
    }
}

/// Parakeet decodes at most one encoder block per call. Feed every whole
/// block, retaining only the unfinished one between HTTP requests.
fn feed_blocks(
    pending: &mut Vec<f32>,
    samples: &[f32],
    is_final: bool,
    size: usize,
    mut decode: impl FnMut(&[f32]) -> Result<()>,
) -> Result<()> {
    pending.extend_from_slice(samples);
    if is_final {
        let padded = (pending.len() + audio::TAIL_SAMPLES).next_multiple_of(size);
        pending.resize(padded, 0.0);
    }
    let mut blocks = pending.chunks_exact(size);
    for block in &mut blocks {
        decode(block)?;
    }
    *pending = blocks.remainder().to_vec();
    Ok(())
}

/// The engine the hub and the command line share: the model it holds (if
/// any) and when it was last used.
#[derive(Clone, Default)]
pub struct Engine {
    inner: Arc<Mutex<Option<Loaded>>>,
}

static RUNTIME: OnceLock<std::result::Result<parakeet_rs::ort::environment::Environment, String>> =
    OnceLock::new();

/// Threads the encoder may use: the model is memory-bound, four is what
/// parakeet-rs defaults to and what a laptop gives without starving the hub.
const INTRA_THREADS: usize = 4;

impl Engine {
    /// Loads ONNX Runtime from `library` (first call only; later calls get
    /// the same environment whatever path they name, so the runtime folder
    /// must not change under a running hub).
    fn environment(
        library: &std::path::Path,
    ) -> Result<parakeet_rs::ort::environment::Environment> {
        let env = RUNTIME.get_or_init(|| {
            parakeet_rs::ort::init_from(library)
                .map_err(|e| format!("loading ONNX Runtime from {}: {e}", library.display()))
                .and_then(|builder| {
                    builder
                        .with_name("hive-voice")
                        .with_telemetry(false)
                        .build()
                        .map_err(|e| format!("starting ONNX Runtime: {e}"))
                })
        });
        env.clone().map_err(|e| anyhow!(e))
    }

    /// Makes sure `spec` is the model in memory, loading it from `paths`
    /// (the files must be set up already: see [`crate::setup::status`]).
    pub fn load(&self, paths: &Paths, spec: &'static ModelSpec) -> Result<()> {
        let mut slot = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        Self::ensure_loaded(&mut slot, paths, spec)
    }

    fn ensure_loaded(
        slot: &mut Option<Loaded>,
        paths: &Paths,
        spec: &'static ModelSpec,
    ) -> Result<()> {
        if let Some(cur) = slot.as_mut()
            && cur.spec.id == spec.id
        {
            cur.last_used = Instant::now();
            return Ok(());
        }
        // Avoid holding two sets of weights while switching models.
        *slot = None;
        let runtime = catalogue::runtime().ok_or_else(|| {
            anyhow!(
                "no ONNX Runtime build for {} {}",
                std::env::consts::OS,
                std::env::consts::ARCH
            )
        })?;
        let library = paths.runtime_library(runtime);
        if !library.is_file() {
            bail!(
                "ONNX Runtime is not set up yet ({} is missing); run `hive voice setup`",
                library.display()
            );
        }
        let dir = paths.model_dir(spec);
        for f in spec.files {
            if !dir.join(f.name).is_file() {
                bail!(
                    "the {} model is not set up yet ({} is missing); run `hive voice setup`",
                    spec.id,
                    dir.join(f.name).display()
                );
            }
        }
        let env = Self::environment(&library)?;
        let config = ExecutionConfig::new()
            .with_intra_threads(INTRA_THREADS)
            .with_inter_threads(1)
            .with_environment(env);
        let handle = NemotronHandle::from_pretrained(&dir, Some(config))
            .map_err(|e| anyhow!("loading the {} model from {}: {e}", spec.id, dir.display()))?;
        *slot = Some(Loaded {
            spec,
            handle,
            last_used: Instant::now(),
            streams: HashMap::new(),
        });
        Ok(())
    }

    /// Transcribes mono 16 kHz samples with the model in memory (loaded
    /// now when it is not). `language` is `voice.language`: `auto` or a
    /// tag for the multilingual model, ignored by the English one.
    pub fn transcribe(
        &self,
        paths: &Paths,
        spec: &'static ModelSpec,
        language: &str,
        samples: &[f32],
    ) -> Result<Transcript> {
        let mut slot = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        Self::ensure_loaded(&mut slot, paths, spec)?;
        let started = Instant::now();
        let loaded = slot.as_mut().expect("just loaded");
        let language = loaded.language(language)?;
        let mut decoder = loaded.decoder(language)?;
        let text = decoder
            .transcribe_audio(&audio::with_margins(samples))
            .map_err(|e| anyhow!("transcribing: {e}"))
            .context("the model failed on this recording")?;
        loaded.last_used = Instant::now();
        Ok(Transcript {
            text: text.trim().to_string(),
            model: loaded.spec.id.to_string(),
            language: language.to_string(),
            seconds: audio::seconds(samples),
            took_ms: started.elapsed().as_millis() as u64,
        })
    }

    /// Returns the cumulative transcript, or `None` if the client needs to
    /// submit the recording in one piece (expired, out of order, or busy).
    pub fn transcribe_chunk(
        &self,
        paths: &Paths,
        spec: &'static ModelSpec,
        language: &str,
        chunk: StreamChunk,
        samples: &[f32],
    ) -> Result<Option<Transcript>> {
        if samples.is_empty() && (!chunk.is_final || chunk.offset == 0) {
            bail!("only the last part of a recording can be empty");
        }
        if chunk.offset.saturating_add(samples.len()) > audio::MAX_PCM_BYTES / 2 {
            bail!("one recording takes up to {} seconds", audio::MAX_SECONDS);
        }
        let mut slot = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if chunk.offset == 0 {
            Self::ensure_loaded(&mut slot, paths, spec)?;
        }
        let Some(loaded) = slot.as_mut().filter(|l| l.spec.id == spec.id) else {
            return Ok(None);
        };
        let started = Instant::now();
        loaded.expire_streams();
        let language = loaded.language(language)?;
        let mut stream = match loaded.streams.get(&chunk.id) {
            Some(s) if s.received == chunk.offset && s.language == language => {
                // On a decode error this state is no longer safe to reuse.
                loaded.streams.remove(&chunk.id).unwrap()
            }
            None if chunk.offset == 0 && loaded.streams.len() < MAX_STREAMS => Stream {
                decoder: loaded.decoder(language)?,
                language,
                received: 0,
                pending: vec![0.0; audio::LEAD_IN_SAMPLES],
                last_used: started,
            },
            _ => return Ok(None),
        };
        feed_blocks(
            &mut stream.pending,
            samples,
            chunk.is_final,
            stream.decoder.chunk_samples(),
            |block| {
                stream
                    .decoder
                    .transcribe_chunk(block)
                    .map(|_| ())
                    .map_err(|e| anyhow!("transcribing: {e}"))
            },
        )?;
        stream.received += samples.len();
        let transcript = Transcript {
            text: stream.decoder.get_transcript().trim().to_string(),
            model: loaded.spec.id.to_string(),
            language: language.to_string(),
            seconds: stream.received as f32 / audio::SAMPLE_RATE as f32,
            took_ms: started.elapsed().as_millis() as u64,
        };
        loaded.last_used = Instant::now();
        if !chunk.is_final {
            stream.last_used = loaded.last_used;
            loaded.streams.insert(chunk.id, stream);
        }
        Ok(Some(transcript))
    }

    /// The id of the model in memory, if any.
    pub fn loaded(&self) -> Option<String> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|l| l.spec.id.to_string())
    }

    /// How long the model in memory has gone unused.
    pub fn idle(&self) -> Option<Duration> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|l| l.last_used.elapsed())
    }

    /// Drops the model when nothing used it for `after`; returns whether
    /// it did.
    pub fn release_idle(&self, after: Duration) -> bool {
        let mut slot = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let Some(loaded) = slot.as_mut() else {
            return false;
        };
        if loaded.last_used.elapsed() >= after {
            *slot = None;
            return true;
        }
        loaded.expire_streams();
        false
    }

    /// Drops the model now.
    pub fn unload(&self) {
        *self.inner.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_sample_is_decoded_once_with_one_pair_of_margins() {
        const SIZE: usize = 8960;
        let samples = vec![0.75; 55_001];
        let mut expected = audio::with_margins(&samples);
        expected.resize(expected.len().next_multiple_of(SIZE), 0.0);
        for final_audio in [true, false] {
            let mut pending = vec![0.0; audio::LEAD_IN_SAMPLES];
            let mut heard = Vec::new();
            let batches = if final_audio {
                &[3, 47_888, 7110][..]
            } else {
                &[55_001, 0][..]
            };
            let mut offset = 0;
            for (i, &len) in batches.iter().enumerate() {
                let end = offset + len;
                feed_blocks(
                    &mut pending,
                    &samples[offset..end],
                    i + 1 == batches.len(),
                    SIZE,
                    |block| {
                        assert_eq!(block.len(), SIZE);
                        heard.extend_from_slice(block);
                        Ok(())
                    },
                )
                .unwrap();
                offset = end;
                assert!(pending.len() < SIZE);
            }
            assert!(pending.is_empty());
            assert_eq!(heard, expected);
        }
    }

    #[test]
    fn a_missing_stream_cannot_restart_or_load_a_model_halfway_through() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path().to_str().unwrap());
        let engine = Engine::default();
        let spec = catalogue::model_or_default("");
        let send = |offset, is_final, audio: &[f32]| {
            engine.transcribe_chunk(
                &paths,
                spec,
                "auto",
                StreamChunk {
                    id: 1,
                    offset,
                    is_final,
                },
                audio,
            )
        };
        assert!(send(1, false, &[0.0]).unwrap().is_none());
        assert!(send(1, true, &[]).unwrap().is_none());
        assert!(send(1, false, &[]).is_err());
        assert!(send(audio::MAX_PCM_BYTES / 2, false, &[0.0]).is_err());
        assert_eq!(engine.loaded(), None);
    }

    #[test]
    #[ignore = "requires HIVE_HOME with the selected model and HIVE_VOICE_WAV with several seconds of English speech"]
    fn local_streaming_speech() {
        let paths = Paths::new(&std::env::var("HIVE_HOME").unwrap());
        let wav = std::fs::read(std::env::var("HIVE_VOICE_WAV").unwrap()).unwrap();
        let (audio, _) = audio::wav_to_samples(&wav).unwrap();
        let engine = Engine::default();
        let id =
            std::env::var("HIVE_VOICE_MODEL").unwrap_or_else(|_| catalogue::DEFAULT_MODEL.into());
        let spec = catalogue::model(&id).expect("known multilingual speech model");
        let batch = engine.transcribe(&paths, spec, "en", &audio).unwrap();
        let send = |offset, is_final, part: &[f32]| {
            engine
                .transcribe_chunk(
                    &paths,
                    spec,
                    "en",
                    StreamChunk {
                        id: 1,
                        offset,
                        is_final,
                    },
                    part,
                )
                .unwrap()
        };
        let mut offset = 0;
        let mut partial = String::new();
        for part in audio.chunks(16_000) {
            let t = send(offset, false, part).unwrap();
            assert_eq!(t.language, "en-US");
            assert!(t.text.starts_with(&partial));
            partial = t.text;
            eprintln!("partial: {partial}");
            assert!(send(offset, false, part).is_none());
            offset += part.len();
        }
        assert!(!partial.is_empty());
        let result = send(offset, true, &[]).unwrap();
        assert!(send(offset, true, &[]).is_none());
        assert_eq!(result.seconds, batch.seconds);
        assert!(result.text.starts_with(&partial));
        assert_eq!(result.model, spec.id);
        assert!(engine.loaded().is_some());
        eprintln!("final: {}\nbatch: {}", result.text, batch.text);
        engine.unload();
    }

    #[test]
    fn an_engine_starts_empty_and_refuses_a_model_that_is_not_set_up() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path().to_str().unwrap());
        let engine = Engine::default();
        assert_eq!(engine.loaded(), None);
        assert_eq!(engine.idle(), None);
        assert!(!engine.release_idle(Duration::ZERO));
        let spec = catalogue::model_or_default("");
        let err = engine.load(&paths, spec).unwrap_err().to_string();
        if catalogue::runtime().is_some() {
            assert!(err.contains("ONNX Runtime is not set up yet"), "{err}");
            assert!(err.contains("hive voice setup"), "{err}");
            // With the library in place but no model, the model is what is named.
            let rt = catalogue::runtime().unwrap();
            let lib = paths.runtime_library(rt);
            std::fs::create_dir_all(lib.parent().unwrap()).unwrap();
            std::fs::write(&lib, b"not a library").unwrap();
            let err = engine.load(&paths, spec).unwrap_err().to_string();
            assert!(err.contains("model is not set up yet"), "{err}");
        } else {
            assert!(err.contains("no ONNX Runtime build"), "{err}");
        }
        engine.unload();
        assert_eq!(engine.loaded(), None);
    }
}
