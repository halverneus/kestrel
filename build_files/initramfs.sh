#!/bin/bash
# Rebuild the initramfs so resources/dracut/99-zz-kestrel-nvidia-late.conf takes effect.
# Same invocation as Aurora's build_scripts/base/19-initramfs.sh.

set -ouex pipefail

KERNEL_VERSION=$(rpm -q --queryformat="%{evr}.%{arch}" kernel-core)
INITRAMFS="/usr/lib/modules/${KERNEL_VERSION}/initramfs.img"

# These os-release fields change with every build; keep them out of the initramfs so it stays
# reproducible (https://github.com/ublue-os/aurora/issues/2568).
TMP_OS_RELEASE=$(mktemp --tmpdir 'os-release-XXXXXXXXXX')
OS_RELEASE="/usr/lib/os-release"
cp "${OS_RELEASE}" "${TMP_OS_RELEASE}"
sed -Ei -e '/^((OSTREE_)?(IMAGE_)?VERSION|PRETTY_NAME|BUILD_ID)=/d' "${OS_RELEASE}"

DRACUT_NO_XATTR=1 /usr/bin/dracut \
    --kver "${KERNEL_VERSION}" \
    --reproducible \
    --force \
    "${INITRAMFS}"

cp "${TMP_OS_RELEASE}" "${OS_RELEASE}"
rm "${TMP_OS_RELEASE}"
chmod 0600 "${INITRAMFS}"

# Fail loudly if Aurora changes how it pulls NVIDIA into the initramfs and our override stops working.
if lsinitrd "${INITRAMFS}" | grep -E '/nvidia[-_a-z]*\.ko'; then
    echo "ERROR: NVIDIA kernel modules are still in the initramfs" >&2
    exit 1
fi

# Capture first: `lsinitrd | grep -q` under pipefail can lose the match (grep exits early, lsinitrd
# gets SIGPIPE, the pipeline fails) and let these checks pass when they shouldn't.
FORCE_DRIVERS=$(lsinitrd -f etc/cmdline.d/20-force_driver.conf "${INITRAMFS}")
echo "initramfs force_drivers: ${FORCE_DRIVERS}"
if grep -q nvidia <<<"${FORCE_DRIVERS}"; then
    echo "ERROR: the initramfs still force-loads nvidia" >&2
    exit 1
fi
if grep -q amdgpu <<<"${FORCE_DRIVERS}"; then
    echo "ERROR: the initramfs still force-loads amdgpu" >&2
    exit 1
fi

ls -l "${INITRAMFS}"
sha256sum "${INITRAMFS}"
