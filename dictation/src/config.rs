//! Settings, stored as TOML in ~/.config/kestrel-dictation/config.toml.

use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Whisper models offered in the settings page: (id, file name, size in MB, label).
pub const MODELS: &[(&str, &str, u64, &str)] = &[
    ("tiny.en", "ggml-tiny.en.bin", 78, "Tiny, English (78 MB, fastest)"),
    ("base.en", "ggml-base.en.bin", 148, "Base, English (148 MB, recommended)"),
    ("small.en", "ggml-small.en.bin", 488, "Small, English (488 MB, more accurate)"),
    ("medium.en", "ggml-medium.en.bin", 1533, "Medium, English (1.5 GB, very accurate)"),
    ("base", "ggml-base.bin", 148, "Base, any language (148 MB)"),
    ("small", "ggml-small.bin", 488, "Small, any language (488 MB)"),
    ("large-v3-turbo", "ggml-large-v3-turbo.bin", 1620, "Large v3 Turbo, any language (1.6 GB, best)"),
];

pub const MODEL_BASE_URL: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/";

pub fn model_file(id: &str) -> Option<&'static str> {
    MODELS.iter().find(|m| m.0 == id).map(|m| m.1)
}

/// English-only models ignore the language setting.
pub fn is_english_only(id: &str) -> bool {
    id.ends_with(".en")
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Output {
    /// Type into whatever window has keyboard focus.
    #[default]
    Type,
    /// Append each sentence to `output_file`.
    File,
}

/// Whole-word fix-up applied to what Whisper heard: "Cross" -> "Krahs".
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Replacement {
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub model: String,
    /// Microphone by name; empty means the system default.
    pub input_device: String,
    /// Whisper language code, or "auto". Only used by multilingual models.
    pub language: String,
    /// 0.0 (picks up everything) to 1.0 (needs a clear voice).
    pub sensitivity: f64,
    /// Pause length that ends a sentence.
    pub silence_ms: u64,
    pub output: Output,
    pub output_file: String,
    /// Names and unusual words. Given to Whisper as a prompt, which makes it
    /// prefer these spellings when it hears something close.
    pub vocabulary: Vec<String>,
    /// Applied after transcription, case-insensitive, whole words only.
    pub replacements: Vec<Replacement>,
    /// Free the model (and its VRAM) after this long without dictating. 0 = never.
    pub unload_after_minutes: u64,
    pub threads: u32,
    /// "auto" (a discrete GPU if there is one, else the integrated one),
    /// "integrated", or "cpu".
    pub gpu: String,
    /// Set once the service has claimed Meta+D, so a later rebinding by the
    /// user in System Settings is never undone.
    pub shortcut_handover_done: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            model: "base.en".into(),
            input_device: String::new(),
            language: "auto".into(),
            sensitivity: 0.5,
            silence_ms: 600,
            output: Output::Type,
            output_file: String::new(),
            vocabulary: Vec::new(),
            replacements: Vec::new(),
            unload_after_minutes: 10,
            threads: std::thread::available_parallelism()
                .map(|n| (n.get() as u32).clamp(1, 8))
                .unwrap_or(4),
            gpu: "auto".into(),
            shortcut_handover_done: false,
        }
    }
}

impl Config {
    pub fn load() -> Self {
        match std::fs::read_to_string(config_path()) {
            Ok(s) => toml::from_str(&s).unwrap_or_else(|e| {
                log::warn!("Ignoring unreadable {}: {}", config_path().display(), e);
                Config::default()
            }),
            Err(_) => Config::default(),
        }
    }

    pub fn save(&self) -> Result<()> {
        let path = config_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, toml::to_string_pretty(self)?)?;
        Ok(())
    }

    pub fn model_path(&self) -> PathBuf {
        models_dir().join(model_file(&self.model).unwrap_or("ggml-base.en.bin"))
    }

    /// What to pass to Whisper as the language.
    pub fn whisper_language(&self) -> String {
        if is_english_only(&self.model) || self.language.is_empty() {
            "en".into()
        } else {
            self.language.clone()
        }
    }
}

pub fn models_dir() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("kestrel-dictation")
        .join("models")
}

fn config_path() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("kestrel-dictation")
        .join("config.toml")
}
