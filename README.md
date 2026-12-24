<p align="center">
  <img src="apps/qucord/assets/icon-256.png" width="120" alt="Qucord">
</p>

# Qucord

**Qucord is a lightweight, native Discord client written in Rust.** No Electron, no browser engine — one small, fast program with a familiar interface, voice, plugins and themes.

## Download

Grab the latest `QucordSetup.exe` from the [Releases](../../releases) page and run it. It installs Qucord in your Programs folder, adds a desktop shortcut and a Start menu entry and adds Qucord to Installed apps. No administrator rights needed.

Qucord updates itself: open **Settings → Update** to check for a new version, read what changed and update with one click. It downloads the new installer, restarts and keeps your login, settings and plugins.

## Build from source

You need Rust 1.98+ with the MSVC toolchain, plus CMake, NASM and LLVM on PATH.

```sh
cargo build --release -p qucord
```

The executable lands in `target/release/qucord.exe`.

## Plugins

Qucord ships with built-in plugins (message logger, fake nitro, translate, text replace, voice messages and more). Toggle them in **Settings → Qucord Plugins**.

## License

Source-available under the [PolyForm Noncommercial 1.0.0](LICENSE). Based on [RustCord](https://github.com/VRonGitHub/RustCord) by VRonGitHub; third-party components keep their own licenses (see `THIRD_PARTY_NOTICES.md`).
