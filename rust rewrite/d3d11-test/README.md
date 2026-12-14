# D3D11 fullscreen test target

Run `cargo run --release` from this folder. The window title includes its PID.
The background changes color continuously. Press F11 to request DXGI exclusive
fullscreen and press F11 again to return to a window. Resizing the window
recreates the swap-chain buffers; close the window to exit.

Exclusive fullscreen requires a compatible display, driver, and Windows
configuration. An error dialog reports a failed DXGI operation. Windows
fullscreen optimizations and game/driver behavior may affect the actual display
path; a successful call alone is not proof of physical scan-out behavior.
