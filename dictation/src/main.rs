//! kestrel-dictation: speech-to-text for KDE Plasma.
//!
//!   kestrel-dictation            run the service (normally started by systemd)
//!   kestrel-dictation toggle     start or stop dictation (what Meta+D runs)
//!   kestrel-dictation start|stop
//!   kestrel-dictation status
//!   kestrel-dictation type TEXT  type TEXT into the focused window (diagnostic)
//!   kestrel-dictation transcribe < audio.f32   transcribe raw 16 kHz audio (diagnostic)

mod audio;
mod config;
mod desktop;
mod downloader;
mod engine;
mod service;
mod text;
mod transcriber;
mod typer;
mod vad;

use anyhow::{bail, Context, Result};
use std::sync::mpsc;
use zbus::blocking::Connection;

fn main() -> Result<()> {
    env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("info,zbus=warn,tracing=warn"),
    )
    .format_timestamp(None)
    .init();

    let arg = std::env::args().nth(1).unwrap_or_default();
    match arg.as_str() {
        "" | "daemon" | "--daemon" => run_service(),
        "toggle" => call("Toggle"),
        "start" => call("Start"),
        "stop" => call("Stop"),
        "status" => status(),
        // Diagnostic: transcribe 16 kHz mono f32le audio from stdin with the
        // configured model (e.g. ffmpeg -i x.wav -f f32le -ac 1 -ar 16000 -).
        "transcribe" => transcribe_stdin(),
        // Diagnostic: type text into the focused window the way dictation does.
        "type" => typer::type_text(&std::env::args().skip(2).collect::<Vec<_>>().join(" ")),
        "-h" | "--help" | "help" => {
            println!("usage: kestrel-dictation [daemon | toggle | start | stop | status]");
            Ok(())
        }
        other => bail!("unknown command {other:?} (try --help)"),
    }
}

/// Ask the running service to do something. D-Bus activation starts it if
/// it isn't running.
fn call(method: &str) -> Result<()> {
    let conn = Connection::session()?;
    conn.call_method(Some(service::BUS_NAME), service::PATH, Some(service::IFACE), method, &())
        .with_context(|| format!("calling {method} on {}", service::BUS_NAME))?;
    Ok(())
}

fn status() -> Result<()> {
    let conn = Connection::session()?;
    let proxy = zbus::blocking::Proxy::new(&conn, service::BUS_NAME, service::PATH, service::IFACE)?;
    let state: String = proxy.get_property("State")?;
    let text: String = proxy.get_property("StatusText")?;
    println!("{state}: {text}");
    Ok(())
}

fn transcribe_stdin() -> Result<()> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::io::stdin().read_to_end(&mut bytes)?;
    let audio: Vec<f32> = bytes.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
    let config = config::Config::load();
    let started = std::time::Instant::now();
    let mut t = transcriber::Transcriber::new(&config.model_path(), config.threads, &config.whisper_language(), &config.gpu)?;
    let loaded = started.elapsed();
    let prompt = text::whisper_prompt(&config.vocabulary, "");
    let text = t.transcribe(&audio, &prompt)?.map(|s| text::apply_replacements(&s, &config.replacements));
    eprintln!("model load {:?}, transcription {:?} for {:.1}s of audio",
        loaded, started.elapsed() - loaded, audio.len() as f64 / 16_000.0);
    println!("{}", text.unwrap_or_default());
    Ok(())
}

fn run_service() -> Result<()> {
    let config = config::Config::load();
    let handover_done = config.shortcut_handover_done;
    let (changed_tx, changed_rx) = mpsc::channel();
    let (desktop, desktop_queue) = desktop::Desktop::new();
    let engine = engine::Engine::new(config, changed_tx, desktop.clone());

    let conn = Connection::session().context("no D-Bus session bus")?;
    conn.object_server()
        .at(service::PATH, service::Service { engine: engine.clone() })?;
    if let Err(e) = conn.request_name(service::BUS_NAME) {
        bail!("{} is already running ({e})", service::BUS_NAME);
    }
    log::info!("Dictation service ready on {}.", service::BUS_NAME);

    desktop_queue.run(conn.clone());
    service::run_notifier(conn.clone(), engine.clone(), changed_rx);

    if !handover_done {
        let engine = engine.clone();
        desktop.claim_shortcut(move |ok| {
            // Done either way: if someone else owns Meta+D we say so once and
            // leave the choice to System Settings, rather than fight every login.
            engine.configure(|c| c.shortcut_handover_done = true);
            if !ok {
                engine.desktop.notify(
                    "Dictation",
                    "Meta+D is taken by another shortcut. Pick a dictation shortcut in System Settings → Keyboard → Shortcuts.",
                );
            }
        });
    }

    loop {
        std::thread::park();
    }
}
