//! GTK user interface for Gnube. Decisions are made in `gnube-core`; this
//! crate runs yt-dlp, fetches pictures and feeds, plays streams and draws.

pub mod app;
pub mod application;
pub mod context;
pub mod downloads;
pub mod downloads_page;
pub mod http;
pub mod library_page;
pub mod player;
pub mod process;
pub mod search_page;
pub mod subscriptions_page;
pub mod thumbnails;
pub mod video_grid;
pub mod video_page;
pub mod window;
pub mod youtube;

pub const APP_ID: &str = "io.github.dmdamen.Gnube";
