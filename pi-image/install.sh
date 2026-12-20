#!/usr/bin/env bash
# PixelHeart Raspberry Pi installer / migrator.
# Downloads the latest signed release from https://releases.pixelheart.io/latest.json,
# verifies its SHA-256 checksum, installs into /opt/pixelheart/releases/<version> with
# an atomic `current` symlink, installs systemd + polkit + dnsmasq configs, and enables
# pixelheart.service + pixelheart-updater.timer.
set -euo pipefail

if [ "$(id -u)" -ne 0 ]; then
  echo "Please run as root (e.g. curl -fsSL https://releases.pixelheart.io/install.sh | sudo bash)" >&2
  exit 1
fi

MANIFEST_URL="${PIXELHEART_UPDATE_MANIFEST_URL:-https://releases.pixelheart.io/latest.json}"
INSTALL_DIR="${PIXELHEART_INSTALL_DIR:-/opt/pixelheart}"
PERSIST_DIR="${PIXELHEART_PERSIST_DIR:-/var/lib/pixelheart}"
PI_USER="${PIXELHEART_USER:-pi}"

ARCH=$(uname -m)
case "$ARCH" in
  aarch64|arm64)
    TARGET="aarch64-unknown-linux-gnu"
    ;;
  armv7l|armv7*)
    TARGET="armv7-unknown-linux-gnueabihf"
    ;;
  *)
    echo "Unsupported architecture: $ARCH (expected aarch64 or armv7l)" >&2
    exit 1
    ;;
esac

for cmd in curl tar sha256sum; do
  if ! command -v "$cmd" >/dev/null 2>&1; then
    echo "Missing required tool: $cmd" >&2
    exit 1
  fi
done

TMPDIR=$(mktemp -d)
trap 'rm -rf "$TMPDIR"' EXIT

echo "Fetching release manifest from ${MANIFEST_URL}..."
curl -fsSL "$MANIFEST_URL" -o "$TMPDIR/latest.json"

# Parse manifest using python3 (standard on Raspberry Pi OS) or jq.
if command -v python3 >/dev/null 2>&1; then
  read -r VERSION ARTIFACT_URL EXPECTED_SHA < <(
    python3 - "$TMPDIR/latest.json" "$TARGET" <<'PY'
import json, sys
with open(sys.argv[1]) as f:
    m = json.load(f)
t = sys.argv[2]
art = m["artifacts"].get(t)
if not art:
    sys.stderr.write(f"No artifact for target {t}\n")
    sys.exit(1)
print(m["version"], art["url"], art["sha256"])
PY
  )
elif command -v jq >/dev/null 2>&1; then
  VERSION=$(jq -r '.version' "$TMPDIR/latest.json")
  ARTIFACT_URL=$(jq -r --arg t "$TARGET" '.artifacts[$t].url' "$TMPDIR/latest.json")
  EXPECTED_SHA=$(jq -r --arg t "$TARGET" '.artifacts[$t].sha256' "$TMPDIR/latest.json")
else
  echo "Need python3 or jq to parse latest.json" >&2
  exit 1
fi

if [ -z "$VERSION" ] || [ -z "$ARTIFACT_URL" ] || [ "$ARTIFACT_URL" = "null" ]; then
  echo "Failed to resolve release artifact for target ${TARGET}" >&2
  exit 1
fi

echo "Downloading PixelHeart v${VERSION} (${TARGET})..."
ARCHIVE="$TMPDIR/pixelheart.tar.gz"
curl -fsSL "$ARTIFACT_URL" -o "$ARCHIVE"

ACTUAL_SHA=$(sha256sum "$ARCHIVE" | awk '{print $1}')
if [ "${ACTUAL_SHA,,}" != "${EXPECTED_SHA,,}" ]; then
  echo "SHA-256 mismatch! expected=${EXPECTED_SHA} actual=${ACTUAL_SHA}" >&2
  exit 1
fi
echo "SHA-256 verified (${ACTUAL_SHA})"

RELEASE_DIR="${INSTALL_DIR}/releases/${VERSION}"
rm -rf "$RELEASE_DIR"
mkdir -p "$RELEASE_DIR" "$PERSIST_DIR"
tar -xzf "$ARCHIVE" -C "$RELEASE_DIR"
chmod +x "$RELEASE_DIR/pixelheart"

# Atomic symlink update for /opt/pixelheart/current
if [ -L "${INSTALL_DIR}/current" ]; then
  PREV_TARGET=$(readlink "${INSTALL_DIR}/current")
  ln -sfn "$PREV_TARGET" "${INSTALL_DIR}/previous"
fi
ln -sfn "releases/${VERSION}" "${INSTALL_DIR}/current.tmp"
mv -Tf "${INSTALL_DIR}/current.tmp" "${INSTALL_DIR}/current"

# Ensure non-root runtime user owns install + persist directories for auto-updates & state
if id "$PI_USER" >/dev/null 2>&1; then
  chown -R "${PI_USER}:${PI_USER}" "$INSTALL_DIR" "$PERSIST_DIR"
fi

# Install systemd units, Polkit rule, and NetworkManager captive-portal dnsmasq config
if [ -d "$RELEASE_DIR/pi-image" ]; then
  sed \
    -e "s|/opt/pixelheart|${INSTALL_DIR}|g" \
    -e "s|/var/lib/pixelheart|${PERSIST_DIR}|g" \
    -e "s|PIXELHEART_DROP_USER=pi|PIXELHEART_DROP_USER=${PI_USER}|g" \
    "$RELEASE_DIR/pi-image/pixelheart.service" > /etc/systemd/system/pixelheart.service
  chmod 0644 /etc/systemd/system/pixelheart.service

  sed \
    -e "s|/opt/pixelheart|${INSTALL_DIR}|g" \
    -e "s|/var/lib/pixelheart|${PERSIST_DIR}|g" \
    -e "s|^User=pi$|User=${PI_USER}|g" \
    "$RELEASE_DIR/pi-image/pixelheart-updater.service" > /etc/systemd/system/pixelheart-updater.service
  chmod 0644 /etc/systemd/system/pixelheart-updater.service

  install -m 0644 "$RELEASE_DIR/pi-image/pixelheart-updater.timer" /etc/systemd/system/pixelheart-updater.timer

  if [ -d /etc/polkit-1/rules.d ]; then
    sed "s|subject.user !== \"pi\"|subject.user !== \"${PI_USER}\"|g" \
      "$RELEASE_DIR/pi-image/50-pixelheart.rules" > /etc/polkit-1/rules.d/50-pixelheart.rules
    chmod 0644 /etc/polkit-1/rules.d/50-pixelheart.rules
  fi

  if [ -d /etc/NetworkManager/dnsmasq-shared.d ]; then
    install -m 0644 "$RELEASE_DIR/pi-image/dnsmasq-portal.conf" /etc/NetworkManager/dnsmasq-shared.d/pixelheart-portal.conf
  fi
fi

# Ensure mpg123 / alsa-utils are available if apt is present (optional, non-fatal)
if command -v apt-get >/dev/null 2>&1 && ! command -v mpg123 >/dev/null 2>&1; then
  apt-get update -qq || true
  apt-get install -y -qq mpg123 || true
fi

systemctl daemon-reload
systemctl enable pixelheart.service pixelheart-updater.timer
systemctl restart pixelheart.service
systemctl start pixelheart-updater.timer

echo "PixelHeart v${VERSION} installed and running!"
echo "Check logs with: journalctl -u pixelheart.service -f"
