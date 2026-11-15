//! Everything in Gnube that does not need a display: what the user typed,
//! what yt-dlp says, which streams to play, what to store and the download
//! queue. The GTK crate only runs processes and draws.

pub mod download;
pub mod feed;
pub mod formats;
pub mod input;
pub mod model;
pub mod queue;
pub mod sort;
pub mod store;
pub mod text;
pub mod ytdlp;
