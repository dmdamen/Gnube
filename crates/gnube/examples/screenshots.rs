//! Drives Gnube against the real YouTube in a headless compositor and saves
//! screenshots of each page to `target/screenshots/` (`./dev.sh screenshots`).
//! Doubles as an end-to-end check: it fails if any step does not work.

use std::path::Path;
use std::time::{Duration, Instant};

use adw::prelude::*;
use gnube::context::Context;
use gnube::window::Window;
use gnube_core::model::VideoSummary;
use gtk::glib;

fn wait_until(what: &str, seconds: u64, mut done: impl FnMut() -> bool) {
    let ctx = glib::MainContext::default();
    let deadline = Instant::now() + Duration::from_secs(seconds);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for: {what}");
        ctx.iteration(false);
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn pump(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    wait_until("pump", 60, || Instant::now() >= end);
}

fn shot(window: &adw::ApplicationWindow, name: &str) {
    pump(300);
    let paintable = gtk::WidgetPaintable::new(Some(window));
    let mut node = None;
    wait_until("window drawn", 10, || {
        let snapshot = gtk::Snapshot::new();
        paintable.snapshot(&snapshot, window.width() as f64, window.height() as f64);
        node = snapshot.to_node();
        node.is_some()
    });
    let node = node.unwrap();
    let texture = window.renderer().expect("realized").render_texture(&node, None);
    let dir = Path::new("target/screenshots");
    std::fs::create_dir_all(dir).unwrap();
    texture.save_to_png(dir.join(format!("{name}.png"))).unwrap();
    println!("saved target/screenshots/{name}.png");
}

fn main() {
    gtk::init().unwrap();
    adw::init().unwrap();
    if std::env::args().any(|a| a == "--dark") {
        adw::StyleManager::default().set_color_scheme(adw::ColorScheme::ForceDark);
    }
    let dir = tempfile::tempdir().unwrap();
    let ctx = Context {
        database: dir.path().join("gnube.db"),
        downloads: dir.path().join("Videos"),
        cache: dir.path().join("cache"),
        audio_sink: "fakesink sync=true".into(),
        ..Context::system()
    };
    let w = Window::new(ctx);
    w.window.set_default_size(1280, 820);
    w.window.present();

    let s = &w.search;
    shot(&w.window, "start");
    s.entry.set_text("GNOME desktop");
    s.entry.emit_activate();
    wait_until("search results", 60, || s.stack.visible_child_name().unwrap() == "results");
    let cards = s.grid.cards();
    println!("search: {} results, first: {}", cards.len(), cards[0].title.text());
    wait_until("thumbnails", 30, || cards.iter().take(8).all(|c| c.picture.paintable().is_some()));
    shot(&w.window, "search");

    w.app.open_video(VideoSummary { id: "aqz-KE-bpKQ".into(), ..Default::default() });
    let page = w.app.video_page().unwrap();
    wait_until("video info", 60, || page.stack.visible_child_name().unwrap() != "loading");
    assert_eq!(page.stack.visible_child_name().unwrap(), "video", "{:?}", page.error.description());
    let started = Instant::now();
    while page.play.icon_name().unwrap() != "media-playback-pause-symbolic" {
        pump(500);
        if started.elapsed() > Duration::from_secs(60) || page.stack.visible_child_name().unwrap() == "error" {
            panic!(
                "not playing: page {:?} error {:?} position {:?} duration {:?} video {}",
                page.stack.visible_child_name(),
                page.error.description(),
                w.app.player().position(),
                w.app.player().duration(),
                w.app.player().has_video()
            );
        }
    }
    w.app.player().seek(30.0);
    wait_until("some playback", 60, || w.app.player().position().unwrap_or(0.0) > 31.0);
    println!("video: {} — playing at {:.1}s", page.title.text(), w.app.player().position().unwrap());
    page.play.emit_clicked();
    shot(&w.window, "video");

    page.download.emit_clicked();
    let dialog = page.download_dialog().unwrap();
    let labels: Vec<String> = dialog.rows.iter().map(|(r, _)| r.title().to_string()).collect();
    println!("download choices: {labels:?}");
    shot(&w.window, "download");
    dialog.dialog.close();
    w.nav.pop();

    // A short video, as video and as audio.
    w.app.open_video(VideoSummary { id: "jNQXAC9IVRw".into(), ..Default::default() });
    let page = w.app.video_page().unwrap();
    wait_until("short video", 60, || page.download.is_sensitive());
    page.subscribe.emit_clicked();
    page.download.emit_clicked();
    let dialog = page.download_dialog().unwrap();
    ActionRowExt::activate(&dialog.rows[0].0);
    page.download.emit_clicked();
    let dialog = page.download_dialog().unwrap();
    ActionRowExt::activate(&dialog.rows.last().unwrap().0);
    w.nav.pop();
    w.stack.set_visible_child_name("downloads");
    let d = &w.downloads_page;
    wait_until("downloads done", 180, || d.rows().len() == 2 && d.rows().iter().all(|r| !r.cancel.is_visible()));
    for r in d.rows() {
        println!("download: {} — {}", r.title.text(), r.status.text());
    }
    shot(&w.window, "downloads");

    w.stack.set_visible_child_name("library");
    wait_until("library", 10, || w.library.rows().len() == 2);
    shot(&w.window, "library");
    ActionRowExt::activate(&w.library.rows()[1].row);
    let page = w.app.video_page().unwrap();
    wait_until("offline playback", 30, || w.app.player().position().unwrap_or(0.0) > 1.0);
    println!("offline: playing {} from {}", page.title.text(), w.library.rows()[1].item.path.display());
    w.nav.pop();

    w.stack.set_visible_child_name("subscriptions");
    let subs = &w.subscriptions;
    println!("subscriptions: {} channels", subs.tiles().len());
    wait_until("logos", 60, || subs.tiles().iter().all(|t| t.avatar.custom_image().is_some()));
    shot(&w.window, "subscriptions");

    w.stack.set_visible_child_name("search");
    let s = &w.search;
    s.entry.set_text("");
    s.entry.emit_activate();
    wait_until("latest", 60, || s.stack.visible_child_name().unwrap() == "latest");
    println!("latest: {} videos", s.latest.cards().len());
    wait_until("latest thumbnails", 30, || s.latest.cards().iter().take(4).all(|c| c.picture.paintable().is_some()));
    shot(&w.window, "latest");
    println!("all good");
}
