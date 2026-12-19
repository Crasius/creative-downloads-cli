//! Opening the system browser for a sign-in.
//!
//! `open` starts the browser detached and reports only whether the launcher started. A launcher can
//! start where nobody sees the browser, so the tool first checks for a graphical session and
//! otherwise falls back to the device flow:
//! - On Linux and the BSDs, a session has `DISPLAY` or `WAYLAND_DISPLAY` (also over SSH with X
//!   forwarding).
//! - On Windows and macOS, an SSH session would open the browser on the desktop of the remote
//!   machine, so `SSH_CONNECTION` or `SSH_TTY` means no graphical session.

/// Opens `url` in the default browser. Returns false when no browser can be opened.
pub fn open(url: &str) -> bool {
    has_graphical_session() && open::that_detached(url).is_ok()
}

fn is_set(variable: &str) -> bool {
    std::env::var_os(variable).is_some_and(|value| !value.is_empty())
}

#[cfg(all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android"))))]
fn has_graphical_session() -> bool {
    is_set("DISPLAY") || is_set("WAYLAND_DISPLAY")
}

#[cfg(not(all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android")))))]
fn has_graphical_session() -> bool {
    !is_set("SSH_CONNECTION") && !is_set("SSH_TTY")
}
