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

#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq)]
pub enum Quality {
    #[default]
    #[serde(rename = "best")]
    Best,
    #[serde(rename = "360")]
    P360,
    #[serde(rename = "720")]
    P720,
    #[serde(rename = "1080")]
    P1080,
    #[serde(rename = "1440")]
    P1440,
    #[serde(rename = "2160")]
    P2160,
}

impl Quality {
    fn selector(self) -> String {
        let limit = match self {
            Self::Best => "",
            Self::P360 => "[height<=360]",
            Self::P720 => "[height<=720]",
            Self::P1080 => "[height<=1080]",
            Self::P1440 => "[height<=1440]",
            Self::P2160 => "[height<=2160]",
        };
        // Pick by resolution first, including VP9/AV1 for high-resolution streams.
        format!(
            "bv{limit}[vcodec~='^(avc|vp9|vp0|av01|h26|hev|hvc)']+ba[ext=m4a]/b[ext=mp4]{limit}/bv[ext=mp4]{limit}+ba"
        )
    }
}

#[derive(Debug, Clone, Copy, Deserialize)]
pub struct Options {
    pub format: Format,
    #[serde(default)]
    pub quality: Quality,
}

impl Format {
    fn extension(self) -> &'static str {
        match self {
            Self::Video => "mp4",
            Self::Audio => "mp3",
        }
    }
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Progress {
    Title(String),
    Video(Transfer),
    Audio(Transfer),
    Processing,
    #[cfg(feature = "managed-tools")]
    Setup(&'static str),
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Transfer {
    percent: Option<f64>,
    bytes: Option<u64>,
    total: Option<u64>,
    estimated: bool,
    speed: Option<f64>,
    eta: Option<u64>,
}

fn parse_progress(line: &str) -> Option<Progress> {
    if let Some(title) = line.strip_prefix("title:") {
        return serde_json::from_str(title).ok().map(Progress::Title);
    }
    if line.starts_with("processing:") {
        return Some(Progress::Processing);
    }
    let mut fields = line.strip_prefix("progress:")?.split('|');
    let codec = fields.next()?;
    let number = |s: &str| {
        s.trim()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && *v >= 0.)
    };
    let bytes = fields.next()?.trim().parse::<u64>().ok();
    let total = fields.next()?.trim().parse::<u64>().ok().filter(|v| *v > 0);
    let estimate = number(fields.next()?).filter(|v| *v > 0.).map(|n| n as u64);
    let speed = number(fields.next()?);
    let eta = number(fields.next()?).map(|n| n.ceil() as u64);
    let percent = number(fields.next()?.trim().trim_end_matches('%')).map(|n| n.min(100.));
    let transfer = Transfer {
        bytes,
        total: total.or(estimate),
        estimated: total.is_none() && estimate.is_some(),
        speed,
        eta,
        percent,
    };
    Some(if codec == "none" {
        Progress::Audio(transfer)
    } else {
        Progress::Video(transfer)
    })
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

fn configure(cmd: &mut Command, options: Options, url: &str, position: Option<usize>) {
    let prefix = position.map(|n| format!("{n:03} - ")).unwrap_or_default();
    cmd.args([
        "--no-playlist",
        "--no-simulate",
        "--newline",
        "--progress",
        "--progress-delta",
        "0.25",
        "--progress-template",
        "download:progress:%(info.vcodec)s|%(progress.downloaded_bytes)s|%(progress.total_bytes)s|%(progress.total_bytes_estimate)s|%(progress.speed)s|%(progress.eta)s|%(progress._percent_str)s",
        "--print",
        "before_dl:title:%(title)j",
        "--print",
        "post_process:processing:%(id)s",
        "--match-filters",
        "!is_live",
        "--output",
        &format!("{prefix}%(title).54s [%(id)s].%(ext)s"),
    ]);
    match options.format {
        Format::Video => cmd.args([
            "-f",
            &options.quality.selector(),
            "-S",
            "res,ext:mp4:m4a",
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
    options: Options,
    folder: &Path,
    position: Option<usize>,
    session: Option<&Session>,
    cancelled: &AtomicBool,
    progress: impl Fn(Progress) + Send + 'static,
) -> Result<PathBuf, Failure> {
    let (mut cmd, _file) = command(session)?;
    configure(&mut cmd, options, url, position);
    execute(cmd, options.format, folder, cancelled, progress)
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
            if let Some(update) = parse_progress(&line) {
                progress(update);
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
