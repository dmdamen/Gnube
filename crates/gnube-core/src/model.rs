//! The things Gnube shows: videos, channels and the streams behind a video.

use crate::formats::Format;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct VideoSummary {
    pub id: String,
    pub title: String,
    pub channel: String,
    pub channel_id: Option<String>,
    /// Length in seconds; `None` for live streams and when YouTube hides it.
    pub duration: Option<u64>,
    pub thumbnail: Option<String>,
    pub views: Option<u64>,
    /// When it was published, in seconds since 1970. Only approximate for
    /// search results ("3 weeks ago").
    pub uploaded: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct VideoInfo {
    pub summary: VideoSummary,
    pub description: String,
    pub formats: Vec<Format>,
    pub is_live: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Channel {
    /// `UC…` id, which the RSS feed needs.
    pub id: String,
    pub name: String,
    /// The channel's square logo.
    pub avatar: Option<String>,
}

impl Channel {
    pub fn url(&self) -> String {
        format!("https://www.youtube.com/channel/{}", self.id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_url_uses_the_id() {
        let c = Channel { id: "UC123".into(), name: "GNOME".into(), avatar: None };
        assert_eq!(c.url(), "https://www.youtube.com/channel/UC123");
    }
}
