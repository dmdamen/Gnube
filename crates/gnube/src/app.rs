//! What every page shares: settings, storage, downloads, the player, and
//! the way to open a video.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

use adw::prelude::*;
use gnube_core::model::{Channel, VideoSummary};
use gnube_core::sort::Sort;
use gnube_core::store::{LibraryItem, Store};

use crate::context::Context;
use crate::downloads::Downloads;
use crate::player::Player;
use crate::thumbnails::Thumbnails;
use crate::video_page::{Source, VideoPage};

#[derive(Clone)]
pub struct App(Rc<Inner>);

struct Inner {
    ctx: Context,
    store: Rc<Store>,
    thumbnails: Rc<Thumbnails>,
    downloads: Downloads,
    player: Player,
    window: adw::ApplicationWindow,
    nav: adw::NavigationView,
    toasts: adw::ToastOverlay,
    last_toast: RefCell<Option<String>>,
    video_page: RefCell<Option<VideoPage>>,
    subscriptions_changed: RefCell<Vec<Rc<dyn Fn()>>>,
    sort: Cell<Sort>,
    watched: RefCell<HashSet<String>>,
    /// Videos that cannot be watched in this country, never shown.
    unavailable: RefCell<HashSet<String>>,
    /// Told when the order of videos or the watched ones change.
    view_changed: RefCell<Vec<Rc<dyn Fn()>>>,
}

impl App {
    pub fn new(
        ctx: Context,
        window: &adw::ApplicationWindow,
        nav: &adw::NavigationView,
        toasts: &adw::ToastOverlay,
    ) -> App {
        let store = Store::open(&ctx.database).unwrap_or_else(|e| {
            toasts.add_toast(adw::Toast::new(&e.to_string()));
            Store::open(":memory:".as_ref()).expect("an in-memory database always opens")
        });
        let store = Rc::new(store);
        let sort = store.setting(SORT).ok().flatten().and_then(|k| Sort::from_key(&k)).unwrap_or_default();
        let watched = store.watched().unwrap_or_default();
        let unavailable = store.unavailable().unwrap_or_default();
        App(Rc::new(Inner {
            sort: Cell::new(sort),
            watched: RefCell::new(watched),
            unavailable: RefCell::new(unavailable),
            view_changed: RefCell::default(),
            thumbnails: Thumbnails::new(ctx.cache.clone()),
            downloads: Downloads::new(ctx.clone(), store.clone()),
            player: Player::new(&ctx.audio_sink),
            store,
            ctx,
            window: window.clone(),
            nav: nav.clone(),
            toasts: toasts.clone(),
            last_toast: RefCell::default(),
            video_page: RefCell::default(),
            subscriptions_changed: RefCell::default(),
        }))
    }

    pub fn ctx(&self) -> &Context {
        &self.0.ctx
    }

    pub fn store(&self) -> Rc<Store> {
        self.0.store.clone()
    }

    pub fn thumbnails(&self) -> &Rc<Thumbnails> {
        &self.0.thumbnails
    }

    pub fn downloads(&self) -> &Downloads {
        &self.0.downloads
    }

    pub fn player(&self) -> &Player {
        &self.0.player
    }

    pub fn window(&self) -> &adw::ApplicationWindow {
        &self.0.window
    }

    pub fn toast(&self, message: &str) {
        self.0.toasts.add_toast(adw::Toast::new(message));
        self.0.last_toast.replace(Some(message.to_string()));
    }

    /// The message last shown at the bottom of the window.
    pub fn last_toast(&self) -> Option<String> {
        self.0.last_toast.borrow().clone()
    }

    /// The video being watched, if any.
    pub fn video_page(&self) -> Option<VideoPage> {
        self.0.video_page.borrow().clone()
    }

    pub fn open_video(&self, video: VideoSummary) {
        self.open(Source::Online(video));
    }

    pub fn open_file(&self, item: LibraryItem) {
        self.open(Source::Offline(item));
    }

    fn open(&self, source: Source) {
        self.mark_watched(match &source {
            Source::Online(video) => &video.id,
            Source::Offline(item) => &item.video.id,
        });
        if let Some(old) = self.0.video_page.take() {
            old.close();
            self.0.nav.pop_to_tag("main");
        }
        let page = VideoPage::new(self, source);
        self.0.nav.push(&page.page);
        *self.0.video_page.borrow_mut() = Some(page);
    }

    /// The video page went away.
    pub(crate) fn video_page_hidden(&self, page: &adw::NavigationPage) {
        let current = self.0.video_page.borrow().as_ref().is_some_and(|p| &p.page == page);
        if current && let Some(p) = self.0.video_page.take() {
            p.close();
        }
    }

    /// The order videos are shown in.
    pub fn sort(&self) -> Sort {
        self.0.sort.get()
    }

    /// Shows videos in this order from now on, also after a restart.
    pub fn set_sort(&self, sort: Sort) {
        self.0.sort.set(sort);
        if let Err(e) = self.0.store.set_setting(SORT, sort.key()) {
            self.toast(&e.to_string());
        }
        self.notify_view_changed();
    }

    pub fn is_watched(&self, video_id: &str) -> bool {
        self.0.watched.borrow().contains(video_id)
    }

    pub fn watched(&self) -> std::cell::Ref<'_, HashSet<String>> {
        self.0.watched.borrow()
    }

    fn mark_watched(&self, video_id: &str) {
        if video_id.is_empty() || !self.0.watched.borrow_mut().insert(video_id.to_string()) {
            return;
        }
        if let Err(e) = self.0.store.mark_watched(video_id) {
            self.toast(&e.to_string());
        }
        self.notify_view_changed();
    }

    pub fn is_unavailable(&self, video_id: &str) -> bool {
        self.0.unavailable.borrow().contains(video_id)
    }

    pub fn unavailable(&self) -> std::cell::Ref<'_, HashSet<String>> {
        self.0.unavailable.borrow()
    }

    /// Hides a video that YouTube will not show in this country, for good.
    pub(crate) fn mark_unavailable(&self, video_id: &str) {
        if !self.0.unavailable.borrow_mut().insert(video_id.to_string()) {
            return;
        }
        if let Err(e) = self.0.store.mark_unavailable(video_id) {
            self.toast(&e.to_string());
        }
        self.notify_view_changed();
    }

    /// Called when the order of videos, which were watched, or which are
    /// hidden changes.
    pub fn connect_view_changed(&self, f: impl Fn() + 'static) {
        self.0.view_changed.borrow_mut().push(Rc::new(f));
    }

    fn notify_view_changed(&self) {
        let listeners: Vec<_> = self.0.view_changed.borrow().clone();
        for listener in listeners {
            listener();
        }
    }

    pub fn is_subscribed(&self, channel_id: &str) -> bool {
        self.0.store.is_subscribed(channel_id).unwrap_or(false)
    }

    /// Subscribes or unsubscribes; returns whether subscribed now.
    pub fn toggle_subscription(&self, channel: &Channel) -> bool {
        let subscribed = self.is_subscribed(&channel.id);
        let result = if subscribed { self.0.store.unsubscribe(&channel.id) } else { self.0.store.subscribe(channel) };
        if let Err(e) = result {
            self.toast(&e.to_string());
        }
        let listeners: Vec<_> = self.0.subscriptions_changed.borrow().clone();
        for listener in listeners {
            listener();
        }
        !subscribed
    }

    pub fn connect_subscriptions_changed(&self, f: impl Fn() + 'static) {
        self.0.subscriptions_changed.borrow_mut().push(Rc::new(f));
    }
}

/// The setting that keeps the order of videos.
const SORT: &str = "sort";

/// "Subscribe" or "Unsubscribe", styled to match.
pub fn show_subscribed(button: &gtk::Button, subscribed: bool) {
    if subscribed {
        button.set_label("Unsubscribe");
        button.remove_css_class("suggested-action");
    } else {
        button.set_label("Subscribe");
        button.add_css_class("suggested-action");
    }
}
