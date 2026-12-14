//! Direct YouTube Music login via an embedded WebKit2GTK WebView window (Metrolist-style).
//!
//! Launches a clean native GTK3 + WebKit2GTK window pointed at Google's YouTube Music
//! sign-in URL, injects Metrolist's popup-containment script, and once the user lands on
//! `https://music.youtube.com`, extracts all auth cookies (including `HttpOnly` cookies)
//! plus `VISITOR_DATA`, `DATASYNC_ID`, and `SESSION_INDEX` from `ytcfg`.

use std::process::Stdio;
#[cfg(not(windows))]
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::oneshot;

use crate::store::{HeadersAuth, SessionData, sanitize_cookie_string, sanitize_data_sync_id};

pub const YT_MUSIC_LOGIN_URL: &str = "https://accounts.google.com/ServiceLogin?ltmpl=music&service=youtube&passive=true&continue=https%3A%2F%2Fwww.youtube.com%2Fsignin%3Faction_handle_signin%3Dtrue%26next%3Dhttps%253A%252F%252Fmusic.youtube.com%252F";

const OUTPUT_PREFIX: &str = "MATERIALFY_AUTH_JSON:";
const CANCEL_EXIT_CODE: i32 = 2;

#[derive(Debug)]
pub enum WebViewLoginError {
    Cancelled,
    Unavailable(String),
    Failed(String),
}

impl std::fmt::Display for WebViewLoginError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cancelled => write!(f, "Sign-in was cancelled."),
            Self::Unavailable(msg) => write!(f, "Embedded sign-in window is unavailable: {msg}"),
            Self::Failed(msg) => write!(f, "{msg}"),
        }
    }
}

impl std::error::Error for WebViewLoginError {}

/// Parse a `MATERIALFY_AUTH_JSON:{...}` line emitted by the WebView helper into `SessionData`.
pub fn parse_helper_output_line(line: &str) -> Result<SessionData, WebViewLoginError> {
    let payload = line
        .trim()
        .strip_prefix(OUTPUT_PREFIX)
        .ok_or_else(|| WebViewLoginError::Failed("Missing auth payload prefix".into()))?;
    let mut session = HeadersAuth::parse_session(payload)
        .map_err(|e| WebViewLoginError::Failed(format!("Invalid auth payload: {e}")))?;
    session.cookie = sanitize_cookie_string(&session.cookie);
    session.data_sync_id = sanitize_data_sync_id(&session.data_sync_id);
    if !session.has_auth() {
        return Err(WebViewLoginError::Failed(
            "Captured cookies did not include SAPISID / __Secure-3PAPISID.".into(),
        ));
    }
    Ok(session)
}

#[cfg(windows)]
fn login_host() -> Option<std::path::PathBuf> {
    use std::path::PathBuf;
    let candidates = [
        std::env::var_os("MATERIALFY_WEBVIEW_HOST").map(PathBuf::from),
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|dir| dir.join("WebView").join("MusicWindow.exe"))),
        std::env::var_os("LOCALAPPDATA").map(|dir| {
            PathBuf::from(dir)
                .join("Programs")
                .join("Materialfy")
                .join("WebView")
                .join("MusicWindow.exe")
        }),
    ];
    candidates.into_iter().flatten().find(|path| path.is_file())
}

/// Windows equivalent of the Linux WebKit2GTK flow: open the embedded WebView2
/// sign-in window, let the user sign in, and receive every YouTube Music cookie
/// (including HttpOnly `SAPISID` cookies) from the host's cookie manager.
///
/// The host exits as soon as the payload is written, so no browser process is
/// left running in the background.
#[cfg(windows)]
pub async fn run_webview_login(
    mut cancel: oneshot::Receiver<()>,
) -> Result<SessionData, WebViewLoginError> {
    let host = login_host().ok_or_else(|| {
        WebViewLoginError::Unavailable(
            "the WebView2 sign-in host is missing (WebView\\MusicWindow.exe); reinstall Materialfy"
                .into(),
        )
    })?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or_default();
    let output = std::env::temp_dir().join(format!(
        "materialfy-auth-{}-{}.json",
        std::process::id(),
        stamp
    ));
    let _ = std::fs::remove_file(&output);

    let mut child = Command::new(&host)
        .arg("--login")
        .arg(&output)
        .creation_flags(0x0800_0000)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| {
            WebViewLoginError::Unavailable(format!(
                "failed to start the WebView2 sign-in window: {e}"
            ))
        })?;

    let mut cancelled = false;
    let status = tokio::select! {
        _ = &mut cancel => {
            cancelled = true;
            None
        }
        status = child.wait() => Some(status.map_err(|e| {
            WebViewLoginError::Failed(format!("WebView2 sign-in wait failed: {e}"))
        })?),
    };
    if cancelled {
        let _ = child.start_kill();
        let _ = child.wait().await;
        let _ = std::fs::remove_file(&output);
        return Err(WebViewLoginError::Cancelled);
    }
    let status = status.expect("wait branch yields a status");

    let payload = std::fs::read_to_string(&output).ok();
    let _ = std::fs::remove_file(&output);
    if let Some(payload) = payload {
        return parse_helper_output_line(payload.trim());
    }
    if status.code() == Some(CANCEL_EXIT_CODE) {
        return Err(WebViewLoginError::Cancelled);
    }
    Err(WebViewLoginError::Failed(format!(
        "WebView2 sign-in exited without a session ({status})."
    )))
}

/// Run the native Linux WebKit2GTK login window and return the captured `SessionData`.
///
/// If `cancel_rx` resolves while the window is open, the child process is terminated and
/// `Err(WebViewLoginError::Cancelled)` is returned.
#[cfg(not(windows))]
pub async fn run_webview_login(
    mut cancel_rx: oneshot::Receiver<()>,
) -> Result<SessionData, WebViewLoginError> {
    #[cfg(not(target_os = "linux"))]
    {
        // The embedded WebKit2GTK window below is Linux-only (GTK3 + WebKit2GTK Python
        // bindings). On Windows/macOS spawning it only flashes the `python3` Store stub,
        // which exits instantly — report Unavailable instead so the caller falls back to
        // opening music.youtube.com in the default browser for the paste-headers flow.
        let _ = &cancel_rx;
        return Err(WebViewLoginError::Unavailable(
            "the embedded sign-in window is Linux-only; use 'Paste cookies / headers' below".into(),
        ));
    }
    let mut cmd = Command::new("python3");
    cmd.arg("-u")
        .arg("-c")
        .arg(LINUX_WEBVIEW_SCRIPT)
        .arg(YT_MUSIC_LOGIN_URL)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let mut child = cmd.spawn().map_err(|e| {
        WebViewLoginError::Unavailable(format!("failed to spawn python3 WebView helper: {e}"))
    })?;

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| WebViewLoginError::Failed("WebView helper stdout unavailable".into()))?;
    let stderr = child.stderr.take();

    let mut stdout_lines = BufReader::new(stdout).lines();
    let stderr_task = tokio::spawn(async move {
        let mut collected = String::new();
        if let Some(err) = stderr {
            let mut lines = BufReader::new(err).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if !collected.is_empty() {
                    collected.push('\n');
                }
                collected.push_str(&line);
            }
        }
        collected
    });

    let mut captured: Option<SessionData> = None;

    loop {
        tokio::select! {
            _ = &mut cancel_rx => {
                let _ = child.kill().await;
                return Err(WebViewLoginError::Cancelled);
            }
            line_res = stdout_lines.next_line() => {
                match line_res {
                    Ok(Some(line)) => {
                        if line.trim_start().starts_with(OUTPUT_PREFIX) {
                            captured = Some(parse_helper_output_line(&line)?);
                            break;
                        }
                    }
                    Ok(None) => break,
                    Err(e) => {
                        let _ = child.kill().await;
                        return Err(WebViewLoginError::Failed(format!("Error reading WebView helper output: {e}")));
                    }
                }
            }
        }
    }

    let status = child.wait().await.map_err(|e| {
        WebViewLoginError::Failed(format!("WebView helper wait failed: {e}"))
    })?;
    let stderr_text = stderr_task.await.unwrap_or_default();

    if let Some(session) = captured {
        return Ok(session);
    }

    if status.code() == Some(CANCEL_EXIT_CODE) {
        return Err(WebViewLoginError::Cancelled);
    }

    if stderr_text.contains("No module named 'gi'")
        || stderr_text.contains("Namespace WebKit2 not available")
        || stderr_text.contains("Namespace Gtk not available")
    {
        return Err(WebViewLoginError::Unavailable(
            "GTK3 / WebKit2GTK Python bindings (python-gobject, webkit2gtk-4.1) are not installed."
                .into(),
        ));
    }

    if !stderr_text.trim().is_empty() {
        return Err(WebViewLoginError::Failed(stderr_text.trim().to_string()));
    }

    Err(WebViewLoginError::Cancelled)
}

#[cfg(not(windows))]
const LINUX_WEBVIEW_SCRIPT: &str = r#"
import json
import sys

try:
    import gi
    gi.require_version("Gtk", "3.0")
    try:
        gi.require_version("WebKit2", "4.1")
    except ValueError:
        gi.require_version("WebKit2", "4.0")
    from gi.repository import GLib, Gtk, WebKit2
except Exception as exc:
    sys.stderr.write(f"WebKit2GTK unavailable: {exc}\n")
    sys.exit(3)

LOGIN_URL = sys.argv[1] if len(sys.argv) > 1 else "https://music.youtube.com"
AUTH_COOKIE_NAMES = ("SAPISID", "__Secure-3PAPISID", "__Secure-1PAPISID")
COOKIE_URLS = (
    "https://music.youtube.com",
    "https://www.youtube.com",
    "https://youtube.com",
    "https://accounts.google.com",
    "https://google.com",
)

INIT_SCRIPT = """
window.open = function(url) {
    if (typeof url === 'string' && url.length > 0) {
        window.location.assign(url);
    }
    return window;
};
document.addEventListener('click', function(event) {
    var element = event.target;
    while (element && element.tagName !== 'A') {
        element = element.parentElement;
    }
    if (element && element.target === '_blank' && element.href) {
        event.preventDefault();
        window.location.assign(element.href);
    }
}, true);
document.addEventListener('submit', function(event) {
    if (event.target && event.target.target && event.target.target !== '_self') {
        event.target.target = '_self';
    }
}, true);
"""

EXTRACT_CONFIG_JS = """
(() => {
    if (location.origin !== 'https://music.youtube.com') return '';
    return JSON.stringify({
        cookie: document.cookie || '',
        visitor_data: (globalThis.ytcfg && globalThis.ytcfg.get && globalThis.ytcfg.get('VISITOR_DATA'))
            || (globalThis.yt && globalThis.yt.config_ && globalThis.yt.config_.VISITOR_DATA) || '',
        data_sync_id: (globalThis.ytcfg && globalThis.ytcfg.get && globalThis.ytcfg.get('DATASYNC_ID'))
            || (globalThis.yt && globalThis.yt.config_ && globalThis.yt.config_.DATASYNC_ID) || '',
        auth_user: String((globalThis.ytcfg && globalThis.ytcfg.get && globalThis.ytcfg.get('SESSION_INDEX'))
            ?? (globalThis.yt && globalThis.yt.config_ && globalThis.yt.config_.SESSION_INDEX) ?? '0')
    });
})()
"""


def has_auth_cookie(cookie_map):
    return any(cookie_map.get(k, "").strip() for k in AUTH_COOKIE_NAMES)


def merge_cookies(primary_pairs, js_cookie_str):
    # Preserve first-seen value so music.youtube.com / youtube.com cookies
    # are NEVER overwritten by accounts.google.com / google.com cookies.
    merged = {}
    for k, v in primary_pairs:
        if k and k not in merged:
            merged[k] = v
    for part in (js_cookie_str or "").split(";"):
        part = part.strip()
        if "=" in part:
            k, v = part.split("=", 1)
            k = k.strip()
            if k and k not in merged:
                merged[k] = v.strip()
    return merged


class LoginWindow(Gtk.Window):
    def __init__(self):
        super().__init__(title="Sign in to YouTube Music")
        self.set_default_size(560, 720)
        self.completed = False
        self.extracting = False

        data_manager = WebKit2.WebsiteDataManager.new_ephemeral()
        self.web_context = WebKit2.WebContext.new_with_website_data_manager(data_manager)
        self.cookie_manager = self.web_context.get_cookie_manager()

        ucm = WebKit2.UserContentManager()
        ucm.add_script(WebKit2.UserScript(
            INIT_SCRIPT,
            WebKit2.UserContentInjectedFrames.TOP_FRAME,
            WebKit2.UserScriptInjectionTime.START,
            None,
            None,
        ))

        self.webview = WebKit2.WebView.new_with_context(self.web_context)
        # Attach user content manager via property if available
        try:
            self.webview = WebKit2.WebView(web_context=self.web_context, user_content_manager=ucm)
        except Exception:
            pass

        settings = self.webview.get_settings()
        settings.set_user_agent(
            "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 "
            "(KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36"
        )
        settings.set_enable_javascript(True)

        self.webview.connect("load-changed", self.on_load_changed)

        vbox = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=0)
        vbox.pack_start(self.webview, True, True, 0)

        bar = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        bar.set_border_width(10)
        self.status_label = Gtk.Label(label="Sign in with your Google account to continue.")
        self.status_label.set_xalign(0.0)
        bar.pack_start(self.status_label, True, True, 0)

        cancel_btn = Gtk.Button(label="Cancel")
        cancel_btn.connect("clicked", self.on_cancel)
        bar.pack_end(cancel_btn, False, False, 0)

        done_btn = Gtk.Button(label="Complete sign-in")
        done_btn.connect("clicked", lambda _b: self.try_extract(manual=True))
        bar.pack_end(done_btn, False, False, 0)

        vbox.pack_end(bar, False, False, 0)
        self.add(vbox)

        self.connect("destroy", self.on_destroy)
        self.webview.load_uri(LOGIN_URL)

    def on_cancel(self, _btn):
        self.close()

    def on_destroy(self, _win):
        Gtk.main_quit()

    def on_load_changed(self, _webview, load_event):
        if self.completed:
            return
        uri = self.webview.get_uri() or ""
        if load_event == WebKit2.LoadEvent.FINISHED and uri.startswith("https://music.youtube.com"):
            GLib.timeout_add(350, self._deferred_extract)

    def _deferred_extract(self):
        self.try_extract(manual=False)
        return False

    def try_extract(self, manual=False):
        if self.completed or self.extracting:
            return
        uri = self.webview.get_uri() or ""
        if not uri.startswith("https://music.youtube.com"):
            if manual:
                self.status_label.set_text("Finish signing in until YouTube Music loads, then click Complete sign-in.")
            return
        self.extracting = True
        self.status_label.set_text("Capturing YouTube Music session...")
        self.webview.run_javascript(EXTRACT_CONFIG_JS, None, self.on_js_done, manual)

    def on_js_done(self, webview, result, manual):
        try:
            js_res = webview.run_javascript_finish(result)
            raw = js_res.get_js_value().to_string() if js_res else ""
        except Exception:
            raw = ""

        config = {}
        if raw and raw != "null" and raw != "undefined":
            try:
                parsed = json.loads(raw)
                if isinstance(parsed, str):
                    parsed = json.loads(parsed)
                if isinstance(parsed, dict):
                    config = parsed
            except Exception:
                config = {}

        self._collect_cookies(0, [], config, manual)

    def _collect_cookies(self, idx, acc, config, manual):
        if idx >= len(COOKIE_URLS):
            self._finish_extraction(acc, config, manual)
            return
        url = COOKIE_URLS[idx]
        self.cookie_manager.get_cookies(
            url,
            None,
            self._on_cookies_for_url,
            (idx, acc, config, manual),
        )

    def _on_cookies_for_url(self, cookie_manager, result, state):
        idx, acc, config, manual = state
        try:
            cookies = cookie_manager.get_cookies_finish(result) or []
            for c in cookies:
                name = c.get_name()
                val = c.get_value()
                if name:
                    acc.append((name, val))
        except Exception:
            pass
        self._collect_cookies(idx + 1, acc, config, manual)

    def _finish_extraction(self, cookie_pairs, config, manual):
        self.extracting = False
        merged = merge_cookies(cookie_pairs, config.get("cookie", ""))
        if not has_auth_cookie(merged):
            if manual:
                self.status_label.set_text("Not signed in yet — complete Google sign-in first.")
            return

        cookie_header = "; ".join(f"{k}={v}" for k, v in merged.items())
        payload = {
            "cookie": cookie_header,
            "visitor_data": config.get("visitor_data", ""),
            "data_sync_id": config.get("data_sync_id", ""),
            "auth_user": config.get("auth_user", "0"),
        }
        self.completed = True
        sys.stdout.write("MATERIALFY_AUTH_JSON:" + json.dumps(payload) + "\n")
        sys.stdout.flush()
        self.close()


win = LoginWindow()
win.show_all()
Gtk.main()
sys.exit(0 if win.completed else 2)
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_helper_output_line() {
        let line = r#"MATERIALFY_AUTH_JSON:{"cookie":"SID=s1; __Secure-3PAPISID=papisid123","visitor_data":"Cgt2aXNpdG9y","data_sync_id":"12345||67890","auth_user":"0"}"#;
        let session = parse_helper_output_line(line).expect("should parse helper payload");
        assert!(session.has_auth());
        assert_eq!(session.sapisid().as_deref(), Some("papisid123"));
        assert_eq!(session.visitor_data, "Cgt2aXNpdG9y");
        assert_eq!(session.data_sync_id, "12345");
        assert_eq!(session.effective_auth_user(), "0");
    }

    #[test]
    fn rejects_helper_output_without_sapisid() {
        let line = r#"MATERIALFY_AUTH_JSON:{"cookie":"SID=s1; YSC=abc","visitor_data":"v"}"#;
        assert!(parse_helper_output_line(line).is_err());
    }

    #[test]
    fn rejects_missing_prefix() {
        let line = r#"{"cookie":"__Secure-3PAPISID=abc"}"#;
        assert!(parse_helper_output_line(line).is_err());
    }
}
