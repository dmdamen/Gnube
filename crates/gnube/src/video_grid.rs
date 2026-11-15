//! A grid of video cards: thumbnail, length, title, channel.

use std::cell::RefCell;
use std::rc::Rc;

use gnube_core::model::VideoSummary;
use gnube_core::text;
use gtk::prelude::*;

use crate::app::App;

#[derive(Clone)]
pub struct VideoCard {
    pub button: gtk::Button,
    pub picture: gtk::Picture,
    pub title: gtk::Label,
    pub details: gtk::Label,
    pub duration: gtk::Label,
}

#[derive(Clone)]
pub struct VideoGrid {
    pub flow: gtk::FlowBox,
    cards: Rc<RefCell<Vec<VideoCard>>>,
    app: App,
}

impl VideoGrid {
    pub fn new(app: &App) -> VideoGrid {
        let flow = gtk::FlowBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .homogeneous(true)
            .min_children_per_line(1)
            .max_children_per_line(6)
            .column_spacing(12)
            .row_spacing(18)
            .valign(gtk::Align::Start)
            .margin_top(12)
            .margin_bottom(24)
            .margin_start(12)
            .margin_end(12)
            .build();
        VideoGrid { flow, cards: Rc::default(), app: app.clone() }
    }

    pub fn cards(&self) -> Vec<VideoCard> {
        self.cards.borrow().clone()
    }

    pub fn set_videos(&self, videos: &[VideoSummary]) {
        self.flow.remove_all();
        let cards: Vec<VideoCard> = videos.iter().map(|v| self.card(v)).collect();
        for card in &cards {
            self.flow.append(&card.button);
        }
        *self.cards.borrow_mut() = cards;
    }

    fn card(&self, video: &VideoSummary) -> VideoCard {
        // Pictures ask for their full size; cards are a fixed 16:9.
        let picture = gtk::Picture::builder()
            .content_fit(gtk::ContentFit::Cover)
            .can_shrink(true)
            .height_request(CARD_WIDTH * 9 / 16)
            .css_classes(["thumbnail"])
            .build();
        picture.set_overflow(gtk::Overflow::Hidden);
        let duration = gtk::Label::builder()
            .label(video.duration.map(text::duration).unwrap_or_default())
            .visible(video.duration.is_some())
            .halign(gtk::Align::End)
            .valign(gtk::Align::End)
            .margin_end(6)
            .margin_bottom(6)
            .css_classes(["duration", "caption", "numeric"])
            .build();
        let overlay = gtk::Overlay::builder().child(&picture).build();
        overlay.add_overlay(&duration);
        let title = gtk::Label::builder()
            .label(&video.title)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .lines(2)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .xalign(0.0)
            .css_classes(["heading"])
            .build();
        let mut parts = vec![video.channel.clone()];
        parts.extend(video.views.map(text::views));
        let details = gtk::Label::builder()
            .label(parts.join(" · "))
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["dim-label", "caption"])
            .build();
        let column = gtk::Box::new(gtk::Orientation::Vertical, 6);
        column.append(&overlay);
        column.append(&title);
        column.append(&details);
        let button =
            gtk::Button::builder().child(&clamp(&column, CARD_WIDTH)).css_classes(["flat", "video-card"]).build();
        button.set_tooltip_text(Some(&video.title));
        self.app.thumbnails().set(&picture, video.thumbnail.as_deref());
        let (app, video) = (self.app.clone(), video.clone());
        button.connect_clicked(move |_| app.open_video(video.clone()));
        VideoCard { button, picture, title, details, duration }
    }
}

const CARD_WIDTH: i32 = 256;

/// `child`, no wider than `width` however much it would like.
pub fn clamp(child: &impl IsA<gtk::Widget>, width: i32) -> adw::Clamp {
    adw::Clamp::builder().maximum_size(width).tightening_threshold(width).child(child).build()
}

/// A grid that scrolls.
pub fn scrolled(child: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(child).build()
}
