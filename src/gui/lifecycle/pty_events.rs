use crate::gui::*;

/// Longest stretch the UI thread spends on PTY output before it hands control
/// back to the event loop, so input, resizing and painting are never starved
/// by a program that writes faster than the terminal can parse.
const PTY_DRAIN_BUDGET: std::time::Duration = std::time::Duration::from_millis(16);

impl App {
    /// Drains pending PTY events from the channel, routing each to the correct window.
    ///
    /// Stops once [`PTY_DRAIN_BUDGET`] is used up and returns `true` when events
    /// may still be waiting, so the caller can resume right after the event loop
    /// has handled window messages.
    pub(super) fn drain_pty_events(&mut self, event_loop: &ActiveEventLoop) -> bool {
        let deadline = std::time::Instant::now() + PTY_DRAIN_BUDGET;
        while let Ok(event) = self.rx.try_recv() {
            let tab_id = match &event {
                PtyEvent::Data { tab_id, .. } => *tab_id,
                PtyEvent::Exited { tab_id, .. } => *tab_id,
            };

            // Find which window owns this tab.
            let win_id = self
                .windows
                .iter()
                .find(|(_, win)| win.tabs.iter().any(|t| t.id == tab_id))
                .map(|(id, _)| *id);

            if let Some(win_id) = win_id {
                if let Some(win) = self.windows.get_mut(&win_id) {
                    win.on_pty_event(&event);
                    win.window.request_redraw();
                }
                self.process_window_requests(event_loop, win_id);
            }

            if std::time::Instant::now() >= deadline {
                return true;
            }
        }
        false
    }
}
