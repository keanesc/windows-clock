use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, POINT, WPARAM},
        UI::WindowsAndMessaging::{
            AppendMenuW, CreatePopupMenu, DestroyMenu, GetForegroundWindow, HMENU, MENU_ITEM_FLAGS,
            MF_CHECKED, MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING, PostMessageW,
            SetForegroundWindow, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenuEx,
            WM_NULL,
        },
    },
    core::{PCWSTR, Result, w},
};

use crate::settings::{FONT_SIZES, OPACITIES, Settings};

const TOPMOST: usize = 1;
const CLICK_THROUGH: usize = 2;
const RESET_POSITION: usize = 3;
const EXIT: usize = 4;
const SHOW_SECONDS: usize = 5;
const OPACITY_FIRST: usize = 100;
const FONT_FIRST: usize = 200;

pub enum Command {
    Topmost,
    ClickThrough,
    ShowSeconds,
    Opacity(u8),
    FontSize(u16),
    ResetPosition,
    Exit,
}

pub fn open(
    hwnd: HWND,
    at: POINT,
    settings: Settings,
    hotkey_available: bool,
) -> Result<Option<Command>> {
    let menu = Popup::new()?;
    menu.item(check(settings.always_on_top), TOPMOST, w!("Always on top"))?;
    let click_flags = check(settings.click_through)
        | if hotkey_available {
            MF_STRING
        } else {
            MF_GRAYED
        };
    let click_label = if hotkey_available {
        w!("Click-through\tCtrl+Alt+Shift+C")
    } else {
        w!("Click-through (shortcut unavailable)")
    };
    menu.item(click_flags, CLICK_THROUGH, click_label)?;
    menu.item(
        check(settings.show_seconds),
        SHOW_SECONDS,
        w!("Show seconds"),
    )?;

    let opacity = Popup::new()?;
    for (index, value) in OPACITIES.into_iter().enumerate() {
        opacity.preset(
            OPACITY_FIRST + index,
            format!("{value}%"),
            settings.opacity == value,
        )?;
    }
    menu.submenu(opacity, w!("Text opacity"))?;

    let font = Popup::new()?;
    for (index, size) in FONT_SIZES.into_iter().enumerate() {
        font.preset(
            FONT_FIRST + index,
            format!("{size} DIP"),
            settings.font_size == size,
        )?;
    }
    menu.submenu(font, w!("Font size"))?;
    menu.item(MF_SEPARATOR, 0, PCWSTR::null())?;
    menu.item(MF_STRING, RESET_POSITION, w!("Reset position"))?;
    menu.item(MF_STRING, EXIT, w!("Exit"))?;

    // SAFETY: The HWND and popup remain alive during the native menu's modal loop. The
    // user opened the menu explicitly. Foreground ownership lets outside clicks dismiss it.
    let id = unsafe {
        let foreground = GetForegroundWindow();
        let _ = SetForegroundWindow(hwnd);
        let id = TrackPopupMenuEx(
            menu.0,
            (TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON).0,
            at.x,
            at.y,
            hwnd,
            None,
        )
        .0 as usize;
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        if !foreground.0.is_null() && foreground != hwnd && GetForegroundWindow() == hwnd {
            let _ = SetForegroundWindow(foreground);
        }
        id
    };

    let command = match id {
        TOPMOST => Some(Command::Topmost),
        CLICK_THROUGH if hotkey_available => Some(Command::ClickThrough),
        SHOW_SECONDS => Some(Command::ShowSeconds),
        RESET_POSITION => Some(Command::ResetPosition),
        EXIT => Some(Command::Exit),
        OPACITY_FIRST..FONT_FIRST => OPACITIES
            .get(id - OPACITY_FIRST)
            .copied()
            .map(Command::Opacity),
        FONT_FIRST.. => FONT_SIZES
            .get(id - FONT_FIRST)
            .copied()
            .map(Command::FontSize),
        _ => None,
    };
    Ok(command)
}

fn check(selected: bool) -> MENU_ITEM_FLAGS {
    if selected {
        MF_CHECKED | MF_STRING
    } else {
        MF_STRING
    }
}

struct Popup(HMENU);

impl Popup {
    fn new() -> Result<Self> {
        // SAFETY: CreatePopupMenu takes no caller-owned arguments.
        unsafe { CreatePopupMenu() }.map(Self)
    }

    fn item(&self, flags: MENU_ITEM_FLAGS, id: usize, label: PCWSTR) -> Result<()> {
        // SAFETY: The popup is live and Windows copies the NUL-terminated label.
        unsafe { AppendMenuW(self.0, flags, id, label) }
    }

    fn preset(&self, id: usize, label: String, selected: bool) -> Result<()> {
        let label = super::window::wide_string(&label);
        self.item(check(selected), id, PCWSTR(label.as_ptr()))
    }

    fn submenu(&self, child: Popup, label: PCWSTR) -> Result<()> {
        self.item(MF_POPUP | MF_STRING, child.0.0 as usize, label)?;
        // DestroyMenu on the parent now owns and destroys this submenu.
        std::mem::forget(child);
        Ok(())
    }
}

impl Drop for Popup {
    fn drop(&mut self) {
        // SAFETY: This guard owns the menu and any attached submenus.
        let _ = unsafe { DestroyMenu(self.0) };
    }
}
