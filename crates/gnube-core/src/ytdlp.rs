//! yt-dlp command lines for looking things up, and reading its JSON.

use serde::Deserialize;

use crate::formats::Format;
use crate::model::{Channel, VideoInfo, VideoSummary};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct Error(pub String);

pub fn search_args(query: &str, count: u32) -> Vec<String> {
    let search = format!("ytsearch{count}:{query}");
    strings(&[
        "--dump-single-json",
        "--flat-playlist",
        "--extractor-args",
        "youtubetab:approximate_date",
        "--no-warnings",
        &search,
    ])
}

pub fn info_args(url: &str) -> Vec<String> {
    strings(&["--dump-single-json", "--no-playlist", "--no-warnings", url])
}

/// Only the channel itself, none of its videos.
pub fn channel_args(url: &str) -> Vec<String> {
    strings(&["--dump-single-json", "--flat-playlist", "--playlist-items", "0", "--no-warnings", url])
}

pub fn parse_search(json: &str) -> Result<Vec<VideoSummary>, Error> {
    let list: RawList = from_json(json)?;
    Ok(list
        .entries
        .unwrap_or_default()
        .into_iter()
        .filter(|e| e.ie_key.as_deref().is_none_or(|k| k == "Youtube") && e.id.len() == 11)
        .map(RawVideo::into_summary)
        .collect())
}

pub fn parse_info(json: &str) -> Result<VideoInfo, Error> {
    let mut raw: RawVideo = from_json(json)?;
    let formats = raw.formats.take().unwrap_or_default();
    Ok(VideoInfo {
        description: raw.description.take().unwrap_or_default(),
        is_live: raw.is_live.unwrap_or(false),
        formats: formats.into_iter().filter_map(RawFormat::into_format).collect(),
        summary: raw.into_summary(),
    })
}

pub fn parse_channel(json: &str) -> Result<Channel, Error> {
    let raw: RawChannel = from_json(json)?;
    match raw.channel_id {
        Some(id) if id.starts_with("UC") => {
            let avatar = avatar(raw.thumbnails.unwrap_or_default());
            Ok(Channel { id, name: raw.channel.or(raw.uploader).or(raw.title).unwrap_or_default(), avatar })
        }
        _ => Err(Error("This is not a YouTube channel".into())),
    }
}

/// Whether yt-dlp failed because the video may not be watched in this
/// country (the uploader chose so, or for copyright).
pub fn blocked_in_country(message: &str) -> bool {
    message.contains("in your country")
}

/// What to tell the user when yt-dlp fails, from its output.
pub fn error_message(output: &str) -> String {
    let lines: Vec<&str> = output.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    if let Some(error) = lines.iter().rev().find_map(|l| l.strip_prefix("ERROR: ")) {
        // "[youtube] <id>: <message>"
        if error.starts_with('[')
            && let Some((_, rest)) = error.split_once("] ")
        {
            return rest.split_once(": ").map_or(rest, |(_, m)| m).to_string();
        }
        return error.to_string();
    }
    lines.last().map_or("yt-dlp failed".into(), |l| l.to_string())
}

fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|s| s.to_string()).collect()
}

fn from_json<'a, T: Deserialize<'a>>(json: &'a str) -> Result<T, Error> {
    serde_json::from_str(json).map_err(|e| Error(format!("Unexpected answer from yt-dlp: {e}")))
}

#[derive(Deserialize)]
struct RawList {
    entries: Option<Vec<RawVideo>>,
}

#[derive(Deserialize)]
struct RawChannel {
    channel_id: Option<String>,
    channel: Option<String>,
    uploader: Option<String>,
    title: Option<String>,
    thumbnails: Option<Vec<RawThumbnail>>,
}

/// The largest square picture of a channel (the others are banners), asked
/// for at 176 pixels when its URL says the size ("=s900-…").
fn avatar(thumbnails: Vec<RawThumbnail>) -> Option<String> {
    let logo = thumbnails.into_iter().filter(|t| t.width.is_some() && t.width == t.height).max_by_key(|t| t.width)?;
    let url = logo.url;
    let Some((base, size)) = url.rsplit_once("=s") else { return Some(url) };
    match size.split_once('-') {
        Some((n, rest)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => {
            Some(format!("{base}=s{AVATAR_SIZE}-{rest}"))
        }
        _ => Some(url),
    }
}

const AVATAR_SIZE: u32 = 176;

#[derive(Deserialize)]
struct RawThumbnail {
    url: String,
    width: Option<u32>,
    height: Option<u32>,
}

#[derive(Deserialize)]
struct RawVideo {
    id: String,
    title: Option<String>,
    channel: Option<String>,
    uploader: Option<String>,
    channel_id: Option<String>,
    duration: Option<f64>,
    view_count: Option<u64>,
    timestamp: Option<f64>,
    thumbnail: Option<String>,
    thumbnails: Option<Vec<RawThumbnail>>,
    ie_key: Option<String>,
    description: Option<String>,
    is_live: Option<bool>,
    formats: Option<Vec<RawFormat>>,
}

impl RawVideo {
    fn into_summary(self) -> VideoSummary {
        // The smallest picture that still looks good in a card.
        let thumbnails = self.thumbnails.unwrap_or_default();
        let card = thumbnails
            .iter()
            .filter(|t| t.width.unwrap_or(0) >= 320)
            .min_by_key(|t| t.width)
            .or(thumbnails.last())
            .map(|t| t.url.clone());
        VideoSummary {
            id: self.id,
            title: self.title.unwrap_or_default(),
            channel: self.channel.or(self.uploader).unwrap_or_default(),
            channel_id: self.channel_id,
            duration: self.duration.map(|d| d.round() as u64),
            thumbnail: card.or(self.thumbnail),
            views: self.view_count,
            uploaded: self.timestamp.map(|t| t as i64),
        }
    }
}

#[derive(Deserialize)]
struct RawFormat {
    format_id: String,
    ext: String,
    vcodec: Option<String>,
    acodec: Option<String>,
    height: Option<u32>,
    fps: Option<f64>,
    tbr: Option<f64>,
    filesize: Option<u64>,
    filesize_approx: Option<f64>,
    /// yt-dlp gives the original audio track of a dubbed video 10.
    language_preference: Option<i64>,
    url: Option<String>,
    protocol: Option<String>,
}

impl RawFormat {
    fn into_format(self) -> Option<Format> {
        let protocol = self.protocol.unwrap_or_default();
        if protocol == "mhtml" {
            return None;
        }
        let codec = |c: Option<String>| c.filter(|c| c != "none");
        Some(Format {
            id: self.format_id,
            ext: self.ext,
            vcodec: codec(self.vcodec),
            acodec: codec(self.acodec),
            height: self.height,
            fps: self.fps,
            tbr: self.tbr,
            filesize: self.filesize.or(self.filesize_approx.map(|s| s as u64)),
            url: self.url?,
            protocol,
            original_language: self.language_preference.is_some_and(|p| p >= 10),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEARCH: &str = include_str!("../fixtures/search.json");
    const INFO: &str = include_str!("../fixtures/info.json");
    const CHANNEL: &str = include_str!("../fixtures/channel.json");
    const DUBBED: &str = include_str!("../fixtures/dubbed.json");

    #[test]
    fn dubbed_videos_play_in_their_original_language() {
        let info = parse_info(DUBBED).unwrap();
        let original = info.formats.iter().find(|f| f.id == "251-23").unwrap();
        assert!(original.original_language);
        let dub = info.formats.iter().find(|f| f.id == "251-1").unwrap();
        assert!(!dub.original_language);
        // The Russian dub has the higher bitrate; the original still wins.
        let play = crate::formats::playback(&info.formats, 1080).unwrap();
        assert_eq!(
            play,
            crate::formats::Playback::Split {
                video: "https://media.example/videoplayback/248".into(),
                audio: "https://media.example/videoplayback/251-23".into(),
                height: 1080
            }
        );
    }

    #[test]
    fn videos_blocked_in_this_country() {
        // As error_message() leaves YouTube's reasons.
        assert!(blocked_in_country("The uploader has not made this video available in your country"));
        assert!(blocked_in_country(
            "Video unavailable. This video contains content from SME, who has blocked it in your country on copyright grounds"
        ));
        assert!(blocked_in_country("This video is not available in your country."));
        assert!(!blocked_in_country("This video is unavailable"));
        assert!(!blocked_in_country("Sign in to confirm your age"));
    }

    #[test]
    fn command_lines() {
        assert_eq!(
            search_args("me at the zoo", 30),
            [
                "--dump-single-json",
                "--flat-playlist",
                // Turns "3 weeks ago" into a date; search results have no other.
                "--extractor-args",
                "youtubetab:approximate_date",
                "--no-warnings",
                "ytsearch30:me at the zoo"
            ]
        );
        assert_eq!(
            info_args("https://youtu.be/x"),
            ["--dump-single-json", "--no-playlist", "--no-warnings", "https://youtu.be/x"]
        );
        assert_eq!(
            channel_args("https://www.youtube.com/@GNOMEDesktop"),
            [
                "--dump-single-json",
                "--flat-playlist",
                "--playlist-items",
                "0",
                "--no-warnings",
                "https://www.youtube.com/@GNOMEDesktop"
            ]
        );
    }

    #[test]
    fn search_results_from_real_output() {
        let results = parse_search(SEARCH).unwrap();
        assert_eq!(results.len(), 3);
        let zoo = &results[0];
        assert_eq!(zoo.id, "jNQXAC9IVRw");
        assert_eq!(zoo.title, "Me at the zoo");
        assert_eq!(zoo.channel, "jawed");
        assert_eq!(zoo.channel_id.as_deref(), Some("UC4QobU6STFB0P71PMvOGN5A"));
        assert_eq!(zoo.duration, Some(19));
        assert!(zoo.views.unwrap() > 400_000_000);
        assert!(zoo.thumbnail.as_deref().unwrap().starts_with("https://i.ytimg.com/vi/jNQXAC9IVRw/"));
        assert_eq!(zoo.uploaded, Some(1131148800));
        assert_eq!(results[1].uploaded, None);
    }

    #[test]
    fn search_skips_channels_and_playlists() {
        let json = r#"{"entries": [
            {"id": "UCabc", "ie_key": "YoutubeTab", "title": "A channel"},
            {"id": "abcdefghijk", "title": "A video", "duration": 61.5, "thumbnails": []},
            {"id": "PLxyz", "title": "A playlist", "ie_key": "YoutubeTab"}
        ]}"#;
        let results = parse_search(json).unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].duration, Some(62));
        assert_eq!(results[0].channel, "");
        assert_eq!(results[0].thumbnail, None);
        assert_eq!(results[0].uploaded, None);
        assert_eq!(parse_search(r#"{"title": "nothing"}"#).unwrap(), vec![]);
    }

    #[test]
    fn video_info_from_real_output() {
        let info = parse_info(INFO).unwrap();
        assert_eq!(info.summary.id, "jNQXAC9IVRw");
        assert_eq!(info.summary.title, "Me at the zoo");
        assert_eq!(info.summary.channel, "jawed");
        assert_eq!(info.summary.duration, Some(19));
        assert!(info.summary.thumbnail.is_some());
        assert_eq!(info.summary.uploaded, Some(1114313512));
        assert!(info.description.starts_with("Microplastics"));
        assert!(!info.is_live);

        let f18 = info.formats.iter().find(|f| f.id == "18").unwrap();
        assert_eq!(f18.vcodec.as_deref(), Some("avc1.42001E"));
        assert_eq!(f18.acodec.as_deref(), Some("mp4a.40.2"));
        assert_eq!(f18.height, Some(240));
        // Only an estimate is known for this one.
        assert_eq!(f18.filesize, Some(635110));
        let opus = info.formats.iter().find(|f| f.id == "251").unwrap();
        assert_eq!(opus.vcodec, None);
        assert_eq!(opus.height, None);
        assert_eq!(opus.protocol, "https");

        let play = crate::formats::playback(&info.formats, 1080).unwrap();
        assert_eq!(
            play,
            crate::formats::Playback::Split {
                video: "https://media.example/videoplayback/242".into(),
                audio: "https://media.example/videoplayback/251".into(),
                height: 240
            }
        );
    }

    #[test]
    fn storyboards_are_not_streams() {
        let json = r#"{"id": "abcdefghijk", "title": "t", "formats": [
            {"format_id": "sb0", "ext": "mhtml", "vcodec": "none", "acodec": "none", "protocol": "mhtml", "url": "u"},
            {"format_id": "251", "ext": "webm", "vcodec": "none", "acodec": "opus", "protocol": "https", "url": "u"}
        ]}"#;
        let ids: Vec<_> = parse_info(json).unwrap().formats.into_iter().map(|f| f.id).collect();
        assert_eq!(ids, ["251"]);
    }

    #[test]
    fn live_streams_are_flagged() {
        let info = parse_info(r#"{"id": "abcdefghijk", "title": "Live", "is_live": true}"#).unwrap();
        assert!(info.is_live);
        assert!(info.formats.is_empty());
    }

    #[test]
    fn channel_from_real_output() {
        let c = parse_channel(CHANNEL).unwrap();
        assert_eq!(c.id, "UCH9zoXlRn8iiaiSmuazAFZw");
        assert_eq!(c.name, "GNOME");
        // The square logo, at the size Gnube shows it, not the banner.
        assert_eq!(
            c.avatar.as_deref(),
            Some(
                "https://yt3.googleusercontent.com/uI3VE4PVqvCy0xnWLqMJnEzyBUm3T8VHOCp4ee-1RxdHqKXCdUE_qXYQnpf9AfuEoIPactVyDhM=s176-c-k-c0x00ffffff-no-rj"
            )
        );
        let plain = parse_channel(
            r#"{"channel_id": "UC1", "title": "x", "thumbnails": [
                {"url": "https://a/banner", "width": 1060, "height": 175},
                {"url": "https://a/logo", "width": 88, "height": 88}]}"#,
        )
        .unwrap();
        assert_eq!(plain.avatar.as_deref(), Some("https://a/logo"));
        let none = parse_channel(r#"{"channel_id": "UC1", "title": "x", "thumbnails": [{"url": "https://a/s0"}]}"#);
        assert_eq!(none.unwrap().avatar, None);
        let no_id = parse_channel(r#"{"id": "@x", "title": "x"}"#);
        assert_eq!(no_id, Err(Error("This is not a YouTube channel".into())));
    }

    #[test]
    fn broken_json_is_an_error() {
        assert!(parse_search("not json").unwrap_err().0.starts_with("Unexpected answer from yt-dlp"));
        assert!(parse_info("[]").is_err());
        assert!(parse_channel("").is_err());
    }

    #[test]
    fn error_messages_are_readable() {
        assert_eq!(
            error_message("ERROR: [youtube] xxxxxxxxxxx: This video is unavailable\n"),
            "This video is unavailable"
        );
        assert_eq!(
            error_message("WARNING: something\nERROR: Unable to download webpage: timed out\n"),
            "Unable to download webpage: timed out"
        );
        assert_eq!(error_message("Traceback\n  boom\n\n"), "boom");
        assert_eq!(error_message(""), "yt-dlp failed");
    }
}
