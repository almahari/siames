use crate::Message;
use std::{io::Write, sync::Arc};
use tao::{
    dpi::LogicalSize,
    event_loop::{EventLoopProxy, EventLoopWindowTarget},
    window::{Window, WindowBuilder},
};
use url::Url;
use wry::{PageLoadEvent, WebView, WebViewBuilder, cookie::Cookie};

const LOGIN: &str =
    "https://accounts.google.com/ServiceLogin?continue=https%3A%2F%2Fwww.youtube.com%2F";

fn trusted(url: &str) -> bool {
    Url::parse(url).is_ok_and(|u| {
        u.scheme() == "https"
            && u.port().is_none()
            && u.username().is_empty()
            && u.password().is_none()
            && matches!(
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
            )
    })
}

pub struct Login {
    pub view: WebView,
    pub window: Window,
}

impl Login {
    pub fn open(
        target: &EventLoopWindowTarget<Message>,
        proxy: EventLoopProxy<Message>,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let window = WindowBuilder::new()
            .with_title("YouTube sign-in · Siames")
            .with_inner_size(LogicalSize::new(640., 710.))
            .build(target)?;
        let id = window.id();
        // A private, separate view with no app IPC and no scripted access to the login page.
        #[cfg(windows)]
        let mut context = crate::platform::web_context("Login");
        #[cfg(windows)]
        let builder = WebViewBuilder::new_with_web_context(&mut context);
        #[cfg(target_os = "macos")]
        let builder = WebViewBuilder::new();
        let view = builder
            .with_incognito(true)
            .with_navigation_handler(|url| trusted(&url))
            .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
            .with_on_page_load_handler(move |event, url| {
                if matches!(event, PageLoadEvent::Finished)
                    && Url::parse(&url).is_ok_and(|u| {
                        matches!(u.host_str(), Some("www.youtube.com" | "youtube.com"))
                    })
                {
                    let _ = proxy.send_event(Message::LoginReturn(id));
                }
            })
            .with_url(LOGIN)
            .build(&window)?;
        Ok(Self { view, window })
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
        for url in [
            "https://www.youtube.com.evil.example/",
            "http://www.youtube.com",
            "https://accounts.google.com@other.example",
            "file:///etc/passwd",
        ] {
            assert!(!trusted(url));
        }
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
