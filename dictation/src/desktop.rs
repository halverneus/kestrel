//! Talking to Plasma: the on-screen display, notifications, and the one-time
//! Meta+D handover in kglobalaccel.
//!
//! All of it runs on one thread with its own queue. D-Bus calls made from
//! inside one of our own D-Bus method handlers would block the connection's
//! executor and deadlock, so handlers only ever enqueue.

use std::collections::HashMap;
use std::sync::mpsc;
use std::time::Duration;
use zbus::blocking::Connection;
use zbus::zvariant::Value;

/// Qt::META | Qt::Key_D, as kglobalaccel stores it.
pub const META_D: i32 = 0x1000_0000 | 0x44;

/// Our component in kglobalaccel: the desktop file's name, and the "_launch"
/// action that runs its Exec line.
const OUR_COMPONENT: &str = "org.kestrel.Dictation.desktop";
const OUR_ACTION: &str = "_launch";

/// Shortcuts that held Meta+D before dictation existed, and may be taken
/// over: KWin's "Peek at Desktop", and the portal shortcut that the old
/// `voice` app registered.
const REPLACEABLE: &[(&str, &str)] = &[("kwin", "Show Desktop"), ("voice", "toggle-dictation")];

enum Msg {
    Osd(String, String),
    Notify(String, String),
    ClaimShortcut(Box<dyn FnOnce(bool) + Send>),
}

#[derive(Clone)]
pub struct Desktop {
    tx: mpsc::Sender<Msg>,
}

pub struct DesktopQueue(mpsc::Receiver<Msg>);

impl Desktop {
    pub fn new() -> (Self, DesktopQueue) {
        let (tx, rx) = mpsc::channel();
        (Self { tx }, DesktopQueue(rx))
    }

    /// The same popup the volume keys use.
    pub fn osd(&self, icon: &str, text: &str) {
        let _ = self.tx.send(Msg::Osd(icon.into(), text.into()));
    }

    pub fn notify(&self, summary: &str, body: &str) {
        let _ = self.tx.send(Msg::Notify(summary.into(), body.into()));
    }

    /// Make Meta+D toggle dictation, taking it from KWin's "Peek at Desktop"
    /// if necessary. `done` is told whether we now hold the key.
    pub fn claim_shortcut(&self, done: impl FnOnce(bool) + Send + 'static) {
        let _ = self.tx.send(Msg::ClaimShortcut(Box::new(done)));
    }
}

impl DesktopQueue {
    pub fn run(self, conn: Connection) {
        std::thread::Builder::new()
            .name("desktop".into())
            .spawn(move || {
                for msg in self.0 {
                    match msg {
                        Msg::Osd(icon, text) => osd(&conn, &icon, &text),
                        Msg::Notify(summary, body) => notify(&conn, &summary, &body),
                        Msg::ClaimShortcut(done) => {
                            let ok = claim_meta_d(&conn).unwrap_or_else(|e| {
                                log::warn!("Couldn't set up Meta+D: {e:#}");
                                false
                            });
                            done(ok);
                        }
                    }
                }
            })
            .expect("spawn desktop thread");
    }
}

fn osd(conn: &Connection, icon: &str, text: &str) {
    if let Err(e) = conn.call_method(
        Some("org.kde.plasmashell"),
        "/org/kde/osdService",
        Some("org.kde.osdService"),
        "showText",
        &(icon, text),
    ) {
        log::debug!("OSD unavailable: {e}");
    }
}

fn notify(conn: &Connection, summary: &str, body: &str) {
    let mut hints: HashMap<&str, Value> = HashMap::new();
    hints.insert("desktop-entry", Value::from("org.kestrel.Dictation"));
    let actions: Vec<&str> = vec![];
    if let Err(e) = conn.call_method(
        Some("org.freedesktop.Notifications"),
        "/org/freedesktop/Notifications",
        Some("org.freedesktop.Notifications"),
        "Notify",
        &("Dictation", 0u32, "audio-input-microphone", summary, body, actions, hints, -1i32),
    ) {
        log::warn!("Couldn't show a notification ({e}): {summary}: {body}");
    }
}

/// A key sequence that is exactly Meta+D (trailing zeros are padding).
fn is_meta_d(seq: &[i32]) -> bool {
    seq.first() == Some(&META_D) && seq[1..].iter().all(|&k| k == 0)
}

type ShortcutInfo = (String, String, String, String, String, String, Vec<i32>, Vec<i32>);

fn kglobalaccel<B, R>(conn: &Connection, method: &str, body: &B) -> zbus::Result<R>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
    R: for<'d> zbus::zvariant::DynamicDeserialize<'d>,
{
    conn.call_method(
        Some("org.kde.kglobalaccel"),
        "/kglobalaccel",
        Some("org.kde.KGlobalAccel"),
        method,
        body,
    )?
    .body()
    .deserialize()
}

fn holders_of_meta_d(conn: &Connection) -> zbus::Result<Vec<ShortcutInfo>> {
    kglobalaccel(conn, "getGlobalShortcutsByKey", &(META_D,))
}

fn set_keys(conn: &Connection, component: &str, action: &str, keys: Vec<(Vec<i32>,)>) -> zbus::Result<()> {
    // The friendly names are ignored for an existing action.
    let id = vec![component, action, "", ""];
    let _: () = kglobalaccel(conn, "setForeignShortcutKeys", &(id, keys))?;
    Ok(())
}

/// Returns true once Meta+D belongs to dictation.
fn claim_meta_d(conn: &Connection) -> zbus::Result<bool> {
    // kglobalaccel (inside KWin since Plasma 6.x) reads desktop-file shortcuts
    // only when it starts. Registering the action ourselves, as the Shortcuts
    // settings page does when you add an application, covers an install made
    // mid-session and any race with KWin at login.
    let _: () = kglobalaccel(conn, "doRegister", &(vec![OUR_COMPONENT, OUR_ACTION, "Dictation", "Dictation"],))?;
    std::thread::sleep(Duration::from_millis(200));
    let holders = holders_of_meta_d(conn)?;

    let is_ours = |h: &ShortcutInfo| h.2 == OUR_COMPONENT && h.0 == OUR_ACTION;
    let others: Vec<&ShortcutInfo> = holders.iter().filter(|h| !is_ours(h)).collect();

    // Decide before touching anything: one shortcut we may not take means we
    // take none, so nobody loses a binding without dictation gaining it.
    if let Some(h) = others.iter().find(|h| !REPLACEABLE.contains(&(h.2.as_str(), h.0.as_str()))) {
        log::warn!("Meta+D belongs to {} / {}; leaving it alone.", h.3, h.1);
        return Ok(false);
    }

    // Note that holding Meta+D ourselves is not enough: registering from the
    // desktop file can hand us the key while the old holder keeps it too.
    for h in others {
        log::info!("Taking Meta+D from {} / {} ({}).", h.3, h.1, h.0);
        // Remove only Meta+D; any other keys on that action stay.
        let keys: Vec<(Vec<i32>,)> = kglobalaccel(conn, "shortcutKeys", &(vec![h.2.as_str(), h.0.as_str(), "", ""],))?;
        // Sequences come back padded to four combinations: [Meta+D, 0, 0, 0].
        let kept: Vec<(Vec<i32>,)> = keys.into_iter().filter(|k| !is_meta_d(&k.0)).collect();
        set_keys(conn, &h.2, &h.0, kept)?;
    }

    if !holders.iter().any(is_ours) {
        set_keys(conn, OUR_COMPONENT, OUR_ACTION, vec![(vec![META_D],)])?;
    }
    let now = holders_of_meta_d(conn)?;
    let ok = now.iter().any(is_ours) && now.iter().all(is_ours);
    if !ok {
        log::warn!("Meta+D is still shared after the handover: {now:?}");
    }
    if ok {
        log::info!("Meta+D now toggles dictation.");
    }
    Ok(ok)
}
