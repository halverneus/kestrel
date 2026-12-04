use anyhow::Result;
use std::path::Path;
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

pub struct Transcriber {
    ctx: WhisperContext,
    n_threads: u32,
    language: String,
}

impl Transcriber {
    pub fn new(model_path: &Path, n_threads: u32, language: &str, gpu: &str) -> Result<Self> {
        log::info!("Loading Whisper model: {}", model_path.display());

        let mut params = WhisperContextParameters::default();
        match pick_gpu(gpu) {
            Some((index, name)) => {
                log::info!("Using GPU {index}: {name}");
                params.use_gpu(true);
                params.gpu_device(index);
            }
            None => {
                log::info!("Using the CPU.");
                params.use_gpu(false);
            }
        }

        // WhisperContext::new_with_params accepts anything that implements AsRef<Path>
        let ctx = WhisperContext::new_with_params(model_path, params)
            .map_err(|e| anyhow::anyhow!("Failed to load '{}': {:?}", model_path.display(), e))?;

        log::info!("Model loaded.");
        Ok(Self {
            ctx,
            n_threads,
            language: language.to_string(),
        })
    }

    /// Transcribe 16 kHz mono f32 audio. Returns cleaned text, or None if
    /// nothing useful was recognised.
    pub fn transcribe(&mut self, audio: &[f32], context: &str) -> Result<Option<String>> {
        let mut state = self.ctx.create_state()?;

        let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        params.set_n_threads(self.n_threads as i32);
        params.set_language(Some(&self.language));
        params.set_print_special(false);
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_timestamps(false);
        params.set_single_segment(true);
        params.set_no_speech_thold(0.6);
        if !context.trim().is_empty() {
            params.set_initial_prompt(context.trim());
        }

        state.full(params, audio)?;

        // full_n_segments() returns c_int (i32) directly in whisper-rs 0.16
        let n = state.full_n_segments();
        let mut text = String::new();
        for i in 0..n {
            if let Some(seg) = state.get_segment(i) {
                // to_str_lossy never fails (replaces invalid UTF-8 with replacement char)
                if let Ok(s) = seg.to_str_lossy() {
                    text.push_str(&s);
                }
            }
        }

        Ok(clean_text(&text))
    }
}

/// Filter Whisper hallucinations and normalise whitespace.
fn clean_text(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    // "[BLANK_AUDIO]", "[inaudible]", etc.
    if s.starts_with('[') && s.ends_with(']') {
        return None;
    }
    // "(background noise)", "(silence)", etc.
    if s.starts_with('(') && s.ends_with(')') {
        return None;
    }
    // Common hallucinations on silent/noise-only audio
    let lower = s.to_lowercase();
    let hallucinations = [
        "thank you for watching",
        "thanks for watching",
        "thank you.",
        "thanks.",
    ];
    for h in hallucinations {
        if lower == h {
            return None;
        }
    }
    Some(s.trim_start().to_string())
}

/// Choose a GPU by kind rather than by number. ggml lists GPUs in Vulkan's
/// order, which on this laptop puts the Intel iGPU first; the RTX 3060 is
/// about 6x faster (0.2 s vs 1.3 s for 7 s of speech with base.en).
///
/// Returns the index among GPU-like devices, which is what whisper.cpp's
/// `gpu_device` counts, plus the device's description.
fn pick_gpu(preference: &str) -> Option<(i32, String)> {
    use whisper_rs_sys as sys;
    if preference == "cpu" {
        return None;
    }
    let mut gpus = Vec::new();
    // SAFETY: ggml's device registry is process-global and read-only here;
    // the returned strings live as long as the registry.
    unsafe {
        for i in 0..sys::ggml_backend_dev_count() {
            let dev = sys::ggml_backend_dev_get(i);
            let kind = sys::ggml_backend_dev_type(dev);
            if kind == sys::ggml_backend_dev_type_GGML_BACKEND_DEVICE_TYPE_GPU
                || kind == sys::ggml_backend_dev_type_GGML_BACKEND_DEVICE_TYPE_IGPU
            {
                let desc = std::ffi::CStr::from_ptr(sys::ggml_backend_dev_description(dev))
                    .to_string_lossy()
                    .into_owned();
                let discrete = kind == sys::ggml_backend_dev_type_GGML_BACKEND_DEVICE_TYPE_GPU;
                gpus.push((gpus.len() as i32, desc, discrete));
            }
        }
    }
    let want_discrete = preference != "integrated";
    gpus.iter()
        .find(|g| g.2 == want_discrete)
        .or_else(|| gpus.first())
        .map(|g| (g.0, g.1.clone()))
}
