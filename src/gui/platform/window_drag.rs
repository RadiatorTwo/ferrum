use winit::error::ExternalError;
#[cfg(not(target_os = "macos"))]
use winit::window::ResizeDirection;
use winit::window::Window;

/// Lets the OS move the window along with the mouse until the button is released.
pub fn drag_window(window: &Window) -> Result<(), ExternalError> {
    #[cfg(target_os = "windows")]
    reset_stale_drag(window);
    window.drag_window()
}

/// Lets the OS resize the window along with the mouse until the button is released.
#[cfg(not(target_os = "macos"))]
pub fn drag_resize_window(
    window: &Window,
    direction: ResizeDirection,
) -> Result<(), ExternalError> {
    #[cfg(target_os = "windows")]
    reset_stale_drag(window);
    window.drag_resize_window(direction)
}

/// Makes winit forget a drag that never really began.
///
/// winit marks the window as "dragging" when a drag is requested, ignores all further
/// requests while the mark is set, and clears it only on `WM_EXITSIZEMOVE`. When the mouse
/// button is already up by the time Windows handles the request, Windows never enters its
/// move loop and never sends that message, so the window could not be moved or resized
/// again until it was closed. A new drag request means no move loop is running, so a mark
/// that is still set is always stale.
#[cfg(target_os = "windows")]
fn reset_stale_drag(window: &Window) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_EXITSIZEMOVE};

    let Some(hwnd) = super::windows::window_hwnd(window) else {
        return;
    };
    // SAFETY: The handle belongs to a live window of this thread, and WM_EXITSIZEMOVE
    // carries no pointers.
    unsafe {
        SendMessageW(hwnd, WM_EXITSIZEMOVE, 0, 0);
    }
}
