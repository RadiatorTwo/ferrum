pub mod settings_window;

use windows_sys::Win32::Foundation::HWND;
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

/// Returns the Win32 handle of `window`.
/// winit only hands it out on the event loop thread; elsewhere this is `None`.
pub(super) fn window_hwnd(window: &Window) -> Option<HWND> {
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(win32) => Some(win32.hwnd.get() as HWND),
        _ => None,
    }
}
