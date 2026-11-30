#![cfg_attr(windows, windows_subsystem = "windows")]
#![deny(unsafe_op_in_unsafe_fn)]

#[cfg(windows)]
mod accent;
#[cfg(any(windows, test))]
mod clock;
#[cfg(windows)]
mod menu;
#[cfg(any(windows, test))]
mod pixels;
#[cfg(windows)]
mod render;
#[cfg(any(windows, test))]
mod settings;
#[cfg(windows)]
mod window;

#[cfg(windows)]
fn main() {
    if let Err(error) = window::run() {
        window::show_error(&format!("Nice Clock could not continue.\n\n{error}"));
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Nice Clock runs on Windows. Cross-build it with --target x86_64-pc-windows-gnu.");
}
