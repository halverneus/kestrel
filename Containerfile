# Allow build scripts to be referenced without being copied into the final image
FROM scratch AS ctx
COPY build_files /
COPY cosign.pub /cosign.pub

# Dictation service: compiled in its own stage so the toolchain stays out of the
# image. Fedora release must match the base image (Aurora stable = Fedora 45).
FROM quay.io/fedora/fedora:45 AS dictation-build
RUN dnf5 -y install cargo rust gcc gcc-c++ clang clang-devel cmake make \
        pkgconf-pkg-config alsa-lib-devel libxkbcommon-devel \
        vulkan-loader-devel vulkan-headers glslang glslc \
    && dnf5 clean all
COPY dictation /src
RUN --mount=type=cache,dst=/root/.cargo/registry \
    cd /src && cargo build --release --locked --features vulkan

# System76 firmware updater (system76-firmware-cli), built from System76's own source at a
# pinned release. Fedora doesn't package it. The daemon from the same repo only serves System76's
# GUI Firmware Manager, which Kestrel doesn't ship, so it is left out.
FROM quay.io/fedora/fedora:45 AS system76-firmware-build
ARG S76FW_TAG=1.0.79
ARG S76FW_COMMIT=1e276b67f8adf1c8e960e801ba7059f7ff251c24
RUN dnf5 -y install cargo rust gcc git-core pkgconf-pkg-config \
        dbus-devel openssl-devel xz-devel \
    && dnf5 clean all
RUN git clone --depth 1 --branch "${S76FW_TAG}" https://github.com/pop-os/system76-firmware /src \
    && test "$(git -C /src rev-parse HEAD)" = "${S76FW_COMMIT}"
RUN --mount=type=cache,dst=/root/.cargo/registry \
    cd /src && cargo build --release --locked --bin system76-firmware-cli

# Scan to Computer: receives scans started with the printer's own button. Our own
# project, built from source at a pinned release. To update, change both values.
FROM quay.io/fedora/fedora:45 AS kestrel-scan-build
ARG KSCAN_TAG=v0.1.0
ARG KSCAN_COMMIT=f20624970b7d5eee261a4354ddd98003686c8962
RUN dnf5 -y install cargo rust gcc git-core \
    && dnf5 clean all
RUN git clone --depth 1 --branch "${KSCAN_TAG}" https://github.com/halverneus/kestrel-scan /src \
    && test "$(git -C /src rev-parse HEAD)" = "${KSCAN_COMMIT}"
RUN --mount=type=cache,dst=/root/.cargo/registry \
    cd /src && cargo build --release --locked

# Base Image
FROM ghcr.io/ublue-os/aurora-dx-nvidia-open:stable

## Other possible base images include:
# FROM ghcr.io/ublue-os/bazzite:latest
# FROM ghcr.io/ublue-os/bluefin-nvidia:stable
#
# ... and so on, here are more base images
# Universal Blue Images: https://github.com/orgs/ublue-os/packages
# Fedora base image: quay.io/fedora/fedora-bootc:41
# CentOS base images: quay.io/centos-bootc/centos-bootc:stream10

### MODIFICATIONS
## make modifications desired in your image and install packages by modifying the build.sh script
## the following RUN directive does all the things required to run "build.sh" as recommended.

RUN --mount=type=bind,from=ctx,source=/,target=/ctx \
    --mount=type=cache,dst=/var/cache \
    --mount=type=cache,dst=/var/log \
    --mount=type=tmpfs,dst=/tmp \
    /ctx/build.sh

# Kestrel Branding
COPY resources/images/kestrel-logo-named-100.png /usr/share/pixmaps/fedora_logo_med.png
COPY resources/images/kestrel-logo-named-100.png /usr/share/pixmaps/fedora-logo.png
COPY resources/images/kestrel-logo-named.svg /usr/share/pixmaps/fedora-logo.svg
COPY resources/images/kestrel-logo-named-32.png /usr/share/pixmaps/fedora-logo-small.png
COPY resources/images/kestrel-logo-128x128.png /usr/share/pixmaps/fedora-logo-sprite.png
COPY resources/images/kestrel-logo.svg /usr/share/icons/hicolor/scalable/distributor-logo.svg
COPY resources/images/kestrel-logo-256x256.png /usr/share/pixmaps/system-logo.png
COPY resources/images/kestrel-logo-256x256.png /usr/share/pixmaps/system-logo-white.png

# YARG Bluetooth Device Fix
COPY resources/yarg/udev/69-hid.rules /usr/lib/udev/rules.d/69-hid.rules

# Voice Dictation udev Fix
COPY resources/voice/udev/80-dotool.rules /usr/lib/udev/rules.d/80-dotool.rules

# Dictation: Meta+D, tray applet, typing through KWin (see dictation/README.md)
RUN --mount=type=bind,from=dictation-build,source=/src/target/release,target=/tmp/dictation-bin \
    --mount=type=bind,source=dictation,target=/tmp/dictation \
    /tmp/dictation/install.sh system / /tmp/dictation-bin/kestrel-dictation

# Scan to Computer: user service and tray applet (https://github.com/halverneus/kestrel-scan)
RUN --mount=type=bind,from=kestrel-scan-build,source=/src,target=/tmp/kestrel-scan \
    /tmp/kestrel-scan/install.sh system / /tmp/kestrel-scan/target/release/kestrel-scan

# System76 Keyboard Backlight Support
COPY resources/system76-keyboard/udev/99-kbd-backlight.rules /usr/lib/udev/rules.d/99-kbd-backlight.rules
COPY resources/system76-keyboard/cli/set-keyboard-light /usr/bin/set-keyboard-light
COPY resources/system76-keyboard/widget/org.kde.kbdbacklight /usr/share/plasma/plasmoids/org.kde.kbdbacklight

# System76 firmware updates: `sudo system76-firmware-cli schedule`, then reboot on AC power
COPY --from=system76-firmware-build /src/target/release/system76-firmware-cli /usr/bin/system76-firmware-cli

# Faster boot: load the NVIDIA driver after the initramfs instead of in it (see the conf file)
COPY resources/dracut/99-zz-kestrel-nvidia-late.conf /usr/lib/dracut/dracut.conf.d/99-zz-kestrel-nvidia-late.conf
RUN --mount=type=bind,from=ctx,source=/,target=/ctx \
    --mount=type=tmpfs,dst=/tmp \
    /ctx/initramfs.sh

# Faster boot: mask iscsi.service. Disabling it is not enough. NetworkManager's dispatcher script
# /usr/lib/NetworkManager/dispatcher.d/04-iscsi runs `systemctl --no-block reload iscsi.service`
# whenever an interface comes up. That reload job is ordered After=network-online.target, and
# remote-fs.target is ordered after iscsi.service, so the login screen waited ~5.6 s for
# NetworkManager-wait-online to reload a unit that wasn't running. A masked unit refuses the
# reload at once. We have no iSCSI storage; `systemctl unmask iscsi.service` undoes this.
RUN systemctl mask iscsi.service


# Verified updates: trust only images signed with our key (see the script and README.md)
RUN --mount=type=bind,from=ctx,source=/,target=/ctx \
    --mount=type=tmpfs,dst=/tmp \
    /ctx/signing.sh

### LINTING
## Verify final image and contents are correct.
RUN bootc container lint
