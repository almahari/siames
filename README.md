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

1. Paste a video link or a batch of links separated by spaces or line breaks. **Shift+Enter** inserts a line break. **Enter** submits the form.
2. Choose **Video (MP4)** or **Audio (MP3)**. For video, select **Best available**, **4K (2160p)**, **1440p**, **1080p**, **720p** or **360p**. Siames selects the highest compatible video up to the chosen height. A stream that only exists above that limit requires a higher setting.
3. Choose the destination with **Change**, then click **Download** or **Add to queue**. When a file is ready, click **Show in Explorer** or **Show in Finder**.

Use links to content you're authorized to save.

## Manage downloads

Two jobs can run at once. Each keeps the format, quality and folder chosen when it was added. You can paste more links or review another playlist while downloads run. Each row shows the current stream's percentage, bytes transferred, total size, speed and estimated time remaining when available. A ≈ marks an estimated total. Video and audio streams can download separately before merging.

- **Pause queue** lets active jobs finish and holds the remaining jobs until **Resume queue**.
- **Cancel** stops one item and removes temporary files. **Cancel all** clears the queue and stops active jobs.
- **Retry** reuses a failed item's settings. If YouTube requests verification or rate-limits requests, the queue pauses automatically. Retry the failed items and resume the queue when ready.
- **History** lists files saved in this session. Existing files are preserved by numbering new copies. Quitting clears the queue.

## Download a playlist

Paste one playlist at a time and choose MP4 or MP3. For a watch link with a playlist ID, use the menu beside **YouTube links** to switch from **This video only** to **Entire playlist**.

Click **Review playlist** to load titles and durations. Clear **Select all** to pick individual videos. Selected videos join the same queue as single links. Filenames start with each video's original playlist position. Unavailable entries are skipped. Completed files stay in place if you cancel. Editing the URL, signing out or quitting clears the current playlist selection.

## Update Siames

Starting with v0.2.0, packaged releases check the [latest stable GitHub release](https://github.com/almahari/siames/releases/latest) at launch. Install v0.2.0 manually if you have an older version.

Open **App updates** beside **History** to check again, install an available update or turn on **Automatically install future updates**. Automatic installation is off by default. Siames waits until the download queue, playlist preview and sign-in are idle before it starts installing. Reopen Siames to use the updated version.

The updater requests release metadata from GitHub and downloads the matching platform asset over HTTPS. It checks the file size and SHA-256 digest against GitHub's release metadata. This relies on the GitHub repository and release account. It does not provide a separate publisher signature. The app folder must be writable. macOS updates require the packaged app bundle. Builds without the `managed-tools` feature omit the updater.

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

The Node.js check covers queue controls, sign-in and updates. Rust tests cover scheduling, transfer data, quality limits and update verification. The media test downloads verified helper tools into a test cache on its first run, then uses a local silent clip to check concurrent MP4 and MP3 output with ffprobe. It does not contact YouTube. The build workflow also launches each release binary and checks that a delayed test session closes an offline sign-in window without a page reload.
