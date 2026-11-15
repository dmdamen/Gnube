//! What every page shares: settings, storage, downloads, the player, and
//! the way to open a video.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gnube_core::model::{Channel, VideoSummary};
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
        App(Rc::new(Inner {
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
