//! Downloaded videos, to watch without a connection.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gnube_core::store::LibraryItem;
use gnube_core::text;
use gtk::gio;

use crate::app::App;

#[derive(Clone)]
pub struct LibraryRow {
    pub row: adw::ActionRow,
    pub item: LibraryItem,
    pub remove: gtk::Button,
}

#[derive(Clone)]
pub struct LibraryPage {
    pub widget: gtk::Box,
    /// "empty" or "list".
    pub stack: gtk::Stack,
    pub list: gtk::ListBox,
    rows: Rc<RefCell<Vec<LibraryRow>>>,
    app: App,
}

impl LibraryPage {
    pub fn new(app: &App) -> LibraryPage {
        let empty = adw::StatusPage::builder()
            .icon_name("folder-videos-symbolic")
            .title("Nothing Downloaded Yet")
            .description("Downloaded videos show up here and play without a connection.")
            .build();
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .valign(gtk::Align::Start)
            .margin_top(12)
            .margin_bottom(24)
            .margin_start(12)
            .margin_end(12)
            .build();
        let clamp = adw::Clamp::builder().maximum_size(900).child(&list).build();
        let stack = gtk::Stack::builder().vexpand(true).build();
        stack.add_named(&empty, Some("empty"));
        stack.add_named(&crate::video_grid::scrolled(&clamp), Some("list"));
        let widget = gtk::Box::new(gtk::Orientation::Vertical, 0);
        widget.append(&stack);
        let page = LibraryPage { widget, stack, list, rows: Rc::default(), app: app.clone() };
        let p = page.clone();
        app.downloads().connect_saved(move || p.refresh());
        let p = page.clone();
        page.widget.connect_map(move |_| p.refresh());
        page.refresh();
        page
    }

    pub fn rows(&self) -> Vec<LibraryRow> {
        self.rows.borrow().clone()
    }

    /// Reloads the list, forgetting files that were deleted.
    pub fn refresh(&self) {
        let store = self.app.store();
        let items = store.forget_missing().and_then(|_| store.library()).unwrap_or_else(|e| {
            self.app.toast(&e.to_string());
            Vec::new()
        });
        self.list.remove_all();
        let rows: Vec<LibraryRow> = items.into_iter().map(|item| self.row(item)).collect();
        for r in &rows {
            self.list.append(&r.row);
        }
        self.stack.set_visible_child_name(if rows.is_empty() { "empty" } else { "list" });
        *self.rows.borrow_mut() = rows;
    }

    fn row(&self, item: LibraryItem) -> LibraryRow {
        let v = &item.video;
        let mut subtitle = vec![v.channel.clone()];
        subtitle.extend(v.duration.map(text::duration));
        subtitle.push(if item.audio_only { "Audio" } else { "Video" }.into());
        let row = adw::ActionRow::builder()
            .title(&v.title)
            .subtitle(subtitle.join(" · "))
            .use_markup(false)
            .activatable(true)
            .build();
        let picture = gtk::Picture::builder()
            .content_fit(gtk::ContentFit::Cover)
            .can_shrink(true)
            .height_request(63)
            .valign(gtk::Align::Center)
            .css_classes(["thumbnail"])
            .build();
        picture.set_overflow(gtk::Overflow::Hidden);
        self.app.thumbnails().set(&picture, v.thumbnail.as_deref());
        let thumb = crate::video_grid::clamp(&picture, 112);
        thumb.set_margin_top(6);
        thumb.set_margin_bottom(6);
        row.add_prefix(&thumb);
        let remove = gtk::Button::builder()
            .icon_name("user-trash-symbolic")
            .tooltip_text("Delete")
            .valign(gtk::Align::Center)
            .css_classes(["flat", "circular"])
            .build();
        row.add_suffix(&remove);
        let (app, i) = (self.app.clone(), item.clone());
        row.connect_activated(move |_| app.open_file(i.clone()));
        let (page, i) = (self.clone(), item.clone());
        remove.connect_clicked(move |_| page.delete(&i));
        LibraryRow { row, item, remove }
    }

    fn delete(&self, item: &LibraryItem) {
        let trashed = gio::File::for_path(&item.path).trash(gio::Cancellable::NONE);
        if trashed.is_err() {
            let _ = std::fs::remove_file(&item.path);
        }
        if let Err(e) = self.app.store().remove_download(&item.path) {
            self.app.toast(&e.to_string());
        }
        self.app.toast(&format!("Deleted “{}”", item.video.title));
        self.refresh();
    }
}
