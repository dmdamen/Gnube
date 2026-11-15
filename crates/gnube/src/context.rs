//! Where Gnube finds yt-dlp and keeps its files. Tests use their own.

use std::path::PathBuf;

use gtk::glib;

#[derive(Debug, Clone)]
pub struct Context {
    /// yt-dlp and any leading arguments.
    pub ytdlp: Vec<String>,
    pub feed_base: String,
    pub database: PathBuf,
    pub downloads: PathBuf,
    /// Thumbnail cache.
    pub cache: PathBuf,
    /// GStreamer description of the audio output.
    pub audio_sink: String,
    pub max_height: u32,
    pub max_downloads: usize,
}

impl Context {
    pub fn system() -> Context {
        let videos =
            glib::user_special_dir(glib::UserDirectory::Videos).unwrap_or_else(|| glib::home_dir().join("Videos"));
        Context {
            ytdlp: vec!["yt-dlp".into()],
            feed_base: gnube_core::feed::BASE.into(),
            database: glib::user_data_dir().join("gnube/gnube.db"),
            downloads: videos.join("Gnube"),
            cache: glib::user_cache_dir().join("gnube/thumbnails"),
            audio_sink: "autoaudiosink".into(),
            max_height: 1080,
            max_downloads: 2,
        }
    }
}
