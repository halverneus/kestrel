//! The dictation engine: one session at a time, a cached Whisper model, and a
//! status snapshot that the D-Bus layer publishes.
//!
//! Threads per session:
//!   cpal callback -> VAD thread (cuts speech into sentences)
//!                 -> Whisper thread (transcribes, then types or appends)
//! Stopping drops the audio stream; the VAD thread flushes what it heard and
//! the Whisper thread finishes that last sentence before exiting, so speaking
//! and then pressing Meta+D straight away does not lose the sentence.

use crate::config::{self, Config, Output, MODELS};
use crate::desktop::Desktop;
use crate::transcriber::Transcriber;
use crate::{audio, downloader, text, typer, vad};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Downloading,
    Loading,
    Listening,
    Error,
}

impl Phase {
    pub fn as_str(self) -> &'static str {
        match self {
            Phase::Idle => "idle",
            Phase::Downloading => "downloading",
            Phase::Loading => "loading",
            Phase::Listening => "listening",
            Phase::Error => "error",
        }
    }
}

/// Everything the UI shows. Cloned out under the lock and published whole.
#[derive(Debug, Clone)]
pub struct Snapshot {
    pub phase: Phase,
    /// True while Whisper is working on a sentence.
    pub busy: bool,
    pub status: String,
    pub last_text: String,
    pub download_progress: f64,
    pub config: Config,
    pub devices: Vec<String>,
    pub installed_models: Vec<String>,
}

struct Session {
    id: u64,
    active: Arc<AtomicBool>,
    /// Dropping the stream stops capture and lets the VAD thread wind down.
    _stream: cpal::Stream,
}

struct Inner {
    snap: Snapshot,
    session: Option<Session>,
    /// A model download is running; start dictating when it finishes.
    start_after_download: bool,
    last_activity: Instant,
}

struct LoadedModel {
    path: PathBuf,
    language: String,
    transcriber: Transcriber,
}

pub struct Engine {
    inner: Mutex<Inner>,
    model: Mutex<Option<LoadedModel>>,
    /// Which model is loaded, readable without waiting on `model` (held for a
    /// whole transcription).
    loaded_key: Mutex<Option<(PathBuf, String)>>,
    next_session: AtomicU64,
    changed: mpsc::Sender<()>,
    pub desktop: Desktop,
}

impl Engine {
    pub fn new(config: Config, changed: mpsc::Sender<()>, desktop: Desktop) -> Arc<Self> {
        let installed_models = installed_models();
        let engine = Arc::new(Self {
            inner: Mutex::new(Inner {
                snap: Snapshot {
                    phase: Phase::Idle,
                    busy: false,
                    status: String::new(),
                    last_text: String::new(),
                    download_progress: 0.0,
                    config,
                    devices: vec!["Default".into()],
                    installed_models,
                },
                session: None,
                start_after_download: false,
                last_activity: Instant::now(),
            }),
            model: Mutex::new(None),
            loaded_key: Mutex::new(None),
            next_session: AtomicU64::new(1),
            changed,
            desktop,
        });
        engine.refresh_status_text();
        engine.refresh_devices();
        engine.spawn_janitor();
        engine
    }

    pub fn snapshot(&self) -> Snapshot {
        self.inner.lock().unwrap().snap.clone()
    }

    fn update(&self, f: impl FnOnce(&mut Inner)) {
        f(&mut self.inner.lock().unwrap());
        let _ = self.changed.send(());
    }

    // ── Commands ────────────────────────────────────────────────────────────

    pub fn toggle(self: &Arc<Self>) {
        let (phase, pending) = {
            let i = self.inner.lock().unwrap();
            (i.snap.phase, i.start_after_download)
        };
        match phase {
            Phase::Listening | Phase::Loading => self.stop(),
            // Pressing the shortcut again during the first download cancels
            // the "start when ready", not the download.
            Phase::Downloading if pending => {
                self.update(|i| i.start_after_download = false);
                self.desktop.osd("microphone-sensitivity-muted", "Dictation off");
            }
            Phase::Downloading => self.update(|i| i.start_after_download = true),
            Phase::Idle | Phase::Error => self.start(),
        }
    }

    pub fn start(self: &Arc<Self>) {
        let mut inner = self.inner.lock().unwrap();
        if inner.snap.phase == Phase::Downloading {
            inner.start_after_download = true;
            return;
        }
        if inner.session.is_some() {
            return;
        }
        let config = inner.snap.config.clone();

        if config.output == Output::File && config.output_file.trim().is_empty() {
            drop(inner);
            self.fail("Choose a file to write to in the Dictation settings.");
            return;
        }

        if !config.model_path().exists() {
            inner.start_after_download = true;
            drop(inner);
            self.download_model();
            return;
        }

        let id = self.next_session.fetch_add(1, Ordering::Relaxed);
        let active = Arc::new(AtomicBool::new(true));
        let (audio_tx, audio_rx) = mpsc::sync_channel::<Vec<f32>>(512);
        let (segment_tx, segment_rx) = mpsc::sync_channel::<Vec<f32>>(8);

        let stream = match audio::start_capture(&config.input_device, audio_tx) {
            Ok(s) => s,
            Err(e) => {
                drop(inner);
                self.fail(&format!("Couldn't open the microphone. Is one plugged in and turned on? ({e})"));
                return;
            }
        };

        let model_ready = self.loaded_key.lock().unwrap().as_ref()
            == Some(&(config.model_path(), config.whisper_language()));

        inner.session = Some(Session { id, active: active.clone(), _stream: stream });
        inner.snap.phase = if model_ready { Phase::Listening } else { Phase::Loading };
        inner.snap.status = if model_ready { "Listening".into() } else { "Loading the speech model…".into() };
        inner.last_activity = Instant::now();
        drop(inner);
        let _ = self.changed.send(());
        self.desktop.osd("audio-input-microphone", "Dictation on");
        log::info!("Dictation started (session {id}).");

        {
            let config = config.clone();
            thread::Builder::new()
                .name("vad".into())
                .spawn(move || run_vad(audio_rx, segment_tx, active, &config))
                .expect("spawn vad thread");
        }
        let engine = self.clone();
        thread::Builder::new()
            .name("whisper".into())
            .spawn(move || engine.run_whisper(id, segment_rx, config))
            .expect("spawn whisper thread");
    }

    pub fn stop(&self) {
        let session = {
            let mut i = self.inner.lock().unwrap();
            let s = i.session.take();
            if s.is_some() {
                i.snap.phase = Phase::Idle;
                i.snap.status = "Ready".into();
                i.last_activity = Instant::now();
            }
            s
        };
        if let Some(s) = session {
            s.active.store(false, Ordering::Relaxed);
            drop(s); // stops capture
            let _ = self.changed.send(());
            self.desktop.osd("microphone-sensitivity-muted", "Dictation off");
            log::info!("Dictation stopped.");
        }
    }

    pub fn download_model(self: &Arc<Self>) {
        let (id, file) = {
            let mut i = self.inner.lock().unwrap();
            // Phase doubles as the download state, so a download during a
            // session would clobber "listening". The UI only offers it when idle.
            if i.snap.phase == Phase::Downloading || i.session.is_some() {
                return;
            }
            let id = i.snap.config.model.clone();
            let Some(file) = config::model_file(&id) else { return };
            let label = MODELS.iter().find(|m| m.0 == id).map(|m| m.3).unwrap_or("");
            i.snap.phase = Phase::Downloading;
            i.snap.download_progress = 0.0;
            i.snap.status = format!("Downloading the speech model: {label}");
            (id, file)
        };
        let _ = self.changed.send(());
        self.desktop.osd("download", "Downloading the speech model…");

        let engine = self.clone();
        thread::Builder::new()
            .name("download".into())
            .spawn(move || {
                let dest = config::models_dir().join(file);
                let url = format!("{}{}", config::MODEL_BASE_URL, file);
                let mut last_pct = -1i64;
                let result = downloader::download(&url, &dest, |done, total| {
                    if let Some(total) = total.filter(|t| *t > 0) {
                        let frac = done as f64 / total as f64;
                        let pct = (frac * 100.0) as i64;
                        if pct != last_pct {
                            last_pct = pct;
                            engine.update(|i| i.snap.download_progress = frac);
                        }
                    }
                });
                let start = match result {
                    Ok(()) => {
                        log::info!("Downloaded model {id} to {}", dest.display());
                        let mut i = engine.inner.lock().unwrap();
                        i.snap.phase = Phase::Idle;
                        i.snap.download_progress = 1.0;
                        i.snap.installed_models = installed_models();
                        std::mem::take(&mut i.start_after_download)
                    }
                    Err(e) => {
                        log::error!("Model download failed: {e:#}");
                        engine.inner.lock().unwrap().start_after_download = false;
                        engine.update(|i| i.snap.phase = Phase::Idle);
                        engine.fail(&format!("Couldn't download the speech model: {e}"));
                        return;
                    }
                };
                engine.refresh_status_text();
                let _ = engine.changed.send(());
                if start {
                    engine.start();
                }
            })
            .expect("spawn download thread");
    }

    /// Re-read the list of microphones. ALSA enumeration is slow, so it runs
    /// off the D-Bus thread and is cached.
    pub fn refresh_devices(self: &Arc<Self>) {
        let engine = self.clone();
        thread::spawn(move || {
            let devices = audio::list_input_devices();
            engine.update(|i| i.snap.devices = devices);
        });
    }

    pub fn configure(self: &Arc<Self>, f: impl FnOnce(&mut Config)) {
        let model_changed;
        {
            let mut i = self.inner.lock().unwrap();
            let before = i.snap.config.clone();
            f(&mut i.snap.config);
            if let Err(e) = i.snap.config.save() {
                log::error!("Couldn't save settings: {e}");
            }
            model_changed = before.model != i.snap.config.model;
        }
        if model_changed {
            // Free the old model's memory now rather than at the next start.
            if self.inner.lock().unwrap().session.is_none() {
                if let Ok(mut m) = self.model.try_lock() {
                    *m = None;
                    *self.loaded_key.lock().unwrap() = None;
                }
            }
        }
        self.refresh_status_text();
        let _ = self.changed.send(());
    }

    // ── Internals ───────────────────────────────────────────────────────────

    fn fail(&self, message: &str) {
        log::error!("{message}");
        self.update(|i| {
            i.snap.phase = Phase::Error;
            i.snap.status = message.to_string();
        });
        self.desktop.notify("Dictation", message);
    }

    fn refresh_status_text(&self) {
        self.update(|i| {
            if i.snap.phase != Phase::Idle {
                return;
            }
            i.snap.status = if i.snap.config.model_path().exists() {
                "Ready".into()
            } else {
                "The speech model downloads the first time you start dictation.".into()
            };
        });
    }

    fn newer_session_than(&self, id: u64) -> bool {
        matches!(&self.inner.lock().unwrap().session, Some(s) if s.id != id)
    }

    fn is_current(&self, id: u64) -> bool {
        matches!(&self.inner.lock().unwrap().session, Some(s) if s.id == id)
    }

    fn run_whisper(self: Arc<Self>, id: u64, segments: mpsc::Receiver<Vec<f32>>, config: Config) {
        let path = config.model_path();
        let language = config.whisper_language();

        // Load (or reuse) the model. Audio is already being captured, so
        // anything said during the load is queued, not lost.
        {
            let mut m = self.model.lock().unwrap();
            let reusable = matches!(&*m, Some(l) if l.path == path && l.language == language);
            if !reusable {
                *m = None; // free the old one before loading the new one
                *self.loaded_key.lock().unwrap() = None;
                match Transcriber::new(&path, config.threads, &language, &config.gpu) {
                    Ok(t) => {
                        *m = Some(LoadedModel { path: path.clone(), language: language.clone(), transcriber: t });
                        *self.loaded_key.lock().unwrap() = Some((path.clone(), language.clone()));
                    }
                    Err(e) => {
                        drop(m);
                        if self.is_current(id) {
                            self.stop_silently();
                            self.fail(&format!("Couldn't load the speech model: {e}"));
                        }
                        return;
                    }
                }
            }
        }
        if self.is_current(id) {
            self.update(|i| {
                if i.snap.phase == Phase::Loading {
                    i.snap.phase = Phase::Listening;
                    i.snap.status = "Listening".into();
                }
            });
        }

        // What this session has typed so far, handed to Whisper as context so a
        // sentence resumed after a pause reads as a continuation.
        let mut context = String::new();
        for segment in segments {
            // After a stop, the last sentence is still typed, unless a newer
            // session has begun (its text would interleave with ours).
            if self.newer_session_than(id) {
                break;
            }
            self.update(|i| if !matches!(&i.session, Some(s) if s.id != id) { i.snap.busy = true });
            let result = {
                let mut m = self.model.lock().unwrap();
                match m.as_mut() {
                    Some(l) => l.transcriber.transcribe(&segment, &text::whisper_prompt(&config.vocabulary, &context)),
                    None => Ok(None),
                }
            };
            match result {
                Ok(Some(heard)) => {
                    let text = text::apply_replacements(&heard, &config.replacements);
                    if text != heard {
                        log::info!("Heard: {heard:?} -> {text:?}");
                    } else {
                        log::info!("Heard: {text:?}");
                    }
                    context.push_str(&text);
                    context.push(' ');
                    if context.len() > 600 {
                        let cut = context.len() - 400;
                        let cut = (cut..context.len()).find(|&i| context.is_char_boundary(i)).unwrap_or(0);
                        context.drain(..cut);
                    }
                    let delivered = match config.output {
                        Output::Type => typer::type_text(&format!("{text} ")).map_err(|e| format!("{e:#}")),
                        Output::File => append_to_file(&config.output_file, &text),
                    };
                    match delivered {
                        Ok(()) => self.update(|i| {
                            i.snap.last_text = text;
                            i.last_activity = Instant::now();
                            if !matches!(&i.session, Some(s) if s.id != id) {
                                i.snap.busy = false;
                            }
                        }),
                        Err(e) => {
                            self.update(|i| if !matches!(&i.session, Some(s) if s.id != id) { i.snap.busy = false });
                            self.stop_silently();
                            self.fail(&format!("Heard you, but couldn't type it: {e}"));
                            return;
                        }
                    }
                }
                Ok(None) => self.update(|i| if !matches!(&i.session, Some(s) if s.id != id) { i.snap.busy = false }),
                Err(e) => {
                    log::error!("Transcription failed: {e:#}");
                    self.update(|i| if !matches!(&i.session, Some(s) if s.id != id) { i.snap.busy = false });
                }
            }
        }
        log::info!("Session {id} finished.");
    }

    /// End the session without the "Dictation off" OSD (an error is about to
    /// be reported instead).
    fn stop_silently(&self) {
        let mut i = self.inner.lock().unwrap();
        if let Some(s) = i.session.take() {
            s.active.store(false, Ordering::Relaxed);
        }
    }

    /// Drops the model after a stretch of not dictating, so it isn't holding
    /// VRAM all day.
    fn spawn_janitor(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        thread::Builder::new()
            .name("janitor".into())
            .spawn(move || loop {
                thread::sleep(Duration::from_secs(30));
                let Some(engine) = weak.upgrade() else { return };
                let expired = {
                    let i = engine.inner.lock().unwrap();
                    let minutes = i.snap.config.unload_after_minutes;
                    i.session.is_none()
                        && minutes > 0
                        && i.last_activity.elapsed() > Duration::from_secs(minutes * 60)
                };
                if expired {
                    if let Ok(mut m) = engine.model.try_lock() {
                        *engine.loaded_key.lock().unwrap() = None;
                        if m.take().is_some() {
                            log::info!("Unloaded the speech model after being idle.");
                        }
                    }
                }
            })
            .expect("spawn janitor thread");
    }
}

pub fn installed_models() -> Vec<String> {
    let dir = config::models_dir();
    MODELS
        .iter()
        .filter(|m| dir.join(m.1).exists())
        .map(|m| m.0.to_string())
        .collect()
}

// ── VAD thread ──────────────────────────────────────────────────────────────

const MIN_SPEECH_SAMPLES: usize = 8_000; // 0.5 s at 16 kHz
const MIN_FINAL_SAMPLES: usize = 3_200; // 0.2 s: the last words before Meta+D
const MAX_SPEECH_SAMPLES: usize = 16_000 * 25; // Whisper works on <= 30 s windows

fn run_vad(
    audio_rx: mpsc::Receiver<Vec<f32>>,
    segment_tx: mpsc::SyncSender<Vec<f32>>,
    active: Arc<AtomicBool>,
    config: &Config,
) {
    let mut vad = vad::Vad::new(config.sensitivity as f32).expect("energy VAD cannot fail");
    let silence_frames_needed = (config.silence_ms / 32).max(5) as u32;
    let mut speech: Vec<f32> = Vec::new();
    let mut silence_frames = 0u32;

    // A piece shorter than MIN_SPEECH_SAMPLES ("into consideration" after a
    // breath) used to be thrown away. Now it stays in the buffer and joins the
    // next piece; only the final flush sends a short one on its own.
    let flush = |buf: &mut Vec<f32>, last: bool| {
        if buf.len() >= MIN_SPEECH_SAMPLES || (last && buf.len() >= MIN_FINAL_SAMPLES) {
            // Blocking: never drop speech. Only fails once Whisper has gone.
            if segment_tx.send(std::mem::take(buf)).is_err() {
                log::warn!("Dropped a sentence: the transcriber has stopped.");
            }
        }
    };

    loop {
        match audio_rx.recv_timeout(Duration::from_millis(100)) {
            Ok(chunk) => {
                for (is_speech, frame) in vad.feed(&chunk) {
                    if is_speech {
                        silence_frames = 0;
                        speech.extend_from_slice(&frame);
                        if speech.len() >= MAX_SPEECH_SAMPLES {
                            flush(&mut speech, false);
                        }
                    } else if !speech.is_empty() {
                        speech.extend_from_slice(&frame);
                        silence_frames += 1;
                        if silence_frames >= silence_frames_needed {
                            flush(&mut speech, false);
                            silence_frames = 0;
                        }
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) if active.load(Ordering::Relaxed) => {}
            Err(_) => break,
        }
    }
    flush(&mut speech, true);
}

fn append_to_file(path: &str, text: &str) -> Result<(), String> {
    use std::io::Write;
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .and_then(|mut f| write!(f, "{text} "))
        .map_err(|e| format!("couldn't write to {path}: {e}"))
}
