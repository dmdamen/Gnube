//! Watching one video: the player, its controls, what it is about, and the
//! buttons to subscribe and download.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gnube_core::download::{AudioFormat, Kind};
use gnube_core::formats::{self, Playback};
use gnube_core::input::watch_url;
use gnube_core::model::{Channel, VideoInfo, VideoSummary};
use gnube_core::store::LibraryItem;
use gnube_core::text;
use gtk::glib;

use crate::app::{App, show_subscribed};
use crate::player::PlayerEvent;

pub enum Source {
    Online(VideoSummary),
    Offline(LibraryItem),
}

#[derive(Clone)]
pub struct DownloadDialog {
    pub dialog: adw::Dialog,
    pub rows: Vec<(adw::ActionRow, Kind)>,
}

#[derive(Clone)]
pub struct VideoPage {
    pub page: adw::NavigationPage,
    /// "loading", "video" or "error".
    pub stack: gtk::Stack,
    pub error: adw::StatusPage,
    pub picture: gtk::Picture,
    pub audio_icon: gtk::Image,
    pub play: gtk::Button,
    pub seek: gtk::Scale,
    pub time: gtk::Label,
    pub volume: gtk::Scale,
    pub fullscreen: gtk::Button,
    pub details_box: gtk::Box,
    pub title: gtk::Label,
    pub channel: gtk::Label,
    pub subscribe: gtk::Button,
    pub details: gtk::Label,
    pub description: gtk::Label,
    pub download: gtk::Button,
    toolbar: adw::ToolbarView,
    state: Rc<PageState>,
    app: App,
}

#[derive(Default)]
struct PageState {
    video: RefCell<VideoSummary>,
    info: RefCell<Option<VideoInfo>>,
    dialog: RefCell<Option<DownloadDialog>>,
    listener: Cell<Option<u64>>,
    ticker: RefCell<Option<glib::SourceId>>,
    ended: Cell<bool>,
    fullscreen: Cell<bool>,
    closed: Cell<bool>,
}

impl VideoPage {
    pub fn new(app: &App, source: Source) -> VideoPage {
        let player = app.player();
        let picture = gtk::Picture::builder().hexpand(true).vexpand(true).build();
        let audio_icon =
            gtk::Image::builder().icon_name("audio-x-generic-symbolic").pixel_size(96).visible(false).build();
        let screen = gtk::Overlay::builder().child(&picture).css_classes(["player"]).build();
        screen.add_overlay(&audio_icon);
        let frame =
            sixteen_nine(&gtk::AspectFrame::builder().ratio(16.0 / 9.0).obey_child(false).child(&screen).build());

        let play = gtk::Button::builder()
            .icon_name("media-playback-start-symbolic")
            .tooltip_text("Play")
            .css_classes(["flat"])
            .build();
        let seek = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 1.0, 1.0);
        seek.set_hexpand(true);
        let time = gtk::Label::builder().label("0:00 / 0:00").css_classes(["numeric", "caption"]).build();
        let volume = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 1.0, 0.05);
        volume.set_width_request(100);
        volume.set_value(player.volume());
        volume.set_tooltip_text(Some("Volume"));
        let fullscreen = gtk::Button::builder()
            .icon_name("view-fullscreen-symbolic")
            .tooltip_text("Fullscreen")
            .css_classes(["flat"])
            .build();
        let controls = gtk::Box::builder().spacing(6).margin_start(6).margin_end(6).build();
        controls.append(&play);
        controls.append(&seek);
        controls.append(&time);
        controls.append(&gtk::Image::from_icon_name("audio-volume-high-symbolic"));
        controls.append(&volume);
        controls.append(&fullscreen);

        let title = gtk::Label::builder().wrap(true).xalign(0.0).selectable(true).css_classes(["title-2"]).build();
        let channel = gtk::Label::builder().xalign(0.0).hexpand(true).css_classes(["heading"]).build();
        let subscribe = gtk::Button::builder()
            .label("Subscribe")
            .sensitive(false)
            .css_classes(["pill", "suggested-action"])
            .build();
        let channel_row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        channel_row.append(&channel);
        channel_row.append(&subscribe);
        let details = gtk::Label::builder().xalign(0.0).css_classes(["dim-label"]).build();
        let description = gtk::Label::builder().wrap(true).xalign(0.0).selectable(true).build();
        let details_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .margin_start(12)
            .margin_end(12)
            .margin_bottom(24)
            .build();
        details_box.append(&title);
        details_box.append(&channel_row);
        details_box.append(&details);
        details_box.append(&description);

        let column = gtk::Box::new(gtk::Orientation::Vertical, 12);
        column.append(&frame);
        column.append(&controls);
        column.append(&details_box);
        let clamp = adw::Clamp::builder().maximum_size(1280).child(&column).build();

        let error = adw::StatusPage::builder().icon_name("dialog-error-symbolic").build();
        let stack = gtk::Stack::new();
        stack.add_named(
            &adw::Spinner::builder()
                .width_request(48)
                .height_request(48)
                .halign(gtk::Align::Center)
                .valign(gtk::Align::Center)
                .build(),
            Some("loading"),
        );
        stack.add_named(&crate::video_grid::scrolled(&clamp), Some("video"));
        stack.add_named(&error, Some("error"));

        let download = gtk::Button::builder()
            .icon_name("folder-download-symbolic")
            .tooltip_text("Download")
            .sensitive(false)
            .build();
        let header = adw::HeaderBar::new();
        header.pack_end(&download);
        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&header);
        toolbar.set_content(Some(&stack));
        let page = adw::NavigationPage::builder().child(&toolbar).title("Video").build();

        let this = VideoPage {
            page,
            stack,
            error,
            picture,
            audio_icon,
            play,
            seek,
            time,
            volume,
            fullscreen,
            details_box,
            title,
            channel,
            subscribe,
            details,
            description,
            download,
            toolbar,
            state: Rc::default(),
            app: app.clone(),
        };
        this.connect_signals();
        match source {
            Source::Online(video) => this.load(video),
            Source::Offline(item) => {
                this.download.set_visible(false);
                this.show_summary(&item.video);
                this.stack.set_visible_child_name("video");
                let uri = glib::filename_to_uri(&item.path, None).map(String::from).unwrap_or_default();
                this.open_player(&[uri]);
            }
        }
        this
    }

    fn connect_signals(&self) {
        let this = self.clone();
        let id = self.app.player().connect_event(move |event| this.on_player(event));
        self.state.listener.set(Some(id));

        let this = self.clone();
        let ticker = glib::timeout_add_local(std::time::Duration::from_millis(200), move || {
            this.tick();
            glib::ControlFlow::Continue
        });
        *self.state.ticker.borrow_mut() = Some(ticker);

        let this = self.clone();
        self.play.connect_clicked(move |_| this.play_pause());
        let this = self.clone();
        self.seek.connect_change_value(move |_, _, value| {
            this.app.player().seek(value);
            glib::Propagation::Proceed
        });
        let this = self.clone();
        self.volume.connect_value_changed(move |s| this.app.player().set_volume(s.value()));
        let this = self.clone();
        self.fullscreen.connect_clicked(move |_| this.toggle_fullscreen());
        let this = self.clone();
        self.subscribe.connect_clicked(move |b| {
            let video = this.state.video.borrow().clone();
            if let Some(id) = video.channel_id {
                show_subscribed(b, this.app.toggle_subscription(&Channel { id, name: video.channel, avatar: None }));
            }
        });
        let this = self.clone();
        self.download.connect_clicked(move |_| this.open_download_dialog());
        let app = self.app.clone();
        self.page.connect_hidden(move |page| app.video_page_hidden(page));
    }

    fn load(&self, video: VideoSummary) {
        self.show_summary(&video);
        self.stack.set_visible_child_name("loading");
        let (this, ctx) = (self.clone(), self.app.ctx().clone());
        glib::spawn_future_local(async move {
            let result = crate::youtube::info(&ctx, &watch_url(&video.id)).await;
            if this.state.closed.get() {
                return;
            }
            match result {
                Ok(info) => this.show_info(info),
                Err(e) => {
                    this.show_error("Can’t load this video", &e);
                    if gnube_core::ytdlp::blocked_in_country(&e) {
                        this.app.mark_unavailable(&video.id);
                    }
                }
            }
        });
    }

    fn show_summary(&self, video: &VideoSummary) {
        self.title.set_text(&video.title);
        self.page.set_title(if video.title.is_empty() { "Video" } else { &video.title });
        self.channel.set_text(&video.channel);
        let details: Vec<String> =
            video.views.map(text::views).into_iter().chain(video.uploaded.map(crate::video_grid::age)).collect();
        self.details.set_text(&details.join(" · "));
        self.subscribe.set_sensitive(video.channel_id.is_some());
        if let Some(id) = &video.channel_id {
            show_subscribed(&self.subscribe, self.app.is_subscribed(id));
        }
        *self.state.video.borrow_mut() = video.clone();
    }

    fn show_info(&self, info: VideoInfo) {
        self.show_summary(&info.summary);
        self.description.set_text(&info.description);
        let playback = formats::playback(&info.formats, self.app.ctx().max_height);
        if info.is_live {
            return self.show_error("Can’t play this video", "Live streams are not supported yet.");
        }
        let Some(playback) = playback else {
            return self.show_error("Can’t play this video", "YouTube offered no stream Gnube can play.");
        };
        self.download.set_sensitive(true);
        *self.state.info.borrow_mut() = Some(info);
        self.stack.set_visible_child_name("video");
        let uris = match playback {
            Playback::Split { video, audio, .. } => vec![video, audio],
            Playback::Single { url } => vec![url],
        };
        self.open_player(&uris);
    }

    fn open_player(&self, uris: &[String]) {
        let player = self.app.player();
        player.open(uris);
        self.picture.set_paintable(player.paintable().as_ref());
    }

    fn show_error(&self, title: &str, description: &str) {
        self.error.set_title(title);
        self.error.set_description(Some(description));
        self.stack.set_visible_child_name("error");
    }

    fn on_player(&self, event: &PlayerEvent) {
        let player = self.app.player();
        match event {
            PlayerEvent::Ready => {
                // After a retry, the streams come with a new picture.
                self.picture.set_paintable(player.paintable().as_ref());
                let has_video = player.has_video();
                self.picture.set_visible(has_video);
                self.audio_icon.set_visible(!has_video);
                self.tick();
                player.play();
            }
            PlayerEvent::Playing => {
                self.state.ended.set(false);
                self.play.set_icon_name("media-playback-pause-symbolic");
            }
            PlayerEvent::Paused => self.play.set_icon_name("media-playback-start-symbolic"),
            PlayerEvent::Ended => {
                self.state.ended.set(true);
                self.play.set_icon_name("view-refresh-symbolic");
            }
            PlayerEvent::Error(e) => self.show_error("Playback failed", e),
        }
    }

    fn tick(&self) {
        let player = self.app.player();
        let (Some(position), Some(duration)) = (player.position(), player.duration()) else { return };
        self.seek.adjustment().set_upper(duration);
        self.seek.set_value(position);
        self.time.set_text(&format!(
            "{} / {}",
            text::duration(position as u64),
            text::duration(duration.round() as u64)
        ));
    }

    pub fn play_pause(&self) {
        let player = self.app.player();
        if self.state.ended.get() {
            player.seek(0.0);
            player.play();
        } else {
            player.toggle();
        }
    }

    pub fn toggle_fullscreen(&self) {
        let full = !self.state.fullscreen.get();
        self.state.fullscreen.set(full);
        self.details_box.set_visible(!full);
        self.toolbar.set_reveal_top_bars(!full);
        let window = self.app.window();
        if full { window.fullscreen() } else { window.unfullscreen() }
    }

    pub fn download_dialog(&self) -> Option<DownloadDialog> {
        self.state.dialog.borrow().clone()
    }

    fn open_download_dialog(&self) {
        let Some(info) = self.state.info.borrow().clone() else { return };
        let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
        let mut rows = Vec::new();
        for quality in formats::qualities(&info.formats) {
            let row = adw::ActionRow::builder().title(&quality.label).activatable(true).build();
            if let Some(size) = quality.size {
                row.set_subtitle(&format!("About {}", text::bytes(size)));
            }
            rows.push((row, Kind::Video { height: quality.height }));
        }
        for (name, format) in [("MP3", AudioFormat::Mp3), ("M4A", AudioFormat::M4a)] {
            let row = adw::ActionRow::builder().title(format!("Audio only ({name})")).activatable(true).build();
            rows.push((row, Kind::Audio(format)));
        }
        let dialog = adw::Dialog::builder().title("Download").content_width(360).build();
        for (row, kind) in &rows {
            row.add_suffix(&gtk::Image::from_icon_name("folder-download-symbolic"));
            list.append(row);
            let (this, kind, video) = (self.clone(), *kind, info.summary.clone());
            row.connect_activated(move |_| {
                this.app.downloads().add(video.clone(), kind);
                this.app.toast(&format!("Downloading “{}”", video.title));
                if let Some(d) = this.state.dialog.take() {
                    d.dialog.close();
                }
            });
        }
        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&adw::HeaderBar::new());
        let body = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .margin_start(12)
            .margin_end(12)
            .margin_bottom(12)
            .build();
        body.append(&list);
        toolbar.set_content(Some(&body));
        dialog.set_child(Some(&toolbar));
        let state = Rc::downgrade(&self.state);
        dialog.connect_closed(move |_| {
            if let Some(state) = state.upgrade() {
                state.dialog.take();
            }
        });
        dialog.present(Some(self.app.window()));
        *self.state.dialog.borrow_mut() = Some(DownloadDialog { dialog, rows });
    }

    /// Stops playback and lets go of the player.
    pub fn close(&self) {
        if self.state.closed.replace(true) {
            return;
        }
        if self.state.fullscreen.get() {
            self.toggle_fullscreen();
        }
        if let Some(id) = self.state.listener.take() {
            self.app.player().disconnect(id);
        }
        if let Some(ticker) = self.state.ticker.take() {
            ticker.remove();
        }
        self.app.player().stop();
    }
}

/// Holds a child and asks for a 16:9 height for its width. A picture alone
/// may shrink to nothing, and gets nothing when the page is taller than the
/// window (a long description) and the scrolled page hands out minimum heights.
mod sixteen_nine {
    use gtk::glib;
    use gtk::prelude::*;
    use gtk::subclass::prelude::*;

    #[derive(Default)]
    pub struct SixteenNine;

    #[glib::object_subclass]
    impl ObjectSubclass for SixteenNine {
        const NAME: &'static str = "GnubeSixteenNine";
        type Type = super::SixteenNine;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for SixteenNine {
        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for SixteenNine {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let child = self.obj().first_child().expect("a child");
            let (min, nat, _, _) = child.measure(orientation, for_size);
            match orientation {
                gtk::Orientation::Vertical if for_size > 0 => {
                    let height = for_size * 9 / 16;
                    (min.max(height), nat.max(height), -1, -1)
                }
                _ => (min, nat, -1, -1),
            }
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            self.obj().first_child().expect("a child").allocate(width, height, baseline, None);
        }
    }
}

glib::wrapper! {
    pub struct SixteenNine(ObjectSubclass<sixteen_nine::SixteenNine>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

fn sixteen_nine(child: &impl IsA<gtk::Widget>) -> SixteenNine {
    let widget: SixteenNine = glib::Object::new();
    child.set_parent(&widget);
    widget
}
