//! Turns what the user typed in the search bar into a search, a video or a
//! channel.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    /// Free text to search for.
    Search(String),
    /// A single video, by its 11-character id.
    Video(String),
    /// A channel page (`/@handle`, `/channel/UC…`, `/c/name`, `/user/name`).
    Channel(String),
    /// Nothing worth doing.
    Empty,
}

pub fn classify(text: &str) -> Input {
    let text = text.trim();
    if text.is_empty() {
        return Input::Empty;
    }
    if let Some(handle) = text.strip_prefix('@')
        && !handle.is_empty()
        && !handle.contains(char::is_whitespace)
    {
        return Input::Channel(format!("https://www.youtube.com/@{handle}"));
    }
    parse_url(text).unwrap_or_else(|| Input::Search(text.into()))
}

/// The canonical watch URL for a video id.
pub fn watch_url(id: &str) -> String {
    format!("https://www.youtube.com/watch?v={id}")
}

fn parse_url(text: &str) -> Option<Input> {
    let rest = text.strip_prefix("https://").or_else(|| text.strip_prefix("http://")).unwrap_or(text);
    let (host, path_and_query) = rest.split_once('/').unwrap_or((rest, ""));
    let host = host.strip_prefix("www.").unwrap_or(host);
    let (path, query) = path_and_query.split_once('?').unwrap_or((path_and_query, ""));
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    match host {
        "youtu.be" => segments.first().and_then(|id| video(id)),
        "youtube.com" | "m.youtube.com" | "music.youtube.com" | "youtube-nocookie.com" => match segments.as_slice() {
            ["watch"] => query.split('&').find_map(|kv| kv.strip_prefix("v=")).and_then(video),
            ["shorts" | "embed" | "live", id, ..] => video(id),
            ["channel" | "c" | "user", _, ..] => Some(Input::Channel(text.into())),
            [first, ..] if first.len() > 1 && first.starts_with('@') => Some(Input::Channel(text.into())),
            _ => None,
        },
        _ => None,
    }
}

fn video(id: &str) -> Option<Input> {
    let valid = id.len() == 11 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    valid.then(|| Input::Video(id.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video(id: &str) -> Input {
        Input::Video(id.into())
    }

    #[test]
    fn plain_text_is_a_search() {
        assert_eq!(classify("  gnome 50 review "), Input::Search("gnome 50 review".into()));
        assert_eq!(classify("   "), Input::Empty);
    }

    #[test]
    fn video_urls_in_every_shape() {
        for url in [
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
            "http://youtube.com/watch?feature=share&v=dQw4w9WgXcQ&t=42",
            "youtube.com/watch?v=dQw4w9WgXcQ",
            "https://m.youtube.com/watch?v=dQw4w9WgXcQ",
            "https://music.youtube.com/watch?v=dQw4w9WgXcQ&list=x",
            "https://youtu.be/dQw4w9WgXcQ",
            "https://youtu.be/dQw4w9WgXcQ?si=abc",
            "https://www.youtube.com/shorts/dQw4w9WgXcQ",
            "https://www.youtube.com/embed/dQw4w9WgXcQ",
            "https://www.youtube.com/live/dQw4w9WgXcQ?feature=x",
            "https://www.youtube-nocookie.com/embed/dQw4w9WgXcQ",
        ] {
            assert_eq!(classify(url), video("dQw4w9WgXcQ"), "{url}");
        }
    }

    #[test]
    fn channel_urls() {
        for url in [
            "https://www.youtube.com/@GNOMEDesktop",
            "https://www.youtube.com/@GNOMEDesktop/videos",
            "https://www.youtube.com/channel/UCXYZ0123456789abcdefghi",
            "https://www.youtube.com/c/Something",
            "https://www.youtube.com/user/Someone",
        ] {
            assert_eq!(classify(url), Input::Channel(url.into()), "{url}");
        }
        assert_eq!(classify("@GNOMEDesktop"), Input::Channel("https://www.youtube.com/@GNOMEDesktop".into()));
    }

    #[test]
    fn broken_or_foreign_urls_are_searched() {
        for text in [
            "https://www.youtube.com/watch?v=short",
            "https://www.youtube.com/watch?list=abc",
            "https://youtu.be/",
            "https://example.com/watch?v=dQw4w9WgXcQ",
            "https://www.youtube.com/feed/trending",
            "https://www.youtube.com/",
        ] {
            assert_eq!(classify(text), Input::Search(text.into()), "{text}");
        }
    }

    #[test]
    fn watch_url_is_canonical() {
        assert_eq!(watch_url("dQw4w9WgXcQ"), "https://www.youtube.com/watch?v=dQw4w9WgXcQ");
    }
}
