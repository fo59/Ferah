<p align="center">
  <img src="src-tauri/icons/128x128@2x.png" width="96" alt="Ferah icon" />
</p>

<h1 align="center">Ferah</h1>

<p align="center"><b>Give your machine room to breathe.</b><br>
A tiny, private system monitor for developers: see what your computer is doing and free it from local AI models, containers and dev servers in one click.</p>

<p align="center">macOS · Linux · free & open source (MIT)</p>

<p align="center">
  <img src="docs/screenshots/overview.png" width="300" alt="Overview" />
  <img src="docs/screenshots/dev-tools.png" width="300" alt="Developer tools" />
  <img src="docs/screenshots/cleaner.png" width="300" alt="Disk and leftovers" />
</p>

> *Ferah* (Turkish): airy, spacious, relieved. How your computer feels after you press **Relax**.

## Why

Activity Monitor and `htop` tell you that `python3.12` uses 9 GB. Ferah tells you that **ComfyUI** does, that it is a
**local AI** workload, and lets you stop it. Ollama models are *unloaded* through Ollama's own API instead of killing the
server, so the next request just reloads them.

## Features

- **Live metrics:** CPU (per core and load), memory with real **memory pressure**, swap, GPU usage and memory,
  CPU temperature with the **OS thermal state**, network up/down, disk.
- **Developer-aware process groups:** helpers fold into their app (Chrome's 23 helpers become one row), and interpreters
  show what they run (`node · vite`, `python · uvicorn`). Categories: Local AI, Containers & VMs, Editors & LSP,
  Dev runtimes, Databases, Build tools, Simulators, Browsers.
- **One-click Relax:** stops the categories you choose (Local AI by default) with a two-step confirmation.
- **Health hints and notifications:** tells you when memory pressure, heat, throttling or swapping is a real problem,
  and only then, even with the panel closed.
- **Ollama panel:** models in memory with one-click unload, installed models with sizes and a *fits in your RAM?*
  estimate.
- **Listening ports:** which of your programs listens on which port, whether it is reachable **from the network** or only
  from this computer, and stop it in one click.
- **Disk & leftovers:** developer caches that rebuild themselves (Xcode DerivedData, npm, pnpm, Yarn, pip, uv, Cargo, Go,
  Gradle, Homebrew, Playwright…) and **background services left behind by apps you deleted** (e.g. a Figma agent that
  keeps running after Figma is gone). Everything goes to the Trash, so it can be restored.
- **Security card (read-only):** disk encryption, firewall, SIP, Gatekeeper (macOS) or Secure Boot (Linux), and ports
  open to the network. Ferah never changes these settings.
- **Battery:** charge, power draw, time left, battery health and cycle count on laptops.
- **Menu bar / tray app** with CPU and RAM in the menu bar, plus an always-on-top **desktop widget**.
- **Glass UI** with built-in themes (Glass Dark, Glass Light, Aurora, Nord, Dracula, Mono) and
  [community themes](themes/) as plain JSON.
- English and Turkish.

## Lightweight by design

| | Ferah 1.0 (Apple Silicon, release build) |
|---|---|
| App size | ~3.7 MB |
| CPU, panel closed | ~0.3 % of one core (5 s sampling, no process scan) |
| Full process scan | ~10–18 ms every 2 s, only while the panel is open |
| Backend memory | ~18 MB (plus the system WebView) |

How: Rust + [Tauri](https://tauri.app) (system WebView, no bundled Chromium), no frontend framework, the process
table is only scanned while you are looking at it, and sensors and disks are polled less often than CPU.

## Security and privacy

Ferah is built to be safe to leave running on a work machine.

- **No network.** No telemetry, analytics, update pings or remote assets. The only connection ever made is to
  `127.0.0.1:11434` (local Ollama). The Content Security Policy blocks everything else, and CI fails if a new URL or
  socket appears in the code. The optional speed test only opens a page in *your browser*.
- **Cleaning is conservative.** Only fixed, well-known locations inside your home folder are scanned, file contents are
  never read, nothing happens without two clicks, items go to the Trash (never deleted), paths are re-validated right
  before moving (inside home, no symlinks, not a top-level folder), and a cache is refused while its tool is running.
  A launch agent is only called a leftover if its program is gone, or it lives in `~/Library` and no installed app
  from the same vendor remains. Apple's own agents, Homebrew services and programs on external drives are never flagged.
- **No root, ever.** Ferah never asks for elevated privileges and can only signal **your own** processes.
- **Protected processes.** OS components (`/System`, `/usr/libexec`, systemd, display servers…), shells, terminals,
  SSH/GPG agents and Ferah itself can never be stopped.
- **No PID-reuse accidents.** Every stop request carries the process start time and is re-verified right before
  signalling. Linux uses `pidfd` for race-free signals. Stopping is SIGTERM first, SIGKILL only if the very same
  process is still alive after 3 s (configurable).
- **Your command lines stay private.** They can contain tokens; they are only parsed in-process to name a group and
  never reach the UI.
- **Minimal attack surface.** The WebView gets no filesystem, shell or HTTP permissions; every action goes through a
  small set of validated Rust commands. Settings and themes are size-limited, schema-checked and sanitized.

See [SECURITY.md](SECURITY.md) for the threat model and how to report a vulnerability.

## Install

Download the latest build from [Releases](https://github.com/fo59/Ferah/releases):

- **macOS:** `Ferah_x.y.z_universal.dmg`. Builds are not notarized yet, so on first launch right-click the app and choose
  **Open**, or run `xattr -dr com.apple.quarantine /Applications/Ferah.app`.
- **Linux:** `.deb`, `.rpm` or `.AppImage`. A tray requires an AppIndicator-capable desktop (GNOME needs the
  *AppIndicator* extension).

## Build from source

Requirements: Rust 1.95+, Node 18+, and on Linux the Tauri dependencies
(`libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev`).

```bash
git clone https://github.com/fo59/Ferah.git && cd Ferah
npm install
npm run dev      # run in development
npm run build    # produce installers in src-tauri/target/release/bundle
cd src-tauri && cargo test
```

## Project layout

```
src-tauri/src/
  main.rs        app setup, tray, windows, commands
  monitor.rs     metric collection and process grouping
  categories.rs  developer-aware classification and protected processes
  killer.rs      verified, unprivileged process termination
  ollama.rs      local model status and unloading
  ports.rs       listening ports (lsof on macOS, /proc on Linux)
  cleaner.rs     developer caches, leftover services, move-to-Trash
  security.rs    read-only security posture checks
  battery.rs     battery and power draw
  util.rs        safe execution of fixed system tools (absolute paths, timeouts)
  platform.rs    macOS / Linux memory pressure, VM stats, thermal state
  settings.rs    validated settings and user themes
ui/              plain HTML/CSS/JS (no build step)
themes/          community themes
```

## Contributing

Issues and pull requests are welcome: process classification rules, translations and themes are the easiest places to
start. See [CONTRIBUTING.md](CONTRIBUTING.md).

---

## Türkçe

**Ferah**, geliştiriciler için hafif ve gizliliğe saygılı bir sistem izleyicisidir. CPU, bellek baskısı, GPU, sıcaklık
(işletim sisteminin termal durumuyla birlikte), ağ ve diski anlık gösterir. Yerel AI modelleri, container'lar ve dev
sunucuları gibi ağır süreçleri tanır ve tek tıkla durdurur. Ollama modellerini sunucuyu öldürmeden RAM'den boşaltır.

- İnternete hiç bağlanmaz, telemetri yoktur, root yetkisi istemez.
- Sadece size ait süreçleri durdurabilir. Sistem bileşenleri, terminaller ve kabuklar korunur.
- Ollama modellerini gösterir, "RAM'ime sığar mı?" tahmini yapar.
- Hangi programın hangi portu dinlediğini ve portun ağa açık olup olmadığını gösterir.
- Geliştirici önbelleklerini ve sildiğin uygulamalardan kalan arka plan servislerini (ör. Figma'nın ajanı) bulur;
  her şeyi Çöp Kutusu'na taşır, yani geri alınabilir.
- Disk şifreleme, güvenlik duvarı gibi güvenlik ayarlarını sadece okur, hiçbirini değiştirmez.
- Panel kapalıyken tek çekirdeğin ~%0,3'ünü kullanır.
- macOS ve Linux'ta çalışır. MIT lisanslıdır ve tamamen ücretsizdir.
