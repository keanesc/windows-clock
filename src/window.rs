use std::{
    cell::{Cell, RefCell},
    mem::size_of,
};

use windows::{
    Win32::{
        Foundation::{
            CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HINSTANCE, HWND, LPARAM,
            LRESULT, POINT, RECT, SIZE, SetLastError, WIN32_ERROR, WPARAM,
        },
        Graphics::Gdi::{
            GetMonitorInfoW, MONITOR_DEFAULTTONULL, MONITOR_DEFAULTTOPRIMARY, MONITORINFO,
            MonitorFromPoint,
        },
        System::{LibraryLoader::GetModuleHandleW, Threading::CreateMutexW},
        UI::{
            HiDpi::{
                AreDpiAwarenessContextsEqual, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
                GetDpiForWindow, GetThreadDpiAwarenessContext, SetProcessDpiAwarenessContext,
            },
            Input::KeyboardAndMouse::{
                MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey, UnregisterHotKey,
                VK_C,
            },
            WindowsAndMessaging::*,
        },
    },
    core::{Error, PCWSTR, Result, w},
};

use crate::{
    accent::Accent,
    clock::{self, LocalTime},
    menu::{self, Command},
    pixels::Rgb,
    render::{LayoutRequest, PrivateFont, Renderer},
    settings::Settings,
};

const CLASS: PCWSTR = w!("NiceClock.Widget");
const TITLE: PCWSTR = w!("Nice Clock");
const CLOCK_TIMER: usize = 1;
const CLICK_HOTKEY: i32 = 1;
const UPDATE_ACCENT: u32 = WM_APP + 1;
const UPDATE_GEOMETRY: u32 = WM_APP + 2;

pub fn run() -> Result<()> {
    let Some(_instance) = SessionInstance::acquire()? else {
        return Ok(());
    };
    dpi_awareness()?;

    let settings = Settings::load();
    let saved = settings.center.map(|(x, y)| POINT { x, y });
    let (display, anchor) = Display::locate(saved)?;
    let accent = Accent::new();
    let color = accent.color();
    let state = Box::new(WindowState {
        app: RefCell::new(App {
            settings,
            accent,
            color,
            time: clock::local_time().0,
            renderer: None,
            font: PrivateFont::register(),
            hotkey: false,
            unsaved: false,
        }),
        pending_dpi_rect: Cell::new(None),
        display_changed: Cell::new(false),
        save_position: Cell::new(false),
        fatal_error: RefCell::new(None),
    });

    let window = create_window(&state, anchor)?;
    let hwnd = window.0;
    {
        let mut app = state.app.borrow_mut();
        app.accent.notify_window(hwnd, UPDATE_ACCENT);
        app.color = app.accent.color();
        // SAFETY: The HWND belongs to this UI thread. The key is a documented virtual-key code.
        app.hotkey = unsafe {
            RegisterHotKey(
                Some(hwnd),
                CLICK_HOTKEY,
                MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT,
                u32::from(VK_C.0),
            )
        }
        .is_ok();
        if app.settings.click_through && (!app.hotkey || set_click_through(hwnd, true).is_err()) {
            app.settings.click_through = false;
        }
        if app.settings.always_on_top {
            set_topmost(hwnd, true)?;
        }
        app.arm_clock(hwnd)?;
        app.place(hwnd, display, anchor, current_dpi(hwnd), false)?;
    }
    // SAFETY: The surface is ready, and this show mode preserves the foreground window.
    let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };

    let mut message = MSG::default();
    loop {
        // SAFETY: The message buffer lives through retrieval and dispatch on the owning UI thread.
        unsafe {
            match GetMessageW(&mut message, None, 0, 0).0 {
                -1 => return Err(Error::from_thread()),
                0 => break,
                _ => {
                    let _ = TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
        }
    }

    if let Some(error) = state.fatal_error.take() {
        Err(error)
    } else {
        Ok(())
    }
}

struct WindowState {
    // A modal menu or synchronous window API can reenter WndProc. Keep notification data
    // outside the mutably borrowed application and defer geometry changes to the queue.
    app: RefCell<App>,
    pending_dpi_rect: Cell<Option<RECT>>,
    display_changed: Cell<bool>,
    save_position: Cell<bool>,
    fatal_error: RefCell<Option<Error>>,
}

struct App {
    settings: Settings,
    accent: Accent,
    color: Rgb,
    time: LocalTime,
    renderer: Option<Renderer>,
    font: Option<PrivateFont>,
    hotkey: bool,
    unsaved: bool,
}

impl App {
    fn arm_clock(&mut self, hwnd: HWND) -> Result<()> {
        let (time, delay) = clock::local_time();
        self.time = time;
        // SAFETY: The timer belongs to this window, with a nonzero ID and no callback pointer.
        // Resetting the same ID realigns it to local time every time it is handled.
        if unsafe { SetTimer(Some(hwnd), CLOCK_TIMER, delay, None) } == 0 {
            return Err(Error::from_thread());
        }
        Ok(())
    }

    fn render(&mut self, hwnd: HWND) -> Result<()> {
        if let Some(renderer) = &mut self.renderer {
            renderer.update(hwnd, self.time, self.color, self.settings.opacity, None)?;
        }
        Ok(())
    }

    fn place(
        &mut self,
        hwnd: HWND,
        display: Display,
        anchor: POINT,
        dpi: u32,
        force: bool,
    ) -> Result<POINT> {
        let request = LayoutRequest {
            font_pixels: ((u32::from(self.settings.font_size) * dpi + 48) / 96) as i32,
            available_width: display.work.right - display.work.left,
            available_height: display.work.bottom - display.work.top,
            show_seconds: self.settings.show_seconds,
        };
        let rebuild = force
            || !self
                .renderer
                .as_ref()
                .is_some_and(|renderer| renderer.matches(request));
        // Present a complete new surface before replacing the last working one.
        let mut replacement = if rebuild {
            Some(Renderer::new(request, self.font.as_ref())?)
        } else {
            None
        };
        let renderer = replacement
            .as_mut()
            .or(self.renderer.as_mut())
            .ok_or_else(|| {
                Error::new(
                    windows::Win32::Foundation::E_FAIL,
                    "The clock surface is unavailable.",
                )
            })?;
        let size = renderer.size();
        let position = display.place(anchor, size);
        renderer.update(
            hwnd,
            self.time,
            self.color,
            self.settings.opacity,
            Some(position),
        )?;
        if let Some(replacement) = replacement {
            self.renderer = Some(replacement);
        }
        Ok(POINT {
            x: position.x + size.cx / 2,
            y: position.y + size.cy / 2,
        })
    }

    fn reconcile_geometry(&mut self, hwnd: HWND, state: &WindowState) -> Result<()> {
        let suggested = state.pending_dpi_rect.take();
        let display_changed = state.display_changed.replace(false);
        let save_position = state.save_position.replace(false);
        let rect = suggested.map_or_else(|| window_rect(hwnd), Ok)?;
        let (display, anchor) = Display::locate(Some(center(rect)))?;
        let position = self.place(hwnd, display, anchor, current_dpi(hwnd), display_changed)?;
        if save_position {
            self.settings.center = Some((position.x, position.y));
            self.save();
        }
        Ok(())
    }

    fn resize_clock(&mut self, hwnd: HWND, settings: Settings) -> Result<()> {
        let (display, anchor) = Display::locate(Some(center(window_rect(hwnd)?)))?;
        let previous = self.settings;
        self.settings = settings;
        match self.place(hwnd, display, anchor, current_dpi(hwnd), false) {
            Ok(position) => {
                if self.settings.center.is_some() {
                    self.settings.center = Some((position.x, position.y));
                }
                Ok(())
            }
            Err(error) => {
                self.settings = previous;
                Err(error)
            }
        }
    }

    fn command(&mut self, hwnd: HWND, command: Command, state: &WindowState) -> Result<()> {
        match command {
            Command::Topmost => {
                let topmost = !self.settings.always_on_top;
                set_topmost(hwnd, topmost)?;
                self.settings.always_on_top = topmost;
            }
            Command::ClickThrough if self.hotkey => {
                let enabled = !self.settings.click_through;
                set_click_through(hwnd, enabled)?;
                self.settings.click_through = enabled;
            }
            Command::Opacity(value) => {
                let previous = self.settings.opacity;
                self.settings.opacity = value;
                if let Err(error) = self.render(hwnd) {
                    self.settings.opacity = previous;
                    return Err(error);
                }
            }
            Command::FontSize(value) => {
                self.resize_clock(
                    hwnd,
                    Settings {
                        font_size: value,
                        ..self.settings
                    },
                )?;
            }
            Command::ShowSeconds => {
                self.time = clock::local_time().0;
                self.resize_clock(
                    hwnd,
                    Settings {
                        show_seconds: !self.settings.show_seconds,
                        ..self.settings
                    },
                )?;
            }
            Command::ResetPosition => {
                let (display, anchor) = Display::locate(None)?;
                let rect = window_rect(hwnd)?;
                let old_size = SIZE {
                    cx: rect.right - rect.left,
                    cy: rect.bottom - rect.top,
                };
                let left = anchor.x - old_size.cx / 2;
                let top = anchor.y - old_size.cy / 2;
                // SAFETY: This move preserves z-order and focus. It brings the window to the
                // primary monitor before querying the target DPI for the final centered layout.
                unsafe {
                    SetWindowPos(
                        hwnd,
                        None,
                        left,
                        top,
                        0,
                        0,
                        SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOSIZE,
                    )?;
                }
                self.place(hwnd, display, anchor, current_dpi(hwnd), false)?;
                state.pending_dpi_rect.take();
                self.settings.center = None;
            }
            Command::ClickThrough | Command::Exit => return Ok(()),
        }
        self.save();
        Ok(())
    }

    fn save(&mut self) {
        self.unsaved = match self.settings.save() {
            Ok(()) => false,
            Err(error) => {
                eprintln!("Could not save Nice Clock settings: {error}");
                true
            }
        };
    }
}

unsafe extern "system" fn wndproc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_NCCREATE {
        // SAFETY: Windows sends a live CREATESTRUCTW for WM_NCCREATE. Its lpCreateParams
        // came from create_window, which keeps the boxed state alive until after destruction.
        unsafe {
            let creation = &*(lparam.0 as *const CREATESTRUCTW);
            SetLastError(WIN32_ERROR(0));
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, creation.lpCreateParams as isize);
            if GetLastError().0 != 0 {
                return LRESULT(0);
            }
            return DefWindowProcW(hwnd, message, wparam, lparam);
        }
    }

    // SAFETY: The slot starts null and only this window procedure writes it. The owning
    // thread outlives the window, and it only exposes a shared, interior-mutable state.
    let state = unsafe { (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const WindowState).as_ref() };
    let Some(state) = state else {
        // SAFETY: Forward the untouched Win32 message and its parameters to the default handler.
        return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
    };

    match message {
        WM_NCHITTEST => return LRESULT(HTCAPTION as isize),
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_ERASEBKGND => return LRESULT(1),
        WM_TIMECHANGE => tick(hwnd, state),
        WM_TIMER if wparam.0 == CLOCK_TIMER => tick(hwnd, state),
        WM_POWERBROADCAST if wparam.0 == PBT_APMRESUMEAUTOMATIC as usize => {
            tick(hwnd, state);
            return LRESULT(1);
        }
        WM_DWMCOLORIZATIONCOLORCHANGED | WM_THEMECHANGED | WM_SYSCOLORCHANGE => {
            post(hwnd, UPDATE_ACCENT)
        }
        WM_SETTINGCHANGE => {
            post(hwnd, UPDATE_ACCENT);
            if wparam.0 == SPI_SETWORKAREA.0 as usize {
                post(hwnd, UPDATE_GEOMETRY);
            }
        }
        UPDATE_ACCENT => {
            if let Ok(mut app) = state.app.try_borrow_mut() {
                app.color = app.accent.color();
                report(app.render(hwnd));
            }
        }
        WM_DPICHANGED => {
            // SAFETY: For WM_DPICHANGED, lParam points to a valid suggested rectangle for
            // the duration of this call. Copy it before deferring the resize.
            let suggested = unsafe { *(lparam.0 as *const RECT) };
            state.pending_dpi_rect.set(Some(suggested));
            post(hwnd, UPDATE_GEOMETRY);
        }
        WM_DISPLAYCHANGE => {
            state.display_changed.set(true);
            post(hwnd, UPDATE_GEOMETRY);
        }
        WM_EXITSIZEMOVE => {
            state.save_position.set(true);
            post(hwnd, UPDATE_GEOMETRY);
        }
        UPDATE_GEOMETRY => {
            if let Ok(mut app) = state.app.try_borrow_mut() {
                report(app.reconcile_geometry(hwnd, state));
            }
        }
        // The default caption handler captures the button and consumes its release.
        WM_NCRBUTTONDOWN => return LRESULT(0),
        WM_NCRBUTTONUP | WM_CONTEXTMENU => context_menu(hwnd, state, lparam),
        WM_HOTKEY if wparam.0 == CLICK_HOTKEY as usize => {
            if let Ok(mut app) = state.app.try_borrow_mut() {
                report(app.command(hwnd, Command::ClickThrough, state));
            }
        }
        WM_DESTROY => {
            if let Ok(mut app) = state.app.try_borrow_mut() {
                app.accent.stop_notifications();
                if app.unsaved {
                    app.save();
                }
            }
            // SAFETY: WM_DESTROY runs on the owning UI thread while the HWND is still valid.
            unsafe {
                let _ = KillTimer(Some(hwnd), CLOCK_TIMER);
                let _ = UnregisterHotKey(Some(hwnd), CLICK_HOTKEY);
                PostQuitMessage(0);
            }
        }
        WM_NCDESTROY => {
            // SAFETY: Clear the borrowed pointer before the final default destruction step.
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                return DefWindowProcW(hwnd, message, wparam, lparam);
            }
        }
        _ => {
            // SAFETY: Non-client drag and other unhandled messages retain their Win32 defaults.
            return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
        }
    }
    LRESULT(0)
}

fn tick(hwnd: HWND, state: &WindowState) {
    if let Ok(mut app) = state.app.try_borrow_mut() {
        if let Err(error) = app.arm_clock(hwnd) {
            state.fatal_error.replace(Some(error));
            post(hwnd, WM_CLOSE);
        } else {
            report(app.render(hwnd));
        }
    }
}

fn context_menu(hwnd: HWND, state: &WindowState, lparam: LPARAM) {
    let Ok(app) = state.app.try_borrow() else {
        return;
    };
    let settings = app.settings;
    let hotkey = app.hotkey;
    // TrackPopupMenuEx dispatches messages, including clock ticks, before it returns.
    drop(app);
    let mut point = POINT {
        x: i32::from(lparam.0 as i16),
        y: i32::from((lparam.0 >> 16) as i16),
    };
    if lparam.0 == -1 {
        // SAFETY: The cursor position is written into a live POINT.
        if unsafe { GetCursorPos(&mut point) }.is_err() {
            return;
        }
    }
    match menu::open(hwnd, point, settings, hotkey) {
        Ok(Some(Command::Exit)) => post(hwnd, WM_CLOSE),
        Ok(Some(command)) => {
            let result = state.app.borrow_mut().command(hwnd, command, state);
            if let Err(error) = result {
                show_error(&format!(
                    "Nice Clock could not apply this setting.\n\n{error}"
                ));
            }
        }
        Ok(None) => {}
        Err(error) => show_error(&format!(
            "Nice Clock could not open its settings.\n\n{error}"
        )),
    }
}

fn post(hwnd: HWND, message: u32) {
    // SAFETY: This posts only an application-defined signal with no borrowed data.
    report(unsafe { PostMessageW(Some(hwnd), message, WPARAM(0), LPARAM(0)) });
}

fn report(result: Result<()>) {
    if let Err(error) = result {
        eprintln!("Nice Clock: {error}");
    }
}

fn create_window(state: &WindowState, anchor: POINT) -> Result<Window> {
    // SAFETY: The class is registered for this process and references static strings and
    // the WndProc above. The state address stays stable for the lifespan of the returned HWND.
    unsafe {
        let instance = HINSTANCE(GetModuleHandleW(None)?.0);
        let class = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_SIZEALL)?,
            lpszClassName: CLASS,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(Error::from_thread());
        }
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            CLASS,
            TITLE,
            WS_POPUP,
            anchor.x,
            anchor.y,
            1,
            1,
            None,
            None,
            Some(instance),
            Some(std::ptr::from_ref(state).cast()),
        )
        .map(Window)
    }
}

struct Window(HWND);

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: This guard runs on the owning thread before dropping the associated state.
        unsafe {
            if IsWindow(Some(self.0)).as_bool() {
                let _ = DestroyWindow(self.0);
            }
        }
    }
}

struct SessionInstance(HANDLE);

impl SessionInstance {
    fn acquire() -> Result<Option<Self>> {
        // SAFETY: The kernel copies the static name. The guard closes the returned handle.
        unsafe {
            SetLastError(WIN32_ERROR(0));
            let instance = Self(CreateMutexW(
                None,
                false,
                w!("Local\\NiceClock.Widget.Instance"),
            )?);
            Ok((GetLastError() != ERROR_ALREADY_EXISTS).then_some(instance))
        }
    }
}

impl Drop for SessionInstance {
    fn drop(&mut self) {
        // SAFETY: The handle is owned by this guard and has not been closed yet.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn dpi_awareness() -> Result<()> {
    // SAFETY: This runs before creating an HWND. An already-configured PMv2 mode also works.
    unsafe {
        let target = DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2;
        match SetProcessDpiAwarenessContext(target) {
            Err(_)
                if AreDpiAwarenessContextsEqual(GetThreadDpiAwarenessContext(), target)
                    .as_bool() =>
            {
                Ok(())
            }
            result => result,
        }
    }
}

fn current_dpi(hwnd: HWND) -> u32 {
    // SAFETY: The window was created on this UI thread and is still live.
    match unsafe { GetDpiForWindow(hwnd) } {
        0 => 96,
        dpi => dpi,
    }
}

fn set_topmost(hwnd: HWND, enabled: bool) -> Result<()> {
    let order = if enabled {
        HWND_TOPMOST
    } else {
        HWND_NOTOPMOST
    };
    // SAFETY: Move within the z-order while preserving geometry and focus.
    unsafe {
        SetWindowPos(
            hwnd,
            Some(order),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        )
    }
}

fn set_click_through(hwnd: HWND, enabled: bool) -> Result<()> {
    // SAFETY: The window is a live top-level layered window, owned by this thread.
    unsafe {
        let current = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let mask = WS_EX_TRANSPARENT.0 as isize;
        let next = if enabled {
            current | mask
        } else {
            current & !mask
        };
        if next != current {
            SetLastError(WIN32_ERROR(0));
            let previous = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next);
            if previous == 0 && GetLastError().0 != 0 {
                return Err(Error::from_thread());
            }
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct Display {
    work: RECT,
}

impl Display {
    fn locate(anchor: Option<POINT>) -> Result<(Self, POINT)> {
        // SAFETY: MonitorFromPoint takes a point by value. A null handle means the point
        // is off-screen, or a removed display used to contain it.
        unsafe {
            let anchor =
                anchor.filter(|point| !MonitorFromPoint(*point, MONITOR_DEFAULTTONULL).0.is_null());
            let monitor = match anchor {
                Some(point) => MonitorFromPoint(point, MONITOR_DEFAULTTONULL),
                None => MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY),
            };
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            GetMonitorInfoW(monitor, &mut info).ok()?;
            Ok((
                Self { work: info.rcWork },
                anchor.unwrap_or_else(|| center(info.rcWork)),
            ))
        }
    }

    fn place(self, anchor: POINT, size: SIZE) -> POINT {
        POINT {
            x: (anchor.x - size.cx / 2).clamp(self.work.left, self.work.right - size.cx),
            y: (anchor.y - size.cy / 2).clamp(self.work.top, self.work.bottom - size.cy),
        }
    }
}

fn center(rect: RECT) -> POINT {
    POINT {
        x: rect.left + (rect.right - rect.left) / 2,
        y: rect.top + (rect.bottom - rect.top) / 2,
    }
}

fn window_rect(hwnd: HWND) -> Result<RECT> {
    let mut rect = RECT::default();
    // SAFETY: rect is a live out buffer and hwnd is owned by the current UI thread.
    unsafe { GetWindowRect(hwnd, &mut rect) }?;
    Ok(rect)
}

pub fn wide_string(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

pub fn show_error(text: &str) {
    let text = wide_string(text);
    // SAFETY: Both strings are NUL-terminated and live until this modal call returns.
    unsafe { MessageBoxW(None, PCWSTR(text.as_ptr()), TITLE, MB_OK | MB_ICONERROR) };
}
