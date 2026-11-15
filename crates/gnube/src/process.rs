//! Running yt-dlp (or anything else) without blocking the window.

use std::ffi::OsStr;

use gtk::gio::prelude::*;
use gtk::{gio, glib};

fn spawn(argv: &[String], flags: gio::SubprocessFlags) -> Result<gio::Subprocess, String> {
    let args: Vec<&OsStr> = argv.iter().map(OsStr::new).collect();
    gio::Subprocess::newv(&args, flags).map_err(|e| format!("Could not start {}: {e}", argv[0]))
}

/// Runs a program to the end. Returns its output, or on failure the
/// message yt-dlp printed.
pub async fn output(argv: Vec<String>) -> Result<String, String> {
    let process = spawn(&argv, gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_PIPE)?;
    let (out, err) = process.communicate_utf8_future(None).await.map_err(|e| e.to_string())?;
    if process.is_successful() {
        Ok(out.map(String::from).unwrap_or_default())
    } else {
        Err(gnube_core::ytdlp::error_message(err.as_deref().unwrap_or("")))
    }
}

/// Starts a program and hands each line it prints (stdout and stderr) to
/// `on_line`, then whether it succeeded to `on_exit`.
pub fn spawn_lines(
    argv: &[String],
    on_line: impl Fn(&str) + 'static,
    on_exit: impl FnOnce(bool) + 'static,
) -> Result<gio::Subprocess, String> {
    let process = spawn(argv, gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_MERGE)?;
    let stream = gio::DataInputStream::new(&process.stdout_pipe().expect("stdout is piped"));
    let p = process.clone();
    glib::spawn_future_local(async move {
        while let Ok(Some(line)) = stream.read_line_utf8_future(glib::Priority::DEFAULT).await {
            on_line(&line);
        }
        let _ = p.wait_future().await;
        on_exit(p.is_successful());
    });
    Ok(process)
}
