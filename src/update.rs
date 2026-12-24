// Only managed builds install updates. The renderer can ask to check or
// install, but it never supplies a URL, destination, version or digest.
use crate::{Message, send};
use semver::Version;
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};
use tao::event_loop::EventLoopProxy;
use wry::WebView;

const LATEST: &str = "https://api.github.com/repos/almahari/siames/releases/latest";
#[cfg(windows)]
const ASSET: &str = "Siames-Windows-x64.exe";
#[cfg(target_os = "macos")]
const ASSET: &str = "Siames-macOS-arm64.zip";
const INVALID: &str = "GitHub returned incomplete release details. Try again later.";
const NETWORK: &str = "Couldn’t reach the Siames release on GitHub. Try again later.";
const VERIFY: &str = "The update failed verification. No changes were made.";
const INSTALL: &str = "Couldn’t install the update. Check that the app folder is writable.";
const MAX_SIZE: u64 = 128 * 1024 * 1024;
type Result<T> = std::result::Result<T, &'static str>;

#[derive(Deserialize)]
struct Metadata {
    draft: bool,
    prerelease: bool,
    tag_name: String,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    digest: Option<String>,
    size: u64,
    state: String,
}

#[derive(Clone, Debug)]
pub struct Release {
    version: Version,
    digest: String,
    size: u64,
}

fn select(data: &[u8], current: &Version) -> Result<Option<Release>> {
    let meta: Metadata = serde_json::from_slice(data).map_err(|_| INVALID)?;
    let version =
        Version::parse(meta.tag_name.strip_prefix('v').ok_or(INVALID)?).map_err(|_| INVALID)?;
    if meta.draft
        || meta.prerelease
        || !version.pre.is_empty()
        || !version.build.is_empty()
        || version <= *current
    {
        return Ok(None);
    }
    let asset = meta
        .assets
        .into_iter()
        .find(|a| a.name == ASSET && a.state == "uploaded" && (1..=MAX_SIZE).contains(&a.size))
        .ok_or(INVALID)?;
    let digest = asset
        .digest
        .as_deref()
        .and_then(|s| s.strip_prefix("sha256:"))
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or(INVALID)?;
    Ok(Some(Release {
        version,
        digest: digest.to_ascii_lowercase(),
        size: asset.size,
    }))
}

fn fetch(url: &str, path: &Path, max: u64, stop: &AtomicBool) -> Result<()> {
    #[cfg(windows)]
    let mut curl = Command::new(crate::platform::system("curl.exe"));
    #[cfg(target_os = "macos")]
    let mut curl = Command::new("/usr/bin/curl");
    curl.args([
        "--disable",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
        "--fail",
        "--silent",
        "--location",
        "--connect-timeout",
        "10",
        "--max-time",
        "120",
        "--max-filesize",
        &max.to_string(),
        "--user-agent",
        concat!("Siames/", env!("CARGO_PKG_VERSION")),
        "--output",
    ])
    .arg(path)
    .arg(url);
    crate::download::invoke(curl, path.parent().ok_or(INSTALL)?, stop, |_| ())
        .map_err(|_| NETWORK)?;
    if fs::metadata(path).map_err(|_| NETWORK)?.len() > max {
        return Err(VERIFY);
    }
    Ok(())
}

fn check() -> Result<Option<Release>> {
    let dir = tempfile::tempdir().map_err(|_| INSTALL)?;
    let data = dir.path().join("release.json");
    fetch(LATEST, &data, 2 * 1024 * 1024, &AtomicBool::new(false))?;
    select(
        &fs::read(data).map_err(|_| INVALID)?,
        &Version::parse(env!("CARGO_PKG_VERSION")).unwrap(),
    )
}

fn verify(path: &Path, release: &Release) -> Result<()> {
    let mut hash = Sha256::new();
    let mut file = fs::File::open(path).map_err(|_| VERIFY)?;
    if io::copy(&mut file, &mut hash).map_err(|_| VERIFY)? != release.size
        || format!("{:x}", hash.finalize()) != release.digest
    {
        return Err(VERIFY);
    }
    Ok(())
}

fn install(release: &Release, stop: &AtomicBool) -> Result<()> {
    let dir = tempfile::tempdir().map_err(|_| INSTALL)?;
    let path = dir.path().join(ASSET);
    let url = format!(
        "https://github.com/almahari/siames/releases/download/v{}/{ASSET}",
        release.version
    );
    fetch(&url, &path, release.size, stop)?;
    verify(&path, release)?;
    if stop.load(Ordering::Relaxed) {
        return Err("Update cancelled.");
    }
    let exe = std::env::current_exe().map_err(|_| INSTALL)?;
    replace(&exe, &path, &release.version).map_err(|_| INSTALL)
}

#[cfg(windows)]
fn replace(exe: &Path, path: &Path, _version: &Version) -> io::Result<()> {
    // Keep a recoverable copy if a Windows file lock prevents replacement.
    let dir = tempfile::tempdir_in(exe.parent().ok_or_else(|| io::Error::other(INSTALL))?)?;
    let backup = dir.path().join("Siames.exe");
    fs::copy(exe, &backup)?;
    if let Err(error) = self_replace::self_replace(path) {
        if !exe.exists() && fs::rename(&backup, exe).is_err() {
            let _ = dir.keep();
        }
        return Err(error);
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn replace(exe: &Path, path: &Path, version: &Version) -> io::Result<()> {
    use std::{
        ffi::CString,
        os::unix::{ffi::OsStrExt, fs::PermissionsExt},
    };
    let invalid = || io::Error::other(INSTALL);
    let bundle = exe.ancestors().nth(3).ok_or_else(invalid)?;
    if !exe.ends_with("Contents/MacOS/Siames") || bundle.extension().is_none_or(|e| e != "app") {
        return Err(invalid());
    }
    let dir = tempfile::tempdir_in(bundle.parent().ok_or_else(invalid)?)?;
    let new = dir.path().join("Siames.app");
    let mut zip = zip::ZipArchive::new(fs::File::open(path)?)?;
    // Only extract known files, never archive paths, links or executable scripts.
    for name in [
        "Info.plist",
        "MacOS/Siames",
        "Resources/Siames.icns",
        "_CodeSignature/CodeResources",
    ] {
        let relative = format!("Siames.app/Contents/{name}");
        let mut member = zip.by_name(&relative)?;
        if !member.is_file() || member.size() > MAX_SIZE {
            return Err(invalid());
        }
        let out = dir.path().join(relative);
        fs::create_dir_all(out.parent().ok_or_else(invalid)?)?;
        io::copy(&mut member, &mut fs::File::create_new(&out)?)?;
    }
    fs::set_permissions(
        new.join("Contents/MacOS/Siames"),
        fs::Permissions::from_mode(0o755),
    )?;
    let plist = |root: &Path, key: &str| -> io::Result<String> {
        let out = Command::new("/usr/bin/plutil")
            .args(["-extract", key, "raw", "-o", "-"])
            .arg(root.join("Contents/Info.plist"))
            .output()?;
        if !out.status.success() {
            return Err(invalid());
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
    };
    if plist(bundle, "CFBundleIdentifier")? != "local.siames.downloader"
        || plist(&new, "CFBundleIdentifier")? != "local.siames.downloader"
        || plist(&new, "CFBundleShortVersionString")? != version.to_string()
        || !Command::new("/usr/bin/codesign")
            .args(["--verify", "--deep", "--strict"])
            .arg(&new)
            .status()?
            .success()
    {
        return Err(invalid());
    }
    let a = CString::new(bundle.as_os_str().as_bytes())?;
    let b = CString::new(new.as_os_str().as_bytes())?;
    // SAFETY: both paths are valid C strings on the same volume. Swap atomically.
    if unsafe { libc::renamex_np(a.as_ptr(), b.as_ptr(), libc::RENAME_SWAP) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn preference() -> Option<PathBuf> {
    dirs::data_local_dir().map(|dir| dir.join("Siames").join("auto-install"))
}

#[derive(Default)]
pub struct Updates {
    checking: bool,
    available: Option<Release>,
    requested: bool,
    installing: Option<Arc<AtomicBool>>,
    installed: bool,
}

impl Updates {
    pub fn check(&mut self, proxy: EventLoopProxy<Message>, view: &WebView) {
        if self.checking || self.requested || self.installing.is_some() || self.installed {
            return;
        }
        self.checking = true;
        self.available = None;
        send(
            view,
            json!({"update":"checking","auto":preference().is_some_and(|p|p.is_file()),"version":env!("CARGO_PKG_VERSION")}),
        );
        thread::spawn(move || {
            let _ = proxy.send_event(Message::Checked(check()));
        });
    }

    pub fn checked(&mut self, result: Result<Option<Release>>, view: &WebView) {
        self.checking = false;
        match result {
            Ok(Some(release)) => {
                send(
                    view,
                    json!({"update":"available","latest":release.version.to_string()}),
                );
                self.available = Some(release);
                if preference().is_some_and(|p| p.is_file()) {
                    self.request(view);
                }
            }
            Ok(None) => send(view, json!({"update":"current"})),
            Err(reason) => send(view, json!({"update":"error","reason":reason})),
        }
    }

    pub fn set_auto(&mut self, enabled: bool, view: &WebView) {
        let result = (|| -> io::Result<()> {
            let path = preference().ok_or_else(|| io::Error::other(INSTALL))?;
            if enabled {
                fs::create_dir_all(path.parent().unwrap())?;
                fs::File::create_new(path)?;
            } else if path.exists() {
                fs::remove_file(path)?;
            }
            Ok(())
        })();
        if result.is_err() {
            send(
                view,
                json!({"update":"preference","auto":preference().is_some_and(|p|p.is_file())}),
            );
        }
    }

    pub fn request(&mut self, view: &WebView) {
        if self.available.is_some() {
            self.requested = true;
            send(view, json!({"update":"waiting"}));
        }
    }

    pub fn start_if_ready(&mut self, proxy: &EventLoopProxy<Message>, view: &WebView) {
        if !self.requested {
            return;
        }
        let Some(release) = self.available.take() else {
            return;
        };
        self.requested = false;
        let flag = Arc::new(AtomicBool::new(false));
        self.installing = Some(flag.clone());
        let proxy = proxy.clone();
        send(view, json!({"update":"installing"}));
        thread::spawn(move || {
            let _ = proxy.send_event(Message::Installed(install(&release, &flag)));
        });
    }

    pub fn finished(&mut self, result: Result<()>, view: &WebView) {
        self.installing = None;
        self.installed = result.is_ok();
        match result {
            Ok(()) => send(view, json!({"update":"installed"})),
            Err(reason) => send(view, json!({"update":"error","reason":reason})),
        }
    }

    pub fn stopping(&self) -> bool {
        if let Some(flag) = &self.installing {
            flag.store(true, Ordering::Relaxed);
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(bytes: &[u8]) -> serde_json::Value {
        json!({"tag_name":"v0.10.0","draft":false,"prerelease":false,
        "assets":[{"name":ASSET,"size":bytes.len(),"state":"uploaded",
        "digest":format!("sha256:{:x}",Sha256::digest(bytes))}]})
    }

    #[test]
    fn only_newer_stable_matching_assets() {
        let mut m = fixture(b"new");
        let check =
            |meta: &serde_json::Value| select(meta.to_string().as_bytes(), &Version::new(0, 9, 0));
        assert_eq!(check(&m).unwrap().unwrap().version, Version::new(0, 10, 0));
        for tag in ["v0.9.0", "v0.1.1", "v1.0.0-rc.1"] {
            m["tag_name"] = json!(tag);
            assert!(check(&m).unwrap().is_none());
        }
        m["tag_name"] = json!("v1.0.0/other");
        assert!(check(&m).is_err());
        for key in ["draft", "prerelease"] {
            let mut meta = fixture(b"new");
            meta[key] = json!(true);
            assert!(check(&meta).unwrap().is_none());
        }
        for (key, bad) in [
            ("name", json!("wrong.zip")),
            ("state", json!("starting")),
            ("digest", json!(null)),
            ("size", json!(MAX_SIZE + 1)),
        ] {
            let mut meta = fixture(b"new");
            meta["assets"][0][key] = bad;
            assert!(check(&meta).is_err());
        }
    }

    #[test]
    fn rejects_corrupt_or_truncated_updates() {
        let release = select(
            fixture(b"new").to_string().as_bytes(),
            &Version::new(0, 2, 0),
        )
        .unwrap()
        .unwrap();
        let path = tempfile::NamedTempFile::new().unwrap();
        fs::write(path.path(), b"new").unwrap();
        verify(path.path(), &release).unwrap();
        for bytes in ["old", "ne"] {
            fs::write(path.path(), bytes).unwrap();
            assert_eq!(verify(path.path(), &release), Err(VERIFY));
        }
    }

    #[cfg(windows)]
    #[test]
    fn replaces_a_disposable_windows_binary() {
        let dir = tempfile::tempdir().unwrap();
        let copy = dir.path().join("test-siames.exe");
        fs::copy(std::env::current_exe().unwrap(), &copy).unwrap();
        let status = Command::new(&copy)
            .env("SIAMES_UPDATE_TEST_COPY", &copy)
            .args(["--exact", "update::tests::windows_worker"])
            .current_dir(dir.path())
            .status()
            .unwrap();
        assert!(status.success());
        assert_eq!(fs::read(copy).unwrap(), b"test replacement");
    }

    #[cfg(windows)]
    #[test]
    fn windows_worker() {
        let exe = std::env::current_exe().unwrap();
        if exe.file_name().unwrap() != "test-siames.exe"
            || std::env::var_os("SIAMES_UPDATE_TEST_COPY").as_deref() != Some(exe.as_os_str())
        {
            return;
        }
        let file = tempfile::NamedTempFile::new().unwrap();
        fs::write(file.path(), b"test replacement").unwrap();
        replace(&exe, file.path(), &Version::new(0, 10, 0)).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn mac_update_does_not_modify_an_unrelated_bundle() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("Other.app/Contents/MacOS/Other");
        fs::create_dir_all(exe.parent().unwrap()).unwrap();
        fs::write(&exe, b"original").unwrap();
        assert!(replace(&exe, dir.path(), &Version::new(1, 0, 0)).is_err());
        assert_eq!(fs::read(exe).unwrap(), b"original");
    }
}
