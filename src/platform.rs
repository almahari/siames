// Platform-specific file and process handling for the desktop app.
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::{
    io,
    path::Path,
    process::{Child, Command},
};
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x08000000;

#[cfg(windows)]
pub fn system(name: &str) -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()))
        .join("System32")
        .join(name)
}

pub fn prepare(command: &mut Command) {
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    #[cfg(windows)]
    command.creation_flags(CREATE_NO_WINDOW);
}

pub fn stop(child: &mut Child) {
    #[cfg(target_os = "macos")]
    // SAFETY: the unreaped child leads its own group, including FFmpeg.
    unsafe {
        libc::kill(-(child.id() as i32), libc::SIGKILL);
    }
    #[cfg(windows)]
    {
        // End descendants too, otherwise FFmpeg may keep the output file open.
        let _ = Command::new(system("taskkill.exe"))
            .args(["/T", "/F", "/PID", &child.id().to_string()])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(target_os = "macos")]
pub fn reveal(path: &Path) -> bool {
    Command::new("/usr/bin/open")
        .arg("-R")
        .arg(path)
        .status()
        .is_ok_and(|s| s.success())
}

#[cfg(windows)]
pub fn reveal(path: &Path) -> bool {
    let mut arg = std::ffi::OsString::from("/select,");
    arg.push(path);
    Command::new("explorer.exe").arg(arg).spawn().is_ok()
}

// Source and destination are on the same volume. Never replace an existing file.
#[cfg(target_os = "macos")]
pub fn move_new(source: &Path, target: &Path) -> io::Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let from = CString::new(source.as_os_str().as_bytes())?;
    let to = CString::new(target.as_os_str().as_bytes())?;
    // SAFETY: both pointers refer to live NUL-terminated paths.
    if unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(windows)]
pub fn move_new(source: &Path, target: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::MoveFileW;
    let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    let (from, to) = (wide(source), wide(target));
    // SAFETY: both buffers are live and NUL-terminated, with paths from the filesystem.
    if unsafe { MoveFileW(from.as_ptr(), to.as_ptr()) } != 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(windows)]
pub fn web_context(profile: &str) -> wry::WebContext {
    wry::WebContext::new(dirs::data_local_dir().map(|dir| dir.join("Siames").join(profile)))
}
