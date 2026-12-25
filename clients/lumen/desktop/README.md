# Lumen desktop shell

This is the Lumen web client in a native window, made with [Tauri 2](https://tauri.app).
The shell has no plugins and no commands of its own. F11 toggles fullscreen.

## Prerequisites

All systems need Rust 1.97, Node.js 22, the `wasm32-unknown-unknown` Rust target and
wasm-bindgen:

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130 --locked
```

- **Linux (Debian, Ubuntu):**
  `sudo apt-get install libwebkit2gtk-4.1-dev libxdo-dev libayatana-appindicator3-dev librsvg2-dev libssl-dev build-essential file patchelf`
- **Windows:** Microsoft C++ Build Tools ("Desktop development with C++") and the WebView2
  runtime. Windows 11 already has WebView2.
- **macOS:** the Xcode Command Line Tools (`xcode-select --install`).

Build the engine package and install the client once. Run this from the repository root:

```sh
(cd bindings/wasm-js && npm ci && npm run build)
(cd clients/lumen && npm ci)
```

## Develop

```sh
cd clients/lumen/desktop
npx --yes @tauri-apps/cli@2.13.1 dev
```

This starts the Vite server on port 5173 and opens the window on it. The content security
policy applies to built apps only, so also try a build before you trust a change.

## Build

```sh
cd clients/lumen/desktop
npx --yes @tauri-apps/cli@2.13.1 build
```

This builds the web client, then the app and its installers. Build on the system you target.
The results are in `src-tauri/target/release/bundle/`:

| System | Packages |
| --- | --- |
| Linux x86_64 | deb, AppImage |
| Windows x86_64 | NSIS installer |
| macOS arm64 | dmg, app |

The app version comes from `clients/lumen/package.json`. Also change `version` in
`src-tauri/Cargo.toml` when it changes. The installers are not signed.

## Icons

The icons come from `clients/lumen/public/icon.svg`. To remake them:

```sh
cd clients/lumen/desktop
npx --yes @tauri-apps/cli@2.13.1 icon ../public/icon.svg -o /tmp/lumen-icons
cp /tmp/lumen-icons/{32x32.png,128x128.png,128x128@2x.png,icon.icns,icon.ico} src-tauri/icons/
```

## What has been tried

Only Linux x86_64 (Ubuntu 24.04) has been built: debug builds and a debug deb package. The
debug app ran the client under a virtual X server with software rendering and reached the main
menu. A game was not played. Release builds, the AppImage, Windows and macOS have not been
built.
