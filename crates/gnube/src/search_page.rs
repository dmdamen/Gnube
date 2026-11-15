//! Search YouTube, or paste a link to a video or channel. Before searching
//! it shows the newest videos of the channels you follow.

use std::cell::Cell;
use std::rc::Rc;

use adw::prelude::*;
use gnube_core::input::{Input, classify};
use gnube_core::model::{Channel, VideoSummary};
use gtk::glib;

use crate::app::{App, show_subscribed};
use crate::video_grid::{VideoGrid, scrolled};
use crate::youtube;

#[derive(Clone)]
pub struct SearchPage {
    pub widget: gtk::Box,
    pub entry: gtk::SearchEntry,
    /// "start", "latest", "loading", "results" or "status".
    pub stack: gtk::Stack,
    pub grid: VideoGrid,
    /// The newest videos of your subscriptions.
    pub latest: VideoGrid,
    pub status: adw::StatusPage,
    pub channel_bar: gtk::Box,
    pub channel_name: gtk::Label,
    pub channel_subscribe: gtk::Button,
    /// Loads the newest subscription videos again.
    pub refresh: gtk::Button,
    channel: Rc<std::cell::RefCell<Option<Channel>>>,
    generation: Rc<Cell<u64>>,
    latest_generation: Rc<Cell<u64>>,
    /// Showing a channel picked on the Subscriptions page, not a search.
    picked_channel: Rc<Cell<bool>>,
    app: App,
}

impl SearchPage {
    pub fn new(app: &App) -> SearchPage {
        let entry =
            gtk::SearchEntry::builder().placeholder_text("Search YouTube or paste a link").hexpand(true).build();
        let clamp = adw::Clamp::builder().maximum_size(640).child(&entry).margin_top(12).margin_bottom(6).build();
        clamp.set_margin_start(12);
        clamp.set_margin_end(12);

        let start = adw::StatusPage::builder()
            .icon_name("system-search-symbolic")
            .title("Search YouTube")
            .description("Type what you are looking for, or paste a link to a video or channel.")
            .build();
        let loading = adw::Spinner::builder()
            .width_request(48)
            .height_request(48)
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Center)
            .build();
        let status = adw::StatusPage::new();

        let channel_name = gtk::Label::builder().css_classes(["title-3"]).hexpand(true).xalign(0.0).build();
        let channel_subscribe = gtk::Button::builder().valign(gtk::Align::Center).css_classes(["pill"]).build();
        let channel_bar =
            gtk::Box::builder().spacing(12).margin_start(18).margin_end(18).margin_top(6).visible(false).build();
        channel_bar.append(&gtk::Image::from_icon_name("avatar-default-symbolic"));
        channel_bar.append(&channel_name);
        channel_bar.append(&channel_subscribe);

        let latest = VideoGrid::new(app);
        let heading = gtk::Label::builder()
            .label("Latest from Your Subscriptions")
            .xalign(0.0)
            .margin_start(18)
            .margin_top(12)
            .css_classes(["title-4"])
            .build();
        let refresh = gtk::Button::builder()
            .icon_name("view-refresh-symbolic")
            .tooltip_text("Refresh")
            .margin_end(18)
            .margin_top(12)
            .css_classes(["flat"])
            .build();
        heading.set_hexpand(true);
        let heading_bar = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        heading_bar.append(&heading);
        heading_bar.append(&refresh);
        let latest_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
        latest_box.append(&heading_bar);
        latest_box.append(&latest.flow);

        let grid = VideoGrid::new(app);
        let results = gtk::Box::new(gtk::Orientation::Vertical, 0);
        results.append(&channel_bar);
        results.append(&grid.flow);

        let stack = gtk::Stack::builder().vexpand(true).build();
        stack.add_named(&start, Some("start"));
        stack.add_named(&scrolled(&latest_box), Some("latest"));
        stack.add_named(&loading, Some("loading"));
        stack.add_named(&scrolled(&results), Some("results"));
        stack.add_named(&status, Some("status"));

        let widget = gtk::Box::new(gtk::Orientation::Vertical, 0);
        widget.append(&clamp);
        widget.append(&stack);

        let page = SearchPage {
            widget,
            entry,
            stack,
            grid,
            latest,
            status,
            channel_bar,
            channel_name,
            channel_subscribe,
            refresh,
            channel: Rc::default(),
            generation: Rc::default(),
            latest_generation: Rc::default(),
            picked_channel: Rc::default(),
            app: app.clone(),
        };
        let p = page.clone();
        page.entry.connect_activate(move |e| p.go(&e.text()));
        let p = page.clone();
        page.channel_subscribe.connect_clicked(move |b| {
            if let Some(channel) = p.channel.borrow().as_ref() {
                show_subscribed(b, p.app.toggle_subscription(channel));
            }
        });
        let p = page.clone();
        page.refresh.connect_clicked(move |_| p.reload_latest());
        let p = page.clone();
        app.connect_subscriptions_changed(move || {
            if let Some(channel) = p.channel.borrow().as_ref() {
                show_subscribed(&p.channel_subscribe, p.app.is_subscribed(&channel.id));
            }
            p.reload_latest();
        });
        page.reload_latest();
        page
    }

    fn go(&self, text: &str) {
        self.picked_channel.set(false);
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        match classify(text) {
            Input::Empty => self.show_start(),
            Input::Video(id) => self.app.open_video(VideoSummary { id, ..Default::default() }),
            Input::Search(query) => {
                self.stack.set_visible_child_name("loading");
                let (this, ctx) = (self.clone(), self.app.ctx().clone());
                glib::spawn_future_local(async move {
                    let result = youtube::search(&ctx, &query).await;
                    if this.generation.get() != generation {
                        return;
                    }
                    match result {
                        Ok(videos) if videos.is_empty() => this.show_status("No results", "Try different words."),
                        Ok(videos) => this.show_videos(None, &videos),
                        Err(e) => this.show_status("Search failed", &e),
                    }
                });
            }
            Input::Channel(url) => {
                self.stack.set_visible_child_name("loading");
                let (this, ctx) = (self.clone(), self.app.ctx().clone());
                glib::spawn_future_local(async move {
                    let channel = youtube::channel(&ctx, &url).await;
                    this.show_channel(generation, channel).await;
                });
            }
        }
    }

    /// A channel's videos, as if its link was searched for.
    pub fn open_channel(&self, channel: &Channel) {
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        self.entry.set_text("");
        self.picked_channel.set(true);
        self.stack.set_visible_child_name("loading");
        let (this, channel) = (self.clone(), channel.clone());
        glib::spawn_future_local(async move { this.show_channel(generation, Ok(channel)).await });
    }

    /// The page is shown again: a channel picked on the Subscriptions page
    /// makes way for the latest videos; searches stay.
    pub fn shown(&self) {
        if self.picked_channel.get() {
            self.go_home();
        }
    }

    /// Back to the latest videos, with an empty search.
    pub fn go_home(&self) {
        self.picked_channel.set(false);
        self.generation.set(self.generation.get() + 1);
        self.entry.set_text("");
        self.channel_bar.set_visible(false);
        self.channel.take();
        self.show_start();
    }

    async fn show_channel(&self, generation: u64, channel: Result<Channel, String>) {
        let result = match channel {
            Ok(channel) => youtube::feed(self.app.ctx(), &channel.id).await.map(|v| (channel, v)),
            Err(e) => Err(e),
        };
        if self.generation.get() != generation {
            return;
        }
        match result {
            Ok((channel, videos)) => self.show_videos(Some(channel), &videos),
            Err(e) => self.show_status("Channel not found", &e),
        }
    }

    /// Loads the newest videos of the subscriptions to start with; with none
    /// (or when they fail to load) the search hint shows instead. Search
    /// results stay until the search is cleared.
    pub fn reload_latest(&self) {
        let generation = self.latest_generation.get() + 1;
        self.latest_generation.set(generation);
        let channels = self.app.store().subscriptions().unwrap_or_default();
        let (this, ctx) = (self.clone(), self.app.ctx().clone());
        glib::spawn_future_local(async move {
            let videos = if channels.is_empty() {
                Vec::new()
            } else {
                youtube::subscriptions_feed(&ctx, &channels).await.unwrap_or_default()
            };
            if this.latest_generation.get() != generation {
                return;
            }
            this.latest.set_videos(&videos[..videos.len().min(LATEST)]);
            if matches!(this.stack.visible_child_name().as_deref(), Some("start" | "latest")) {
                this.show_start();
            }
        });
    }

    fn show_start(&self) {
        let latest = !self.latest.cards().is_empty();
        self.stack.set_visible_child_name(if latest { "latest" } else { "start" });
    }

    fn show_status(&self, title: &str, description: &str) {
        self.status.set_title(title);
        self.status.set_description(Some(description));
        self.status.set_icon_name(Some("system-search-symbolic"));
        self.stack.set_visible_child_name("status");
    }

    fn show_videos(&self, channel: Option<Channel>, videos: &[VideoSummary]) {
        self.channel_bar.set_visible(channel.is_some());
        if let Some(channel) = &channel {
            self.channel_name.set_text(&channel.name);
            show_subscribed(&self.channel_subscribe, self.app.is_subscribed(&channel.id));
        }
        *self.channel.borrow_mut() = channel;
        self.grid.set_videos(videos);
        self.stack.set_visible_child_name("results");
    }
}

/// How many subscription videos the search page starts with.
const LATEST: usize = 12;
