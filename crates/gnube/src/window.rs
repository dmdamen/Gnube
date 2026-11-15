//! The main window: Search, Subscriptions, Downloads and Library, with
//! videos opening on top.

use adw::prelude::*;
use gtk::{gdk, gio};

use crate::app::App;
use crate::context::Context;
use crate::downloads_page::DownloadsPage;
use crate::library_page::LibraryPage;
use crate::search_page::SearchPage;
use crate::subscriptions_page::SubscriptionsPage;

pub struct Window {
    pub window: adw::ApplicationWindow,
    pub nav: adw::NavigationView,
    pub stack: adw::ViewStack,
    pub search: SearchPage,
    pub subscriptions: SubscriptionsPage,
    pub downloads_page: DownloadsPage,
    pub library: LibraryPage,
    pub app: App,
}

impl Window {
    pub fn new(ctx: Context) -> Window {
        load_css();
        let window = adw::ApplicationWindow::builder().title("Gnube").default_width(1100).default_height(760).build();
        let nav = adw::NavigationView::new();
        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&nav));
        window.set_content(Some(&toasts));
        let app = App::new(ctx, &window, &nav, &toasts);

        let search = SearchPage::new(&app);
        let subscriptions = SubscriptionsPage::new(&app);
        let downloads_page = DownloadsPage::new(&app);
        let library = LibraryPage::new(&app);
        let stack = adw::ViewStack::new();
        stack.add_titled_with_icon(&search.widget, Some("search"), "Search", "system-search-symbolic");
        stack.add_titled_with_icon(&subscriptions.widget, Some("subscriptions"), "Subscriptions", "starred-symbolic");
        stack.add_titled_with_icon(&downloads_page.widget, Some("downloads"), "Downloads", "folder-download-symbolic");
        stack.add_titled_with_icon(&library.widget, Some("library"), "Library", "folder-videos-symbolic");

        let (s, st) = (search.clone(), stack.clone());
        subscriptions.connect_open(move |channel| {
            st.set_visible_child_name("search");
            s.open_channel(channel);
        });

        let header = adw::HeaderBar::builder()
            .title_widget(&adw::ViewSwitcher::builder().stack(&stack).policy(adw::ViewSwitcherPolicy::Wide).build())
            .build();
        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&header);
        toolbar.set_content(Some(&stack));
        nav.add(&adw::NavigationPage::builder().child(&toolbar).title("Gnube").tag("main").build());

        // A finished download marks the Downloads tab until it is looked at.
        let (s, page) = (stack.clone(), stack.page(&downloads_page.widget));
        app.downloads().connect_saved(move || {
            if s.visible_child_name().as_deref() != Some("downloads") {
                page.set_needs_attention(true);
            }
        });
        let page = stack.page(&downloads_page.widget);
        stack.connect_visible_child_name_notify(move |s| {
            if s.visible_child_name().as_deref() == Some("downloads") {
                page.set_needs_attention(false);
            }
        });

        let w = Window { window, nav, stack, search, subscriptions, downloads_page, library, app };
        w.add_actions();
        let app = w.app.clone();
        w.window.connect_close_request(move |_| {
            app.downloads().cancel_all();
            if let Some(page) = app.video_page() {
                page.close();
            }
            gtk::glib::Propagation::Proceed
        });
        w
    }

    fn add_actions(&self) {
        let search = gio::SimpleAction::new("search", None);
        let (stack, entry) = (self.stack.clone(), self.search.entry.clone());
        let nav = self.nav.clone();
        search.connect_activate(move |_, _| {
            nav.pop_to_tag("main");
            stack.set_visible_child_name("search");
            entry.grab_focus();
        });
        let play = gio::SimpleAction::new("play-pause", None);
        let app = self.app.clone();
        play.connect_activate(move |_, _| {
            if let Some(page) = app.video_page() {
                page.play_pause();
            }
        });
        let fullscreen = gio::SimpleAction::new("fullscreen", None);
        let app = self.app.clone();
        fullscreen.connect_activate(move |_, _| {
            if let Some(page) = app.video_page() {
                page.toggle_fullscreen();
            }
        });
        for action in [search, play, fullscreen] {
            self.window.add_action(&action);
        }
    }
}

fn load_css() {
    let provider = gtk::CssProvider::new();
    provider.load_from_string(include_str!("style.css"));
    if let Some(display) = gdk::Display::default() {
        gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    }
}
