//! yt-dlp command lines for downloading, and reading its progress lines.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioFormat {
    Mp3,
    M4a,
}

/// What to download.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Video with sound, no taller than `height`.
    Video {
        height: u32,
    },
    Audio(AudioFormat),
}

impl Kind {
    /// How many streams yt-dlp fetches (video and audio are separate).
    pub fn parts(self) -> u32 {
        match self {
            Kind::Video { .. } => 2,
            Kind::Audio(_) => 1,
        }
    }

    pub fn label(self) -> String {
        match self {
            Kind::Video { height } => format!("{height}p"),
            Kind::Audio(AudioFormat::Mp3) => "MP3".into(),
            Kind::Audio(AudioFormat::M4a) => "M4A".into(),
        }
    }
}

/// One line of yt-dlp output, understood.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Progress {
        downloaded: u64,
        total: Option<u64>,
        /// Bytes per second.
        speed: Option<f64>,
        /// Seconds left.
        eta: Option<u64>,
        /// This stream is complete.
        finished: bool,
    },
    /// Where the finished file ended up.
    File(PathBuf),
    Error(String),
}

const PROGRESS: &str = "GNUBE-PROGRESS ";
const FILE: &str = "GNUBE-FILE ";

pub fn args(url: &str, kind: Kind, dir: &Path) -> Vec<String> {
    let output = dir.join("%(title)s [%(id)s].%(ext)s");
    let mut args: Vec<String> = vec![
        "--newline".into(),
        "--progress".into(),
        "--no-warnings".into(),
        "--no-playlist".into(),
        "--progress-template".into(),
        format!("download:{PROGRESS}%(progress)j"),
        "--print".into(),
        format!("after_move:{FILE}%(filepath)s"),
        "-o".into(),
        output.to_string_lossy().into_owned(),
    ];
    let rest: Vec<String> = match kind {
        Kind::Video { height } => vec![
            "-f".into(),
            format!("bv*[height<={height}]+ba/b[height<={height}]"),
            "--merge-output-format".into(),
            "mp4/mkv".into(),
        ],
        Kind::Audio(format) => {
            let (select, codec) = match format {
                AudioFormat::Mp3 => ("ba", "mp3"),
                AudioFormat::M4a => ("ba[ext=m4a]/ba", "m4a"),
            };
            ["-f", select, "-x", "--audio-format", codec, "--audio-quality", "0"].map(String::from).to_vec()
        }
    };
    args.extend(rest);
    args.push(url.into());
    args
}

#[derive(serde::Deserialize)]
struct RawProgress {
    status: String,
    downloaded_bytes: Option<f64>,
    total_bytes: Option<f64>,
    total_bytes_estimate: Option<f64>,
    speed: Option<f64>,
    eta: Option<f64>,
}

pub fn parse_line(line: &str) -> Option<Event> {
    let line = line.trim_end();
    if let Some(json) = line.strip_prefix(PROGRESS) {
        let p: RawProgress = serde_json::from_str(json).ok()?;
        return Some(Event::Progress {
            downloaded: p.downloaded_bytes.unwrap_or(0.0) as u64,
            total: p.total_bytes.or(p.total_bytes_estimate).map(|t| t as u64),
            speed: p.speed,
            eta: p.eta.map(|e| e as u64),
            finished: p.status == "finished",
        });
    }
    if let Some(path) = line.strip_prefix(FILE) {
        return Some(Event::File(path.into()));
    }
    if line.starts_with("ERROR: ") {
        return Some(Event::Error(crate::ytdlp::error_message(line)));
    }
    None
}

/// Whether `file_name` is something an interrupted download of `video_id`
/// left behind (partial streams, unmerged parts), as opposed to a finished
/// file.
pub fn is_leftover(file_name: &str, video_id: &str) -> bool {
    let Some((_, rest)) = file_name.split_once(&format!("[{video_id}]")) else {
        return false;
    };
    // One stream of several: ".f242.webm", ".f251-drc.webm".
    let stream = rest.strip_prefix(".f").is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit()));
    stream
        || rest.starts_with(".temp.")
        || rest.ends_with(".part")
        || rest.ends_with(".ytdl")
        || rest.contains(".part-Frag")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leftovers_of_a_cancelled_download() {
        let id = "jNQXAC9IVRw";
        for name in [
            "Me at the zoo [jNQXAC9IVRw].f242.webm.part",
            "Me at the zoo [jNQXAC9IVRw].f242.webm",
            "Me at the zoo [jNQXAC9IVRw].f251-drc.webm",
            "Me at the zoo [jNQXAC9IVRw].webm.ytdl",
            "Me at the zoo [jNQXAC9IVRw].mp4.part-Frag3",
            "Me at the zoo [jNQXAC9IVRw].temp.mkv",
        ] {
            assert!(is_leftover(name, id), "{name}");
        }
        for name in [
            "Me at the zoo [jNQXAC9IVRw].mkv",
            "Me at the zoo [jNQXAC9IVRw].mp3",
            "Other [abcdefghijk].f242.webm.part",
            "Me at the zoo [jNQXAC9IVRw].final.mkv",
            "notes.txt",
        ] {
            assert!(!is_leftover(name, id), "{name}");
        }
    }

    #[test]
    fn kinds() {
        assert_eq!(Kind::Video { height: 1080 }.parts(), 2);
        assert_eq!(Kind::Audio(AudioFormat::Mp3).parts(), 1);
        assert_eq!(Kind::Video { height: 720 }.label(), "720p");
        assert_eq!(Kind::Audio(AudioFormat::Mp3).label(), "MP3");
        assert_eq!(Kind::Audio(AudioFormat::M4a).label(), "M4A");
    }

    fn common(rest: &[&str]) -> Vec<String> {
        let mut v: Vec<String> = [
            "--newline",
            "--progress",
            "--no-warnings",
            "--no-playlist",
            "--progress-template",
            "download:GNUBE-PROGRESS %(progress)j",
            "--print",
            "after_move:GNUBE-FILE %(filepath)s",
            "-o",
            "/home/me/Videos/Gnube/%(title)s [%(id)s].%(ext)s",
        ]
        .map(String::from)
        .to_vec();
        v.extend(rest.iter().map(|s| s.to_string()));
        v
    }

    #[test]
    fn video_download_command() {
        let dir = Path::new("/home/me/Videos/Gnube");
        assert_eq!(
            args("https://youtu.be/x", Kind::Video { height: 720 }, dir),
            common(&[
                "-f",
                "bv*[height<=720]+ba/b[height<=720]",
                "--merge-output-format",
                "mp4/mkv",
                "https://youtu.be/x"
            ])
        );
    }

    #[test]
    fn audio_download_commands() {
        let dir = Path::new("/home/me/Videos/Gnube");
        assert_eq!(
            args("u", Kind::Audio(AudioFormat::Mp3), dir),
            common(&["-f", "ba", "-x", "--audio-format", "mp3", "--audio-quality", "0", "u"])
        );
        assert_eq!(
            args("u", Kind::Audio(AudioFormat::M4a), dir),
            common(&["-f", "ba[ext=m4a]/ba", "-x", "--audio-format", "m4a", "--audio-quality", "0", "u"])
        );
    }

    #[test]
    fn progress_lines_from_real_output() {
        let line = r#"GNUBE-PROGRESS {"status": "downloading", "downloaded_bytes": 3072, "total_bytes": 223779, "tmpfilename": "x", "eta": 0, "speed": 2254181.57, "elapsed": 0.04, "ctx_id": null, "_percent": 1.37}"#;
        assert_eq!(
            parse_line(line),
            Some(Event::Progress {
                downloaded: 3072,
                total: Some(223779),
                speed: Some(2254181.57),
                eta: Some(0),
                finished: false
            })
        );
        let first = r#"GNUBE-PROGRESS {"status": "downloading", "downloaded_bytes": 1024, "total_bytes": null, "total_bytes_estimate": 5000.7, "eta": null, "speed": null}"#;
        assert_eq!(
            parse_line(first),
            Some(Event::Progress { downloaded: 1024, total: Some(5000), speed: None, eta: None, finished: false })
        );
        let done = r#"GNUBE-PROGRESS {"downloaded_bytes": 252182, "total_bytes": 252182, "status": "finished", "speed": 11347308.0}"#;
        assert!(matches!(parse_line(done), Some(Event::Progress { finished: true, .. })));
    }

    #[test]
    fn file_and_error_lines() {
        assert_eq!(
            parse_line("GNUBE-FILE /tmp/out/Me at the zoo [jNQXAC9IVRw].mkv\n"),
            Some(Event::File("/tmp/out/Me at the zoo [jNQXAC9IVRw].mkv".into()))
        );
        assert_eq!(
            parse_line("ERROR: [youtube] xxxxxxxxxxx: This video is unavailable"),
            Some(Event::Error("This video is unavailable".into()))
        );
        assert_eq!(parse_line("[Merger] Merging formats"), None);
        assert_eq!(parse_line("GNUBE-PROGRESS {broken"), None);
        assert_eq!(parse_line(""), None);
    }
}
