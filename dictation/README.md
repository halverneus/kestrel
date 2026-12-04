# Dictation

Speech to text for Kestrel OS. Press **Meta+D**, talk, press Meta+D again. What
you say is typed into whatever window has focus.

## What the user sees

- **Meta+D** toggles dictation anywhere. It's a normal KDE global shortcut
  (System Settings → Keyboard → Shortcuts → Dictation), so it can be changed there.
- An **on-screen popup** ("Dictation on" / "off"), the same one the volume keys use.
- A **tray applet**. It sits in the hidden items while idle and shows itself while
  listening. Middle-click toggles; left-click shows status and the last
  sentence heard; *Configure…* holds the settings (model, microphone, language,
  sensitivity, type into the window or append to a file).
- Errors arrive as normal Plasma notifications.
- The first start downloads the speech model (base.en, 148 MB) and then starts
  listening by itself.

## How it fits together

| Piece | File | Notes |
|---|---|---|
| Service | `src/`, `kestrel-dictation daemon` | Rust. cpal → energy VAD → whisper.cpp (Vulkan). systemd user unit, D-Bus name `org.kestrel.Dictation`, interface `org.kestrel.Dictation1` |
| Shortcut | `data/org.kestrel.Dictation.desktop` | `X-KDE-Shortcuts=Meta+D`, linked from `/usr/share/kglobalaccel/` like Spectacle's |
| Typing | `src/typer.rs` | KWin's `org_kde_kwin_fake_input`, granted by `X-KDE-Wayland-Interfaces` in the same desktop file. No uinput, ydotool or input group |
| Tray | `plasmoid/org.kestrel.dictation` | QML, `org.kde.plasma.workspace.dbus`. Loaded while the service is on the bus (`X-Plasma-DBusActivationService`) |

Things that were measured, not guessed:

- **Meta+D belongs to KWin's "Peek at Desktop" by default.** On first run the
  service moves it to dictation through kglobalaccel, taking it only from
  "Peek at Desktop" or the old `voice` app's portal shortcut. If anything else
  holds it, nothing changes and a notification points to System Settings. It
  runs once (`shortcut_handover_done` in the config), so a later rebinding sticks.
- **KWin's `keyboard_keysym` request applies Shift one key late** ("hEllo") and
  drops characters missing from the layout. `typer.rs` reads the session's
  XKB keymap and sends key codes with explicit Shift instead. Characters
  the layout lacks are transliterated (é → e, “ → ").
- **ggml lists the Intel iGPU first.** The RTX 3060 transcribes 7 s of speech
  in 0.2 s vs 1.3 s, so the service picks a discrete GPU by device type
  (`gpu = "auto" | "integrated" | "cpu"` in the config). The first run on a
  GPU compiles shaders (~15 s); after that it's cached.
- The model loads on first use and unloads after 10 idle minutes
  (`unload_after_minutes`), so it isn't holding VRAM all day.

Settings: `~/.config/kestrel-dictation/config.toml`. Models:
`~/.local/share/kestrel-dictation/models/`.

## Testing locally

```bash
cargo build --release --features vulkan
./install.sh user "$(cargo metadata --format-version 1 --no-deps | jq -r .target_directory)/release/kestrel-dictation"
systemctl --user restart plasma-plasmashell.service   # loads the tray applet
journalctl --user -u kestrel-dictation -f
./install.sh uninstall-user                           # when done
```

Diagnostics: `kestrel-dictation status`, `kestrel-dictation type "Hello"`
(types into the focused window), and
`ffmpeg -i x.wav -f f32le -ac 1 -ar 16000 - | kestrel-dictation transcribe`
(prints the GPU used and the timings).

The image build compiles the service in a Fedora stage (see `Containerfile`)
and runs `install.sh system`.
