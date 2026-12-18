#!/bin/bash
set -euo pipefail

if [ "$(whoami)" != "root" ]; then
  echo "Sorry, you are not root. Re-run this script using sudo"
  exit 1
fi

PI_USER="${SUDO_USER:-pi}"
PI_HOME=$(eval echo "~$PI_USER")
REPO_DIR="$(pwd)"
INSTALL_DIR="/opt/pixelheart"
PERSIST_DIR="/var/lib/pixelheart"

# Install OS dependencies (no Node.js required on the Pi)
apt-get update
apt-get install -y \
  build-essential \
  network-manager \
  dnsmasq-base \
  avahi-daemon \
  openssl \
  curl \
  mpg123 \
  alsa-utils

# Ensure NetworkManager is enabled
systemctl enable --now NetworkManager
systemctl enable --now avahi-daemon

# Install captive-portal dnsmasq config (only active during setup AP mode)
mkdir -p /etc/NetworkManager/dnsmasq-shared.d
cp "$REPO_DIR/pi-image/dnsmasq-portal.conf" /etc/NetworkManager/dnsmasq-shared.d/pixelheart-portal.conf

# Install polkit rule so `pi` can manage Wi-Fi and restart pixelheart.service without sudo
mkdir -p /etc/polkit-1/rules.d
cp "$REPO_DIR/pi-image/50-pixelheart.rules" /etc/polkit-1/rules.d/50-pixelheart.rules

# Prepare immutable release dir and mutable state dir
mkdir -p "$INSTALL_DIR/releases/local" "$INSTALL_DIR/staging" "$PERSIST_DIR"
chown -R "$PI_USER:$PI_USER" "$INSTALL_DIR" "$PERSIST_DIR"

# Install Rust toolchain if building locally on the Pi
if [ ! -x "$PI_HOME/.cargo/bin/cargo" ]; then
  su - "$PI_USER" -c 'curl --proto "=https" --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal'
fi

# Build the native Rust binary and install into /opt/pixelheart/releases/local
su - "$PI_USER" -c "export PATH=\"$PI_HOME/.cargo/bin:\$PATH\" && cd \"$REPO_DIR\" && cargo build --release -p pixelheart"
cp "$REPO_DIR/target/release/pixelheart" "$INSTALL_DIR/releases/local/pixelheart"
cp -r "$REPO_DIR/audio" "$INSTALL_DIR/releases/local/audio"
if [ -d "$REPO_DIR/dist/client" ]; then
  cp -r "$REPO_DIR/dist/client" "$INSTALL_DIR/releases/local/client"
fi
chown -R "$PI_USER:$PI_USER" "$INSTALL_DIR"
ln -sfn releases/local "$INSTALL_DIR/current"

# Install systemd service + updater timer
cp "$REPO_DIR/pi-image/pixelheart.service" /etc/systemd/system/pixelheart.service
cp "$REPO_DIR/pi-image/pixelheart-updater.service" /etc/systemd/system/pixelheart-updater.service
cp "$REPO_DIR/pi-image/pixelheart-updater.timer" /etc/systemd/system/pixelheart-updater.timer
systemctl daemon-reload
systemctl enable pixelheart.service
systemctl enable --now pixelheart-updater.timer

echo "PixelHeart appliance setup complete! Start with: sudo systemctl start pixelheart"
