//! Picking streams: what to play, and which qualities can be downloaded.

/// One stream as yt-dlp lists it under `formats`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Format {
    pub id: String,
    pub ext: String,
    /// `None` when the stream has no video ("none" in yt-dlp).
    pub vcodec: Option<String>,
    /// `None` when the stream has no audio.
    pub acodec: Option<String>,
    pub height: Option<u32>,
    pub fps: Option<f64>,
    /// Total bitrate in kbit/s.
    pub tbr: Option<f64>,
    pub filesize: Option<u64>,
    pub url: String,
    pub protocol: String,
    /// The audio is in the language the video was made in, not a dub.
    /// False for every stream of videos that have no dubs.
    pub original_language: bool,
}

/// What the player opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Playback {
    /// Separate video and audio streams, played in sync.
    Split { video: String, audio: String, height: u32 },
    /// One stream with both.
    Single { url: String },
}

/// A download choice for a video.
#[derive(Debug, Clone, PartialEq)]
pub struct Quality {
    pub height: u32,
    /// `1080p`, or `1080p60` for high frame rates.
    pub label: String,
    /// Rough size of video plus best audio, when YouTube says.
    pub size: Option<u64>,
}

/// The best streams GStreamer can play directly, no taller than `max_height`.
/// Separate video and audio are preferred (that is how YouTube serves HD);
/// a combined stream is the fallback.
pub fn playback(formats: &[Format], max_height: u32) -> Option<Playback> {
    let direct = || formats.iter().filter(|f| f.protocol == "https");
    let video = direct()
        .filter(|f| f.acodec.is_none())
        .filter_map(|f| Some((f, f.height?, video_rank(f.vcodec.as_deref()?)?)))
        .filter(|(_, h, _)| (1..=max_height).contains(h))
        .max_by(|a, b| (a.1, a.2).cmp(&(b.1, b.2)).then(cmp(a.0.fps, b.0.fps)).then(cmp(a.0.tbr, b.0.tbr)));
    let audio = direct()
        .filter(|f| f.vcodec.is_none())
        .filter_map(|f| Some((f, audio_rank(f.acodec.as_deref()?)?)))
        // Never a dub over the original language; "-drc" streams have their
        // dynamic range squashed, so keep the original sound too.
        .max_by(|a, b| {
            let key = |(f, rank): &(&Format, u8)| (f.original_language, *rank, !f.id.ends_with("-drc"));
            key(a).cmp(&key(b)).then(cmp(a.0.tbr, b.0.tbr))
        });
    if let (Some((v, height, _)), Some((a, _))) = (video, audio) {
        return Some(Playback::Split { video: v.url.clone(), audio: a.url.clone(), height });
    }
    let combined: Vec<_> =
        direct().filter(|f| f.acodec.is_some() && f.vcodec.as_deref().and_then(video_rank).is_some()).collect();
    let fitting = combined.iter().filter(|f| f.height.unwrap_or(0) <= max_height).max_by_key(|f| f.height);
    let best = fitting.or_else(|| combined.iter().min_by_key(|f| f.height))?;
    Some(Playback::Single { url: best.url.clone() })
}

/// The heights a video can be downloaded in, tallest first.
pub fn qualities(formats: &[Format]) -> Vec<Quality> {
    let audio_size = formats.iter().filter(|f| f.vcodec.is_none()).filter_map(|f| f.filesize).max();
    let mut heights: Vec<u32> =
        formats.iter().filter(|f| f.vcodec.is_some()).filter_map(|f| f.height).filter(|&h| h > 0).collect();
    heights.sort_unstable_by(|a, b| b.cmp(a));
    heights.dedup();
    heights
        .into_iter()
        .map(|height| {
            let same: Vec<_> = formats.iter().filter(|f| f.vcodec.is_some() && f.height == Some(height)).collect();
            let fps = same.iter().filter_map(|f| f.fps).fold(0.0, f64::max);
            let sized = |video_only: bool| {
                same.iter()
                    .filter(|f| f.filesize.is_some() && f.acodec.is_none() == video_only)
                    .max_by_key(|f| f.filesize)
            };
            let largest = sized(true).or_else(|| sized(false));
            let size = largest.and_then(|f| match f.acodec {
                Some(_) => f.filesize,
                None => Some(f.filesize? + audio_size.unwrap_or(0)),
            });
            let label = if fps > 30.5 { format!("{height}p{}", fps.round() as u32) } else { format!("{height}p") };
            Quality { height, label, size }
        })
        .collect()
}

fn video_rank(codec: &str) -> Option<u8> {
    // VP9 decodes cheaply everywhere; H.264 needs a codec that some systems
    // lack; AV1 is costly to decode in software.
    match codec {
        c if c.starts_with("vp9") || c.starts_with("vp09") => Some(3),
        c if c.starts_with("avc1") => Some(2),
        c if c.starts_with("av01") => Some(1),
        _ => None,
    }
}

fn audio_rank(codec: &str) -> Option<u8> {
    match codec {
        "opus" => Some(2),
        c if c.starts_with("mp4a") => Some(1),
        _ => None,
    }
}

fn cmp(a: Option<f64>, b: Option<f64>) -> std::cmp::Ordering {
    a.unwrap_or(0.0).total_cmp(&b.unwrap_or(0.0))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn video(id: &str, codec: &str, height: u32, fps: f64, tbr: f64) -> Format {
        Format {
            id: id.into(),
            ext: "webm".into(),
            vcodec: Some(codec.into()),
            acodec: None,
            height: Some(height),
            fps: Some(fps),
            tbr: Some(tbr),
            filesize: Some(height as u64 * 1000),
            url: format!("https://v/{id}"),
            protocol: "https".into(),
            original_language: false,
        }
    }

    pub fn audio(id: &str, codec: &str, tbr: f64) -> Format {
        Format {
            id: id.into(),
            ext: "webm".into(),
            vcodec: None,
            acodec: Some(codec.into()),
            tbr: Some(tbr),
            filesize: Some(500),
            url: format!("https://a/{id}"),
            protocol: "https".into(),
            ..Default::default()
        }
    }

    fn combined(id: &str, height: u32) -> Format {
        Format { acodec: Some("mp4a.40.2".into()), ext: "mp4".into(), ..video(id, "avc1.42001E", height, 30.0, 500.0) }
    }

    fn split(video: &str, audio: &str, height: u32) -> Option<Playback> {
        Some(Playback::Split { video: format!("https://v/{video}"), audio: format!("https://a/{audio}"), height })
    }

    #[test]
    fn prefers_the_original_language_over_dubs() {
        let dub = |id: &str, codec: &str, tbr: f64| Format { original_language: false, ..audio(id, codec, tbr) };
        let formats = [
            dub("251-0", "opus", 130.0),
            Format { original_language: true, ..audio("140-1", "mp4a.40.2", 128.0) },
            dub("140-0", "mp4a.40.2", 129.0),
            video("248", "vp9", 1080, 30.0, 3000.0),
        ];
        assert_eq!(playback(&formats, 1080), split("248", "140-1", 1080));
    }

    #[test]
    fn plays_the_best_split_pair_up_to_the_limit() {
        let formats = [
            audio("139", "mp4a.40.5", 48.0),
            audio("251", "opus", 130.0),
            audio("250", "opus", 70.0),
            video("160", "avc1.4d400c", 144, 30.0, 100.0),
            video("247", "vp9", 720, 30.0, 1500.0),
            video("136", "avc1.4d401f", 720, 30.0, 1200.0),
            video("248", "vp9", 1080, 30.0, 3000.0),
            video("313", "vp9", 2160, 30.0, 18000.0),
            combined("18", 360),
        ];
        assert_eq!(playback(&formats, 1080), split("248", "251", 1080));
        assert_eq!(playback(&formats, 720), split("247", "251", 720));
    }

    #[test]
    fn prefers_vp9_then_h264_then_av1_at_equal_height() {
        let av1 = video("399", "av01.0.08M.08", 1080, 30.0, 2000.0);
        let avc = video("137", "avc1.640028", 1080, 30.0, 4000.0);
        let vp9 = video("248", "vp09.00.40.08", 1080, 30.0, 3000.0);
        let opus = audio("251", "opus", 130.0);
        let all = [av1.clone(), avc.clone(), vp9, opus.clone()];
        assert_eq!(playback(&all, 1080), split("248", "251", 1080));
        assert_eq!(playback(&[av1.clone(), avc, opus.clone()], 1080), split("137", "251", 1080));
        assert_eq!(playback(&[av1, opus], 1080), split("399", "251", 1080));
    }

    #[test]
    fn prefers_higher_frame_rate_then_bitrate() {
        let formats = [
            video("a", "vp9", 1080, 30.0, 9000.0),
            video("b", "vp9", 1080, 60.0, 4000.0),
            video("c", "vp9", 1080, 60.0, 5000.0),
            audio("x", "mp4a.40.2", 128.0),
            audio("y", "opus", 50.0),
        ];
        // Opus wins over AAC whatever the bitrate.
        assert_eq!(playback(&formats, 1080), split("c", "y", 1080));
    }

    #[test]
    fn skips_unplayable_or_unsupported_streams() {
        let mut hls = video("hls", "vp9", 1080, 30.0, 3000.0);
        hls.protocol = "m3u8_native".into();
        let weird = video("w", "theora", 1080, 30.0, 3000.0);
        let mut no_height = video("nh", "vp9", 0, 30.0, 3000.0);
        no_height.height = None;
        let formats = [hls, weird, no_height, video("ok", "vp9", 480, 30.0, 800.0), audio("251", "opus", 130.0)];
        assert_eq!(playback(&formats, 1080), split("ok", "251", 480));
    }

    #[test]
    fn prefers_original_audio_over_compressed_dynamic_range() {
        let formats =
            [video("242", "vp9", 240, 30.0, 100.0), audio("251-drc", "opus", 107.0), audio("251", "opus", 106.0)];
        assert_eq!(playback(&formats, 1080), split("242", "251", 240));
    }

    #[test]
    fn falls_back_to_a_combined_stream() {
        let formats = [video("248", "vp9", 1080, 30.0, 3000.0), combined("18", 360)];
        assert_eq!(playback(&formats, 1080), Some(Playback::Single { url: "https://v/18".into() }));
        // Below every height limit there is still something to play.
        let formats = [audio("251", "opus", 1.0), combined("22", 720), combined("18", 360)];
        assert_eq!(playback(&formats, 240), Some(Playback::Single { url: "https://v/18".into() }));
    }

    #[test]
    fn nothing_to_play() {
        assert_eq!(playback(&[], 1080), None);
        assert_eq!(playback(&[audio("251", "opus", 130.0)], 1080), None);
    }

    #[test]
    fn download_qualities_are_distinct_heights_best_first() {
        let mut no_size = video("137", "avc1", 1080, 30.0, 4000.0);
        no_size.filesize = None;
        let mut hls = video("hls", "avc1", 1440, 30.0, 4000.0);
        hls.protocol = "m3u8_native".into();
        hls.filesize = None;
        let formats = [
            audio("251", "opus", 130.0),
            audio("140", "mp4a", 128.0),
            video("160", "avc1", 144, 30.0, 100.0),
            video("248", "vp9", 1080, 30.0, 3000.0),
            no_size,
            video("299", "avc1", 1080, 60.0, 6000.0),
            video("247", "vp9", 720, 30.0, 1500.0),
            hls,
            combined("18", 360),
        ];
        let q = qualities(&formats);
        let labels: Vec<_> = q.iter().map(|q| q.label.as_str()).collect();
        assert_eq!(labels, ["1440p", "1080p60", "720p", "360p", "144p"]);
        // Largest video at that height plus the largest audio track.
        assert_eq!(q[1].size, Some(1_080_000 + 500));
        assert_eq!(q[0].size, None);
        assert_eq!(q[3].size, Some(360_000));
    }

    #[test]
    fn sizes_count_separate_streams_when_there_are_any() {
        // yt-dlp downloads video plus audio, not the combined stream.
        let formats = [audio("251", "opus", 130.0), combined("18", 360), video("243", "vp9", 360, 30.0, 300.0)];
        let mut big_combined = combined("18", 360);
        big_combined.filesize = Some(999_999);
        let q = qualities(&[formats[0].clone(), big_combined, formats[2].clone()]);
        assert_eq!(q[0].size, Some(360_000 + 500));
    }

    #[test]
    fn no_video_no_qualities() {
        assert!(qualities(&[audio("251", "opus", 1.0)]).is_empty());
    }
}
