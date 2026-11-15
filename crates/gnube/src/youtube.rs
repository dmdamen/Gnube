//! Asking YouTube things, through yt-dlp and the channel feeds.

use gnube_core::model::{Channel, VideoInfo, VideoSummary};
use gnube_core::{feed, ytdlp};
use gtk::glib;

use crate::context::Context;
use crate::{http, process};

async fn run(ctx: &Context, args: Vec<String>) -> Result<String, String> {
    let mut argv = ctx.ytdlp.clone();
    argv.extend(args);
    process::output(argv).await
}

pub async fn search(ctx: &Context, query: &str) -> Result<Vec<VideoSummary>, String> {
    let json = run(ctx, ytdlp::search_args(query, 30)).await?;
    ytdlp::parse_search(&json).map_err(|e| e.0)
}

pub async fn info(ctx: &Context, url: &str) -> Result<VideoInfo, String> {
    let json = run(ctx, ytdlp::info_args(url)).await?;
    ytdlp::parse_info(&json).map_err(|e| e.0)
}

pub async fn channel(ctx: &Context, url: &str) -> Result<Channel, String> {
    let json = run(ctx, ytdlp::channel_args(url)).await?;
    ytdlp::parse_channel(&json).map_err(|e| e.0)
}

/// A channel's latest videos.
pub async fn feed(ctx: &Context, channel_id: &str) -> Result<Vec<VideoSummary>, String> {
    let body = http::get(&feed::url(&ctx.feed_base, channel_id)).await?;
    feed::parse(&String::from_utf8_lossy(&body)).map_err(|e| e.to_string())
}

/// The latest videos of all channels, newest first. Channels whose feed
/// fails are left out, unless all fail.
pub async fn subscriptions_feed(ctx: &Context, channels: &[Channel]) -> Result<Vec<VideoSummary>, String> {
    // Started together, so they load in parallel.
    let tasks: Vec<_> = channels
        .iter()
        .map(|c| {
            let (ctx, id) = (ctx.clone(), c.id.clone());
            glib::spawn_future_local(async move { feed(&ctx, &id).await })
        })
        .collect();
    let mut feeds = Vec::new();
    let mut error = None;
    for task in tasks {
        match task.await.expect("feed task runs to the end") {
            Ok(videos) => feeds.push(videos),
            Err(e) => error = error.or(Some(e)),
        }
    }
    match error {
        Some(e) if feeds.is_empty() => Err(e),
        _ => Ok(feed::merge(feeds, 120)),
    }
}
