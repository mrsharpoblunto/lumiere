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
PI_UID="1000"
PI_HOME="/home/${PI_USER}"
if id "$PI_USER" >/dev/null 2>&1; then
  PI_UID=$(id -u "$PI_USER")
  PI_HOME=$(getent passwd "$PI_USER" | cut -d: -f6)
  chown -R "${PI_USER}:${PI_USER}" "$INSTALL_DIR" "$PERSIST_DIR"
  usermod -aG audio "$PI_USER" 2>/dev/null || true
fi

# Install audio runtime packages (needed on Raspberry Pi OS Lite where PipeWire/mpg123 aren't preinstalled)
if command -v apt-get >/dev/null 2>&1; then
  MISSING_PKGS=()
  for pkg in mpg123 alsa-utils pipewire pipewire-pulse pipewire-alsa wireplumber pulseaudio-utils; do
    if ! dpkg -s "$pkg" >/dev/null 2>&1; then
      MISSING_PKGS+=("$pkg")
    fi
  done
  if [ "${#MISSING_PKGS[@]}" -gt 0 ]; then
    echo "Installing audio dependencies: ${MISSING_PKGS[*]}..."
    apt-get update -qq || true
    apt-get install -y -qq "${MISSING_PKGS[@]}" || true
  fi
fi

# Disable onboard PWM audio (required for Adafruit RGB Matrix HAT PWM and keeps USB DAC default)
REBOOT_RECOMMENDED=0
BOOT_CONFIG=""
if [ -f /boot/firmware/config.txt ]; then
  BOOT_CONFIG="/boot/firmware/config.txt"
elif [ -f /boot/config.txt ]; then
  BOOT_CONFIG="/boot/config.txt"
fi
if [ -n "$BOOT_CONFIG" ]; then
  if grep -Eq '^[[:space:]]*dtparam=audio=on' "$BOOT_CONFIG"; then
    sed -i -E 's/^[[:space:]]*dtparam=audio=on/dtparam=audio=off/' "$BOOT_CONFIG"
    REBOOT_RECOMMENDED=1
  elif ! grep -Eq '^[[:space:]]*dtparam=audio=off' "$BOOT_CONFIG"; then
    printf '\n# Required for RGB Matrix HAT PWM audio isolation\ndtparam=audio=off\n' >> "$BOOT_CONFIG"
    REBOOT_RECOMMENDED=1
  fi
fi
if [ -d /etc/modprobe.d ]; then
  if ! grep -Eq '^[[:space:]]*blacklist[[:space:]]+snd_bcm2835' /etc/modprobe.d/raspi-blacklist.conf 2>/dev/null; then
    printf 'blacklist snd_bcm2835\n' >> /etc/modprobe.d/raspi-blacklist.conf
    REBOOT_RECOMMENDED=1
  fi
fi

# Configure headless PipeWire audio for $PI_USER
if id "$PI_USER" >/dev/null 2>&1; then
  # Prevent legacy PulseAudio from conflicting with PipeWire
  systemctl disable --now pulseaudio.service 2>/dev/null || true

  # On Raspberry Pi OS Desktop images, mask rpi-first-boot-wizard audio so it cannot steal USB DACs
  if id rpi-first-boot-wizard >/dev/null 2>&1; then
    WIZ_UID=$(id -u rpi-first-boot-wizard)
    WIZ_HOME=$(getent passwd rpi-first-boot-wizard | cut -d: -f6)
    mkdir -p "${WIZ_HOME}/.config/systemd/user"
    for unit in wireplumber.service pipewire.service pipewire.socket pipewire-pulse.service pipewire-pulse.socket; do
      ln -sfn /dev/null "${WIZ_HOME}/.config/systemd/user/${unit}"
    done
    chown -R rpi-first-boot-wizard:rpi-first-boot-wizard "${WIZ_HOME}/.config" 2>/dev/null || true
    if [ -d "/run/user/${WIZ_UID}" ]; then
      su -s /bin/sh rpi-first-boot-wizard -c \
        "XDG_RUNTIME_DIR=/run/user/${WIZ_UID} systemctl --user stop wireplumber.service pipewire-pulse.service pipewire.service pipewire.socket pipewire-pulse.socket" \
        2>/dev/null || true
    fi
  fi

  # Install WirePlumber USB-audio priority rules (both 0.4 Lua and 0.5+ SPA-JSON)
  if [ -d "$RELEASE_DIR/pi-image" ]; then
    mkdir -p "${PI_HOME}/.config/wireplumber/main.lua.d" "${PI_HOME}/.config/wireplumber/wireplumber.conf.d"
    if [ -f "$RELEASE_DIR/pi-image/51-usb-audio-priority.lua" ]; then
      install -m 0644 "$RELEASE_DIR/pi-image/51-usb-audio-priority.lua" \
        "${PI_HOME}/.config/wireplumber/main.lua.d/51-usb-audio-priority.lua"
    fi
    if [ -f "$RELEASE_DIR/pi-image/51-usb-audio-priority.conf" ]; then
      install -m 0644 "$RELEASE_DIR/pi-image/51-usb-audio-priority.conf" \
        "${PI_HOME}/.config/wireplumber/wireplumber.conf.d/51-usb-audio-priority.conf"
    fi
    chown -R "${PI_USER}:${PI_USER}" "${PI_HOME}/.config/wireplumber" 2>/dev/null || true
  fi

  # Enable linger so PipeWire/WirePlumber start at boot without a login session
  loginctl enable-linger "$PI_USER" 2>/dev/null || true
  systemctl start "user@${PI_UID}.service" 2>/dev/null || true

  if [ -d "/run/user/${PI_UID}" ]; then
    su -s /bin/sh "$PI_USER" -c "
      export XDG_RUNTIME_DIR=/run/user/${PI_UID}
      systemctl --user disable --now pulseaudio.service pulseaudio.socket 2>/dev/null || true
      systemctl --user mask pulseaudio.service pulseaudio.socket 2>/dev/null || true
      systemctl --user enable --now pipewire.service pipewire-pulse.service wireplumber.service 2>/dev/null || true
      systemctl --user restart wireplumber.service 2>/dev/null || true
      sleep 1
      USB_SINK=\$(pactl list sinks short 2>/dev/null | awk '/alsa_output\.usb-/{print \$2; exit}')
      if [ -n \"\$USB_SINK\" ]; then
        pactl set-default-sink \"\$USB_SINK\" 2>/dev/null || true
      fi
    " || true
  fi
fi

# Install systemd units, Polkit rule, and NetworkManager captive-portal dnsmasq config
if [ -d "$RELEASE_DIR/pi-image" ]; then
  sed \
    -e "s|/opt/pixelheart|${INSTALL_DIR}|g" \
    -e "s|/var/lib/pixelheart|${PERSIST_DIR}|g" \
    -e "s|PIXELHEART_DROP_USER=pi|PIXELHEART_DROP_USER=${PI_USER}|g" \
    -e "s|HOME=/home/pi|HOME=${PI_HOME}|g" \
    -e "s|user@1000.service|user@${PI_UID}.service|g" \
    -e "s|/run/user/1000|/run/user/${PI_UID}|g" \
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

systemctl daemon-reload
systemctl enable pixelheart.service pixelheart-updater.timer
systemctl restart pixelheart.service
systemctl start pixelheart-updater.timer

echo "PixelHeart v${VERSION} installed and running!"
if [ "$REBOOT_RECOMMENDED" -eq 1 ]; then
  echo "Note: onboard audio was disabled for RGB Matrix HAT PWM — reboot once to apply."
fi
echo "Check logs with: journalctl -u pixelheart.service -f"
