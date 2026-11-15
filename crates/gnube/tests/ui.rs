//! UI and integration tests, run against a headless Wayland compositor (see
//! `./dev.sh`). GTK must run on one thread, so this uses its own harness
//! (`harness = false`) and runs every test in turn on the main thread.
//!
//! yt-dlp is replaced by `tests/fake-yt-dlp`, YouTube's thumbnail and feed
//! servers by a small HTTP server, and video streams by files generated here.

use std::cell::RefCell;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use adw::prelude::*;
use gnube::context::Context;
use gnube::player::{Player, PlayerEvent};
use gnube::window::Window;
use gnube_core::download::{AudioFormat, Kind};
use gnube_core::model::{Channel, VideoSummary};
use gnube_core::queue::State;
use gst::prelude::*;
use gtk::{gdk, gio, glib};

const ZOO: &str = "jNQXAC9IVRw";

/// Shared by all tests: media files and the HTTP server.
struct World {
    media: PathBuf,
    http: String,
    hits: Arc<AtomicUsize>,
    _dir: tempfile::TempDir,
}

struct Env {
    world: Rc<World>,
    dir: tempfile::TempDir,
}

impl Env {
    fn new(world: &Rc<World>) -> Self {
        Env { world: world.clone(), dir: tempfile::tempdir().unwrap() }
    }

    fn context(&self) -> Context {
        let fake = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fake-yt-dlp");
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../gnube-core/fixtures");
        Context {
            ytdlp: vec![
                fake.to_string_lossy().into(),
                fixtures.to_string_lossy().into(),
                self.world.http.clone(),
                self.world.media.to_string_lossy().into(),
            ],
            feed_base: format!("{}/feeds/videos.xml", self.world.http),
            database: self.dir.path().join("data/gnube.db"),
            downloads: self.dir.path().join("Videos/Gnube"),
            cache: self.dir.path().join("cache"),
            audio_sink: "fakesink sync=true".into(),
            max_height: 1080,
            max_downloads: 2,
        }
    }

    fn window(&self) -> Window {
        let w = Window::new(self.context());
        w.window.present();
        w
    }
}

/// Runs the main loop until `done` holds (or fails after 15 s).
fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let ctx = glib::MainContext::default();
    let deadline = Instant::now() + Duration::from_secs(15);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for: {what}");
        ctx.iteration(false);
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Runs the main loop for a while.
fn pump(ms: u64) {
    let ctx = glib::MainContext::default();
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        ctx.iteration(false);
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn block_on<T: 'static>(f: impl std::future::Future<Output = T> + 'static) -> T {
    let result = Rc::new(RefCell::new(None));
    let r = result.clone();
    glib::spawn_future_local(async move {
        *r.borrow_mut() = Some(f.await);
    });
    wait_until("future", || result.borrow().is_some());
    result.take().unwrap()
}

fn text(label: &gtk::Label) -> String {
    label.text().to_string()
}

// ---------------------------------------------------------------- setup

fn make_media(dir: &Path) {
    let make = |name: &str, desc: &str| {
        let path = dir.join(name);
        let pipeline = gst::parse::launch(&desc.replace("{out}", &path.to_string_lossy())).unwrap();
        pipeline.set_state(gst::State::Playing).unwrap();
        let bus = pipeline.bus().unwrap();
        let msg = bus
            .timed_pop_filtered(gst::ClockTime::from_seconds(30), &[gst::MessageType::Eos, gst::MessageType::Error])
            .unwrap();
        assert!(matches!(msg.view(), gst::MessageView::Eos(_)), "making {name}: {msg:?}");
        pipeline.set_state(gst::State::Null).unwrap();
    };
    let video = "videotestsrc num-buffers=60 ! video/x-raw,width=320,height=240,framerate=30/1 ! vp8enc deadline=1";
    let audio = "audiotestsrc num-buffers=100 ! audio/x-raw,rate=48000 ! audioconvert ! opusenc";
    make("242.webm", &format!("{video} ! webmmux ! filesink location={{out}}"));
    make("251.webm", &format!("{audio} ! webmmux ! filesink location={{out}}"));
    make(
        "18.webm",
        &format!("webmmux name=mux ! filesink location={{out}} {video} ! queue ! mux. {audio} ! queue ! mux."),
    );
}

/// Serves `/thumb/<id>.png`, `/feeds/videos.xml?channel_id=…`, and the test
/// media like YouTube's stream servers do at their worst: `/flaky/<id>`
/// refuses the first two requests (403), `/forbidden/<id>` every one.
/// 404 otherwise.
fn serve(png: Vec<u8>, media: PathBuf, http: String, hits: Arc<AtomicUsize>, listener: TcpListener) {
    let mut refused = std::collections::HashMap::<String, u32>::new();
    let feed = include_str!("../../gnube-core/fixtures/feed.xml").replace("https://i3.ytimg.com", &http);
    for stream in listener.incoming() {
        let Ok(mut stream) = stream else { continue };
        hits.fetch_add(1, Ordering::SeqCst);
        let mut request = String::new();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        reader.read_line(&mut request).unwrap();
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                break;
            }
        }
        let path = request.split_whitespace().nth(1).unwrap_or("").to_string();
        let (status, body, kind): (&str, Vec<u8>, &str) = if path.starts_with("/thumb/") {
            ("200 OK", png.clone(), "image/png")
        } else if path.starts_with("/feeds/videos.xml?channel_id=UC") {
            ("200 OK", feed.clone().into_bytes(), "application/atom+xml")
        } else if path.starts_with("/forbidden/") {
            ("403 Forbidden", b"no".to_vec(), "text/plain")
        } else if let Some(id) = path.strip_prefix("/flaky/") {
            let count = refused.entry(id.to_string()).or_default();
            *count += 1;
            match *count {
                1 | 2 => ("403 Forbidden", b"not yet".to_vec(), "text/plain"),
                _ => ("200 OK", std::fs::read(media.join(format!("{id}.webm"))).unwrap(), "video/webm"),
            }
        } else {
            ("404 Not Found", b"nope".to_vec(), "text/plain")
        };
        let head = format!(
            "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let _ = stream.write_all(head.as_bytes());
        let _ = stream.write_all(&body);
    }
}

fn world() -> Rc<World> {
    let dir = tempfile::tempdir().unwrap();
    let media = dir.path().join("media");
    std::fs::create_dir_all(&media).unwrap();
    make_media(&media);
    let png = gdk::MemoryTexture::new(
        4,
        3,
        gdk::MemoryFormat::R8g8b8a8,
        &glib::Bytes::from_owned(vec![200u8; 4 * 3 * 4]),
        16,
    )
    .save_to_png_bytes()
    .to_vec();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let http = format!("http://{}", listener.local_addr().unwrap());
    let hits = Arc::new(AtomicUsize::new(0));
    let (h, s, m) = (hits.clone(), http.clone(), media.clone());
    std::thread::spawn(move || serve(png, m, s, h, listener));
    Rc::new(World { media, http, hits, _dir: dir })
}

// ---------------------------------------------------------------- processes and data

fn processes(world: &Rc<World>) {
    let env = Env::new(world);
    let argv = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(block_on(gnube::process::output(argv(&["sh", "-c", "echo hi"]))), Ok("hi\n".into()));
    assert_eq!(
        block_on(gnube::process::output(argv(&["sh", "-c", "echo 'ERROR: [x] y: nope' >&2; exit 1"]))),
        Err("nope".into())
    );
    let missing = block_on(gnube::process::output(argv(&["/no/such/program"])));
    assert!(missing.unwrap_err().starts_with("Could not start /no/such/program"));

    let lines = Rc::new(RefCell::new(Vec::new()));
    let exit = Rc::new(RefCell::new(None));
    let (l, e) = (lines.clone(), exit.clone());
    gnube::process::spawn_lines(
        &argv(&["sh", "-c", "echo one; echo two >&2; printf three; exit 3"]),
        move |line| l.borrow_mut().push(line.to_string()),
        move |ok| *e.borrow_mut() = Some(ok),
    )
    .unwrap();
    wait_until("process exit", || exit.borrow().is_some());
    assert_eq!(*lines.borrow(), ["one", "two", "three"]);
    assert_eq!(*exit.borrow(), Some(false));
    assert!(gnube::process::spawn_lines(&argv(&["/no/such"]), |_| {}, |_| {}).is_err());

    let ctx = env.context();
    let c = ctx.clone();
    let found = block_on(async move { gnube::youtube::search(&c, "zoo").await }).unwrap();
    assert_eq!(found.len(), 3);
    let c = ctx.clone();
    let err = block_on(async move { gnube::youtube::search(&c, "fail").await });
    assert_eq!(err, Err("Unable to download webpage: offline".into()));
    let c = ctx.clone();
    let info = block_on(async move { gnube::youtube::info(&c, "https://youtu.be/x").await }).unwrap();
    assert_eq!(info.summary.title, "Me at the zoo");
    let c = ctx.clone();
    let channel = block_on(async move { gnube::youtube::channel(&c, "@GNOMEDesktop").await }).unwrap();
    assert_eq!(channel.name, "GNOME");
    let c = ctx.clone();
    let err = block_on(async move { gnube::youtube::channel(&c, "nochannel").await });
    assert_eq!(err, Err("This channel does not exist".into()));
    let c = ctx.clone();
    let feed = block_on(async move { gnube::youtube::feed(&c, "UCH9zoXlRn8iiaiSmuazAFZw").await }).unwrap();
    assert_eq!(feed.len(), 3);
    let c = ctx.clone();
    let err = block_on(async move { gnube::youtube::feed(&c, "nope").await }).unwrap_err();
    assert!(err.contains("404"), "{err}");

    let mut broken = ctx.clone();
    broken.feed_base = "http://127.0.0.1:1/feeds".into();
    let err = block_on(async move { gnube::youtube::feed(&broken, "UC1").await }).unwrap_err();
    assert!(err.starts_with("Could not reach YouTube"), "{err}");
    let mut weird = ctx.clone();
    weird.feed_base = "not a url".into();
    assert!(block_on(async move { gnube::youtube::feed(&weird, "UC1").await }).is_err());

    // Several channels, one broken: the others still show.
    let channels = vec![
        Channel { id: "UCH9zoXlRn8iiaiSmuazAFZw".into(), name: "GNOME".into(), avatar: None },
        Channel { id: "broken".into(), name: "Broken".into(), avatar: None },
    ];
    let c = ctx.clone();
    let ch = channels.clone();
    let merged = block_on(async move { gnube::youtube::subscriptions_feed(&c, &ch).await }).unwrap();
    assert_eq!(merged.len(), 3);
    let c = ctx.clone();
    let err = block_on(async move { gnube::youtube::subscriptions_feed(&c, &channels[1..]).await });
    assert!(err.is_err());
    let c = ctx.clone();
    let none = block_on(async move { gnube::youtube::subscriptions_feed(&c, &[]).await });
    assert_eq!(none, Ok(vec![]));
}

fn thumbnails(world: &Rc<World>) {
    let env = Env::new(world);
    let cache = env.dir.path().join("thumbs");
    let thumbs = gnube::thumbnails::Thumbnails::new(cache.clone());
    let picture = gtk::Picture::new();
    let url = format!("{}/thumb/a.png", world.http);
    thumbs.set(&picture, Some(&url));
    wait_until("thumbnail", || picture.paintable().is_some());
    assert_eq!(picture.paintable().unwrap().intrinsic_width(), 4);

    // From memory, then from disk, without asking the server again.
    let before = world.hits.load(Ordering::SeqCst);
    let p2 = gtk::Picture::new();
    thumbs.set(&p2, Some(&url));
    assert!(p2.paintable().is_some());
    let fresh = gnube::thumbnails::Thumbnails::new(cache);
    let p3 = gtk::Picture::new();
    fresh.set(&p3, Some(&url));
    wait_until("disk cache", || p3.paintable().is_some());
    assert_eq!(world.hits.load(Ordering::SeqCst), before);

    // Broken pictures and no picture leave the placeholder alone.
    let p4 = gtk::Picture::new();
    thumbs.set(&p4, Some(&format!("{}/nothing.png", world.http)));
    thumbs.set(&p4, None);
    let p5 = gtk::Picture::new();
    thumbs.set(&p5, Some(&format!("{}/feeds/videos.xml?channel_id=UC1", world.http)));
    pump(300);
    assert!(p4.paintable().is_none() && p5.paintable().is_none());
}

fn uri(world: &World, id: &str) -> String {
    glib::filename_to_uri(world.media.join(format!("{id}.webm")), None).unwrap().to_string()
}

fn player(world: &Rc<World>) {
    let player = Player::new("fakesink sync=true");
    let events = Rc::new(RefCell::new(Vec::new()));
    let e = events.clone();
    player.connect_event(move |ev| e.borrow_mut().push(ev.clone()));
    let has = |ev: PlayerEvent| events.borrow().contains(&ev);

    player.open(&[uri(world, "242"), uri(world, "251")]);
    wait_until("ready", || has(PlayerEvent::Ready));
    assert!(player.has_video());
    assert!((player.duration().unwrap() - 2.0).abs() < 0.2, "{:?}", player.duration());
    player.play();
    wait_until("playing", || player.is_playing());
    wait_until("time passes", || player.position().unwrap_or(0.0) > 0.3);
    player.toggle();
    wait_until("paused", || !player.is_playing());
    player.seek(1.5);
    wait_until("seeked", || (player.position().unwrap_or(0.0) - 1.5).abs() < 0.2);
    player.set_volume(0.25);
    assert_eq!(player.volume(), 0.25);
    player.toggle();
    wait_until("end", || has(PlayerEvent::Ended));

    // A file with sound only.
    events.borrow_mut().clear();
    player.open(&[uri(world, "251")]);
    wait_until("audio ready", || has(PlayerEvent::Ready));
    assert!(!player.has_video());
    assert_eq!(player.volume(), 0.25, "volume is kept");

    // One file with both.
    events.borrow_mut().clear();
    player.open(&[uri(world, "18")]);
    wait_until("combined ready", || has(PlayerEvent::Ready));
    assert!(player.has_video());

    // YouTube sometimes refuses a fresh stream link for a few seconds.
    player.set_retry_delays(vec![Duration::from_millis(100); 3]);
    events.borrow_mut().clear();
    player.open(&[format!("{}/flaky/242", world.http), uri(world, "251")]);
    wait_until("ready after being refused", || has(PlayerEvent::Ready));
    assert!(player.has_video());
    assert!(!events.borrow().iter().any(|e| matches!(e, PlayerEvent::Error(_))), "{:?}", events.borrow());

    // When it keeps refusing: one clear error, and the sound stops too.
    events.borrow_mut().clear();
    player.open(&[format!("{}/forbidden/242", world.http), uri(world, "251")]);
    wait_until("refused", || events.borrow().iter().any(|e| matches!(e, PlayerEvent::Error(_))));
    pump(500);
    assert_eq!(
        *events.borrow(),
        [PlayerEvent::Error("YouTube refused to send this video. Try again in a minute.".into())]
    );
    assert!(player.paintable().is_none(), "stopped");

    events.borrow_mut().clear();
    player.open(&["file:///no/such/file.webm".into()]);
    wait_until("error", || events.borrow().iter().any(|e| matches!(e, PlayerEvent::Error(_))));
    player.stop();
    assert_eq!(player.position(), None);
    assert_eq!(player.duration(), None);
    player.seek(1.0);
    player.toggle();
    assert!(!player.is_playing());

    // Dropping a player that still plays shuts its streams down.
    let other = Player::new("fakesink sync=true");
    let ready = Rc::new(RefCell::new(false));
    let r = ready.clone();
    other.connect_event(move |ev| *r.borrow_mut() |= *ev == PlayerEvent::Ready);
    other.open(&[uri(world, "251")]);
    wait_until("other ready", || *ready.borrow());
    drop(other);
    pump(200);
}

fn summary(id: &str) -> VideoSummary {
    VideoSummary {
        id: id.into(),
        title: format!("Video {id}"),
        channel: "Chan".into(),
        channel_id: Some("UCH9zoXlRn8iiaiSmuazAFZw".into()),
        thumbnail: Some("https://i.ytimg.com/vi/x/hq.jpg".into()),
        ..Default::default()
    }
}

fn downloads(world: &Rc<World>) {
    let env = Env::new(world);
    let ctx = env.context();
    let store = Rc::new(gnube_core::store::Store::open(&ctx.database).unwrap());
    let downloads = gnube::downloads::Downloads::new(ctx.clone(), store.clone());
    let changes = Rc::new(AtomicUsize::new(0));
    let c = changes.clone();
    downloads.connect_changed(move || {
        c.fetch_add(1, Ordering::SeqCst);
    });
    let state = |id| downloads.job(id).unwrap().state;

    let video = downloads.add(summary("videovideo1"), Kind::Video { height: 720 });
    let mp3 = downloads.add(summary("audioaudio1"), Kind::Audio(AudioFormat::Mp3));
    let slow = downloads.add(summary("slowslowslo"), Kind::Audio(AudioFormat::M4a));
    assert_eq!(state(slow), State::Queued, "only two at a time");
    wait_until("both done", || state(video).is_finished() && state(mp3).is_finished());
    let file = ctx.downloads.join("Video videovideo1 [videovideo1].mkv");
    assert_eq!(state(video), State::Done(file.clone()));
    assert!(file.exists());
    assert!(changes.load(Ordering::SeqCst) >= 4);

    let library = store.library().unwrap();
    assert_eq!(library.len(), 2);
    let item = library.iter().find(|i| i.video.id == "audioaudio1").unwrap();
    assert!(item.audio_only);
    assert!(item.path.ends_with("Video audioaudio1 [audioaudio1].mp3"));
    assert!(!library.iter().find(|i| i.video.id == "videovideo1").unwrap().audio_only);

    // The slow one started when a slot freed up; cancel it.
    wait_until("slow started", || downloads.job(slow).unwrap().fraction > 0.0);
    let part = ctx.downloads.join("Video slowslowslo [slowslowslo].f242.webm.part");
    assert!(part.exists());
    downloads.cancel(slow);
    assert_eq!(state(slow), State::Cancelled);
    wait_until("leftovers removed", || !part.exists());

    let broken = downloads.add(summary("brokenbroke"), Kind::Video { height: 1080 });
    wait_until("broken fails", || state(broken).is_finished());
    assert_eq!(state(broken), State::Failed("This video is unavailable".into()));

    assert_eq!(downloads.jobs().len(), 4);
    downloads.clear_finished();
    assert!(downloads.jobs().is_empty());

    // Cleared from the list before its process has even ended.
    let gone = downloads.add(summary("slowslowsl3"), Kind::Video { height: 360 });
    let part3 = ctx.downloads.join("Video slowslowsl3 [slowslowsl3].f242.webm.part");
    wait_until("slow 3 started", || part3.exists());
    downloads.cancel(gone);
    downloads.clear_finished();
    wait_until("leftovers of a forgotten job removed", || !part3.exists());

    // Quitting stops what still runs.
    let a = downloads.add(summary("slowslowsl2"), Kind::Video { height: 360 });
    wait_until("started", || downloads.job(a).unwrap().fraction > 0.0);
    downloads.cancel_all();
    assert_eq!(state(a), State::Cancelled);

    // yt-dlp missing entirely.
    let mut no_ytdlp = ctx.clone();
    no_ytdlp.ytdlp = vec!["/no/such/yt-dlp".into()];
    let d2 = gnube::downloads::Downloads::new(no_ytdlp, store);
    let id = d2.add(summary("abcdefghijk"), Kind::Video { height: 360 });
    let State::Failed(msg) = d2.job(id).unwrap().state else { panic!() };
    assert!(msg.starts_with("Could not start"), "{msg}");
}

// ---------------------------------------------------------------- the window

fn search_shows_results(world: &Rc<World>) {
    let env = Env::new(world);
    let w = env.window();
    let s = &w.search;
    assert_eq!(s.stack.visible_child_name().unwrap(), "start");

    s.entry.set_text("zoo");
    s.entry.emit_activate();
    assert_eq!(s.stack.visible_child_name().unwrap(), "loading");
    wait_until("results", || s.stack.visible_child_name().unwrap() == "results");
    let cards = s.grid.cards();
    assert_eq!(cards.len(), 3);
    assert_eq!(text(&cards[0].title), "Me at the zoo");
    // With its age, which grows; YouTube says "20 years ago".
    let details = text(&cards[0].details);
    assert!(details.starts_with("jawed · 448.5M views · ") && details.ends_with(" years ago"), "{details}");
    assert_eq!(text(&cards[1].details).matches(" · ").count(), 1, "no date, no age");
    assert_eq!(text(&cards[0].duration), "0:19");
    wait_until("thumbnails", || cards.iter().all(|c| c.picture.paintable().is_some()));

    s.entry.set_text("fail");
    s.entry.emit_activate();
    wait_until("error", || s.stack.visible_child_name().unwrap() == "status");
    assert_eq!(s.status.title(), "Search failed");
    assert_eq!(s.status.description().unwrap(), "Unable to download webpage: offline");

    s.entry.set_text("nothing");
    s.entry.emit_activate();
    wait_until("empty", || s.status.title() == "No results");

    s.entry.set_text("   ");
    s.entry.emit_activate();
    assert_eq!(s.stack.visible_child_name().unwrap(), "start");

    // Ctrl+F focuses the search.
    w.stack.set_visible_child_name("library");
    WidgetExt::activate_action(&w.window, "win.search", None).unwrap();
    assert_eq!(w.stack.visible_child_name().unwrap(), "search");
}

fn sorting_videos(world: &Rc<World>) {
    let env = Env::new(world);
    let w = env.window();
    let s = &w.search;
    // Cards by their channel: jawed's has 448M views and a date, bianca's
    // 8K views, Vvvvva's 364K views; neither has a date.
    let order = |s: &gnube::search_page::SearchPage| -> Vec<String> {
        s.grid.cards().iter().map(|c| text(&c.details).split(" · ").next().unwrap().to_string()).collect()
    };
    let state = |w: &Window| ActionGroupExt::action_state(&w.window, "sort").unwrap().get::<String>().unwrap();
    let sort = |key: &str| WidgetExt::activate_action(&w.window, "win.sort", Some(&key.to_variant())).unwrap();

    // Newest first unless chosen otherwise; the menu is with the videos.
    assert_eq!(state(&w), "newest");
    assert!(w.sort_button.is_visible());
    w.stack.set_visible_child_name("library");
    assert!(!w.sort_button.is_visible());
    w.stack.set_visible_child_name("search");
    assert!(w.sort_button.is_visible());
    s.entry.set_text("zoo");
    s.entry.emit_activate();
    wait_until("results", || s.stack.visible_child_name().unwrap() == "results");
    assert_eq!(order(s), ["jawed", "bianca", "VvvvvaVvvvvvr"]);

    sort("views");
    assert_eq!(state(&w), "views");
    assert_eq!(order(s), ["jawed", "VvvvvaVvvvvvr", "bianca"]);

    // Watching a video marks it.
    assert!(s.grid.cards().iter().all(|c| !c.watched.is_visible()));
    s.grid.cards()[0].button.emit_clicked();
    w.nav.pop();
    let cards = s.grid.cards();
    assert!(cards[0].watched.is_visible() && !cards[1].watched.is_visible());
    sort("unwatched");
    // Neither unwatched one has a date, so they keep YouTube's order.
    assert_eq!(order(s), ["bianca", "VvvvvaVvvvvvr", "jawed"]);

    // The choice and what was watched are kept.
    let again = env.window();
    assert_eq!(state(&again), "unwatched");
    assert!(again.app.is_watched("jNQXAC9IVRw"));
    again.window.close();
    w.window.close();
}

fn hiding_videos_blocked_here(world: &Rc<World>) {
    let env = Env::new(world);
    let w = env.window();
    let s = &w.search;
    s.grid.set_videos(&[summary("geoblocked1"), summary(ZOO)]);
    assert_eq!(s.grid.cards().len(), 2);

    // YouTube says so when the video is opened; the page tells why, and
    // the video is gone from the lists when coming back.
    s.grid.cards()[0].button.emit_clicked();
    let page = w.app.video_page().unwrap();
    wait_until("error", || page.stack.visible_child_name().unwrap() == "error");
    assert_eq!(page.error.description().unwrap(), "The uploader has not made this video available in your country");
    w.nav.pop();
    assert_eq!(s.grid.cards().len(), 1);
    s.latest.set_videos(&[summary("geoblocked1")]);
    assert!(s.latest.cards().is_empty());

    // Other failures do not hide videos; and it is remembered.
    w.app.open_video(summary("unavailabl1"));
    let page = w.app.video_page().unwrap();
    wait_until("error", || page.stack.visible_child_name().unwrap() == "error");
    assert!(!w.app.is_unavailable("unavailabl1"));
    w.nav.pop();
    let again = env.window();
    assert!(again.app.is_unavailable("geoblocked1"));
    again.window.close();
    w.window.close();
}

fn watching_a_video(world: &Rc<World>) {
    let env = Env::new(world);
    let w = env.window();
    let s = &w.search;
    s.entry.set_text("zoo");
    s.entry.emit_activate();
    wait_until("results", || s.grid.cards().len() == 3);
    s.grid.cards()[0].button.emit_clicked();

    let page = w.app.video_page().expect("video page");
    assert_eq!(w.nav.visible_page().unwrap(), page.page);
    assert_eq!(text(&page.title), "Me at the zoo");
    wait_until("loaded", || page.stack.visible_child_name().unwrap() == "video");
    assert!(page.description.text().starts_with("Microplastics"));
    let details = text(&page.details);
    assert!(details.starts_with("448.5M views · ") && details.ends_with(" years ago"), "{details}");
    wait_until("ready", || page.seek.adjustment().upper() > 1.0);
    assert!(page.picture.paintable().is_some());
    assert!(page.picture.is_visible() && !page.audio_icon.is_visible());
    // The picture keeps its 16:9 room, also when the description is longer
    // than the window is tall.
    page.description.set_text(&"A long description.\n".repeat(100));
    let sixteen_nine = || {
        let (width, height) = (page.picture.width(), page.picture.height());
        width > 0 && (height as f64 - width as f64 * 9.0 / 16.0).abs() <= 2.0
    };
    wait_until("16:9 picture", sixteen_nine);

    // Starts playing by itself; the button pauses and resumes.
    wait_until("playing", || page.play.icon_name().unwrap() == "media-playback-pause-symbolic");
    wait_until("time", || text(&page.time).starts_with("0:01"));
    assert!(text(&page.time).ends_with(" / 0:02"), "{}", text(&page.time));
    page.play.emit_clicked();
    wait_until("paused", || page.play.icon_name().unwrap() == "media-playback-start-symbolic");
    page.seek.emit_by_name::<bool>("change-value", &[&gtk::ScrollType::Jump, &0.5f64]);
    wait_until("seeked", || (page.seek.value() - 0.5).abs() < 0.2);
    page.volume.set_value(0.3);
    assert_eq!(w.app.player().volume(), 0.3);
    WidgetExt::activate_action(&w.window, "win.play-pause", None).unwrap();
    wait_until("end", || page.play.icon_name().unwrap() == "view-refresh-symbolic");
    page.play.emit_clicked();
    wait_until("plays again", || page.play.icon_name().unwrap() == "media-playback-pause-symbolic");

    page.fullscreen.emit_clicked();
    assert!(!page.details_box.is_visible());
    WidgetExt::activate_action(&w.window, "win.fullscreen", None).unwrap();
    assert!(page.details_box.is_visible());

    // Leaving the page stops the video.
    w.nav.pop();
    wait_until("stopped", || !w.app.player().is_playing());
    pump(200);
    assert!(w.app.video_page().is_none());
}

fn opening_links_and_failures(world: &Rc<World>) {
    let env = Env::new(world);
    let w = env.window();
    let s = &w.search;
    s.entry.set_text("https://youtu.be/jNQXAC9IVRw");
    s.entry.emit_activate();
    let page = w.app.video_page().unwrap();
    wait_until("loaded", || page.stack.visible_child_name().unwrap() == "video");
    assert_eq!(text(&page.title), "Me at the zoo");
    w.nav.pop();

    w.app.open_video(VideoSummary { id: "unavailabl1".into(), ..Default::default() });
    let page = w.app.video_page().unwrap();
    wait_until("error", || page.stack.visible_child_name().unwrap() == "error");
    assert_eq!(page.error.description().unwrap(), "This video is unavailable");
    assert!(!page.download.is_sensitive());
    w.nav.pop();

    w.app.open_video(VideoSummary { id: "liveliveliv".into(), ..Default::default() });
    let page = w.app.video_page().unwrap();
    wait_until("live", || page.stack.visible_child_name().unwrap() == "error");
    assert_eq!(page.error.title(), "Can’t play this video");
    assert_eq!(page.error.description().unwrap(), "Live streams are not supported yet.");
    w.nav.pop();

    // A player error (here: the stream file is gone) shows up as well.
    std::fs::rename(world.media.join("242.webm"), world.media.join("242.bak")).unwrap();
    w.app.open_video(VideoSummary { id: ZOO.into(), ..Default::default() });
    let page = w.app.video_page().unwrap();
    wait_until("player error", || page.stack.visible_child_name().unwrap() == "error");
    std::fs::rename(world.media.join("242.bak"), world.media.join("242.webm")).unwrap();
    assert_eq!(page.error.title(), "Playback failed");
}

fn downloading_from_the_video_page(world: &Rc<World>) {
    let env = Env::new(world);
    let w = env.window();
    w.app.open_video(VideoSummary { id: ZOO.into(), ..Default::default() });
    let page = w.app.video_page().unwrap();
    wait_until("loaded", || page.download.is_sensitive());
    page.download.emit_clicked();
    let dialog = page.download_dialog().expect("dialog open");
    let labels: Vec<String> = dialog.rows.iter().map(|(r, _)| r.title().to_string()).collect();
    assert_eq!(labels, ["240p", "144p", "Audio only (MP3)", "Audio only (M4A)"]);
    assert_eq!(dialog.rows[0].0.subtitle().unwrap(), "About 742.4 KB");
    assert_eq!(dialog.rows[0].1, Kind::Video { height: 240 });
    ActionRowExt::activate(&dialog.rows[2].0);
    assert!(page.download_dialog().is_none());

    // The download shows on the Downloads page and lands in the library.
    let d = &w.downloads_page;
    wait_until("row", || d.rows().len() == 1);
    let row = &d.rows()[0];
    assert_eq!(text(&row.title), "Me at the zoo");
    wait_until("done", || text(&row.status).starts_with("Saved to "));
    assert_eq!(row.progress.fraction(), 1.0);
    assert!(row.play.is_visible() && !row.cancel.is_visible());
    row.folder.emit_clicked();
    wait_until("folder error", || w.app.last_toast().is_some_and(|t| t.starts_with("Could not show the folder")));
    assert!(w.stack.page(&d.widget).needs_attention());
    w.stack.set_visible_child_name("downloads");
    assert!(!w.stack.page(&d.widget).needs_attention());

    let lib = &w.library;
    wait_until("library", || lib.rows().len() == 1);
    assert_eq!(lib.rows()[0].row.title(), "Me at the zoo");
    assert_eq!(lib.rows()[0].row.subtitle().unwrap(), "jawed · 0:19 · Audio");

    // Play it from the Downloads page: offline, sound only.
    w.nav.pop();
    row.play.emit_clicked();
    let page = w.app.video_page().unwrap();
    wait_until("offline ready", || page.seek.adjustment().upper() > 1.0);
    assert!(!page.download.is_visible());
    assert!(page.audio_icon.is_visible() && !page.picture.is_visible());
    w.nav.pop();

    // A failing and a cancelled download, then clearing the list.
    w.app.downloads().add(summary("brokenbroke"), Kind::Video { height: 360 });
    w.app.downloads().add(summary("slowslowslo"), Kind::Video { height: 360 });
    wait_until("rows", || d.rows().len() == 3);
    wait_until("failed", || text(&d.rows()[1].status) == "This video is unavailable");
    wait_until("slow running", || text(&d.rows()[2].status).contains("% ·"));
    assert_eq!(text(&d.rows()[2].status), "25% · 2.0 KB/s · 0:03 left");
    d.rows()[2].cancel.emit_clicked();
    wait_until("cancelled", || text(&d.rows()[2].status) == "Cancelled");
    d.clear.emit_clicked();
    assert!(d.rows().is_empty());
    assert_eq!(d.stack.visible_child_name().unwrap(), "empty");

    // Removing from the library deletes the file.
    let path = lib.rows()[0].item.path.clone();
    assert!(path.exists());
    ActionRowExt::activate(&lib.rows()[0].row);
    let page = w.app.video_page().unwrap();
    wait_until("plays from library", || page.seek.adjustment().upper() > 1.0);
    w.nav.pop();
    lib.rows()[0].remove.emit_clicked();
    wait_until("removed", || lib.rows().is_empty());
    assert!(!path.exists());
    assert_eq!(lib.stack.visible_child_name().unwrap(), "empty");

    // Files deleted behind Gnube's back disappear from the library too.
    let id = w.app.downloads().add(summary("videovideo2"), Kind::Video { height: 360 });
    wait_until("lib again", || lib.rows().len() == 1);
    assert!(w.app.downloads().job(id).unwrap().state.is_finished());
    std::fs::remove_file(&lib.rows()[0].item.path).unwrap();
    lib.refresh();
    assert!(lib.rows().is_empty());
}

/// A click on the Search tab of the header, as the pointer would do it.
fn click_search_tab(w: &Window) {
    pump(100);
    let is_search = |d: &gtk::Widget| d.downcast_ref::<gtk::Label>().is_some_and(|l| l.label() == "Search");
    let tab = descendants(w.switcher.upcast_ref())
        .into_iter()
        .find(|d| d.is::<gtk::ToggleButton>() && descendants(d).iter().any(is_search))
        .expect("a Search tab");
    let point = tab
        .compute_point(&w.switcher, &gtk::graphene::Point::new(tab.width() as f32 / 2.0, tab.height() as f32 / 2.0))
        .unwrap();
    let (x, y) = (point.x() as f64, point.y() as f64);
    w.switcher_click.emit_by_name::<()>("pressed", &[&1i32, &x, &y]);
}

fn descendants(widget: &gtk::Widget) -> Vec<gtk::Widget> {
    let mut all = Vec::new();
    let mut child = widget.first_child();
    while let Some(c) = child {
        all.extend(descendants(&c));
        child = c.next_sibling();
        all.push(c);
    }
    all
}

fn subscriptions(world: &Rc<World>) {
    let env = Env::new(world);
    let w = env.window();
    let subs = &w.subscriptions;
    let s = &w.search;
    w.stack.set_visible_child_name("subscriptions");
    assert_eq!(subs.stack.visible_child_name().unwrap(), "empty");
    assert_eq!(s.stack.visible_child_name().unwrap(), "start");

    // Subscribe from a video.
    w.app.open_video(VideoSummary { id: ZOO.into(), ..Default::default() });
    let page = w.app.video_page().unwrap();
    wait_until("loaded", || page.subscribe.is_sensitive());
    assert_eq!(page.subscribe.label().unwrap(), "Subscribe");
    page.subscribe.emit_clicked();
    assert_eq!(page.subscribe.label().unwrap(), "Unsubscribe");
    assert!(w.app.store().is_subscribed("UC4QobU6STFB0P71PMvOGN5A").unwrap());
    page.subscribe.emit_clicked();
    assert!(!w.app.store().is_subscribed("UC4QobU6STFB0P71PMvOGN5A").unwrap());
    page.subscribe.emit_clicked();
    w.nav.pop();

    // The Subscriptions page shows the channel: its name, and its logo,
    // looked up once since a video does not say it.
    assert_eq!(subs.stack.visible_child_name().unwrap(), "channels");
    let names = |subs: &gnube::subscriptions_page::SubscriptionsPage| -> Vec<String> {
        subs.tiles().iter().map(|t| text(&t.name)).collect()
    };
    assert_eq!(names(subs), ["jawed"]);
    assert_eq!(subs.tiles()[0].avatar.text().unwrap(), "jawed");
    wait_until("logo", || subs.tiles()[0].avatar.custom_image().is_some());
    let avatar = w.app.store().subscriptions().unwrap()[0].avatar.clone().unwrap();
    assert!(avatar.ends_with("/thumb/avatar.png"), "{avatar}");

    // The search page starts with the channels' newest videos (the fixture
    // feed is GNOME's, served for any UC… id).
    wait_until("latest", || s.stack.visible_child_name().unwrap() == "latest");
    assert_eq!(s.latest.cards().len(), 3);
    let details = text(&s.latest.cards()[0].details);
    assert!(details.starts_with("GNOME · 1.6K views · ") && details.ends_with(" ago"), "{details}");
    s.latest.cards()[0].button.emit_clicked();
    let page = w.app.video_page().unwrap();
    assert_eq!(text(&page.title), "GNOME.Asia Summit 2026 - Day 2 - Track 1");
    w.nav.pop();

    // Search for a channel and subscribe from there.
    s.entry.set_text("@GNOMEDesktop");
    s.entry.emit_activate();
    wait_until("channel", || s.stack.visible_child_name().unwrap() == "results");
    assert!(s.channel_bar.is_visible());
    assert_eq!(text(&s.channel_name), "GNOME");
    wait_until("channel videos", || s.grid.cards().len() == 3);
    assert_eq!(s.channel_subscribe.label().unwrap(), "Subscribe");
    s.channel_subscribe.emit_clicked();
    assert_eq!(s.channel_subscribe.label().unwrap(), "Unsubscribe");
    assert_eq!(names(subs), ["GNOME", "jawed"]);
    // This one came with its logo.
    assert!(w.app.store().subscriptions().unwrap()[0].avatar.is_some());
    wait_until("logos", || subs.tiles().iter().all(|t| t.avatar.custom_image().is_some()));

    s.entry.set_text("https://www.youtube.com/@nochannel");
    s.entry.emit_activate();
    wait_until("no channel", || s.status.title() == "Channel not found");
    s.entry.set_text("zoo");
    s.entry.emit_activate();
    wait_until("results", || s.stack.visible_child_name().unwrap() == "results");
    assert!(!s.channel_bar.is_visible());
    // New feed videos do not replace search results; clearing the search shows them.
    s.refresh.emit_clicked();
    pump(300);
    assert_eq!(s.stack.visible_child_name().unwrap(), "results");
    s.entry.set_text("");
    s.entry.emit_activate();
    assert_eq!(s.stack.visible_child_name().unwrap(), "latest");

    // Picking a channel shows its videos on the search page.
    subs.tiles()[1].button.emit_clicked();
    assert_eq!(w.stack.visible_child_name().unwrap(), "search");
    wait_until("jawed", || s.stack.visible_child_name().unwrap() == "results");
    assert!(s.channel_bar.is_visible());
    assert_eq!(text(&s.channel_name), "jawed");
    assert_eq!(s.channel_subscribe.label().unwrap(), "Unsubscribe");
    assert_eq!(s.grid.cards().len(), 3);
    // Coming back to Search leaves the channel for the latest videos...
    w.stack.set_visible_child_name("subscriptions");
    w.stack.set_visible_child_name("search");
    assert_eq!(s.stack.visible_child_name().unwrap(), "latest");
    // ...but keeps what was searched for.
    s.entry.set_text("zoo");
    s.entry.emit_activate();
    wait_until("results", || s.stack.visible_child_name().unwrap() == "results");
    w.stack.set_visible_child_name("library");
    w.stack.set_visible_child_name("search");
    assert_eq!(s.stack.visible_child_name().unwrap(), "results");
    assert_eq!(s.entry.text(), "zoo");
    // Clicking the Search tab while on it goes back to the latest videos.
    click_search_tab(&w);
    assert_eq!(s.stack.visible_child_name().unwrap(), "latest");
    assert_eq!(s.entry.text(), "");
    subs.tiles()[1].button.emit_clicked();
    wait_until("channel again", || s.stack.visible_child_name().unwrap() == "results");
    click_search_tab(&w);
    assert_eq!(s.stack.visible_child_name().unwrap(), "latest");
    assert!(!s.channel_bar.is_visible());

    // Unsubscribe both, from the menu a right click opens.
    let tile = subs.tiles()[1].clone();
    tile.context.emit_by_name::<()>("pressed", &[&1i32, &10f64, &10f64]);
    assert!(tile.menu.is_visible());
    tile.unsubscribe.emit_clicked();
    assert!(!tile.menu.is_visible());
    assert_eq!(names(subs), ["GNOME"]);
    subs.tiles()[0].unsubscribe.emit_clicked();
    assert!(w.app.store().subscriptions().unwrap().is_empty());
    assert_eq!(subs.stack.visible_child_name().unwrap(), "empty");
    s.entry.set_text("");
    s.entry.emit_activate();
    wait_until("start", || s.stack.visible_child_name().unwrap() == "start");
    assert!(s.latest.cards().is_empty());

    // A feed that cannot be loaded: the search hint, and the channel's error.
    w.app.store().subscribe(&Channel { id: "broken".into(), name: "Broken".into(), avatar: None }).unwrap();
    s.refresh.emit_clicked();
    pump(300);
    assert_eq!(s.stack.visible_child_name().unwrap(), "start");
    subs.reload();
    subs.tiles()[0].button.emit_clicked();
    assert_eq!(s.stack.visible_child_name().unwrap(), "loading");
    wait_until("feed error", || s.stack.visible_child_name().unwrap() == "status");
    assert_eq!(s.status.title(), "Channel not found");
    assert!(s.status.description().unwrap().contains("404"));
}

fn the_application(world: &Rc<World>) {
    let env = Env::new(world);
    let ctx = env.context();
    let app = gnube::application::build(Box::new(move || ctx.clone()));
    app.register(None::<&gio::Cancellable>).unwrap();
    app.activate();
    let first = app.active_window().expect("window");
    app.activate();
    assert_eq!(app.active_window().unwrap(), first);
    assert_eq!(app.accels_for_action("win.search"), ["<Control>f", "<Control>l"]);
    first.close();
    pump(100);

    let system = Context::system();
    assert_eq!(system.ytdlp, ["yt-dlp"]);
    assert!(system.database.ends_with("gnube/gnube.db"));
    assert!(system.downloads.ends_with("Gnube"));
    assert_eq!(system.audio_sink, "autoaudiosink");
}

type Test = fn(&Rc<World>);

fn main() {
    gtk::init().unwrap();
    adw::init().unwrap();
    gst::init().unwrap();
    // Pages appear and go at once; nothing waits for animations.
    gtk::Settings::default().unwrap().set_gtk_enable_animations(false);
    let world = world();
    let tests: &[(&str, Test)] = &[
        ("processes", processes),
        ("thumbnails", thumbnails),
        ("player", player),
        ("downloads", downloads),
        ("search_shows_results", search_shows_results),
        ("sorting_videos", sorting_videos),
        ("hiding_videos_blocked_here", hiding_videos_blocked_here),
        ("watching_a_video", watching_a_video),
        ("opening_links_and_failures", opening_links_and_failures),
        ("downloading_from_the_video_page", downloading_from_the_video_page),
        ("subscriptions", subscriptions),
        ("the_application", the_application),
    ];
    let filter: Vec<String> = std::env::args().skip(1).filter(|a| !a.starts_with('-')).collect();
    let mut failed = Vec::new();
    for (name, test) in tests {
        if !filter.is_empty() && !filter.iter().any(|f| name.contains(f.as_str())) {
            continue;
        }
        println!("test {name} ...");
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| test(&world)));
        match result {
            Ok(()) => println!("test {name} ... ok"),
            Err(_) => {
                println!("test {name} ... FAILED");
                failed.push(*name);
            }
        }
    }
    if !failed.is_empty() {
        println!("failed: {failed:?}");
        std::process::exit(1);
    }
    println!("test result: ok");
}
