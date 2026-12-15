//! Opens URLs and files with the application the operating system has registered.

use std::path::Path;
#[cfg(not(target_os = "windows"))]
use std::process::Command;

/// File types that run code when opened. They are shown in the file manager
/// instead, so a click on terminal output never starts a program.
const RUNNABLE_EXTENSIONS: [&str; 30] = [
    "app", "appref-ms", "bat", "chm", "cmd", "com", "command", "cpl", "desktop", "exe", "hta",
    "jar", "js", "jse", "lnk", "msc", "msi", "msp", "pif", "ps1", "py", "pyw", "reg", "scr", "sh",
    "tool", "url", "vbe", "vbs", "wsf",
];

/// Opens a URL in the default browser.
pub(super) fn open_url(url: &str) {
    open_in_background(url.to_string());
}

/// Opens a file or directory. Runnable files are only shown in the file manager.
pub(super) fn open_path(path: &Path) {
    if is_runnable(path) {
        reveal(path);
    } else {
        open_in_background(path.to_string_lossy().into_owned());
    }
}

fn is_runnable(path: &Path) -> bool {
    let by_extension = path.extension().is_some_and(|ext| {
        RUNNABLE_EXTENSIONS
            .iter()
            .any(|runnable| ext.eq_ignore_ascii_case(runnable))
    });
    by_extension || has_execute_permission(path)
}

#[cfg(unix)]
fn has_execute_permission(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn has_execute_permission(_path: &Path) -> bool {
    false
}

/// Opening can block (slow handlers, "Open with" dialogs), so it runs on its own thread.
fn open_in_background(target: String) {
    std::thread::spawn(move || {
        if let Err(e) = open_with_default_app(&target) {
            eprintln!("[ferrum] cannot open {target}: {e}");
        }
    });
}

#[cfg(target_os = "windows")]
fn open_with_default_app(target: &str) -> anyhow::Result<()> {
    use windows_sys::Win32::System::Com::{
        COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
    };
    use windows_sys::Win32::UI::Shell::{SE_ERR_NOASSOC, ShellExecuteW};
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let wide = |text: &str| -> Vec<u16> { text.encode_utf16().chain(std::iter::once(0)).collect() };
    let file = wide(target);
    let execute = |verb: Option<&[u16]>| {
        // SAFETY: `file` and `verb` are NUL-terminated UTF-16 buffers that outlive
        // the call. All other pointer arguments are documented as optional.
        let code = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb.map_or(std::ptr::null(), <[u16]>::as_ptr),
                file.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        code as usize
    };

    // SAFETY: called on a thread that was created for this function, and balanced
    // by `CoUninitialize` below when it succeeds.
    let com_ready = unsafe {
        CoInitializeEx(
            std::ptr::null(),
            (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
        )
    } >= 0;

    let mut code = execute(None);
    if code == SE_ERR_NOASSOC as usize {
        // No application is registered for this file type: let the user pick one.
        code = execute(Some(&wide("openas")));
    }

    if com_ready {
        // SAFETY: balances the successful `CoInitializeEx` above on the same thread.
        unsafe { CoUninitialize() };
    }

    // ShellExecuteW reports success with any value greater than 32.
    anyhow::ensure!(code > 32, "ShellExecuteW failed with code {code}");
    Ok(())
}

#[cfg(not(target_os = "windows"))]
fn open_with_default_app(target: &str) -> anyhow::Result<()> {
    #[cfg(target_os = "macos")]
    const OPENER: &str = "open";
    #[cfg(not(target_os = "macos"))]
    const OPENER: &str = "xdg-open";

    let status = Command::new(OPENER).arg(target).status()?;
    anyhow::ensure!(status.success(), "{OPENER} exited with {status}");
    Ok(())
}

/// Shows a file in the file manager without opening it.
#[cfg(target_os = "windows")]
fn reveal(path: &Path) {
    use std::os::windows::process::CommandExt;
    // Explorer needs the quotes around the path only, not around the whole argument.
    // A Windows path cannot contain quotes itself.
    let result = std::process::Command::new("explorer.exe")
        .raw_arg(format!("/select,\"{}\"", path.display()))
        .spawn();
    if let Err(e) = result {
        eprintln!("[ferrum] cannot show {}: {e}", path.display());
    }
}

#[cfg(target_os = "macos")]
fn reveal(path: &Path) {
    if let Err(e) = Command::new("open").arg("-R").arg(path).spawn() {
        eprintln!("[ferrum] cannot show {}: {e}", path.display());
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn reveal(path: &Path) {
    if let Some(parent) = path.parent() {
        open_in_background(parent.to_string_lossy().into_owned());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_and_scripts_are_runnable() {
        assert!(is_runnable(Path::new("setup.EXE")));
        assert!(is_runnable(Path::new("dir/run.bat")));
    }

    #[test]
    fn documents_are_not_runnable() {
        assert!(!is_runnable(Path::new("src/main.rs")));
        assert!(!is_runnable(Path::new("README")));
    }
}
