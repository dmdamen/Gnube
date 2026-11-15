//! The orders videos can be shown in.

use std::cmp::Reverse;
use std::collections::HashSet;

use crate::model::VideoSummary;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Sort {
    /// Newest first.
    #[default]
    Newest,
    /// Most viewed first.
    MostViewed,
    /// Videos not watched yet first, each part newest first.
    Unwatched,
}

impl Sort {
    /// How the order is saved and named in the menu's action.
    pub fn key(self) -> &'static str {
        match self {
            Sort::Newest => "newest",
            Sort::MostViewed => "views",
            Sort::Unwatched => "unwatched",
        }
    }

    pub fn from_key(key: &str) -> Option<Sort> {
        [Sort::Newest, Sort::MostViewed, Sort::Unwatched].into_iter().find(|s| s.key() == key)
    }
}

/// The videos to show, without the `hidden` ones, in the order `sort` asks for.
pub fn shown(
    videos: &[VideoSummary],
    sort: Sort,
    watched: &HashSet<String>,
    hidden: &HashSet<String>,
) -> Vec<VideoSummary> {
    let visible: Vec<VideoSummary> = videos.iter().filter(|v| !hidden.contains(&v.id)).cloned().collect();
    sorted(&visible, sort, watched)
}

/// `videos` in the order `sort` asks for. Videos that tie keep their order.
pub fn sorted(videos: &[VideoSummary], sort: Sort, watched: &HashSet<String>) -> Vec<VideoSummary> {
    let mut videos = videos.to_vec();
    // `None` is the smallest, so reversed, videos without a date or views go last.
    match sort {
        Sort::Newest => videos.sort_by_key(|v| Reverse(v.uploaded)),
        Sort::MostViewed => videos.sort_by_key(|v| Reverse(v.views)),
        Sort::Unwatched => videos.sort_by_key(|v| (watched.contains(&v.id), Reverse(v.uploaded))),
    }
    videos
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(id: &str, uploaded: Option<i64>, views: Option<u64>) -> VideoSummary {
        VideoSummary { id: id.into(), uploaded, views, ..Default::default() }
    }

    fn ids(videos: &[VideoSummary]) -> Vec<&str> {
        videos.iter().map(|v| v.id.as_str()).collect()
    }

    fn videos() -> Vec<VideoSummary> {
        vec![
            v("old", Some(100), Some(5_000)),
            v("undated", None, Some(10)),
            v("new", Some(300), Some(50)),
            v("middle", Some(200), None),
        ]
    }

    #[test]
    fn newest_first_is_the_default() {
        assert_eq!(Sort::default(), Sort::Newest);
        // Videos without a date go last, in the order they came.
        assert_eq!(ids(&sorted(&videos(), Sort::Newest, &HashSet::new())), ["new", "middle", "old", "undated"]);
    }

    #[test]
    fn most_viewed_first() {
        assert_eq!(ids(&sorted(&videos(), Sort::MostViewed, &HashSet::new())), ["old", "new", "undated", "middle"]);
    }

    #[test]
    fn unwatched_first_then_newest() {
        let watched: HashSet<String> = ["new".to_string(), "undated".to_string()].into();
        assert_eq!(ids(&sorted(&videos(), Sort::Unwatched, &watched)), ["middle", "old", "new", "undated"]);
    }

    #[test]
    fn hidden_videos_are_left_out() {
        let hidden: HashSet<String> = ["new".to_string()].into();
        assert_eq!(ids(&shown(&videos(), Sort::Newest, &HashSet::new(), &hidden)), ["middle", "old", "undated"]);
    }

    #[test]
    fn names_for_settings_and_menus() {
        for sort in [Sort::Newest, Sort::MostViewed, Sort::Unwatched] {
            assert_eq!(Sort::from_key(sort.key()), Some(sort));
        }
        assert_eq!(Sort::Newest.key(), "newest");
        assert_eq!(Sort::MostViewed.key(), "views");
        assert_eq!(Sort::Unwatched.key(), "unwatched");
        assert_eq!(Sort::from_key("random"), None);
    }
}
