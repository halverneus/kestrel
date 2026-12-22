#!/bin/bash
# Make machines running Kestrel verify that updates are signed with our key (cosign.pub).
#
# CI signs every image with the matching private key (the SIGNING_SECRET repository secret).
# This adds the public key and a policy rule for ghcr.io/halverneus/kestrel to the image. A machine
# enforces the rule as soon as it boots an image that has it, even if `rpm-ostree status` still says
# ostree-unverified-registry. See "Verified Updates" in README.md.
#
# To change the key: first publish an image that trusts both keys (use "keyPaths" with a list),
# update every machine to it, and only then sign with the new key. Otherwise updates are refused.

set -ouex pipefail

IMAGE="ghcr.io/halverneus/kestrel"
KEY="/usr/lib/pki/containers/kestrel.pub"

install -Dm0644 /ctx/cosign.pub "${KEY}"

# /etc wins over /usr/share when both exist. Aurora currently ships only the /usr/share one.
POLICY="/usr/share/containers/policy.json"
if [[ -e /etc/containers/policy.json ]]; then
    POLICY="/etc/containers/policy.json"
fi

TMP_POLICY=$(mktemp)
jq --arg image "${IMAGE}" --arg key "${KEY}" '
    .transports.docker[$image] = [{
        type: "sigstoreSigned",
        keyPath: $key,
        signedIdentity: {type: "matchRepository"}
    }]' "${POLICY}" > "${TMP_POLICY}"
install -m0644 "${TMP_POLICY}" "${POLICY}"
rm "${TMP_POLICY}"

# Without this, the signatures stored next to the image in the registry are never looked up.
install -d /etc/containers/registries.d
cat > /etc/containers/registries.d/kestrel.yaml <<EOF
docker:
  ${IMAGE}:
    use-sigstore-attachments: true
EOF

# ostree refuses verified updates when the default policy accepts anything, so fail here instead of
# on a machine if Aurora ever changes that.
if ! jq -e '.default[0].type == "reject"' "${POLICY}" >/dev/null; then
    echo "ERROR: the default container policy in ${POLICY} is no longer \"reject\"" >&2
    exit 1
fi
