# Nice Clock

Nice Clock is a native desktop clock for 64-bit Windows 11. It shows local time in 24-hour `HH:MM` format by default, with fixed-width digits in the Windows accent colour. The local date appears underneath in English, for example `Monday, 30 November`. It starts in the centre of the primary monitor's work area, and the desktop is visible through the background and translucent text.

## Run and configure

Open [`dist/nice-clock.exe`](dist/nice-clock.exe). Keep the [Google Sans licence](dist/OFL-Google-Sans.txt) with the executable if you redistribute it. The font is embedded and the app uses Windows system libraries.

Drag a visible digit to move the clock. Right-click a digit to open the menu.

| Menu item | What it does |
| --- | --- |
| Always on top | Keeps the widget above ordinary windows. Off by default. |
| Click-through | Passes mouse input through the digits. Off by default. Press **Ctrl+Alt+Shift+C** to toggle it from anywhere. Windows must reserve that shortcut for Nice Clock before click-through can be enabled. |
| Show seconds | Switches the display to `HH:MM:SS`. Off by default. |
| Text opacity | Selects 30%, 50%, 65%, 75%, 85% or 100%. Defaults to 85%. |
| Font size | Selects 32, 48, 64, 80, 96, 128, 160, 192, 224 or 256 device-independent pixels. Defaults to 160. The date scales with the time at the 13:44 font-size ratio of the Waffles Shell minimal clock. The widget shrinks to fit smaller work areas. |
| Reset position | Returns the clock to the centre of the primary work area. |
| Exit | Closes the widget. |

Settings are saved in `%LOCALAPPDATA%\NiceClock\settings.ini`. The file stores the menu preferences and the centre coordinates in desktop pixels after dragging. Missing or invalid values use defaults. To restore all defaults, exit the widget and delete the settings file. One instance can run per Windows session.

## Build from Linux

Install stable Rust through [rustup](https://rustup.rs/) and install MinGW-w64. On Debian or Ubuntu, use `sudo apt install gcc-mingw-w64-x86-64`. On Arch Linux, use `sudo pacman -S mingw-w64-gcc`.

Run these commands from the project directory.

```sh
rustup target add x86_64-pc-windows-gnu
cargo build --release --target x86_64-pc-windows-gnu
```

The executable is `target/x86_64-pc-windows-gnu/release/nice-clock.exe`. Cargo uses `x86_64-w64-mingw32-gcc` and the release profile enables LTO and strips symbols. Add `--locked` to enforce the checked-in dependency versions. Copy the executable and `assets/OFL-Google-Sans.txt` when preparing a distribution.

Run `cargo test --locked` on Linux to check time formatting and alignment, pixel alpha math, and settings parsing. Inspect the release PE with `file` and `x86_64-w64-mingw32-objdump -p`.

The [GitHub Actions workflow](.github/workflows/windows-build.yml) builds the GNU target on Ubuntu. In **Actions → Build Nice Clock → Run workflow**, enable `build_msvc` for an additional build on a Windows runner. Both jobs upload the executable and its font licence in the run's artifacts.

## Implementation

The Win32 message loop owns one borderless, per-monitor DPI-aware layered window. A native timer aligns to the next wall-clock second. Clock-change and resume messages trigger a fresh local-time read. The renderer caches the digit and colon masks and reuses a 32-bit bitmap. The window uses per-pixel alpha for text smoothing and a fully transparent background, and normal updates preserve keyboard focus.

The clock queries the system accent through WinRT `UISettings` and reacts to colour-change events and Win32 colour and theme broadcasts. If the query fails, it tries the DWM colour and then falls back to `#0078D4`. GDI loads [Google Sans Bold v14.000](https://github.com/googlefonts/googlesans/releases/tag/v14.000), the same face and weight used by the Waffles Shell desktop clock, privately from the executable. It falls back to Segoe UI Bold. The running app uses no network access or telemetry.

## Verification

The release was built on Linux. All six unit tests passed, and the GitHub Actions workflow passed `actionlint`. PE inspection confirmed an x86-64 Windows GUI executable with only Windows system DLL imports.

The packaged executable was exercised under Wine 11.22 on a 1440 × 900 virtual display. Checks covered transparency over light and dark backgrounds, seconds advancing while another window kept focus, dragging, the native menu, text opacity and size, always-on-top, restoring a saved position and topmost preference after relaunch, click-through and shortcut recovery, reset, and exit. A second launch left the existing instance running. After switching to Bold, a fresh Wine prefix confirmed that GDI selects the embedded face even when Google Sans is absent from the system font list.

The seconds toggle was also verified under Wine. A fresh launch hid seconds, the clock resized around its centre in both directions, and both menu states were restored after relaunch. The date row was checked at the default size and at 32 DIP, including with seconds displayed. The 32 DIP setting was restored after relaunch.

Native Windows 11 acceptance remains pending for live accent changes with title-bar accent disabled, mixed-DPI dragging, monitor removal, clock changes after resume, and idle CPU and memory measurements. The optional MSVC build still needs a GitHub Actions run.
