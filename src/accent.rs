use windows::{
    Foundation::TypedEventHandler,
    UI::ViewManagement::{UIColorType, UISettings},
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        Graphics::Dwm::DwmGetColorizationColor,
        System::WinRT::{RO_INIT_SINGLETHREADED, RoInitialize, RoUninitialize},
        UI::WindowsAndMessaging::PostMessageW,
    },
    core::BOOL,
};

use crate::pixels::Rgb;

pub struct Accent {
    settings: Option<UISettings>,
    change_token: Option<i64>,
    // Drop the WinRT object before uninitializing its apartment.
    _apartment: Option<Apartment>,
}

impl Accent {
    pub fn new() -> Self {
        // SAFETY: This runs on the sole UI thread. A success is balanced by Apartment::drop.
        let apartment = unsafe { RoInitialize(RO_INIT_SINGLETHREADED) }
            .ok()
            .map(|()| Apartment);
        let settings = apartment.as_ref().and_then(|_| UISettings::new().ok());
        Self {
            settings,
            change_token: None,
            _apartment: apartment,
        }
    }

    pub fn notify_window(&mut self, hwnd: HWND, message: u32) {
        let Some(settings) = &self.settings else {
            return;
        };
        let window = hwnd.0 as usize;
        let handler = TypedEventHandler::new(move |_, _| {
            // SAFETY: PostMessageW can run on the WinRT notification thread. It carries
            // no references and Windows rejects a handle that has been destroyed.
            let _ = unsafe { PostMessageW(Some(HWND(window as _)), message, WPARAM(0), LPARAM(0)) };
            Ok(())
        });
        self.change_token = settings.ColorValuesChanged(&handler).ok();
    }

    pub fn stop_notifications(&mut self) {
        if let (Some(settings), Some(token)) = (&self.settings, self.change_token.take()) {
            let _ = settings.RemoveColorValuesChanged(token);
        }
    }

    pub fn color(&self) -> Rgb {
        if let Some(color) = self
            .settings
            .as_ref()
            .and_then(|settings| settings.GetColorValue(UIColorType::Accent).ok())
        {
            return Rgb(color.R, color.G, color.B);
        }

        let mut argb = 0;
        let mut opaque = BOOL(0);
        // SAFETY: Both out pointers refer to writable variables of the required types.
        if unsafe { DwmGetColorizationColor(&mut argb, &mut opaque) }.is_ok() {
            return Rgb::from_argb(argb);
        }
        Rgb(0, 120, 212)
    }
}

impl Drop for Accent {
    fn drop(&mut self) {
        self.stop_notifications();
    }
}

struct Apartment;

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: Each guard is created after successful initialization on this thread.
        unsafe { RoUninitialize() };
    }
}
