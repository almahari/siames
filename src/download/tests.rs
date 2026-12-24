use super::*;
use serde_json::json;

#[test]
fn canonicalizes_single_video_links() {
    let expected = "https://www.youtube.com/watch?v=a_B-c012345";
    for link in [
        " https://youtu.be/a_B-c012345?si=abc ",
        "youtube.com/watch?list=playlist&v=a_B-c012345&t=123",
        "https://m.youtube.com/shorts/a_B-c012345",
        "https://www.youtube-nocookie.com/embed/a_B-c012345",
        "http://youtube.com/live/a_B-c012345/",
        "https://music.youtube.com/watch?v=a_B-c012345",
    ] {
        assert_eq!(video_url(link).unwrap(), expected);
    }
}

#[test]
fn rejects_foreign_urls_and_invalid_ids() {
    for link in [
        "",
        "file:///etc/passwd",
        "https://www.youtube.com.invalid/watch?v=a_B-c012345",
        "https://youtube.com@localhost/watch?v=a_B-c012345",
        "https://youtu.be/a_B-c012345/other",
        "youtube.com/playlist?list=a_B-c012345",
        "youtube.com/watch?v=a_B-c01234!",
        "youtu.be/short",
        "--exec echo",
    ] {
        assert!(video_url(link).is_err(), "{link}");
    }
}

#[test]
fn does_not_replace_existing_media() {
    let dir = tempfile::tempdir().unwrap();
    let stage = tempfile::tempdir_in(dir.path()).unwrap();
    let file = stage.path().join("clip.mp4");
    let original = dir.path().join("clip.mp4");
    fs::write(&file, b"new").unwrap();
    fs::write(&original, b"original").unwrap();
    let saved = publish(&file, dir.path(), "mp4").unwrap();
    assert_eq!(saved.file_name().unwrap(), "clip (2).mp4");
    assert_eq!(fs::read(original).unwrap(), b"original");
    assert_eq!(fs::read(saved).unwrap(), b"new");
}

#[test]
fn cancels_process_group_and_cleans_up() {
    let dir = tempfile::tempdir().unwrap();
    #[cfg(windows)]
    let mut cmd = Command::new("powershell.exe");
    #[cfg(windows)]
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        "Write-Output 'progress:avc1:42%'; Start-Sleep -Seconds 30",
    ]);
    #[cfg(unix)]
    let mut cmd = Command::new("/bin/sh");
    #[cfg(unix)]
    cmd.args(["-c", "touch partial.mp4; echo progress:avc1:42%; sleep 30"]);
    let cancel = std::sync::Arc::new(AtomicBool::new(false));
    let signal = cancel.clone();
    let start = std::time::Instant::now();
    let result = execute(cmd, Format::Video, dir.path(), &cancel, move |value| {
        if value == Progress::Video(42.) {
            signal.store(true, Ordering::Relaxed);
        }
    });
    assert!(start.elapsed() < Duration::from_secs(5));
    assert_eq!(result.unwrap_err().error, "Download cancelled.");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn explains_youtube_limits() {
    assert!(
        explain("WARNING: HTTP Error 429\nERROR: unavailable")
            .error
            .contains("limiting requests")
    );
    assert!(explain("ERROR: Private video").error.contains("sign-in"));
}

#[test]
#[ignore = "requires yt-dlp, FFmpeg and ffprobe"]
fn saves_mp4_and_mp3_with_real_tools() {
    let dir = tempfile::tempdir().unwrap();
    #[cfg(feature = "managed-tools")]
    crate::tools::ensure(&AtomicBool::new(false), |_| {}).unwrap();
    let folder = dir.path().join("Saved files");
    fs::create_dir(&folder).unwrap();
    let video = dir.path().join("source.mp4");
    let audio = dir.path().join("source.m4a");
    let result = Command::new("ffmpeg")
        .env("PATH", tool_path())
        .args([
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=size=160x90:duration=1",
            "-f",
            "lavfi",
            "-i",
            "anullsrc=d=1",
            "-map",
            "0:v",
            "-c:v",
            "libx264",
        ])
        .arg(&video)
        .args(["-map", "1:a", "-c:a", "aac"])
        .arg(&audio)
        .status()
        .unwrap();
    assert!(result.success());

    // Use yt-dlp's own metadata loader to exercise both stream selection and
    // post-processing without allowing file URLs in the application.
    let info = json!({
        "title":"Offline test", "id":"a_B-c012345", "extractor":"youtube",
        "extractor_key":"Youtube", "webpage_url":"https://www.youtube.com/watch?v=a_B-c012345",
        "formats":[
            {"format_id":"140", "url":Url::from_file_path(audio).unwrap().as_str(),
             "ext":"m4a", "vcodec":"none", "acodec":"mp4a.40.2"},
            {"format_id":"137", "url":Url::from_file_path(video).unwrap().as_str(),
             "ext":"mp4", "vcodec":"avc1.640028", "acodec":"none"}
        ]
    });
    let metadata = dir.path().join("fixture.info.json");
    fs::write(&metadata, info.to_string()).unwrap();
    for format in [Format::Video, Format::Audio] {
        let (mut cmd, _file) = command(None).unwrap();
        cmd.args(["--enable-file-urls", "--load-info-json"])
            .arg(&metadata);
        configure(
            &mut cmd,
            format,
            "https://www.youtube.com/watch?v=a_B-c012345",
            Some(3),
        );
        let (sender, receiver) = std::sync::mpsc::channel();
        let file = execute(cmd, format, &folder, &AtomicBool::new(false), move |p| {
            sender.send(p).unwrap()
        })
        .unwrap();
        assert_eq!(file.extension().unwrap(), format.extension());
        assert!(
            file.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("003 - ")
        );
        let updates = receiver.into_iter().collect::<Vec<_>>();
        assert!(updates.contains(&Progress::Audio(100.)), "{updates:?}");
        if matches!(format, Format::Video) {
            assert!(updates.contains(&Progress::Video(100.)), "{updates:?}");
        }
        assert!(updates.contains(&Progress::Processing), "{updates:?}");
        let probe = Command::new("ffprobe")
            .env("PATH", tool_path())
            .args([
                "-v",
                "error",
                "-show_entries",
                "stream=codec_name",
                "-of",
                "csv=p=0",
            ])
            .arg(file)
            .output()
            .unwrap();
        assert!(probe.status.success());
        let codecs = String::from_utf8(probe.stdout).unwrap();
        match format {
            Format::Video => assert!(
                codecs.contains("h264") && codecs.contains("aac"),
                "{codecs}"
            ),
            Format::Audio => assert_eq!(codecs.trim(), "mp3"),
        }
    }
    assert_eq!(fs::read_dir(folder).unwrap().count(), 2);
}

#[test]
fn public_video_verification_is_not_a_privacy_error() {
    let stderr = "WARNING: [youtube] a_B-c012345: Unable to download webpage: HTTP Error 429: Too Many Requests\nERROR: [youtube] a_B-c012345: Sign in to confirm you’re not a bot";
    let message = explain(stderr);
    assert!(message.verification);
    assert!(
        message.error.contains("429") && message.error.contains("verification"),
        "{message:?}"
    );
    assert!(!message.error.contains("with a public video"));
    assert_ne!(message, explain("ERROR: HTTP Error 429: Too Many Requests"));
    assert_ne!(message, explain("ERROR: Private video"));
}

#[test]
fn an_id_containing_429_is_not_a_rate_limit() {
    let message = explain("ERROR: [youtube] abc429defgh: Requested format is not available");
    assert!(message.error.contains("compatible stream"), "{message:?}");
}

#[test]
fn playlist_links_are_canonical_and_separate_from_video_links() {
    let expected = "https://www.youtube.com/playlist?list=PL_1-3abcdef";
    for link in [
        "youtube.com/playlist?list=PL_1-3abcdef&si=test",
        "https://youtu.be/a_B-c012345?list=PL_1-3abcdef",
        "https://www.youtube.com/watch?v=a_B-c012345&list=PL_1-3abcdef&index=42",
    ] {
        assert_eq!(playlist_url(link).unwrap(), expected);
    }
    for link in [
        "https://other.example/playlist?list=PL1234",
        "youtube.com/playlist?list=bad%26test",
        "youtube.com/playlist?list=",
    ] {
        assert!(playlist_url(link).is_err());
    }
    assert!(video_url(expected).is_err());
}

#[test]
fn no_browser_import_and_numbered_playlist_files() {
    let url = video_url("youtu.be/a_B-c012345").unwrap();
    let mut cmd = Command::new("yt-dlp");
    configure(&mut cmd, Format::Audio, &url, Some(7));
    let args: Vec<_> = cmd.get_args().map(|a| a.to_str().unwrap()).collect();
    assert!(!args.contains(&"--cookies-from-browser"));
    assert!(args.iter().any(|a| a.starts_with("007 - ")));
    assert!(args.contains(&"--no-playlist"));
}
