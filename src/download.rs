use crate::session::Session;
use serde::{Deserialize, Serialize};
use std::{
    env,
    ffi::OsString,
    fs,
    io::{self, BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Duration,
};
use url::Url;

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Video,
    Audio,
}

impl Format {
    fn extension(self) -> &'static str {
        match self {
            Self::Video => "mp4",
            Self::Audio => "mp3",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Progress {
    Video(f32),
    Audio(f32),
    Processing,
    #[cfg(feature = "managed-tools")]
    Setup(&'static str),
}

const BAD_LINK: &str = "Paste a YouTube video or playlist link.";

fn parse(input: &str) -> Result<Url, &'static str> {
    let input = input.trim();
    let url = if input.contains("://") {
        Url::parse(input)
    } else {
        Url::parse(&format!("https://{input}"))
    }
    .map_err(|_| BAD_LINK)?;

    if !matches!(url.scheme(), "https" | "http")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
    {
        return Err(BAD_LINK);
    }
    Ok(url)
}

pub fn playlist_url(input: &str) -> Result<String, &'static str> {
    let url = parse(input)?;
    let direct = matches!(
        url.host_str(),
        Some("youtube.com" | "www.youtube.com" | "m.youtube.com" | "music.youtube.com")
    ) && url.path().trim_end_matches('/') == "/playlist";
    if !direct && video_url(input).is_err() {
        return Err(BAD_LINK);
    }
    let list = url
        .query_pairs()
        .find(|(k, _)| k == "list")
        .map(|(_, v)| v.into_owned())
        .ok_or(BAD_LINK)?;
    if !(2..=128).contains(&list.len()) || !valid_id(&list) {
        return Err(BAD_LINK);
    }
    Ok(format!("https://www.youtube.com/playlist?list={list}"))
}

fn valid_id(id: &str) -> bool {
    id.bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

pub fn valid_video_id(id: &str) -> bool {
    id.len() == 11 && valid_id(id)
}

pub fn video_url(input: &str) -> Result<String, &'static str> {
    let url = parse(input)?;
    let path = url.path().trim_end_matches('/');
    let id = match url.host_str().unwrap_or("") {
        "youtu.be" | "www.youtu.be" => path.strip_prefix('/').map(str::to_owned),
        "youtube.com"
        | "www.youtube.com"
        | "m.youtube.com"
        | "music.youtube.com"
        | "www.youtube-nocookie.com"
        | "youtube-nocookie.com" => {
            if path == "/watch" {
                url.query_pairs()
                    .find(|(key, _)| key == "v")
                    .map(|(_, id)| id.into_owned())
            } else {
                ["/shorts/", "/embed/", "/live/"]
                    .iter()
                    .find_map(|prefix| path.strip_prefix(prefix))
                    .map(str::to_owned)
            }
        }
        _ => None,
    }
    .ok_or(BAD_LINK)?;
    if !valid_video_id(&id) {
        return Err(BAD_LINK);
    }
    Ok(format!("https://www.youtube.com/watch?v={id}"))
}

fn tool_path() -> OsString {
    let mut paths = Vec::new();
    #[cfg(feature = "managed-tools")]
    if let Some(dir) = crate::tools::directory() {
        paths.push(dir);
    }
    #[cfg(not(feature = "managed-tools"))]
    if let Ok(exe) = env::current_exe()
        && let Some(macos) = exe.parent()
        && macos.ends_with("Contents/MacOS")
    {
        paths.push(macos.join("../Resources/bin"));
    } else {
        paths.push(Path::new(env!("CARGO_MANIFEST_DIR")).join(".tools"));
    }
    #[cfg(target_os = "macos")]
    paths.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from));
    paths.extend(
        env::split_paths(&env::var_os("PATH").unwrap_or_default()).filter(|p| p.is_absolute()),
    );
    env::join_paths(paths).unwrap_or_default()
}

fn downloader() -> Result<Command, String> {
    let path = tool_path();
    let find = |name: &str| {
        env::split_paths(&path)
            .map(|p| p.join(format!("{name}{}", env::consts::EXE_SUFFIX)))
            .find(|p| p.is_file())
    };
    let program = find("yt-dlp").ok_or("Install yt-dlp to download videos.")?;
    if find("ffmpeg").is_none() || find("ffprobe").is_none() {
        return Err("Install FFmpeg, including ffprobe, to save MP4 and MP3 files.".into());
    }
    let mut cmd = Command::new(program);
    cmd.env("PATH", &path);
    if find("deno").is_none() && find("node").is_some() {
        cmd.args(["--js-runtimes", "node"]);
    }
    Ok(cmd)
}

pub(crate) fn command(
    session: Option<&Session>,
) -> Result<(Command, Option<tempfile::NamedTempFile>), Failure> {
    let mut cmd = downloader()?;
    cmd.args([
        "--ignore-config",
        "--encoding",
        "utf-8",
        "--socket-timeout",
        "15",
        "--retries",
        "2",
        "--no-color",
    ]);
    let file = session
        .map(Session::temporary_file)
        .transpose()
        .map_err(|_| "Couldn’t prepare the YouTube session.")?;
    if let Some(ref file) = file {
        cmd.arg("--cookies").arg(file.path()).arg("--no-cache-dir");
    }
    Ok((cmd, file))
}

fn configure(cmd: &mut Command, format: Format, url: &str, position: Option<usize>) {
    let prefix = position.map(|n| format!("{n:03} - ")).unwrap_or_default();
    cmd.args([
        "--no-playlist",
        "--no-simulate",
        "--newline",
        "--progress",
        "--progress-delta",
        "0.25",
        "--progress-template",
        "download:progress:%(info.vcodec)s:%(progress._percent_str)s",
        "--print",
        "post_process:processing:%(id)s",
        "--match-filters",
        "!is_live",
        "--output",
        &format!("{prefix}%(title).54s [%(id)s].%(ext)s"),
    ]);
    match format {
        Format::Video => cmd.args([
            "-f",
            "bv[ext=mp4][vcodec^=avc1]+ba[ext=m4a]/b[ext=mp4]/bv[ext=mp4]+ba[ext=m4a]",
            "--merge-output-format",
            "mp4",
        ]),
        Format::Audio => cmd.args([
            "-f",
            "ba/b",
            "-x",
            "--audio-format",
            "mp3",
            "--audio-quality",
            "0",
        ]),
    };
    cmd.args(["--", url]);
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Failure {
    pub error: String,
    pub verification: bool,
    pub unavailable: bool,
}

impl From<String> for Failure {
    fn from(error: String) -> Self {
        Self {
            error,
            verification: false,
            unavailable: false,
        }
    }
}

impl From<&str> for Failure {
    fn from(error: &str) -> Self {
        error.to_owned().into()
    }
}

fn explain(stderr: &str) -> Failure {
    let lower = stderr.to_lowercase();
    let limited = lower.contains("http error 429") || lower.contains("too many requests");
    let challenge = lower.contains("not a bot")
        || lower.contains("confirm you're human")
        || lower.contains("confirm you’re human");
    let verification = |message: &str| Failure {
        error: message.to_owned(),
        verification: true,
        unavailable: false,
    };
    if lower.contains("no space left") {
        "The drive is full. Choose a different folder or free up space.".into()
    } else if lower.contains("cookie")
        && lower.contains("error:")
        && !challenge
        && !limited
        && !lower.contains("sign in")
    {
        verification("YouTube couldn’t use this session. Sign out and try again.")
    } else if limited && challenge {
        verification(
            "YouTube limited this network (HTTP 429) and requested verification. This can happen with public videos.",
        )
    } else if challenge {
        verification("YouTube requested human verification. This can happen with public videos.")
    } else if limited {
        verification(
            "YouTube is limiting requests from this network (HTTP 429). Please wait before retrying.",
        )
    } else if lower.contains("private video") {
        Failure {
            error: "This video is private and requires sign-in with an authorized account.".into(),
            verification: false,
            unavailable: true,
        }
    } else if lower.contains("unavailable") || lower.contains("video has been removed") {
        Failure {
            error: "This video is unavailable.".into(),
            verification: false,
            unavailable: true,
        }
    } else if lower.contains("sign in") {
        verification("YouTube requires sign-in for this request.")
    } else if lower.contains("requested format") {
        Failure {
            error: "This video has no compatible stream for the selected format.".into(),
            verification: false,
            unavailable: true,
        }
    } else if lower.contains("timed out") || lower.contains("unable to download webpage") {
        "Couldn’t reach YouTube. Check your connection and try again.".into()
    } else {
        stderr
            .lines()
            .rev()
            .find_map(|line| line.strip_prefix("ERROR: "))
            .unwrap_or("Download failed. Check the link and try again.")
            .chars()
            .take(220)
            .collect::<String>()
            .into()
    }
}

// Keep partial files private until the final media exists. RENAME_EXCL also
// prevents concurrent downloads from overwriting one another on macOS.
fn publish(source: &Path, folder: &Path, ext: &str) -> io::Result<PathBuf> {
    let stem = source.file_stem().unwrap().to_string_lossy();
    for n in 1..=999 {
        let suffix = if n == 1 {
            String::new()
        } else {
            format!(" ({n})")
        };
        let path = folder.join(format!("{stem}{suffix}.{ext}"));
        match crate::platform::move_new(source, &path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other("Too many files with this name."))
}

pub fn run(
    url: &str,
    format: Format,
    folder: &Path,
    position: Option<usize>,
    session: Option<&Session>,
    cancelled: &AtomicBool,
    progress: impl Fn(Progress) + Send + 'static,
) -> Result<PathBuf, Failure> {
    let (mut cmd, _file) = command(session)?;
    configure(&mut cmd, format, url, position);
    execute(cmd, format, folder, cancelled, progress)
}

fn execute(
    cmd: Command,
    format: Format,
    folder: &Path,
    cancelled: &AtomicBool,
    progress: impl Fn(Progress) + Send + 'static,
) -> Result<PathBuf, Failure> {
    let stage = tempfile::Builder::new()
        .prefix(".siames-")
        .tempdir_in(folder)
        .map_err(|e| format!("Can’t write to this folder. Choose another folder. ({e})"))?;
    invoke(cmd, stage.path(), cancelled, move |stdout| {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if line.starts_with("processing:") {
                progress(Progress::Processing);
            } else if let Some(raw) = line.strip_prefix("progress:")
                && let Some((codec, percent)) = raw.split_once(':')
                && let Ok(value) = percent.trim().trim_end_matches('%').parse::<f32>()
            {
                let percent = value.clamp(0., 100.);
                progress(if codec == "none" {
                    Progress::Audio(percent)
                } else {
                    Progress::Video(percent)
                });
            }
        }
    })?;
    let ext = format.extension();
    let media = fs::read_dir(stage.path())
        .map_err(|e| e.to_string())?
        .flatten()
        .map(|e| e.path())
        .find(|p| {
            p.extension().is_some_and(|e| e == ext)
                && p.symlink_metadata()
                    .is_ok_and(|m| m.is_file() && m.len() > 0)
        })
        .ok_or("No file was produced. Choose a public video that isn’t live.")?;
    publish(&media, folder, ext).map_err(|e| format!("Couldn’t save the file. {e}").into())
}

pub(crate) fn invoke<T: Send + 'static>(
    mut cmd: Command,
    folder: &Path,
    cancelled: &AtomicBool,
    read: impl FnOnce(std::process::ChildStdout) -> T + Send + 'static,
) -> Result<T, Failure> {
    if cancelled.load(Ordering::Relaxed) {
        return Err("Download cancelled.".into());
    }
    // Keep helper scratch files out of the destination and clean them on cancel.
    let scratch = tempfile::tempdir().map_err(|e| e.to_string())?;
    let log = scratch.path().join("errors.log");
    crate::platform::prepare(&mut cmd);
    let mut child = cmd
        .current_dir(folder)
        .env("TMPDIR", scratch.path())
        .env("TEMP", scratch.path())
        .env("TMP", scratch.path())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(fs::File::create(&log).map_err(|e| e.to_string())?)
        .spawn()
        .map_err(|e| format!("Couldn’t start yt-dlp. {e}"))?;
    let stdout = child.stdout.take().unwrap();
    let reader = thread::spawn(move || read(stdout));
    let status = loop {
        if cancelled.load(Ordering::Relaxed) {
            crate::platform::stop(&mut child);
            let _ = reader.join();
            return Err("Download cancelled.".into());
        }
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break status;
        }
        thread::sleep(Duration::from_millis(100));
    };
    let response = reader
        .join()
        .map_err(|_| "Unable to read the downloader response.")?;
    if !status.success() {
        return Err(explain(&fs::read_to_string(log).unwrap_or_default()));
    }
    Ok(response)
}

#[cfg(test)]
mod tests;
