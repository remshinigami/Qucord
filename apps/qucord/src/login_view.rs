//! Embedded webview helpers shared by the captcha widget (`captcha_view`):
//! where its WebView2 folder lives, an address safe to log, and how a page is
//! built without flashing an empty window when WebView2 fails to start.
//!
//! The sign-in form itself is native (`ui::login`, `discord::auth`): no web
//! page is loaded for logging in any more.

use wry::raw_window_handle::HasWindowHandle;
use wry::{WebContext, WebView, WebViewBuilder};

/// Scheme + host + path, without query strings or fragments (which can carry
/// secrets): the only form of a page's address that goes to the log or the screen.
pub fn short(url: &str) -> String {
    match url::Url::parse(url) {
        Ok(u) => format!("{}://{}{}", u.scheme(), u.host_str().unwrap_or(""), u.path()).chars().take(120).collect(),
        Err(_) => url.split(['?', '#']).next().unwrap_or("").chars().take(60).collect(),
    }
}

/// The WebView2 folder of the captcha pages, in Qucord's cache.
/// (They are incognito: nothing of theirs is kept in it.) WebView2's own pick
/// is a folder next to the program, which fails to start where that folder
/// can't be written to, and which the uninstaller doesn't know of.
pub fn page_context() -> Box<WebContext> {
    Box::new(WebContext::new(crate::paths::cache_dir().map(|d| d.join("discord-pages"))))
}

/// Removes the folder WebView2 kept next to the program before
/// [`page_context`] (`qucord.exe.WebView2`, about 30 MB), which only ever
/// held those pages' empty profile.
#[cfg(windows)]
pub fn remove_old_data() {
    // (Without a cache folder, or with a folder set for every WebView2,
    // that one may still be the one in use.)
    if crate::paths::cache_dir().is_none() || std::env::var_os("WEBVIEW2_USER_DATA_FOLDER").is_some() {
        return;
    }
    let Ok(exe) = std::env::current_exe() else { return };
    let Some(name) = exe.file_name().and_then(|n| n.to_str()) else { return };
    let old = exe.with_file_name(format!("{name}.WebView2"));
    let going = exe.with_file_name(format!("{name}.WebView2.old"));
    // Moved aside first, which fails while anything in it is still open (an
    // earlier Qucord's WebView2 that hasn't ended yet): then it stays whole
    // until a later start. What was moved aside is deleted, even half.
    if old.is_dir() {
        if let Err(e) = std::fs::rename(&old, &going) {
            log::info!("login: WebView2's old folder next to the program is still in use ({e}); it goes at a later start");
            return;
        }
    }
    if going.is_dir() {
        match std::fs::remove_dir_all(&going) {
            Ok(()) => log::info!("login: removed WebView2's old folder next to the program"),
            Err(e) => log::info!("login: WebView2's old folder next to the program goes at a later start ({e})"),
        }
    }
}

/// Microsoft's WebView2 Runtime installer (the Evergreen bootstrapper).
pub const RUNTIME_DOWNLOAD: &str = "https://go.microsoft.com/fwlink/p/?LinkId=2124703";

/// Builds a page into `parent`, shown only once it has been made. On Windows,
/// wry makes the page's window before WebView2 starts; when WebView2 then
/// fails, that window stays behind, empty, over everything Qucord draws in
/// its place (the error that says so included). It is made hidden here, and
/// destroyed if the page couldn't be made.
pub fn build_hidden(builder: WebViewBuilder, parent: &impl HasWindowHandle) -> wry::Result<WebView> {
    #[cfg(windows)]
    {
        let before = page_windows(parent);
        // (A page that can't be shown is no page either: dropped, its window goes with it.)
        let built = builder.with_visible(false).with_focused(false).build_as_child(parent).and_then(|view| {
            view.set_visible(true)?;
            let _ = view.focus();
            Ok(view)
        });
        if built.is_err() {
            use windows_sys::Win32::UI::WindowsAndMessaging::DestroyWindow;
            for hwnd in page_windows(parent).into_iter().filter(|w| !before.contains(w)) {
                // SAFETY: a window of this thread that no view owns (its view failed to be made).
                unsafe { DestroyWindow(hwnd as _) };
                log::info!("webview: removed the window a failed page left behind");
            }
        }
        built
    }
    #[cfg(not(windows))]
    builder.build_as_child(parent)
}

/// The windows wry has made for pages directly in `parent`.
#[cfg(windows)]
fn page_windows(parent: &impl HasWindowHandle) -> Vec<isize> {
    use windows_sys::Win32::UI::WindowsAndMessaging::FindWindowExW;
    use wry::raw_window_handle::RawWindowHandle;
    let Some(parent) = parent.window_handle().ok().and_then(|h| match h.as_raw() {
        RawWindowHandle::Win32(w) => Some(w.hwnd.get()),
        _ => None,
    }) else {
        return Vec::new();
    };
    let class: Vec<u16> = "WRY_WEBVIEW\0".encode_utf16().collect();
    let mut found = Vec::new();
    let mut after = std::ptr::null_mut();
    // (Bounded: a handful exist at most.)
    while found.len() < 64 {
        // SAFETY: `class` is NUL-terminated and outlives the call.
        let next = unsafe { FindWindowExW(parent as _, after, class.as_ptr(), std::ptr::null()) };
        if next.is_null() {
            break;
        }
        found.push(next as isize);
        after = next;
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logged_addresses_carry_no_query_or_fragment() {
        assert_eq!(short("https://example.com/cb?code=secret&state=x#token=abc"), "https://example.com/cb");
        assert_eq!(short("not a url?token=abc"), "not a url");
        assert!(short(&format!("https://example.com/{}", "a".repeat(500))).len() <= 120);
    }
}
