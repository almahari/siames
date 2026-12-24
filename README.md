# Siames

A Rust desktop app for saving YouTube videos and playlists as MP4 video or MP3 audio on Windows and macOS.

## Download

[Latest release](https://github.com/almahari/siames/releases/latest)

| Platform | File | Getting started |
| --- | --- | --- |
| Windows 10/11, 64-bit Intel or AMD | [Siames-Windows-x64.exe](https://github.com/almahari/siames/releases/latest/download/Siames-Windows-x64.exe) | Run the executable. If the window cannot open, check that the [WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/) is installed. |
| macOS, Apple silicon | [Siames-macOS-arm64.zip](https://github.com/almahari/siames/releases/latest/download/Siames-macOS-arm64.zip) | Unzip and open Siames.app. |

The Windows executable is unsigned. The Mac app is ad-hoc signed and has not been notarized. Your operating system may warn you about an unknown publisher. Each release includes SHA-256 checksums.

On the first download or playlist preview, the app fetches yt-dlp, FFmpeg, ffprobe and Deno from their upstream releases on GitHub. Allow a few minutes for setup and about 1 GB of free space. Siames verifies the [pinned checksums](src/tools.rs) and caches the tools under `%LOCALAPPDATA%\Siames\tools` on Windows or `~/Library/Application Support/Siames/tools` on macOS.

## Use the app

1. Paste a YouTube link with **Paste**, **Ctrl+V** or **Command+V**. Standard watch links, Shorts and youtu.be links work.
2. Choose **Video (MP4)** or **Audio (MP3)**. Use **Change** to save somewhere other than Downloads.
3. Click **Download**. When the file is ready, click **Show in Explorer** or **Show in Finder**.

Video and audio streams can download separately. The percentage shows progress for the current stream. **Cancel** stops the job and removes its temporary files. If a file already exists, Siames adds a number to the new filename. **History** lists files saved in the current session.

Use links to content you're authorized to save.

## Download a playlist

Paste a YouTube playlist link and choose MP4 or MP3. For a watch link with a playlist ID, use the menu beside **YouTube link** to switch from **This video only** to **Entire playlist**.

Click **Review playlist** to load titles and durations. Clear **Select all** to pick individual videos. The download button shows how many files will be saved. Siames downloads them one at a time into the selected folder. Filenames start with each video's original playlist position. Unavailable entries are skipped.

If you cancel or YouTube blocks a request, completed files stay in place. Click **Review playlist** again to continue with the remaining selection. Editing the URL, signing out or quitting clears the selection.

## Optional YouTube sign-in

Downloads start as a guest. If YouTube requests verification, Siames shows an inline message. To sign in, click **Sign in** and **Continue to Google**. This opens a separate private window. Complete any verification Google requests. Siames checks for a YouTube session once a second. Once signed in, the window closes and **Sign out** appears. Start the download again when ready.

If the window stalls after phone verification, click **Retry sign-in** in the main Siames window. This reopens YouTube in the same private window. **Cancel** or the window close button ends the attempt. After five minutes without a session, Siames closes the window and shows a timeout message.

Siames doesn't read other browsers' cookie stores. It holds the YouTube session in memory until sign-out or quit. While each signed-in request runs, yt-dlp reads a temporary cookie file in your user profile. The app removes that file when the request ends. If Google declines the sign-in, close the window to continue as a guest.

YouTube may restrict accounts used for downloads. A browser session cannot guarantee access when the network is rate-limited. See the [yt-dlp FAQ on HTTP 429](https://github.com/yt-dlp/yt-dlp/wiki/FAQ#http-error-429-too-many-requests-or-402-payment-required) and the [YouTube account warning](https://github.com/yt-dlp/yt-dlp/wiki/Extractors#exporting-youtube-cookies).

## Build from source

Install stable Rust and the platform build tools. Windows needs Visual Studio Build Tools with the C++ desktop workload, a Windows SDK and WebView2. Apple silicon Macs need Xcode Command Line Tools.

```sh
cargo run --release --locked --features managed-tools
```

For a release executable on 64-bit Windows, run `cargo build --release --locked --features managed-tools`. The output is `target\release\siames.exe`. On an Apple silicon Mac, run `./macos/build.sh --release-package` to produce `dist/release/Siames-macOS-arm64.zip`.

For development without automatic installation, place yt-dlp, FFmpeg, ffprobe and Deno or Node.js on PATH or in `.tools/` and use `cargo run --release --locked`. On macOS the local script `./macos/build.sh` can also bundle the four standalone tools from `.tools/` when using Node.js.

## Test

```sh
cargo fmt --check
cargo clippy --release --locked --all-features --all-targets -- -D warnings
node tests/ui.cjs
cargo test --release --locked --features managed-tools -- --include-ignored
```

The Node.js check exercises the interface and playlist queue. The media test downloads verified helper tools into a test cache on its first run, then uses a local silent clip to check MP4 and MP3 output with ffprobe. It does not contact YouTube. The build workflow also launches each release binary and checks that a delayed test session closes an offline sign-in window without a page reload.
