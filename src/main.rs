#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod platform;
#[cfg(feature = "managed-tools")]
mod tools;
#[cfg(feature = "managed-tools")]
mod update;
#[cfg(target_os = "macos")]
use tao::platform::macos::WindowBuilderExtMacOS;
mod download;
mod playlist;
mod queue;
mod session;

use download::Options;
use playlist::Playlist;
use serde::Deserialize;
use serde_json::{Value, json};
use session::{Login, Session};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Instant,
};
use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy, EventLoopWindowTarget},
    window::WindowBuilder,
};
use wry::{WebView, WebViewBuilder};

#[derive(Debug, Deserialize)]
#[serde(tag = "action", rename_all = "lowercase")]
enum Action {
    Ready,
    #[cfg(feature = "managed-tools")]
    CheckUpdates,
    #[cfg(feature = "managed-tools")]
    InstallUpdate,
    #[cfg(feature = "managed-tools")]
    AutoInstall {
        enabled: bool,
    },
    Paste,
    Folder,
    CancelJob {
        id: u32,
    },
    Retry {
        id: u32,
    },
    Pause {
        paused: bool,
    },
    Download {
        id: u32,
        link: String,
        #[serde(flatten)]
        options: Options,
        index: Option<usize>,
    },
    Preview {
        link: String,
    },
    Login,
    RetryLogin,
    Logout,
    Cancel,
    Reveal {
        index: usize,
    },
}

#[derive(Debug)]
enum Message {
    Quit,
    #[cfg(feature = "managed-tools")]
    Checked(Result<Option<update::Release>, &'static str>),
    #[cfg(feature = "managed-tools")]
    Installed(Result<(), &'static str>),
    Request(Action),
    Progress(Option<u32>, download::Progress),
    Finished(u32, Result<PathBuf, download::Failure>),
    Preview(Result<Playlist, download::Failure>),
}

fn send(view: &WebView, data: Value) {
    let _ = view.evaluate_script(&format!("window.receive({data})"));
}

fn prepare_tools(
    _proxy: &EventLoopProxy<Message>,
    _flag: &AtomicBool,
    _job: Option<u32>,
) -> Result<(), download::Failure> {
    #[cfg(feature = "managed-tools")]
    tools::ensure(_flag, |name| {
        let _ = _proxy.send_event(Message::Progress(_job, download::Progress::Setup(name)));
    })?;
    Ok(())
}

struct App {
    closing: bool,
    folder: PathBuf,
    history: Vec<PathBuf>,
    playlist: Option<Playlist>,
    session: Option<Session>,
    login: Option<Login>,
    preview: Option<Arc<AtomicBool>>,
    queue: queue::Queue,
    #[cfg(feature = "managed-tools")]
    updates: update::Updates,
    proxy: EventLoopProxy<Message>,
}

impl App {
    fn cancel(&self) {
        if let Some(flag) = &self.preview {
            flag.store(true, Ordering::Relaxed);
        }
    }

    fn close_login(&mut self, view: &WebView, result: Value) {
        if let Some(login) = self.login.take() {
            login.window.set_visible(false);
            drop(login);
            send(view, result);
            self.pump(view);
        }
    }

    fn check_login(&mut self, view: &WebView) {
        let now = Instant::now();
        if let Some(login) = &mut self.login
            && now >= login.next_check
        {
            match login.check(now) {
                Ok(Some(session)) => {
                    self.session = Some(session);
                    self.close_login(view, json!({"connected":true}));
                }
                Ok(None) => {}
                Err(message) => self.close_login(view, json!({"error":message})),
            }
        }
    }

    fn start_preview(&mut self) -> Arc<AtomicBool> {
        let flag = Arc::new(AtomicBool::new(false));
        self.preview = Some(flag.clone());
        flag
    }

    fn handle(&mut self, msg: Message, view: &WebView, target: &EventLoopWindowTarget<Message>) {
        match msg {
            Message::Quit => {
                self.closing = true;
                self.queue.stop();
                self.cancel();
            }
            Message::Request(Action::Ready) => {
                send(view, json!({"folder":self.folder}));
                #[cfg(feature = "managed-tools")]
                self.updates.check(self.proxy.clone(), view);
            }
            #[cfg(feature = "managed-tools")]
            Message::Request(Action::CheckUpdates) => self.updates.check(self.proxy.clone(), view),
            #[cfg(feature = "managed-tools")]
            Message::Request(Action::InstallUpdate) => self.updates.request(view),
            #[cfg(feature = "managed-tools")]
            Message::Request(Action::AutoInstall { enabled }) => {
                self.updates.set_auto(enabled, view)
            }
            #[cfg(feature = "managed-tools")]
            Message::Checked(result) => self.updates.checked(result, view),
            #[cfg(feature = "managed-tools")]
            Message::Installed(result) => self.updates.finished(result, view),
            Message::Request(Action::Cancel) => {
                self.cancel();
                self.close_login(view, json!({"loginClosed": true}));
            }
            Message::Request(Action::Reveal { index }) => {
                if let Some(path) = self.history.get(index)
                    && (!path.exists() || !platform::reveal(path))
                {
                    send(
                        view,
                        json!({"missing": "Couldn’t locate the file. It may have moved."}),
                    );
                }
            }
            Message::Request(Action::CancelJob { id }) => {
                if self.queue.cancel(id) {
                    send(view, json!({"job":id,"cancelled":true}));
                }
            }
            Message::Request(Action::Pause { paused }) => {
                self.queue.paused = paused;
                send(view, json!({"paused":paused}));
            }
            Message::Request(Action::Retry { id }) => self.queue.retry(id),
            Message::Request(_) if self.preview.is_some() => {}
            Message::Request(Action::Paste) => {
                match arboard::Clipboard::new().and_then(|mut clipboard| clipboard.get_text()) {
                    Ok(text) => send(view, json!({"paste": text.trim()})),
                    Err(_) => send(view, json!({"error": "Copy a YouTube link first."})),
                }
            }
            Message::Request(Action::Folder) => {
                if let Some(folder) = rfd::FileDialog::new()
                    .set_directory(&self.folder)
                    .set_title("Save downloads to")
                    .pick_folder()
                {
                    self.folder = folder;
                    send(view, json!({"folder": self.folder}));
                }
            }
            Message::Request(Action::Login) => {
                if let Some(login) = &self.login {
                    login.window.set_focus();
                    return;
                }
                match Login::open(target, false) {
                    Ok(login) => self.login = Some(login),
                    Err(_) => send(view, json!({"error":"Couldn’t open YouTube sign-in."})),
                }
            }
            Message::Request(Action::RetryLogin) => {
                if let Some(login) = &self.login
                    && login.retry().is_err()
                {
                    self.close_login(
                        view,
                        json!({"error":"Couldn’t reopen YouTube. Please sign in again."}),
                    );
                }
            }
            Message::Request(Action::Logout) => {
                self.session = None;
                self.login = None;
                self.playlist = None;
                send(view, json!({"connected":false}));
            }
            Message::Request(Action::Preview { link }) => {
                let Ok(url) = download::playlist_url(&link) else {
                    return send(
                        view,
                        json!({"invalid":"Paste a YouTube playlist link with a list ID."}),
                    );
                };
                self.playlist = None;
                let flag = self.start_preview();
                let session = self.session.clone();
                let proxy = self.proxy.clone();
                thread::spawn(move || {
                    let result = prepare_tools(&proxy, &flag, None)
                        .and_then(|()| Playlist::load(url, session.as_ref(), &flag));
                    let _ = proxy.send_event(Message::Preview(result));
                });
            }
            Message::Preview(result) => {
                if self
                    .preview
                    .take()
                    .is_some_and(|flag| flag.load(Ordering::Relaxed))
                {
                    return send(view, json!({"cancelled":true}));
                }
                match result {
                    Ok(list) => {
                        send(view, json!({"playlist":list}));
                        self.playlist = Some(list);
                    }
                    Err(failure) => send(view, json!(failure)),
                }
            }
            Message::Request(Action::Download {
                id,
                link,
                options,
                index,
            }) => {
                let (url, position) = if let Some(index) = index {
                    let item = download::playlist_url(&link)
                        .ok()
                        .and_then(|url| self.playlist.as_ref()?.item(&url, index));
                    let Some((url, number)) = item else {
                        return send(
                            view,
                            json!({"job":id,"invalid":"Reopen the playlist and choose a valid video."}),
                        );
                    };
                    (url, Some(number))
                } else {
                    match download::video_url(&link) {
                        Ok(url) => (url, None),
                        Err(reason) => return send(view, json!({"job":id,"invalid":reason})),
                    }
                };
                self.queue.add(queue::Job {
                    id,
                    url,
                    options,
                    position,
                    folder: self.folder.clone(),
                });
            }
            Message::Progress(job, update) => send(view, json!({"job":job,"progress":update})),
            Message::Finished(id, result) => {
                let cancelled = self.queue.finish(id, result.is_err());
                let mut data = match result {
                    Ok(path) => {
                        let data = json!({"saved":path.file_name().unwrap().to_string_lossy(),"index":self.history.len()});
                        self.history.push(path);
                        data
                    }
                    Err(_) if cancelled => json!({"cancelled":true}),
                    Err(reason) => {
                        if reason.verification {
                            self.queue.paused = true;
                            send(view, json!({"paused":true}));
                        }
                        json!(reason)
                    }
                };
                data["job"] = json!(id);
                send(view, data);
            }
        }
        self.pump(view);
    }

    fn pump(&mut self, view: &WebView) {
        if self.closing || self.login.is_some() {
            return;
        }
        #[cfg(feature = "managed-tools")]
        if self.preview.is_none() && !self.queue.busy() {
            self.updates.start_if_ready(&self.proxy, view);
        }
        while let Some((job, flag)) = self.queue.start() {
            let id = job.id;
            let proxy = self.proxy.clone();
            let session = self.session.clone();
            send(view, json!({"job":id,"started":true}));
            thread::spawn(move || {
                let updates = proxy.clone();
                let result = prepare_tools(&proxy, &flag, Some(id)).and_then(|()| {
                    download::run(
                        &job.url,
                        job.options,
                        &job.folder,
                        job.position,
                        session.as_ref(),
                        &flag,
                        move |p| {
                            let _ = updates.send_event(Message::Progress(Some(id), p));
                        },
                    )
                });
                let _ = proxy.send_event(Message::Finished(id, result));
            });
        }
    }
}

#[cfg(target_os = "macos")]
fn menu(proxy: EventLoopProxy<Message>) -> Result<muda::Menu, muda::Error> {
    use muda::accelerator::{Accelerator, Code, Modifiers};
    use muda::{Menu, MenuEvent, MenuItem, PredefinedMenuItem as Item, Submenu};
    let quit = MenuItem::new(
        "Quit Siames",
        true,
        Some(Accelerator::new(Modifiers::META, Code::KeyQ)),
    );
    let id = quit.id().clone();
    MenuEvent::set_event_handler(Some(Arc::new(move |event| {
        if event.id == id {
            let _ = proxy.send_event(Message::Quit);
        }
    })));
    Menu::with_items(&[
        &Submenu::with_items(
            "Siames",
            true,
            &[&Item::hide(None), &Item::separator(), &quit],
        )?,
        &Submenu::with_items("File", true, &[&Item::close_window(None)])?,
        &Submenu::with_items(
            "Edit",
            true,
            &[
                &Item::undo(None),
                &Item::redo(None),
                &Item::separator(),
                &Item::cut(None),
                &Item::copy(None),
                &Item::paste(None),
                &Item::select_all(None),
            ],
        )?,
    ])
}

fn main() {
    let smoke = std::env::args_os().any(|arg| arg == "--smoke-test");
    if let Err(error) = launch(smoke) {
        if smoke {
            eprintln!("Startup failed: {error}");
            std::process::exit(1);
        }
        let note = if cfg!(windows) {
            "Check that Microsoft Edge WebView2 Runtime is installed."
        } else {
            ""
        };
        rfd::MessageDialog::new()
            .set_title("Siames")
            .set_level(rfd::MessageLevel::Error)
            .set_description(format!("Siames couldn’t start. {note}\n{error}"))
            .show();
    }
}

fn launch(smoke: bool) -> Result<(), Box<dyn std::error::Error>> {
    let events = EventLoopBuilder::<Message>::with_user_event().build();
    let builder = WindowBuilder::new().with_title("Siames");
    #[cfg(target_os = "macos")]
    let builder = builder
        .with_title_hidden(true)
        .with_titlebar_transparent(true)
        .with_fullsize_content_view(true);
    let window = builder
        .with_inner_size(LogicalSize::new(740., 780.))
        .with_min_inner_size(LogicalSize::new(540., 590.))
        .build(&events)?;
    let mut app = App {
        closing: false,
        folder: dirs::download_dir()
            .or_else(dirs::home_dir)
            .ok_or("Missing home directory")?,
        history: vec![],
        session: None,
        playlist: None,
        login: None,
        preview: None,
        queue: queue::Queue::default(),
        #[cfg(feature = "managed-tools")]
        updates: update::Updates::default(),
        proxy: events.create_proxy(),
    };
    let proxy = events.create_proxy();
    let html = include_str!("../ui/index.html")
        .replace("/*styles*/", include_str!("../ui/style.css"))
        .replace("<!--art-->", include_str!("../ui/tape.svg"))
        .replace("/*script*/", include_str!("../ui/app.js"));
    #[cfg(windows)]
    let html = html.replace("Show in Finder", "Show in Explorer");
    #[cfg(windows)]
    let mut context = platform::web_context("Interface");
    #[cfg(windows)]
    let builder = WebViewBuilder::new_with_web_context(&mut context)
        // Give WebView2 a stable, app-owned origin for both navigation and IPC.
        .with_custom_protocol("siames".into(), move |_, request| {
            if request.uri().path() != "/" {
                return wry::http::Response::builder()
                    .status(404)
                    .body(Vec::new().into())
                    .unwrap();
            }
            wry::http::Response::builder()
                .header("Content-Type", "text/html; charset=utf-8")
                .header("Cache-Control", "no-store")
                .body(html.as_bytes().to_vec().into())
                .unwrap()
        })
        .with_url("siames://localhost/")
        .with_navigation_handler(|url| url == "http://siames.localhost/");
    #[cfg(target_os = "macos")]
    let builder = WebViewBuilder::new()
        .with_html(html)
        .with_navigation_handler(|url| url == "about:blank");
    let view = builder
        .with_on_page_load_handler(move |event, _| {
            if smoke {
                eprintln!(
                    "Interface navigation {}",
                    if matches!(event, wry::PageLoadEvent::Finished) {
                        "finished"
                    } else {
                        "started"
                    }
                );
            }
        })
        .with_ipc_handler(move |req| {
            if let Ok(action) = serde_json::from_str(req.body()) {
                let _ = proxy.send_event(Message::Request(action));
            }
        })
        .build(&window)?;

    #[cfg(target_os = "macos")]
    let menu = menu(events.create_proxy())?;
    #[cfg(target_os = "macos")]
    menu.init_for_nsapp();
    if smoke {
        eprintln!("Window and webview created");
    }
    events.run(move |event, target, control| {
        *control = ControlFlow::Wait;
        match event {
            Event::WindowEvent {
                window_id,
                event: WindowEvent::CloseRequested,
                ..
            } => {
                if window_id == window.id() {
                    app.handle(Message::Quit, &view, target);
                } else if app
                    .login
                    .as_ref()
                    .is_some_and(|login| login.window.id() == window_id)
                {
                    app.close_login(&view, json!({"loginClosed":true}));
                }
            }
            // CI waits for the actual frontend to initialize and send its first IPC message.
            Event::UserEvent(Message::Request(Action::Ready)) if smoke => {
                eprintln!("Interface ready");
                app.login = Some(Login::smoke_test(target));
            }
            Event::MainEventsCleared if app.login.is_some() => {
                app.check_login(&view);
                if smoke && app.login.is_none() {
                    assert!(
                        app.session.is_some(),
                        "Delayed test session was not detected"
                    );
                    eprintln!("Sign-in window closed");
                    app.closing = true;
                }
            }
            Event::UserEvent(msg) => app.handle(msg, &view, target),
            _ => {}
        }
        if let Some(login) = &app.login {
            *control = ControlFlow::WaitUntil(login.next_check);
        }
        if app.closing {
            window.set_visible(false);
            #[cfg(feature = "managed-tools")]
            if app.updates.stopping() {
                return;
            }
            if app.preview.is_none() && !app.queue.busy() {
                *control = ControlFlow::Exit;
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_queue_request_with_quality() {
        let request = r#"{"action":"download","id":7,"link":"https://youtu.be/a_B-c012345","format":"video","quality":"1440"}"#;
        let Action::Download {
            id, options, index, ..
        } = serde_json::from_str(request).unwrap()
        else {
            panic!()
        };
        assert_eq!(
            (id, index, options.quality),
            (7, None, download::Quality::P1440)
        );
        assert!(serde_json::from_str::<Action>(&request.replace("1440", "unexpected")).is_err());
    }
}
