# Aurora Crosshair — Rust rewrite

This is a Windows 10/11 desktop controller and crosshair overlay written in
Rust. It is separate from the original C++ renderer and Python controller.
The desktop overlay is a transparent, click-through, non-activating,
always-on-top window centered on the primary monitor. A separate, opt-in
in-game overlay targets 64-bit Direct3D 11 games, including exclusive
fullscreen. Its compatibility depends on the game and has to be tested in
the target game.

## Build and run

The Windows setup executable installs the app for the current user under
`%LOCALAPPDATA%\Programs\Aurora Crosshair Rust` and adds a Start menu shortcut.
Uninstall it from Windows Installed Apps. Installation and removal leave
existing crosshair settings in Documents untouched.

Install the Rust stable MSVC toolchain and the Visual Studio C++ build tools
with a Windows SDK. In a PowerShell terminal, from this directory, run:

```powershell
cargo run --release
```

The program starts the controller. Use its controls to select a crosshair,
adjust its scale, and start or stop the overlay. Closing the controller leaves
the overlay running. To run the overlay directly, use:

```powershell
cargo run --release -- --overlay
```

For distribution, build both components with the Microsoft C runtime linked
statically. Run these commands in the same PowerShell session:

```powershell
$env:RUSTFLAGS = '-C target-feature=+crt-static'
cargo build --release
cargo build --release --manifest-path ingame\Cargo.toml
Copy-Item ingame\target\release\aurora_ingame.dll target\release\
```

The controller is `target\release\aurora-crosshair-rust.exe`.
After building both components, compile `installer\AuroraCrosshairRust.iss`
with Inno Setup 6 to package the controller, in-game DLL, assets and
dependency notices into a setup executable in `dist`.

To try in-game mode, start the game, select its window under **In-game
Direct3D 11**, then choose **Attach / Show**. Refresh updates the list of
visible windows. Loading the DLL is not proof that the overlay is drawing;
the controller reports **Draw command queued** after the game's render
callback queues the overlay. Verify that it is visible in the game; this
status does not prove that a frame reached the display. If a game stops presenting frames, the request can
remain pending. **Hide** requests that the selected game's overlay stop
drawing on its next frame. The DLL stays loaded until the game exits; choosing
**Attach / Show** again requests that it draw again without reinjection.
The controller checks that a selected window still belongs to the same
process before acting. A load timeout has an unknown outcome; restart the
game before retrying.

In-game mode runs code in the chosen game process. Use it only where the
game's rules allow overlays: anti-cheat systems may block it or penalize its
use. It currently supports x64 Direct3D 11 only, not 32-bit games, Direct3D 9
or 12, OpenGL, or Vulkan. The target and controller should run as the same
Windows user; Windows permissions or a game running at a higher privilege
level can prevent attachment. The normal desktop overlay remains available
through **Start Overlay** and **Stop Overlay**.

For a portable copy, place the executable alongside an
`AuroraCrosshairDX\resources\crosshairs` directory containing the PNG assets,
preserving their category and nested directories, and place the in-game DLL
beside the executable if using that mode. This rewrite includes its own
copy of the original crosshair assets, detected automatically when running from
this source tree.

## Settings and resources

The application uses the existing `overlay_config.txt` format and defaults to
`%USERPROFILE%\Documents\Crosshair overlay`. Set `AURORA_OVERLAY_HOME` to
choose a different directory. The crosshair library under that directory's
`AuroraCrosshairDX\resources\crosshairs` takes precedence over the assets next
to the executable or in the source tree. Nested folders and Unicode paths are
supported. Invalid configuration transactions keep the previous settings.

The controller saves complete settings through a temporary file and an atomic
replacement. In-game control and status files live in the current user's
Local AppData `AuroraCrosshair` directory, identified by game process ID.
The overlay can also read compatible settings written by the
original controller. A sample configuration is:

```ini
scale=1.5
crosshair=dots/osupink.png
```

## Tests

Run `cargo test` for the Rust tests. Test the controller and overlay on an
interactive Windows desktop as well, including click-through behavior, display
and DPI changes, and the target game. A successful build or unit test alone
does not establish gameplay compatibility or performance.

The in-game renderer uses the MIT-licensed [hudhook](https://github.com/veeenu/hudhook)
framework. See `ingame/THIRD-PARTY-NOTICES.txt` for dependency notices. Its
settings worker checks for changes every 250 ms while the target process runs;
PNG decoding is off the rendering thread, while texture uploads occur when an
image changes.
