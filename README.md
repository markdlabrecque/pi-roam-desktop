# Pi Roam desktop

A window onto [Pi Roam](https://pi.dev/roam) running on another computer, over
Tailscale. The Pi Roam server stays on the always-on machine; this app only
shows its page.

It's Conveyor's desktop app (`conveyor/desktop`) with Pi Roam's name, address
and checks: a [Tauri 2](https://v2.tauri.app) app for macOS and Linux, with no
npm packages.

## Install

Needs Rust (`rustup default stable`) and the Tauri CLI
(`cargo install tauri-cli --version '^2' --locked`).

```sh
sh install.sh              # build and install for this user, no root
sh install.sh --uninstall  # remove it
```

On macOS it builds one app for both Mac chips, signed ad hoc only, into
`~/Applications/Pi Roam.app`. On Linux it installs
`~/.local/bin/pi-roam-desktop` and a launcher entry.

On NixOS, build it with Nix instead: `rustPlatform.buildRustPackage` with
`cargo-tauri.hook`, `cargoRoot = "src-tauri"`, and `webkitgtk_4_1`,
`glib-networking`, `aws-lc` and GStreamer's `gst-plugins-base` and
`gst-plugins-good` as build inputs (nixpkgs builds `aws-lc-sys`
against its own AWS-LC). Skip the test that resolves a name, since the build
sandbox has no network: `--skip=check::tests::a_name_that_does_not_resolve_is_not_found`.

## Releases

A release is a version tag on main (`v0.2.0`). Set the same version in
`src-tauri/Cargo.toml` and `src-tauri/tauri.conf.json` first. There's no CI:
installs build from the tag on the machine.

## Use

The app starts at `https://nix.tailc0e3c3.ts.net:8799`. To change it, choose
Change address in the Pi Roam menu. It asks the address for Pi Roam's page
before showing it, and while there's no answer it says why:

- **Tailscale looks off:** the name doesn't resolve.
- **Not answering:** the computer is asleep or offline.
- **Pi Roam is not running:** Tailscale Serve answers 502.
- **Pi Roam refuses this address:** 403. Add the address under Pi Roam's
  Settings → Public address on the server.

It checks again every 10 seconds while failing, and every 30 while shown. Links
to other sites open in the default browser, and the page can call nothing in
the app.

## Microphone

Pi Roam's page can use the microphone for voice. The first time it asks, you're
asked too, and the answer is kept:

- **macOS** asks with its own prompt and remembers the answer for the app. To
  change it: System Settings → Privacy & Security → Microphone. The app is
  signed ad hoc, so macOS may ask again after a rebuild.
- **Linux** has no such prompt, so the app asks in a dialog and keeps the answer
  in `~/.config/dev.markdlabrecque.pi-roam-desktop/config.json`. To be asked
  again, choose Ask Again About the Microphone in the Pi Roam menu. Changing the
  address also forgets the answer. Audio capture needs GStreamer's
  `gst-plugins-good` (PulseAudio) or PipeWire's GStreamer plugin.

Only Pi Roam's page gets the microphone, never the app's own status screen. The
camera and other devices get the webview's usual handling.

The icon is Pi Roam's own home-screen icon (`/icons/apple-touch-icon.png` on its
server), redrawn at full size in `app-icon.svg`. To regenerate the icons:
`cd src-tauri && cargo tauri icon ../app-icon.svg -o icons`.

## Test

```sh
cargo test --manifest-path src-tauri/Cargo.toml
```

## License

MIT. The fonts in `ui/fonts` (Fraunces, Instrument Sans) are under the SIL Open Font License.
