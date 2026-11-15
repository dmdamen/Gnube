//! The main window: Search, Subscriptions, Downloads and Library, with
//! videos opening on top.

use adw::prelude::*;
use gnube_core::sort::Sort;
use gtk::{gdk, gio, glib};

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
    /// Chooses the order of videos; only shown with them.
    pub sort_button: gtk::MenuButton,
    /// The tabs in the header.
    pub switcher: adw::ViewSwitcher,
    /// Notices clicks on the tab already shown, which the tabs ignore.
    pub switcher_click: gtk::GestureClick,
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

        let s = search.clone();
        stack.connect_visible_child_name_notify(move |st| {
            if st.visible_child_name().as_deref() == Some("search") {
                s.shown();
            }
        });
        let (s, st) = (search.clone(), stack.clone());
        subscriptions.connect_open(move |channel| {
            st.set_visible_child_name("search");
            s.open_channel(channel);
        });

        let switcher = adw::ViewSwitcher::builder().stack(&stack).policy(adw::ViewSwitcherPolicy::Wide).build();
        let header = adw::HeaderBar::builder().title_widget(&switcher).build();
        // Clicking Search while on it goes back to the latest videos. Seen
        // before the tab's own button takes the click, which would cancel
        // this gesture's release.
        let switcher_click = gtk::GestureClick::builder().propagation_phase(gtk::PropagationPhase::Capture).build();
        let (st, s, sw) = (stack.clone(), search.clone(), switcher.clone());
        switcher_click.connect_pressed(move |_, _, x, y| {
            let on_active_tab = sw
                .pick(x, y, gtk::PickFlags::DEFAULT)
                .and_then(|w| w.ancestor(gtk::ToggleButton::static_type()))
                .and_then(|b| b.downcast::<gtk::ToggleButton>().ok())
                .is_some_and(|b| b.is_active());
            if on_active_tab && st.visible_child_name().as_deref() == Some("search") {
                s.go_home();
            }
        });
        switcher.add_controller(switcher_click.clone());
        let menu = gio::Menu::new();
        for (label, sort) in
            [("Newest", Sort::Newest), ("Most Viewed", Sort::MostViewed), ("Unwatched First", Sort::Unwatched)]
        {
            menu.append(Some(label), Some(&format!("win.sort::{}", sort.key())));
        }
        let sort_button = gtk::MenuButton::builder()
            .icon_name("view-sort-descending-symbolic")
            .tooltip_text("Sort Videos")
            .menu_model(&menu)
            .build();
        header.pack_start(&sort_button);
        let b = sort_button.clone();
        let show_sort = move |s: &adw::ViewStack| b.set_visible(s.visible_child_name().as_deref() == Some("search"));
        show_sort(&stack);
        stack.connect_visible_child_name_notify(show_sort);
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

        let w = Window {
            window,
            nav,
            stack,
            search,
            subscriptions,
            downloads_page,
            library,
            sort_button,
            switcher,
            switcher_click,
            app,
        };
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
        let sort =
            gio::SimpleAction::new_stateful("sort", Some(glib::VariantTy::STRING), &self.app.sort().key().to_variant());
        let app = self.app.clone();
        sort.connect_activate(move |action, key| {
            if let Some(sort) = key.and_then(|k| k.str()).and_then(Sort::from_key) {
                action.set_state(&sort.key().to_variant());
                app.set_sort(sort);
            }
        });
        for action in [search, play, fullscreen, sort] {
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
