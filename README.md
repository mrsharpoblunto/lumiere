# PixelHeart

Control a 64×32 RGB LED matrix for an animated ambient display on a Raspberry Pi or ESP32-S3. To preview the visualizations in your browser (powered by the same Rust core compiled to WebAssembly), visit [pixelheart.io](https://pixelheart.io/).

![Fireplace installation](/fireplace.gif)

## Hardware

### Raspberry Pi
- Raspberry Pi (Zero 2 W, 3, 4, or 5 running Raspberry Pi OS Bookworm+)
- 64×32 RGB LED matrix panel like [this](https://www.adafruit.com/product/420)
- Adafruit RGB Matrix HAT + RTC ([Amazon](https://www.amazon.com/gp/product/B00SK69C6E/ref=ppx_yo_dt_b_asin_title_o00_s01?ie=UTF8&psc=1))
- 5V DC power adapter ([Amazon](https://www.amazon.com/gp/product/B07CMM2BBR/ref=ppx_od_dt_b_asin_title_s00?ie=UTF8&psc=1))
- Optional USB sound card for ambient audio

### ESP32-S3
- ESP32-S3 board with 8 MB+ flash (see [rust/pixelheart-esp32](rust/pixelheart-esp32))
- 64×32 HUB75 RGB LED matrix panel

## Raspberry Pi Installation

PixelHeart ships as a single native Rust binary with embedded web assets—**no Node.js installation is required on the Pi**.

### 1. Disable onboard audio (required for PWM matrix HAT)

In `/boot/firmware/config.txt`, set:

```ini
dtparam=audio=off
```

If onboard audio still loads, also blacklist `snd_bcm2835` in `/etc/modprobe.d/raspi-blacklist.conf`:

```text
blacklist snd_bcm2835
```

Then reboot.

### 2. Install the latest signed release

Run the installer on your Raspberry Pi (supports both 64-bit `aarch64` and 32-bit `armv7` Raspberry Pi OS Bookworm+):

```bash
curl -fsSL https://releases.pixelheart.io/install.sh | sudo bash
```

To customize the install directory, state directory, or runtime user:

```bash
curl -fsSL https://releases.pixelheart.io/install.sh \
  | sudo PIXELHEART_INSTALL_DIR=/home/pi/pixelheart \
         PIXELHEART_PERSIST_DIR=/home/pi/pixelheart/persist \
         PIXELHEART_USER=pi \
         bash
```

This downloads the latest release from `https://releases.pixelheart.io/latest.json`, verifies its SHA-256 checksum, sets up an atomic `current` symlink, installs `pixelheart.service`, `pixelheart-updater.timer`, Polkit rules, and captive-portal `dnsmasq` config, and starts PixelHeart immediately.

Check service logs with:

```bash
journalctl -u pixelheart.service -f
```

### Building from source on a Pi

If you prefer to compile locally from a git checkout (build the client bundle on a dev machine with `npm run build:client` first if you don't want Node.js on the Pi):

```bash
sudo ./scripts/setup.sh
sudo systemctl start pixelheart
```

## First-Run Wi-Fi Setup, Controls & HomeKit

1. **First boot (unprovisioned):** PixelHeart starts an open Wi-Fi hotspot named `pixelheart_<uid>` and renders a scannable `SETUP` Wi-Fi join QR code (`WIFI:T:nopass;S:pixelheart_<uid>;;`) on the LED matrix.
2. **Scan & configure Wi-Fi:** Scan the QR code with your iPhone or Android camera to join `pixelheart_<uid>` in one tap—the captive portal opens the setup page automatically (or open `http://10.42.0.1`), then pick your home Wi-Fi network and enter its password.
3. **Connected:** Once connected, the LED matrix defaults to the **Connect** visualization (`CONNECT` QR code for `http://<pi-ip>` or `http://<hostname>.local`). If the password was incorrect, PixelHeart automatically restores `pixelheart_<uid>` and the `SETUP` QR code.
4. **Controls & Connect QR:** Use the web UI to toggle power, switch scenes (`Aquarium`, `Bonsai`, `Fire`, `Snowy Cabin`), or select **Connect** to show the scannable Web UI QR code on the LED matrix at any time.
5. **Settings & Factory Reset:** Tap the gear icon in the top-right to adjust volume, check for firmware updates, or run **Reset Settings & Forget Wi-Fi** to return to first-run setup mode.
6. **Apple HomeKit:** Pair using PIN `031-45-155` (configurable via `PIXELHEART_HOMEKIT_PIN`, port `51826`).

| Controls | Wi-Fi Setup | Settings & Factory Reset |
| --- | --- | --- |
| ![Desktop Controls](docs/screenshots/desktop-controls.png) | ![Mobile Wi-Fi Setup](docs/screenshots/mobile-wifi-setup.png) | ![Mobile Settings](docs/screenshots/mobile-settings.png) |

## Auto-Updates & Releases

Every push to `main` runs `.github/workflows/release.yml`, which auto-increments the patch version tag (`v1.0.x`), cross-compiles all targets, signs every artifact with Ed25519, and publishes them plus `latest.json` to Cloudflare R2 (`https://releases.pixelheart.io`):

- `aarch64-unknown-linux-gnu` — 64-bit Raspberry Pi tarball
- `armv7-unknown-linux-gnueabihf` — 32-bit Raspberry Pi tarball
- `xtensa-esp32s3-espidf` — ESP32-S3 OTA app `.bin` and merged 8 MB factory `.bin`

On Raspberry Pi, `pixelheart-updater.timer` checks for updates every 6 hours (or immediately via **Settings → Check for Software Update**). Downloads are verified against the baked-in Ed25519 public key and SHA-256 digest before swapping `current` atomically. If a new version crashes within 30 seconds of boot, `pixelheart verify-boot` automatically rolls back to `previous` and blacklists the bad version.

### Release pipeline configuration

GitHub Actions **Variables**:
- `PIXELHEART_R2_BUCKET` — Cloudflare R2 bucket name (e.g. `pixelheart-releases`)
- `PIXELHEART_R2_PUBLIC_URL` — Public base URL (e.g. `https://releases.pixelheart.io`)
- `PIXELHEART_RELEASE_PUBKEY` — Base64 Ed25519 public key (generated via `cargo run -p pixelheart -- keygen`)

GitHub Actions **Secrets**:
- `PIXELHEART_SIGNING_KEY` — Base64 Ed25519 private signing key
- `CLOUDFLARE_API_TOKEN` — Cloudflare API token with R2 Edit + Workers Edit permissions
- `CLOUDFLARE_ACCOUNT_ID` — Cloudflare account ID

## ESP32-S3 Firmware

The standalone ESP32-S3 firmware lives in [rust/pixelheart-esp32](rust/pixelheart-esp32) and shares `pixelheart-core` (`f32` visualizations + QR renderer) with the Pi and WebAssembly builds.

### Flash a prebuilt factory image

Download `pixelheart-<version>-esp32s3-factory.bin` from `https://releases.pixelheart.io` (or GitHub Releases) and flash at offset `0x0`:

```bash
espflash write-bin --chip esp32s3 0x0 pixelheart-<version>-esp32s3-factory.bin
```

Subsequent updates are downloaded automatically over HTTPS from `https://releases.pixelheart.io/latest.json` into the inactive A/B OTA partition (`ota_0` / `ota_1`), verified with Ed25519 + SHA-256, and automatically rolled back by the ESP-IDF bootloader if the new firmware fails to confirm healthy boot after 30 seconds.

### Build locally

With the Espressif Rust toolchain (`espup` + `espflash`) installed:

```bash
cd rust/pixelheart-esp32
cargo build --release
```

## Audio (Headless Raspberry Pi Setup)

`pi-image/install.sh` automatically installs PipeWire + WirePlumber + `mpg123` + `alsa-utils`, disables onboard PWM audio (`dtparam=audio=off` + `blacklist snd_bcm2835`), enables user linger, masks conflicting `rpi-first-boot-wizard` / `pulseaudio` units, and installs WirePlumber rules (`51-usb-audio-priority.lua` / `.conf`) so any USB speaker/DAC is preferred over HDMI automatically.

If you need to verify or configure audio manually on a headless Pi:

- Disable PulseAudio to avoid conflicts with PipeWire:
```bash
systemctl --user disable --now pulseaudio.service pulseaudio.socket
systemctl --user mask pulseaudio.service pulseaudio.socket
sudo systemctl disable --now pulseaudio.service
```

- Ensure PipeWire + WirePlumber are enabled and linger is active:
```bash
systemctl --user enable --now pipewire pipewire-pulse wireplumber
sudo loginctl enable-linger pi
```

- Verify the USB audio output is active:
```bash
pactl list sinks short
```

## Local Development

```bash
# Run Rust unit tests (workspace + ESP OTA simulator)
cargo test --workspace
cargo test -p pixelheart --no-default-features --features esp32

# Build WASM + Pi control web UI (dist/client)
npm run build:client

# Run the PixelHeart server locally without Pi hardware (mock Wi-Fi onboarding)
cargo run -p pixelheart -- --headless --mock-wifi
```

Key environment variables (see [rust/pixelheart/src/config.rs](rust/pixelheart/src/config.rs) for all options):

| Variable | Default | Description |
| --- | --- | --- |
| `PIXELHEART_ENV` | `development` | Set to `production` to bind port 80 (or 443 with HTTPS) and enable static caching. |
| `PIXELHEART_PORT` | `3000` / `80` | HTTP(S) listen port. |
| `PIXELHEART_DROP_USER` | *(none)* | Drop root privileges to this user after binding port 80 and initializing GPIO. |
| `PIXELHEART_PROVISIONING` | `1` on ARM | Enable first-run `pixelheart_<uid>` Wi-Fi AP onboarding. |
| `PIXELHEART_HOMEKIT_PIN` | `031-45-155` | HomeKit pairing PIN. |
| `PIXELHEART_LATITUDE` / `PIXELHEART_LONGITUDE` | `37.563` / `-122.3255` | Coordinates used for sunrise/sunset sky lighting. |
| `PIXELHEART_HTTPS` | `0` | Set to `1` to enable TLS using `PIXELHEART_SSL_CERT` and `PIXELHEART_SSL_KEY`. |

## The Website (`pixelheart.io`)

The browser build of the visualizations is served at [pixelheart.io](https://pixelheart.io/) by Cloudflare Workers:

- `npm run dev:www` runs it locally with hot reloading.
- `npm run build:www` builds it into `dist/www`, and `npx wrangler dev` serves that build locally.

Each push to `main` runs `.github/workflows/main.yml`, which builds `dist/www` and deploys two Workers with `wrangler deploy`:

| Config | Worker | Purpose |
| --- | --- | --- |
| `wrangler.jsonc` | `pixelheart-io` | Serves `dist/www` at `pixelheart.io` as static assets. No Worker code runs for these requests. |
| `wrangler.redirect.jsonc` | `pixelheart-io-redirect` | Redirects `vibes.pixelheart.io` and `www.pixelheart.io` to `pixelheart.io`. |

Pull requests build the site and run `wrangler deploy --dry-run` without deploying.

Note: a hostname that still has DNS records of its own cannot become a custom domain of a Worker (deploy fails with error `100117`)—delete those DNS records before the first deploy.

## Optional HTTPS (Let's Encrypt)

By default, PixelHeart serves HTTP on port 80 on your local network. To enable HTTPS with a Let's Encrypt certificate (using Cloudflare DNS-01):

1. Install Certbot and the Cloudflare plugin:
   ```bash
   sudo apt install certbot python3-certbot-dns-cloudflare
   ```
2. Create `/etc/letsencrypt/cloudflare.ini` (`sudo chmod 600 /etc/letsencrypt/cloudflare.ini`):
   ```ini
   dns_cloudflare_api_token = your-cloudflare-dns-token
   ```
3. Request your certificate and verify renewal:
   ```bash
   sudo certbot certonly \
     --dns-cloudflare \
     --dns-cloudflare-credentials /etc/letsencrypt/cloudflare.ini \
     -d yourdomain.com
   sudo certbot renew --dry-run
   ```
4. Enable HTTPS in `/etc/systemd/system/pixelheart.service`:
   ```ini
   Environment=PIXELHEART_HTTPS=1
   Environment=PIXELHEART_SSL_KEY=/etc/letsencrypt/live/yourdomain.com/privkey.pem
   Environment=PIXELHEART_SSL_CERT=/etc/letsencrypt/live/yourdomain.com/fullchain.pem
   ```
   (PixelHeart loads TLS certificates before dropping root privileges, so no extra file-group workarounds are needed.)
5. Add a renewal hook at `/etc/letsencrypt/renewal-hooks/post/restart-pixelheart.sh` (`sudo chmod +x`):
   ```bash
   #!/bin/bash
   systemctl restart pixelheart
   ```
