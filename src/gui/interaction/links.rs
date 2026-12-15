//! Hover and click handling for links in the terminal area.

use std::path::{Path, PathBuf};

use crate::core::{Link, LinkTarget, PageCoord};
use crate::gui::opener::{open_path, open_url};
use crate::gui::renderer::shared::path_display::home_dir;
use crate::gui::*;

impl FerrumWindow {
    /// Returns the cell under the mouse in the focused pane.
    fn cell_under_mouse(&self) -> Option<PageCoord> {
        let tab = self.active_tab_ref()?;
        let rect = self.pane_content_rect(tab.focused_pane)?;
        let x = (self.mouse_pos.0 as u32).checked_sub(rect.x)?;
        let y = (self.mouse_pos.1 as u32).checked_sub(rect.y)?;
        let row = (y / self.backend.cell_height()) as usize;
        if x >= rect.width || y >= rect.height || row >= tab.focused_leaf()?.terminal.screen.viewport_rows() {
            return None;
        }
        Some(PageCoord {
            abs_row: self.screen_to_abs(row),
            col: (x / self.backend.cell_width()) as usize,
        })
    }

    /// Returns the link under the mouse if a click would open it.
    pub(in crate::gui) fn link_under_mouse(&self) -> Option<Link> {
        // Shift always selects text.
        if self.modifiers.shift_key() {
            return None;
        }
        let at = self.cell_under_mouse()?;
        let leaf = self.active_leaf_ref()?;
        let link = leaf
            .terminal
            .link_at(at, |text| resolve_path(text, || leaf.cwd()))?;

        // A click already has a meaning in programs that use the mouse and on the
        // line being edited. Text that only looks like a link needs Ctrl/Cmd there.
        let forced = self.modifiers.control_key() || self.modifiers.super_key();
        let cursor_row = leaf.terminal.screen.viewport_start_abs() + leaf.terminal.cursor_row();
        let click_is_taken = self.is_mouse_reporting()
            || link.runs.iter().any(|run| run.abs_row == cursor_row);
        (link.explicit || forced || !click_is_taken).then_some(link)
    }

    /// Updates the highlighted link and the mouse cursor.
    pub(in crate::gui) fn update_hovered_link(&mut self) {
        let dragging = self.is_selecting && self.has_selection();
        let link = if dragging { None } else { self.link_under_mouse() };
        if link.is_some() {
            self.window.set_cursor(CursorIcon::Pointer);
        } else if self.hovered_link.is_some() {
            self.window.set_cursor(CursorIcon::Text);
        }
        self.hovered_link = link;
    }

    /// Finishes a click that started on a link. Returns `true` if the link was opened.
    pub(in crate::gui) fn open_pressed_link(&mut self) -> bool {
        let Some(link) = self.pressed_link.take() else {
            return false;
        };
        let released_on_link = self.cell_under_mouse().is_some_and(|at| link.contains(at));
        if !released_on_link || self.has_selection() {
            return false;
        }
        match &link.target {
            LinkTarget::Url(url) => open_url(url),
            LinkTarget::File(path) => open_path(path),
        }
        true
    }

    fn has_selection(&self) -> bool {
        self.active_leaf_ref().is_some_and(|leaf| leaf.selection.is_some())
    }
}

/// Resolves path text from the terminal to an existing file or directory.
fn resolve_path(text: &str, cwd: impl FnOnce() -> Option<String>) -> Option<PathBuf> {
    // Network paths are refused: just checking one would contact a server that
    // the terminal output chose, and Windows would send it the user's credentials.
    if text.starts_with(['/', '\\']) && text[1..].starts_with(['/', '\\']) {
        return None;
    }
    let mut path = native_path(text);
    if !path.is_absolute() {
        path = native_path(&cwd()?).join(path);
    }
    (path.is_file() || path.is_dir()).then_some(path)
}

/// Converts path text to a native path, expanding `~`.
fn native_path(text: &str) -> PathBuf {
    if let Some(rest) = text.strip_prefix("~/").or_else(|| text.strip_prefix("~\\")) {
        return Path::new(&home_dir()).join(rest);
    }
    #[cfg(target_os = "windows")]
    {
        // Git Bash writes C:\dir as /c/dir.
        let text = match text.as_bytes() {
            [b'/', drive, b'/', ..] if drive.is_ascii_alphabetic() => {
                format!("{}:{}", char::from(*drive), &text[2..])
            }
            _ => text.to_string(),
        };
        PathBuf::from(text.replace('/', "\\"))
    }
    #[cfg(not(target_os = "windows"))]
    PathBuf::from(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project_dir() -> Option<String> {
        Some(env!("CARGO_MANIFEST_DIR").to_string())
    }

    #[test]
    fn resolves_relative_path_against_cwd() {
        let path = resolve_path("src/main.rs", project_dir).unwrap();
        assert!(path.is_absolute());
        assert!(path.ends_with("src/main.rs"));
    }

    #[test]
    fn missing_file_is_not_resolved() {
        assert_eq!(resolve_path("src/does_not_exist.rs", project_dir), None);
    }

    #[test]
    fn network_paths_are_refused() {
        for path in [r"\\server\share\a.txt", "//server/share/a.txt", r"/\server\share"] {
            assert_eq!(resolve_path(path, project_dir), None);
        }
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn git_bash_drive_is_converted() {
        assert_eq!(native_path("/c/dir/a.txt"), PathBuf::from(r"c:\dir\a.txt"));
    }
}
