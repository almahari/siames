use crate::Message;
use std::{
    io::Write,
    sync::Arc,
    time::{Duration, Instant},
};
use tao::{
    dpi::LogicalSize,
    event_loop::EventLoopWindowTarget,
    window::{Window, WindowBuilder},
};
use url::Url;
use wry::{WebView, WebViewBuilder, cookie::Cookie};

// Let YouTube choose the Google verification flow and the YouTube callback.
const LOGIN: &str = "https://www.youtube.com/signin?app=desktop&next=%2F";
const CHECK_INTERVAL: Duration = Duration::from_secs(1);
const TIMEOUT: Duration = Duration::from_secs(5 * 60);

// Regional redirects may set the Google session before returning to YouTube.
// Only accept these endpoints on domains from https://www.google.com/supported_domains.
fn regional_redirect(url: &Url) -> bool {
    matches!(
        url.path(),
        "/accounts/SetSID" | "/SetSID" | "/CheckCookie" | "/accounts/CheckCookie"
    ) && url
        .host_str()
        .and_then(|host| host.strip_prefix("accounts.google."))
        .is_some_and(|suffix| {
            include_str!("google-suffixes.txt")
                .split_ascii_whitespace()
                .any(|s| s == suffix)
        })
}

fn trusted(url: &str) -> bool {
    Url::parse(url).is_ok_and(|u| {
        u.scheme() == "https"
            && u.port().is_none()
            && u.username().is_empty()
            && u.password().is_none()
            && (regional_redirect(&u)
                || matches!(
                    u.host_str(),
                    Some(
                        "accounts.google.com"
                            | "accounts.youtube.com"
                            | "youtube.com"
                            | "www.youtube.com"
                            | "consent.youtube.com"
                            | "consent.google.com"
                            | "www.google.com"
                            | "myaccount.google.com"
                    )
                ))
    })
}

pub struct Login {
    view: WebView,
    pub next_check: Instant,
    deadline: Instant,
    pub window: Window,
}

impl Login {
    pub fn open(
        target: &EventLoopWindowTarget<Message>,
        offline: bool,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let window = WindowBuilder::new()
            .with_title("YouTube sign-in · Siames")
            .with_inner_size(LogicalSize::new(640., 710.))
            .build(target)?;
        // A private, separate view with no app IPC and no scripted access to the login page.
        #[cfg(windows)]
        let mut context = crate::platform::web_context("Login");
        #[cfg(windows)]
        let builder = WebViewBuilder::new_with_web_context(&mut context);
        #[cfg(target_os = "macos")]
        let builder = WebViewBuilder::new();
        let view = builder
            .with_incognito(true)
            .with_navigation_handler(move |url| {
                if offline {
                    url == "about:blank"
                } else {
                    trusted(&url)
                }
            })
            .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
            .with_url(if offline { "about:blank" } else { LOGIN })
            .build(&window)?;
        let now = Instant::now();
        Ok(Self {
            view,
            window,
            next_check: now + CHECK_INTERVAL,
            deadline: now + TIMEOUT,
        })
    }

    pub fn retry(&self) -> wry::Result<()> {
        self.view.load_url(LOGIN)?;
        self.window.set_focus();
        Ok(())
    }

    // Google verification can finish without a final page-load notification.
    // WebView2 may also expose the session after navigation has completed.
    pub fn check(&mut self, now: Instant) -> Result<Option<Session>, &'static str> {
        if now >= self.deadline {
            return Err("Sign-in timed out. Choose Sign in to try again.");
        }
        self.next_check = (now + CHECK_INTERVAL).min(self.deadline);
        #[cfg(windows)]
        let cookies = self.view.cookies_for_url("https://www.youtube.com/");
        #[cfg(target_os = "macos")]
        let cookies = self.view.cookies();
        cookies
            .map(Session::from_youtube)
            .map_err(|_| "Couldn’t check the YouTube session. Please sign in again.")
    }

    // Run the native smoke test in an offline private window. No account or
    // network access is needed, and there is no navigation after the first check.
    pub fn smoke_test(target: &EventLoopWindowTarget<Message>) -> Self {
        let mut login = Self::open(target, true).expect("Open offline sign-in window");
        assert!(login.check(Instant::now()).unwrap().is_none());
        assert!(login.check(login.deadline).is_err());
        login
            .view
            .set_cookie(
                &Cookie::build(("SAPISID", "offline-fixture"))
                    .domain("www.youtube.com")
                    .path("/")
                    .secure(true)
                    .build(),
            )
            .unwrap();
        login
    }
}

// Keep YouTube's session in memory until sign-out or quit. Only the helper
// process needs a Netscape cookie file, and only while its job is running.
#[derive(Clone)]
pub struct Session(Arc<str>);

impl Session {
    pub fn from_youtube(cookies: Vec<Cookie<'static>>) -> Option<Self> {
        let mut jar = String::from("# Netscape HTTP Cookie File\n");
        let mut authenticated = false;
        let now = wry::cookie::time::OffsetDateTime::now_utc().unix_timestamp();
        for c in cookies {
            let domain = match c.domain() {
                Some("youtube.com") => ".youtube.com\tTRUE",
                Some("www.youtube.com") => "www.youtube.com\tFALSE",
                _ => continue,
            };
            let expires = c
                .expires_datetime()
                .map(|t| t.unix_timestamp())
                .unwrap_or(0);
            let path = c.path().unwrap_or("/");
            if (expires != 0 && expires <= now)
                || !path.starts_with('/')
                || [c.name(), c.value(), path]
                    .iter()
                    .any(|v| v.contains(['\t', '\n', '\r']))
            {
                continue;
            }
            let secure = c.secure() == Some(true);
            authenticated |= secure
                && !c.value().is_empty()
                && matches!(
                    c.name(),
                    "__Secure-1PSID" | "__Secure-3PSID" | "SAPISID" | "SSID"
                );
            let flag = if secure { "TRUE" } else { "FALSE" };
            jar.push_str(&format!(
                "{domain}\t{path}\t{flag}\t{expires}\t{}\t{}\n",
                c.name(),
                c.value()
            ));
        }
        authenticated.then(|| Self(jar.into()))
    }

    pub fn temporary_file(&self) -> std::io::Result<tempfile::NamedTempFile> {
        let mut file = tempfile::NamedTempFile::new()?;
        file.write_all(self.0.as_bytes())?;
        Ok(file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn login_navigation_is_limited_to_trusted_origins() {
        assert!(trusted(LOGIN));
        assert!(trusted("https://accounts.google.com/v3/signin/identifier"));
        assert!(trusted("https://accounts.google.com.bh/accounts/SetSID"));
        assert!(trusted("https://accounts.google.co.uk/SetSID"));
        assert!(trusted(
            "https://www.youtube.com/signin?action_handle_signin=true"
        ));
        for url in [
            "https://www.youtube.com.evil.example/",
            "http://www.youtube.com",
            "https://accounts.google.com@other.example",
            "file:///etc/passwd",
            "https://accounts.google.com.bh.evil.example/accounts/SetSID",
            "https://accounts.google.com.bh/other",
            "https://accounts.google.example/SetSID",
            "https://accounts.google.com:8443/",
            "http://accounts.google.com.bh/accounts/SetSID",
        ] {
            assert!(!trusted(url));
        }
    }

    #[test]
    fn missing_expired_and_invalid_session_cookies_do_not_finish_login() {
        let cookie = |value| {
            Cookie::build(("SAPISID", value))
                .domain(".youtube.com")
                .secure(true)
        };
        let cookies = vec![
            cookie("").build(),
            cookie("invalid\n").build(),
            cookie("expired")
                .expires(wry::cookie::time::OffsetDateTime::now_utc() - Duration::from_secs(10))
                .build(),
            cookie("insecure").secure(false).build(),
            cookie("other").domain(".youtube.com.example").build(),
        ];
        assert!(Session::from_youtube(cookies).is_none());
    }

    #[test]
    fn only_youtube_session_is_shared_and_file_is_removed() {
        #[cfg(unix)]
        use std::os::unix::fs::PermissionsExt;
        let cookie = |domain: &'static str, name: &'static str| {
            Cookie::build((name, "fixture"))
                .domain(domain)
                .secure(true)
                .build()
        };
        let cookies = vec![
            cookie(".google.com", "SAPISID"),
            cookie(".youtube.com", "visitor"),
        ];
        assert!(Session::from_youtube(cookies.clone()).is_none());
        let mut cookies = cookies;
        cookies.push(cookie(".youtube.com", "__Secure-3PSID"));
        let session = Session::from_youtube(cookies).unwrap();
        let temp = session.temporary_file().unwrap();
        let path = temp.path().to_owned();
        #[cfg(unix)]
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o077,
            0
        );
        assert!(
            !std::fs::read_to_string(&path)
                .unwrap()
                .contains("google.com")
        );
        drop(temp);
        assert!(!path.exists());
    }
}
