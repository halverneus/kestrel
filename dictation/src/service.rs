//! The D-Bus face of the engine: org.kestrel.Dictation1 at /org/kestrel/Dictation.
//!
//! Properties are read-only; settings change through Set* methods, which is
//! far easier to call from QML than Properties.Set with typed variants.

use crate::config::{self, Output, MODELS};
use crate::engine::{Engine, Snapshot};
use crate::text;
use std::collections::HashMap;
use std::sync::{mpsc, Arc};
use zbus::blocking::Connection;
use zbus::interface;
use zbus::zvariant::Value;

pub const BUS_NAME: &str = "org.kestrel.Dictation";
pub const PATH: &str = "/org/kestrel/Dictation";
pub const IFACE: &str = "org.kestrel.Dictation1";

pub struct Service {
    pub engine: Arc<Engine>,
}

#[interface(name = "org.kestrel.Dictation1")]
impl Service {
    fn toggle(&self) {
        self.engine.toggle();
    }
    fn start(&self) {
        self.engine.start();
    }
    fn stop(&self) {
        self.engine.stop();
    }
    fn download_model(&self) {
        self.engine.download_model();
    }
    fn refresh_devices(&self) {
        self.engine.refresh_devices();
    }

    fn set_model(&self, id: String) -> zbus::fdo::Result<()> {
        if config::model_file(&id).is_none() {
            return Err(zbus::fdo::Error::InvalidArgs(format!("unknown model {id}")));
        }
        self.engine.configure(|c| c.model = id);
        Ok(())
    }
    fn set_input_device(&self, name: String) {
        let name = if name == "Default" { String::new() } else { name };
        self.engine.configure(|c| c.input_device = name);
    }
    fn set_language(&self, code: String) {
        self.engine.configure(|c| c.language = code);
    }
    /// A decimal string, 0 to 1. A string because QML numbers can reach D-Bus
    /// as either an int or a double, and a typed argument would reject one.
    fn set_sensitivity(&self, value: String) -> zbus::fdo::Result<()> {
        let v: f64 = value
            .trim()
            .parse()
            .map_err(|_| zbus::fdo::Error::InvalidArgs(format!("not a number: {value}")))?;
        self.engine.configure(|c| c.sensitivity = v.clamp(0.0, 1.0));
        Ok(())
    }
    fn set_output(&self, mode: String) -> zbus::fdo::Result<()> {
        let mode = match mode.as_str() {
            "type" => Output::Type,
            "file" => Output::File,
            _ => return Err(zbus::fdo::Error::InvalidArgs(format!("unknown output {mode}"))),
        };
        self.engine.configure(|c| c.output = mode);
        Ok(())
    }
    fn set_output_file(&self, path: String) {
        self.engine.configure(|c| c.output_file = path);
    }
    /// Names and words, one per line.
    fn set_vocabulary(&self, words: String) {
        self.engine.configure(|c| c.vocabulary = text::parse_vocabulary(&words));
    }
    /// `heard -> typed`, one per line.
    fn set_replacements(&self, lines: String) {
        self.engine.configure(|c| c.replacements = text::parse_replacements(&lines));
    }

    /// idle, downloading, loading, listening or error.
    #[zbus(property)]
    fn state(&self) -> String {
        self.engine.snapshot().phase.as_str().into()
    }
    #[zbus(property)]
    fn busy(&self) -> bool {
        self.engine.snapshot().busy
    }
    #[zbus(property)]
    fn status_text(&self) -> String {
        self.engine.snapshot().status
    }
    #[zbus(property)]
    fn last_text(&self) -> String {
        self.engine.snapshot().last_text
    }
    #[zbus(property)]
    fn download_progress(&self) -> f64 {
        self.engine.snapshot().download_progress
    }
    #[zbus(property)]
    fn model(&self) -> String {
        self.engine.snapshot().config.model
    }
    #[zbus(property)]
    fn model_ids(&self) -> Vec<String> {
        MODELS.iter().map(|m| m.0.to_string()).collect()
    }
    #[zbus(property)]
    fn model_names(&self) -> Vec<String> {
        MODELS.iter().map(|m| m.3.to_string()).collect()
    }
    #[zbus(property)]
    fn installed_models(&self) -> Vec<String> {
        self.engine.snapshot().installed_models
    }
    #[zbus(property)]
    fn input_device(&self) -> String {
        let d = self.engine.snapshot().config.input_device;
        if d.is_empty() { "Default".into() } else { d }
    }
    #[zbus(property)]
    fn input_devices(&self) -> Vec<String> {
        self.engine.snapshot().devices
    }
    #[zbus(property)]
    fn language(&self) -> String {
        self.engine.snapshot().config.language
    }
    #[zbus(property)]
    fn sensitivity(&self) -> f64 {
        self.engine.snapshot().config.sensitivity
    }
    #[zbus(property)]
    fn output(&self) -> String {
        match self.engine.snapshot().config.output {
            Output::Type => "type".into(),
            Output::File => "file".into(),
        }
    }
    #[zbus(property)]
    fn output_file(&self) -> String {
        self.engine.snapshot().config.output_file
    }
    #[zbus(property)]
    fn vocabulary(&self) -> String {
        text::format_vocabulary(&self.engine.snapshot().config.vocabulary)
    }
    #[zbus(property)]
    fn replacements(&self) -> String {
        text::format_replacements(&self.engine.snapshot().config.replacements)
    }
}

/// Publish every property whenever the engine says something changed.
/// Bursts (download progress) are coalesced.
pub fn run_notifier(conn: Connection, engine: Arc<Engine>, changed: mpsc::Receiver<()>) {
    std::thread::Builder::new()
        .name("notifier".into())
        .spawn(move || {
            let mut last: Option<HashMap<&'static str, Value<'static>>> = None;
            while changed.recv().is_ok() {
                while changed.try_recv().is_ok() {}
                let props = properties(&engine.snapshot());
                let diff: HashMap<&str, &Value> = props
                    .iter()
                    .filter(|(k, v)| last.as_ref().and_then(|l| l.get(*k)) != Some(*v))
                    .map(|(k, v)| (*k, v))
                    .collect();
                if !diff.is_empty() {
                    let invalidated: Vec<&str> = vec![];
                    if let Err(e) = conn.emit_signal(
                        None::<&str>,
                        PATH,
                        "org.freedesktop.DBus.Properties",
                        "PropertiesChanged",
                        &(IFACE, diff, invalidated),
                    ) {
                        log::warn!("Couldn't publish state: {e}");
                    }
                }
                last = Some(props);
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        })
        .expect("spawn notifier thread");
}

fn properties(s: &Snapshot) -> HashMap<&'static str, Value<'static>> {
    let mut m = HashMap::new();
    m.insert("State", Value::from(s.phase.as_str().to_string()));
    m.insert("Busy", Value::from(s.busy));
    m.insert("StatusText", Value::from(s.status.clone()));
    m.insert("LastText", Value::from(s.last_text.clone()));
    m.insert("DownloadProgress", Value::from(s.download_progress));
    m.insert("Model", Value::from(s.config.model.clone()));
    m.insert("InstalledModels", Value::from(s.installed_models.clone()));
    let device = if s.config.input_device.is_empty() { "Default".to_string() } else { s.config.input_device.clone() };
    m.insert("InputDevice", Value::from(device));
    m.insert("InputDevices", Value::from(s.devices.clone()));
    m.insert("Language", Value::from(s.config.language.clone()));
    m.insert("Sensitivity", Value::from(s.config.sensitivity));
    let output = match s.config.output { Output::Type => "type", Output::File => "file" };
    m.insert("Output", Value::from(output.to_string()));
    m.insert("OutputFile", Value::from(s.config.output_file.clone()));
    m.insert("Vocabulary", Value::from(text::format_vocabulary(&s.config.vocabulary)));
    m.insert("Replacements", Value::from(text::format_replacements(&s.config.replacements)));
    m
}
