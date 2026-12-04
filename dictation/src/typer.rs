//! Typing through KWin's fake-input protocol.
//!
//! `org_kde_kwin_fake_input` is how KDE's own components (the remote-desktop
//! portal, KDE Connect) inject input on Wayland. It is a restricted interface:
//! KWin only advertises it to programs whose desktop file lists it under
//! `X-KDE-Wayland-Interfaces` and whose `Exec` points at the running binary.
//! That is `org.kestrel.Dictation.desktop`.
//!
//! Why key codes and not `keyboard_keysym` (v6): measured on KWin 6.8.3, the
//! keysym request applies Shift one key late ("Hello" arrives as "hEllo",
//! "3:45" as "3;$5") and silently drops anything not on the layout. So we read
//! the same XKB keymap every client receives, find the key and level for each
//! character ourselves, and press Shift explicitly.

use anyhow::{anyhow, Context, Result};
use std::collections::HashMap;
use std::os::fd::OwnedFd;
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::{wl_keyboard, wl_registry, wl_seat};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, WEnum};
use xkbcommon::xkb;

#[allow(non_upper_case_globals, non_camel_case_types, dead_code, unused_imports, clippy::all)]
mod protocol {
    use wayland_client;
    use wayland_client::protocol::*;

    pub mod __interfaces {
        use wayland_client::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("protocols/fake-input.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_client_code!("protocols/fake-input.xml");
}

use protocol::org_kde_kwin_fake_input::OrgKdeKwinFakeInput;

const PRESSED: u32 = 1;
const RELEASED: u32 = 0;
/// evdev KEY_LEFTSHIFT. XKB keycodes are evdev codes + 8.
const KEY_LEFTSHIFT: u32 = 42;
const EVDEV_OFFSET: u32 = 8;

#[derive(Default)]
struct State {
    keymap: Option<(OwnedFd, u32)>,
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(_: &mut Self, _: &wl_registry::WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<OrgKdeKwinFakeInput, ()> for State {
    fn event(_: &mut Self, _: &OrgKdeKwinFakeInput, _: protocol::org_kde_kwin_fake_input::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<wl_seat::WlSeat, ()> for State {
    fn event(_: &mut Self, _: &wl_seat::WlSeat, _: wl_seat::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for State {
    fn event(state: &mut Self, _: &wl_keyboard::WlKeyboard, event: wl_keyboard::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_keyboard::Event::Keymap { format: WEnum::Value(wl_keyboard::KeymapFormat::XkbV1), fd, size } = event {
            state.keymap = Some((fd, size));
        }
    }
}

/// A key press that produces one character: evdev code, and whether Shift is held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stroke {
    pub code: u32,
    pub shift: bool,
}

/// Character -> key, for the first layout group of a keymap. Only levels 1
/// (plain) and 2 (Shift) are used; AltGr levels are left to transliteration.
pub struct Layout {
    keys: HashMap<u32, Stroke>,
}

impl Layout {
    pub fn from_keymap(keymap: &xkb::Keymap) -> Self {
        let mut keys = HashMap::new();
        let (min, max) = (keymap.min_keycode().raw(), keymap.max_keycode().raw());
        for level in 0..2u32 {
            for kc in min..=max {
                let keycode = xkb::Keycode::new(kc);
                if kc < EVDEV_OFFSET || keymap.num_levels_for_key(keycode, 0) <= level {
                    continue;
                }
                for sym in keymap.key_get_syms_by_level(keycode, 0, level) {
                    // Prefer the plain level and the lowest keycode (main block over keypad).
                    keys.entry(sym.raw()).or_insert(Stroke { code: kc - EVDEV_OFFSET, shift: level == 1 });
                }
            }
        }
        Self { keys }
    }

    /// The strokes that type `c`, transliterating if the layout lacks it.
    pub fn strokes(&self, c: char, out: &mut Vec<Stroke>) -> bool {
        if let Some(s) = self.stroke_for(c) {
            out.push(s);
            return true;
        }
        let plain = deunicode::deunicode_char(c).unwrap_or("");
        let strokes: Option<Vec<Stroke>> = plain.chars().map(|p| self.stroke_for(p)).collect();
        match strokes {
            Some(s) if !s.is_empty() => {
                out.extend(s);
                true
            }
            _ => false,
        }
    }

    fn stroke_for(&self, c: char) -> Option<Stroke> {
        let sym = match c {
            '\n' => 0xff0d, // Return
            '\t' => 0xff09, // Tab
            _ => xkb::utf32_to_keysym(c as u32).raw(),
        };
        self.keys.get(&sym).copied()
    }
}

/// Type `text` into the focused window.
///
/// One short-lived Wayland connection per call: an utterance arrives every few
/// seconds at most, connecting costs a millisecond, and the keymap is always
/// the current one (layout switches included).
pub fn type_text(text: &str) -> Result<()> {
    let conn = Connection::connect_to_env().context("no Wayland session to type into")?;
    let (globals, mut queue) = registry_queue_init::<State>(&conn)?;
    let qh = queue.handle();

    let input: OrgKdeKwinFakeInput = globals.bind(&qh, 4..=6, ()).map_err(|_| {
        anyhow!(
            "KWin did not offer keyboard access (org_kde_kwin_fake_input). \
             Is org.kestrel.Dictation.desktop installed with an Exec line pointing at this program?"
        )
    })?;
    let seat: wl_seat::WlSeat = globals.bind(&qh, 1..=7, ()).context("no wl_seat")?;
    let keyboard = seat.get_keyboard(&qh, ());

    let mut state = State::default();
    queue.roundtrip(&mut state)?;
    if state.keymap.is_none() {
        queue.roundtrip(&mut state)?;
    }
    let (fd, size) = state.keymap.take().ok_or_else(|| anyhow!("the compositor sent no keymap"))?;
    let ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    // SAFETY: fd and size come straight from wl_keyboard.keymap.
    let keymap = unsafe {
        xkb::Keymap::new_from_fd(&ctx, fd, size as usize, xkb::KEYMAP_FORMAT_TEXT_V1, xkb::COMPILE_NO_FLAGS)
    }
    .context("couldn't read the keymap")?
    .ok_or_else(|| anyhow!("couldn't compile the keymap"))?;
    let layout = Layout::from_keymap(&keymap);

    input.authenticate("Dictation".into(), "Types the words you dictate".into());

    let mut strokes = Vec::new();
    for c in text.chars() {
        if !layout.strokes(c, &mut strokes) {
            log::warn!("No key types {c:?} on this keyboard layout; skipped.");
        }
    }

    let mut shift = false;
    for (i, s) in strokes.iter().enumerate() {
        if s.shift != shift {
            shift = s.shift;
            input.keyboard_key(KEY_LEFTSHIFT, if shift { PRESSED } else { RELEASED });
        }
        input.keyboard_key(s.code, PRESSED);
        input.keyboard_key(s.code, RELEASED);
        if i % 32 == 31 {
            conn.flush()?;
        }
    }
    if shift {
        input.keyboard_key(KEY_LEFTSHIFT, RELEASED);
    }
    queue.roundtrip(&mut state)?;
    keyboard.release();
    if input.version() >= 5 {
        input.destroy();
    }
    conn.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn us_layout() -> Layout {
        let ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let keymap = xkb::Keymap::new_from_names(&ctx, "evdev", "pc105", "us", "", None, xkb::COMPILE_NO_FLAGS)
            .expect("the us layout ships with xkeyboard-config");
        Layout::from_keymap(&keymap)
    }

    fn typed(layout: &Layout, text: &str) -> Vec<Stroke> {
        let mut out = Vec::new();
        for c in text.chars() {
            layout.strokes(c, &mut out);
        }
        out
    }

    const KEY_H: u32 = 35;
    const KEY_SEMICOLON: u32 = 39;
    const KEY_E: u32 = 18;
    const KEY_ENTER: u32 = 28;

    #[test]
    fn capitals_and_shifted_punctuation_hold_shift() {
        let l = us_layout();
        assert_eq!(typed(&l, "H"), vec![Stroke { code: KEY_H, shift: true }]);
        assert_eq!(typed(&l, "h"), vec![Stroke { code: KEY_H, shift: false }]);
        assert_eq!(typed(&l, ":"), vec![Stroke { code: KEY_SEMICOLON, shift: true }]);
        assert_eq!(typed(&l, ";"), vec![Stroke { code: KEY_SEMICOLON, shift: false }]);
    }

    #[test]
    fn newline_is_enter() {
        assert_eq!(typed(&us_layout(), "\n"), vec![Stroke { code: KEY_ENTER, shift: false }]);
    }

    #[test]
    fn characters_missing_from_the_layout_are_transliterated() {
        let l = us_layout();
        assert_eq!(typed(&l, "é"), vec![Stroke { code: KEY_E, shift: false }]);
        let quote = typed(&l, "“");
        assert_eq!(quote, typed(&l, "\""));
        assert!(!typed(&l, "—").is_empty());
    }
}
