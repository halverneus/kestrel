#!/usr/bin/env bash
# Install Kestrel dictation.
#
#   install.sh system <root> <binary>   image build: into <root>/usr, enabled for every user
#   install.sh user <binary>            local testing: into ~/.local, enabled for this user
#   install.sh uninstall-user           remove a local install
#
# Both modes install the same files; only the prefix and the way the
# service gets enabled differ.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
mode="${1:-}"

case "$mode" in
system)
    root="${2:?root}"; binary="${3:?binary}"
    bindir=/usr/bin
    apps="$root/usr/share/applications"
    kga="$root/usr/share/kglobalaccel"
    dbus="$root/usr/share/dbus-1/services"
    units="$root/usr/lib/systemd/user"
    plasmoids="$root/usr/share/plasma/plasmoids"
    install_bin="$root$bindir"
    ;;
user)
    binary="${2:?binary}"
    mkdir -p "$HOME/.local/bin"
    # KWin matches the desktop file's Exec against the canonical path of the
    # running binary (/proc/<pid>/exe), and ~ is a symlink into /var/home here.
    bindir="$(readlink -f "$HOME/.local/bin")"
    apps="$HOME/.local/share/applications"
    kga="$HOME/.local/share/kglobalaccel"
    dbus="$HOME/.local/share/dbus-1/services"
    units="$HOME/.config/systemd/user"
    plasmoids="$HOME/.local/share/plasma/plasmoids"
    install_bin="$bindir"
    systemctl --user stop kestrel-dictation.service 2>/dev/null || true
    ;;
uninstall-user)
    systemctl --user disable --now kestrel-dictation.service 2>/dev/null || true
    rm -f "$HOME/.local/bin/kestrel-dictation" \
          "$HOME/.local/share/applications/org.kestrel.Dictation.desktop" \
          "$HOME/.local/share/kglobalaccel/org.kestrel.Dictation.desktop" \
          "$HOME/.local/share/dbus-1/services/org.kestrel.Dictation.service" \
          "$HOME/.config/systemd/user/kestrel-dictation.service"
    rm -rf "$HOME/.local/share/plasma/plasmoids/org.kestrel.dictation"
    systemctl --user daemon-reload
    kbuildsycoca6 >/dev/null 2>&1 || true
    echo "Removed. Settings and models stay in ~/.config/kestrel-dictation and ~/.local/share/kestrel-dictation."
    exit 0
    ;;
*)
    sed -n '2,10p' "$0"; exit 2 ;;
esac

subst() { sed "s|@BINDIR@|$bindir|g" "$1" > "$2"; }

install -Dm755 "$binary" "$install_bin/kestrel-dictation"
mkdir -p "$apps" "$kga" "$dbus" "$units" "$plasmoids"
subst "$here/data/org.kestrel.Dictation.desktop" "$apps/org.kestrel.Dictation.desktop"
subst "$here/data/org.kestrel.Dictation.service" "$dbus/org.kestrel.Dictation.service"
subst "$here/data/kestrel-dictation.service" "$units/kestrel-dictation.service"
# Plasma's own convention: kglobalaccel reads shortcuts from symlinks to
# application desktop files.
ln -sfn "$(realpath -m --relative-to="$kga" "$apps/org.kestrel.Dictation.desktop")" "$kga/org.kestrel.Dictation.desktop"
rm -rf "$plasmoids/org.kestrel.dictation"
cp -R "$here/plasmoid/org.kestrel.dictation" "$plasmoids/"

if [ "$mode" = system ]; then
    mkdir -p "$units/graphical-session.target.wants"
    ln -sfn ../kestrel-dictation.service "$units/graphical-session.target.wants/kestrel-dictation.service"
else
    kbuildsycoca6 >/dev/null 2>&1 || true
    systemctl --user daemon-reload
    systemctl --user enable --now kestrel-dictation.service
    echo "Installed. The service registers Meta+D itself. Restart plasmashell to load the tray icon:"
    echo "  systemctl --user restart plasma-plasmashell.service"
fi
