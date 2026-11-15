//! The channels you follow, as logos with names, like files in a folder.
//! Picking one shows its videos; their newest videos together are on the
//! search page.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use adw::prelude::*;
use gnube_core::model::Channel;
use gtk::glib;

use crate::app::App;
use crate::video_grid::scrolled;

/// A channel: its logo and name, and a menu to unsubscribe.
#[derive(Clone)]
pub struct ChannelTile {
    pub channel_id: String,
    pub button: gtk::Button,
    pub avatar: adw::Avatar,
    pub name: gtk::Label,
    /// Opens the menu (right click, or a long press).
    pub context: gtk::GestureClick,
    pub menu: gtk::Popover,
    pub unsubscribe: gtk::Button,
}

/// Told which channel was picked.
type Listener = dyn Fn(&Channel);

#[derive(Clone)]
pub struct SubscriptionsPage {
    pub widget: gtk::Box,
    /// "empty" or "channels".
    pub stack: gtk::Stack,
    pub flow: gtk::FlowBox,
    tiles: Rc<RefCell<Vec<ChannelTile>>>,
    open: Rc<RefCell<Vec<Rc<Listener>>>>,
    /// Channels whose logo was already looked up this session.
    looked_up: Rc<RefCell<HashSet<String>>>,
    app: App,
}

impl SubscriptionsPage {
    pub fn new(app: &App) -> SubscriptionsPage {
        let empty = adw::StatusPage::builder()
            .icon_name("starred-symbolic")
            .title("No Subscriptions")
            .description("Subscribe from a video, or search for a channel by its @name or link.")
            .build();
        let flow = gtk::FlowBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .homogeneous(true)
            .min_children_per_line(2)
            .max_children_per_line(12)
            .column_spacing(6)
            .row_spacing(12)
            .valign(gtk::Align::Start)
            .margin_top(18)
            .margin_bottom(18)
            .margin_start(18)
            .margin_end(18)
            .build();
        let stack = gtk::Stack::builder().vexpand(true).build();
        stack.add_named(&empty, Some("empty"));
        stack.add_named(&scrolled(&flow), Some("channels"));
        let widget = gtk::Box::new(gtk::Orientation::Vertical, 0);
        widget.append(&stack);

        let page = SubscriptionsPage {
            widget,
            stack,
            flow,
            tiles: Rc::default(),
            open: Rc::default(),
            looked_up: Rc::default(),
            app: app.clone(),
        };
        let p = page.clone();
        app.connect_subscriptions_changed(move || p.reload());
        page.reload();
        page
    }

    pub fn tiles(&self) -> Vec<ChannelTile> {
        self.tiles.borrow().clone()
    }

    /// Shows the channels again, from the store.
    pub fn reload(&self) {
        self.flow.remove_all();
        let channels = self.app.store().subscriptions().unwrap_or_default();
        let tiles: Vec<ChannelTile> = channels.iter().map(|c| self.tile(c)).collect();
        for t in &tiles {
            self.flow.append(&t.button);
        }
        self.stack.set_visible_child_name(if tiles.is_empty() { "empty" } else { "channels" });
        *self.tiles.borrow_mut() = tiles.clone();
        for (channel, tile) in channels.into_iter().zip(tiles) {
            match &channel.avatar {
                Some(url) => self.app.thumbnails().set_avatar(&tile.avatar, url),
                None => self.look_up_avatar(channel),
            }
        }
    }

    /// Called with the channel the user picked.
    pub fn connect_open(&self, f: impl Fn(&Channel) + 'static) {
        self.open.borrow_mut().push(Rc::new(f));
    }

    /// Channels subscribed to from a video do not have their logo yet.
    fn look_up_avatar(&self, channel: Channel) {
        if !self.looked_up.borrow_mut().insert(channel.id.clone()) {
            return;
        }
        let (app, tiles) = (self.app.clone(), self.tiles.clone());
        glib::spawn_future_local(async move {
            let Ok(Channel { avatar: Some(url), .. }) = crate::youtube::channel(app.ctx(), &channel.url()).await else {
                return;
            };
            if let Err(e) = app.store().set_avatar(&channel.id, &url) {
                app.toast(&e.to_string());
            }
            // The tiles may have been made again in the meantime.
            for tile in tiles.borrow().iter().filter(|t| t.channel_id == channel.id) {
                app.thumbnails().set_avatar(&tile.avatar, &url);
            }
        });
    }

    fn tile(&self, channel: &Channel) -> ChannelTile {
        let avatar = adw::Avatar::builder().size(96).text(&channel.name).show_initials(true).build();
        let name = gtk::Label::builder()
            .label(&channel.name)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .lines(2)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .justify(gtk::Justification::Center)
            .max_width_chars(14)
            .build();
        let column = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(8).margin_top(6).build();
        column.append(&avatar);
        column.append(&name);
        let button = gtk::Button::builder().child(&column).css_classes(["flat"]).tooltip_text(&channel.name).build();

        let unsubscribe = gtk::Button::builder().label("Unsubscribe").css_classes(["flat"]).build();
        let menu = gtk::Popover::builder().child(&unsubscribe).has_arrow(true).build();
        menu.set_parent(&button);
        let m = menu.clone();
        button.connect_destroy(move |_| m.unparent());
        let context = gtk::GestureClick::builder().button(gtk::gdk::BUTTON_SECONDARY).build();
        let m = menu.clone();
        context.connect_pressed(move |_, _, _, _| m.popup());
        button.add_controller(context.clone());
        let long = gtk::GestureLongPress::builder().touch_only(true).build();
        let m = menu.clone();
        long.connect_pressed(move |_, _, _| m.popup());
        button.add_controller(long);

        let (app, c, m) = (self.app.clone(), channel.clone(), menu.clone());
        unsubscribe.connect_clicked(move |_| {
            m.popdown();
            app.toggle_subscription(&c);
        });
        let (open, c) = (self.open.clone(), channel.clone());
        button.connect_clicked(move |_| {
            let listeners: Vec<_> = open.borrow().clone();
            for listener in listeners {
                listener(&c);
            }
        });
        ChannelTile { channel_id: channel.id.clone(), button, avatar, name, context, menu, unsubscribe }
    }
}
