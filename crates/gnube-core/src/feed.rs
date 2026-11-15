//! Subscriptions use each channel's public RSS feed: quick, and no account.

use crate::model::VideoSummary;

pub const BASE: &str = "https://www.youtube.com/feeds/videos.xml";

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("Could not read the channel feed: {0}")]
pub struct Error(pub String);

/// The feed URL of a channel; `base` is [`BASE`] except in tests.
pub fn url(base: &str, channel_id: &str) -> String {
    format!("{base}?channel_id={channel_id}")
}

pub fn parse(xml: &str) -> Result<Vec<VideoSummary>, Error> {
    use quick_xml::events::Event;
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut videos = Vec::new();
    let mut entry: Option<VideoSummary> = None;
    // Names of the open elements, outermost first.
    let mut path: Vec<String> = Vec::new();
    loop {
        let event = reader.read_event().map_err(|e| Error(e.to_string()))?;
        match event {
            Event::Start(e) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                if name == "entry" {
                    entry = Some(VideoSummary::default());
                }
                path.push(name);
            }
            Event::Empty(e) => {
                let Some(video) = entry.as_mut() else { continue };
                let attr = |key: &[u8]| {
                    e.try_get_attribute(key)
                        .ok()
                        .flatten()
                        .and_then(|a| a.unescape_value().ok().map(|v| v.into_owned()))
                };
                match e.name().as_ref() {
                    b"media:thumbnail" => video.thumbnail = attr(b"url"),
                    b"media:statistics" => video.views = attr(b"views").and_then(|v| v.parse().ok()),
                    _ => {}
                }
            }
            Event::Text(t) => {
                let Some(video) = entry.as_mut() else { continue };
                let text = t.unescape().map_err(|e| Error(e.to_string()))?.into_owned();
                let parent = path.iter().rev().nth(1).map(String::as_str);
                match (parent, path.last().map(String::as_str)) {
                    (Some("entry"), Some("yt:videoId")) => video.id = text,
                    (Some("entry"), Some("yt:channelId")) => video.channel_id = Some(text),
                    (Some("entry"), Some("title")) => video.title = text,
                    (Some("entry"), Some("published")) => video.uploaded = unix_time(&text),
                    (Some("author"), Some("name")) => video.channel = text,
                    _ => {}
                }
            }
            Event::End(_) => {
                if path.pop().as_deref() == Some("entry")
                    && let Some(video) = entry.take()
                    && !video.id.is_empty()
                {
                    videos.push(video);
                }
            }
            Event::Eof => return Ok(videos),
            _ => {}
        }
    }
}

/// All feeds as one list, newest first, each video once, at most `limit`.
pub fn merge(feeds: Vec<Vec<VideoSummary>>, limit: usize) -> Vec<VideoSummary> {
    let mut seen = std::collections::HashSet::new();
    let mut all: Vec<VideoSummary> = feeds.into_iter().flatten().filter(|v| seen.insert(v.id.clone())).collect();
    all.sort_by_key(|v| std::cmp::Reverse(v.uploaded));
    all.truncate(limit);
    all
}

/// `2026-11-02T00:14:12+00:00` (as feeds write times) in seconds since 1970.
pub fn unix_time(text: &str) -> Option<i64> {
    let num = |range: std::ops::Range<usize>| -> Option<i64> {
        let part = text.get(range)?;
        if part.bytes().all(|b| b.is_ascii_digit()) { part.parse().ok() } else { None }
    };
    let (year, month, day) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (hour, minute, second) = (num(11..13)?, num(14..16)?, num(17..19)?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    // Fractions of a second do not matter; then Z or ±hh:mm.
    let zone = text[19..].trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    let offset = match zone.as_bytes().first() {
        Some(b'+' | b'-') => {
            let sign = if zone.starts_with('-') { -1 } else { 1 };
            let at = text.len() - zone.len();
            sign * (num(at + 1..at + 3)? * 3600 + num(at + 4..at + 6)? * 60)
        }
        _ => 0,
    };
    // Days since 1970 of a date (Howard Hinnant's days_from_civil).
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + hour * 3600 + minute * 60 + second - offset)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FEED: &str = include_str!("../fixtures/feed.xml");

    #[test]
    fn feed_url() {
        assert_eq!(
            url(BASE, "UCH9zoXlRn8iiaiSmuazAFZw"),
            "https://www.youtube.com/feeds/videos.xml?channel_id=UCH9zoXlRn8iiaiSmuazAFZw"
        );
    }

    #[test]
    fn entries_from_a_real_feed() {
        let videos = parse(FEED).unwrap();
        assert_eq!(videos.len(), 3);
        let v = &videos[0];
        assert_eq!(v.id, "22-2vkTWz-s");
        assert_eq!(v.title, "GNOME.Asia Summit 2026 - Day 2 - Track 1");
        assert_eq!(v.channel, "GNOME");
        assert_eq!(v.channel_id.as_deref(), Some("UCH9zoXlRn8iiaiSmuazAFZw"));
        // 2026-11-02T00:14:12+00:00
        assert_eq!(v.uploaded, Some(1_793_578_452));
        assert_eq!(v.thumbnail.as_deref(), Some("https://i3.ytimg.com/vi/22-2vkTWz-s/hqdefault.jpg"));
        assert_eq!(v.views, Some(1600));
        assert_eq!(v.duration, None);
    }

    #[test]
    fn entities_and_missing_parts() {
        let xml = r#"<feed xmlns:yt="y" xmlns:media="m"><entry>
            <yt:videoId>abcdefghijk</yt:videoId><title>Tom &amp; Jerry</title>
        </entry><entry><title>No id</title></entry></feed>"#;
        let videos = parse(xml).unwrap();
        assert_eq!(videos.len(), 1);
        assert_eq!(videos[0].title, "Tom & Jerry");
        assert_eq!(videos[0].views, None);
    }

    #[test]
    fn times() {
        assert_eq!(unix_time("1970-01-01T00:00:00+00:00"), Some(0));
        assert_eq!(unix_time("2000-02-29T12:00:00Z"), Some(951_825_600));
        assert_eq!(unix_time("2026-11-02T02:14:12+02:00"), Some(1_793_578_452));
        assert_eq!(unix_time("2026-11-01T19:14:12-05:00"), Some(1_793_578_452));
        assert_eq!(unix_time("2026-11-02T00:14:12.5+00:00"), Some(1_793_578_452));
        assert_eq!(unix_time("yesterday"), None);
        assert_eq!(unix_time("2026-13-02T00:14:12+00:00"), None);
        assert_eq!(unix_time("2026-11-02T00:14:12+0x:00"), None);
    }

    #[test]
    fn broken_feeds() {
        assert!(parse("<feed><entry><title>x</wrong></entry></feed>").is_err());
        assert_eq!(parse("").unwrap(), vec![]);
    }

    #[test]
    fn merged_newest_first() {
        let v = |id: &str, at: i64| VideoSummary { id: id.into(), uploaded: Some(at), ..Default::default() };
        let merged = merge(
            vec![
                vec![v("a", 2_000), v("b", 1_000)],
                vec![v("c", 3_000), v("a", 2_000)],
                vec![VideoSummary { id: "d".into(), ..Default::default() }],
            ],
            3,
        );
        let ids: Vec<_> = merged.iter().map(|v| v.id.as_str()).collect();
        assert_eq!(ids, ["c", "a", "b"]);
    }
}
