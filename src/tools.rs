//! First-use installation for public releases. Only pinned HTTPS downloads are
//! accepted. No scripts, archive-supplied paths or elevation are needed.
use crate::download::{Failure, invoke};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicBool, Ordering},
};

struct Package {
    label: &'static str,
    url: &'static str,
    sha256: &'static str,
    /// An empty archive member means that the download is the executable.
    files: &'static [(&'static str, &'static str)],
}

#[cfg(windows)]
const PACKAGES: &[Package] = &[
    Package {
        label: "yt-dlp",
        url: "https://github.com/yt-dlp/yt-dlp/releases/download/2026.12.12/yt-dlp.exe",
        sha256: "4ecf269cf8d492df9a1e5c8b52658a2b531bb18cb7739045229707fa3d8c76b6",
        files: &[("", "yt-dlp.exe")],
    },
    Package {
        label: "FFmpeg",
        url: "https://github.com/GyanD/codexffmpeg/releases/download/9.1/ffmpeg-9.1-essentials_build.zip",
        sha256: "b9bbbb3acece000cbeec994f856649354e52c773807841e78908374b24d658fd",
        files: &[
            ("ffmpeg-9.1-essentials_build/bin/ffmpeg.exe", "ffmpeg.exe"),
            ("ffmpeg-9.1-essentials_build/bin/ffprobe.exe", "ffprobe.exe"),
        ],
    },
    Package {
        label: "Deno",
        url: "https://github.com/denoland/deno/releases/download/v2.9.10/deno-x86_64-pc-windows-msvc.zip",
        sha256: "a450f28de01bcad49005eb4a1963883e871c19a0a1f642292882e5d079f3482d",
        files: &[("deno.exe", "deno.exe")],
    },
];

#[cfg(target_os = "macos")]
const PACKAGES: &[Package] = &[
    Package {
        label: "yt-dlp",
        url: "https://github.com/yt-dlp/yt-dlp/releases/download/2026.12.12/yt-dlp_macos",
        sha256: "1f5896e8d8f6a29c97ce1b9831923284cbe852d086a52b9d7286065e5bbed619",
        files: &[("", "yt-dlp")],
    },
    Package {
        label: "FFmpeg",
        url: "https://github.com/eugeneware/ffmpeg-static/releases/download/b6.1.1/ffmpeg-darwin-arm64",
        sha256: "a90e3db6a3fd35f6074b013f948b1aa45b31c6375489d39e572bea3f18336584",
        files: &[("", "ffmpeg")],
    },
    Package {
        label: "ffprobe",
        url: "https://github.com/eugeneware/ffmpeg-static/releases/download/b6.1.1/ffprobe-darwin-arm64",
        sha256: "bb2db6f5d8cef919da12fbf592119a987202a8c060a886f3cab091f9cab90b64",
        files: &[("", "ffprobe")],
    },
    Package {
        label: "Deno",
        url: "https://github.com/denoland/deno/releases/download/v2.9.10/deno-aarch64-apple-darwin.zip",
        sha256: "ca251cc3a3e5372d6e3e45fe897f618b85b810996d23397d5c07c2581e7d0b85",
        files: &[("deno", "deno")],
    },
];

pub fn directory() -> Option<PathBuf> {
    #[cfg(test)]
    let root = Some(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/test-tools"));
    #[cfg(not(test))]
    let root = dirs::data_local_dir();
    let mut hash = Sha256::new();
    for package in PACKAGES {
        hash.update(package.sha256);
    }
    let version = format!("{:x}", hash.finalize());
    root.map(|root| root.join("Siames").join("tools").join(&version[..16]))
}

fn install(package: &Package, archive: &Path, dest: &Path) -> io::Result<()> {
    let mut hash = Sha256::new();
    io::copy(&mut File::open(archive)?, &mut hash)?;
    if format!("{:x}", hash.finalize()) != package.sha256 {
        return Err(io::Error::other("SHA-256 verification failed"));
    }
    for &(member, name) in package.files {
        let output = dest.join(name);
        let mut temp = tempfile::NamedTempFile::new_in(dest)?;
        if member.is_empty() {
            io::copy(&mut File::open(archive)?, &mut temp)?;
        } else {
            let mut zip = zip::ZipArchive::new(File::open(archive)?)?;
            io::copy(&mut zip.by_name(member)?, &mut temp)?;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            temp.as_file()
                .set_permissions(fs::Permissions::from_mode(0o755))?;
        }
        if let Err(e) = temp.persist_noclobber(&output)
            && !output.is_file()
        {
            return Err(e.error);
        }
    }
    Ok(())
}

pub fn ensure(cancel: &AtomicBool, update: impl Fn(&'static str)) -> Result<(), Failure> {
    // Concurrent workers share one first-run download of the managed tools.
    static SETUP: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = loop {
        match SETUP.try_lock() {
            Ok(guard) => break guard,
            Err(std::sync::TryLockError::WouldBlock) if !cancel.load(Ordering::Relaxed) => {
                std::thread::sleep(std::time::Duration::from_millis(100))
            }
            Err(_) => return Err("Setup interrupted. Retry the download.".into()),
        }
    };
    let dest = directory().ok_or("Couldn’t find the local app data directory.")?;
    fs::create_dir_all(&dest).map_err(|e| format!("Can’t create the tools folder. {e}"))?;
    for package in PACKAGES {
        if cancel.load(Ordering::Relaxed) {
            return Err("Setup cancelled.".into());
        }
        if package
            .files
            .iter()
            .all(|(_, name)| dest.join(name).is_file())
        {
            continue;
        }
        update(package.label);
        let work = tempfile::tempdir_in(&dest).map_err(|e| e.to_string())?;
        #[cfg(windows)]
        let mut curl = Command::new(crate::platform::system("curl.exe"));
        #[cfg(target_os = "macos")]
        let mut curl = Command::new("/usr/bin/curl");
        curl.args([
            "--disable",
            "--proto",
            "=https",
            "--fail",
            "--silent",
            "--show-error",
            "--location",
            "--connect-timeout",
            "20",
            "--max-time",
            "900",
            "--retry",
            "2",
            "--output",
            "package",
            package.url,
        ]);
        invoke(curl, work.path(), cancel, |_| ()).map_err(|_| {
            format!(
                "Couldn’t download {}. Check your connection to GitHub and retry.",
                package.label
            )
        })?;
        install(package, &work.path().join("package"), &dest)
            .map_err(|e| format!("Couldn’t install {}. {e}", package.label))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn corrupted_package_does_not_install() {
        let tmp = tempfile::tempdir().unwrap();
        let bad = tmp.path().join("bad");
        fs::write(&bad, b"invalid download").unwrap();
        assert!(install(&PACKAGES[0], &bad, tmp.path()).is_err());
        assert!(!tmp.path().join(PACKAGES[0].files[0].1).exists());
    }
}
