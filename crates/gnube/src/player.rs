//! Plays one or more streams in sync with GStreamer and shows the picture in
//! a GTK paintable. YouTube serves HD video and audio as separate streams;
//! each URI gets its own decoder in one pipeline, so they share a clock and
//! seek together.
//!
//! State changes and seeks run on a worker thread, in order: the picture
//! sink needs the main thread while it changes state, so the main thread
//! must never wait for the pipeline.
//!
//! YouTube sometimes refuses a fresh stream link (403) for a few seconds; the
//! player then opens the streams again a few times before it gives up.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gst::prelude::*;
use gtk::gdk;

#[derive(Debug, Clone, PartialEq)]
pub enum PlayerEvent {
    /// Opened; duration and streams are known.
    Ready,
    Playing,
    Paused,
    Ended,
    Error(String),
}

type Listener = Rc<dyn Fn(&PlayerEvent)>;

#[derive(Clone)]
pub struct Player(Rc<Inner>);

enum Command {
    State(gst::Pipeline, gst::State),
    Seek(gst::Pipeline, gst::ClockTime),
}

struct Inner {
    audio_sink: String,
    worker: std::sync::mpsc::Sender<Command>,
    volume: Arc<Mutex<f64>>,
    session: RefCell<Option<Session>>,
    listeners: RefCell<Vec<(u64, Listener)>>,
    next_listener: Cell<u64>,
    /// How long to wait before each new try after a refusal.
    retry_delays: RefCell<Vec<Duration>>,
}

const REFUSED: &str = "YouTube refused to send this video. Try again in a minute.";

/// One opened set of streams.
struct Session {
    pipeline: gst::Pipeline,
    paintable: gdk::Paintable,
    _bus: gst::bus::BusWatchGuard,
    has_video: Arc<AtomicBool>,
    volume_element: Arc<Mutex<Option<gst::Element>>>,
    playing: Cell<bool>,
    ready: Cell<bool>,
    /// The pipeline has prerolled at least once.
    prerolled: Cell<bool>,
    /// Decoders that have exposed a stream; Ready waits for all of them, or
    /// a slow video stream would look like a video without one.
    exposed: Arc<AtomicUsize>,
    uris: Vec<String>,
    /// Tries made before this one.
    retries: usize,
    /// Failed; later messages from the dying pipeline are ignored.
    failed: Cell<bool>,
}

impl Player {
    /// `audio_sink` is a GStreamer description, such as `autoaudiosink`.
    pub fn new(audio_sink: &str) -> Player {
        gst::init().expect("GStreamer works");
        let (worker, commands) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for command in commands {
                match command {
                    Command::State(pipeline, state) => {
                        let _ = pipeline.set_state(state);
                    }
                    Command::Seek(pipeline, at) => {
                        let _ = pipeline.seek_simple(gst::SeekFlags::FLUSH | gst::SeekFlags::ACCURATE, at);
                    }
                }
            }
        });
        Player(Rc::new(Inner {
            audio_sink: audio_sink.into(),
            worker,
            volume: Arc::new(Mutex::new(1.0)),
            session: RefCell::default(),
            listeners: RefCell::default(),
            next_listener: Cell::new(1),
            retry_delays: RefCell::new([1, 2, 3, 4].map(Duration::from_secs).to_vec()),
        }))
    }

    /// The picture of the open streams.
    pub fn paintable(&self) -> Option<gdk::Paintable> {
        self.0.session.borrow().as_ref().map(|s| s.paintable.clone())
    }

    fn send(&self, command: Command) {
        self.0.worker.send(command).expect("the worker lives as long as the player");
    }

    /// Calls `f` for everything that happens; returns an id for
    /// [`Player::disconnect`].
    pub fn connect_event(&self, f: impl Fn(&PlayerEvent) + 'static) -> u64 {
        let id = self.0.next_listener.get();
        self.0.next_listener.set(id + 1);
        self.0.listeners.borrow_mut().push((id, Rc::new(f)));
        id
    }

    pub fn disconnect(&self, id: u64) {
        self.0.listeners.borrow_mut().retain(|(i, _)| *i != id);
    }

    /// The waits between tries when the server refuses the streams.
    pub fn set_retry_delays(&self, delays: Vec<Duration>) {
        *self.0.retry_delays.borrow_mut() = delays;
    }

    /// Opens the streams, paused. [`PlayerEvent::Ready`] follows, with a new
    /// [`Player::paintable`].
    pub fn open(&self, uris: &[String]) {
        self.open_try(uris, 0);
    }

    fn open_try(&self, uris: &[String], retries: usize) {
        self.stop();
        let pipeline = gst::Pipeline::new();
        let video_sink =
            gst::ElementFactory::make("gtk4paintablesink").build().expect("gtk4paintablesink is installed");
        let paintable = video_sink.property::<gdk::Paintable>("paintable");
        let has_video = Arc::new(AtomicBool::new(false));
        let has_audio = Arc::new(AtomicBool::new(false));
        let volume_element = Arc::new(Mutex::new(None));
        let exposed = Arc::new(AtomicUsize::new(0));
        for uri in uris {
            let decoder =
                gst::ElementFactory::make("uridecodebin3").property("uri", uri).build().expect("uridecodebin3");
            pipeline.add(&decoder).expect("add decoder");
            let link = Linker {
                pipeline: pipeline.downgrade(),
                video_sink: video_sink.clone(),
                audio_sink: self.0.audio_sink.clone(),
                has_video: has_video.clone(),
                has_audio: has_audio.clone(),
                volume: self.0.volume.clone(),
                volume_element: volume_element.clone(),
                exposed: exposed.clone(),
                first: AtomicBool::new(true),
            };
            decoder.connect_pad_added(move |_, pad| link.pad_added(pad));
        }
        let weak = Rc::downgrade(&self.0);
        let bus = pipeline.bus().expect("pipelines have a bus");
        let watch_pipeline = pipeline.downgrade();
        let guard = bus
            .add_watch_local(move |_, message| {
                if let Some(inner) = weak.upgrade()
                    && let Some(pipeline) = watch_pipeline.upgrade()
                {
                    Player(inner).on_message(&pipeline, message);
                }
                gtk::glib::ControlFlow::Continue
            })
            .expect("one bus watch");
        self.send(Command::State(pipeline.clone(), gst::State::Paused));
        *self.0.session.borrow_mut() = Some(Session {
            pipeline,
            paintable,
            _bus: guard,
            has_video,
            volume_element,
            playing: Cell::new(false),
            ready: Cell::new(false),
            prerolled: Cell::new(false),
            exposed,
            uris: uris.to_vec(),
            retries,
            failed: Cell::new(false),
        });
    }

    fn on_message(&self, pipeline: &gst::Pipeline, message: &gst::Message) {
        use gst::MessageView;
        let event = {
            let session = self.0.session.borrow();
            let Some(session) = session.as_ref().filter(|s| &s.pipeline == pipeline && !s.failed.get()) else {
                return;
            };
            match message.view() {
                MessageView::AsyncDone(_) | MessageView::Application(_) if !session.ready.get() => {
                    if matches!(message.view(), MessageView::AsyncDone(_)) {
                        session.prerolled.set(true);
                    }
                    if !session.prerolled.get() || session.exposed.load(Ordering::SeqCst) < session.uris.len() {
                        return;
                    }
                    session.ready.set(true);
                    PlayerEvent::Ready
                }
                MessageView::StateChanged(change) if message.src() == Some(pipeline.upcast_ref()) => {
                    match (change.old(), change.current()) {
                        (_, gst::State::Playing) => {
                            session.playing.set(true);
                            PlayerEvent::Playing
                        }
                        (gst::State::Playing, gst::State::Paused) => {
                            session.playing.set(false);
                            PlayerEvent::Paused
                        }
                        _ => return,
                    }
                }
                MessageView::Eos(_) => {
                    session.playing.set(false);
                    self.send(Command::State(pipeline.clone(), gst::State::Paused));
                    PlayerEvent::Ended
                }
                MessageView::Error(e) => {
                    session.failed.set(true);
                    let refused = e.details().and_then(|d| d.get::<u32>("http-status-code").ok()) == Some(403);
                    let delay = self.0.retry_delays.borrow().get(session.retries).copied();
                    match delay {
                        Some(delay) if refused => {
                            let (uris, retries) = (session.uris.clone(), session.retries + 1);
                            let weak = Rc::downgrade(&self.0);
                            let pipeline = pipeline.clone();
                            gtk::glib::timeout_add_local_once(delay, move || {
                                let Some(inner) = weak.upgrade() else { return };
                                let player = Player(inner);
                                // Unless something else was opened meanwhile.
                                if player.pipeline() == Some(pipeline) {
                                    player.open_try(&uris, retries);
                                }
                            });
                            return;
                        }
                        _ => {
                            // No sound without a picture: stop everything (below).
                            PlayerEvent::Error(if refused { REFUSED.into() } else { e.error().to_string() })
                        }
                    }
                }
                _ => return,
            }
        };
        if matches!(event, PlayerEvent::Error(_)) {
            self.stop();
        }
        let listeners: Vec<Listener> = self.0.listeners.borrow().iter().map(|(_, l)| l.clone()).collect();
        for listener in listeners {
            listener(&event);
        }
    }

    fn pipeline(&self) -> Option<gst::Pipeline> {
        self.0.session.borrow().as_ref().map(|s| s.pipeline.clone())
    }

    pub fn play(&self) {
        if let Some(p) = self.pipeline() {
            self.send(Command::State(p, gst::State::Playing));
        }
    }

    pub fn pause(&self) {
        if let Some(p) = self.pipeline() {
            self.send(Command::State(p, gst::State::Paused));
        }
    }

    pub fn toggle(&self) {
        if self.is_playing() { self.pause() } else { self.play() }
    }

    pub fn is_playing(&self) -> bool {
        self.0.session.borrow().as_ref().is_some_and(|s| s.playing.get())
    }

    pub fn has_video(&self) -> bool {
        self.0.session.borrow().as_ref().is_some_and(|s| s.has_video.load(Ordering::SeqCst))
    }

    /// Jumps to `seconds` from the start.
    pub fn seek(&self, seconds: f64) {
        if let Some(p) = self.pipeline() {
            let at = gst::ClockTime::from_nseconds((seconds.max(0.0) * 1e9) as u64);
            self.send(Command::Seek(p, at));
        }
    }

    pub fn position(&self) -> Option<f64> {
        let t = self.pipeline()?.query_position::<gst::ClockTime>()?;
        Some(t.nseconds() as f64 / 1e9)
    }

    pub fn duration(&self) -> Option<f64> {
        let t = self.pipeline()?.query_duration::<gst::ClockTime>()?;
        Some(t.nseconds() as f64 / 1e9)
    }

    /// 0.0 to 1.0; kept for the next streams too.
    pub fn set_volume(&self, volume: f64) {
        *self.0.volume.lock().unwrap() = volume;
        if let Some(session) = self.0.session.borrow().as_ref()
            && let Some(element) = session.volume_element.lock().unwrap().as_ref()
        {
            element.set_property("volume", volume);
        }
    }

    pub fn volume(&self) -> f64 {
        *self.0.volume.lock().unwrap()
    }

    /// Closes the streams.
    pub fn stop(&self) {
        let session = self.0.session.borrow_mut().take();
        if let Some(session) = session {
            self.send(Command::State(session.pipeline, gst::State::Null));
        }
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        // Pipelines must be shut down before they are freed.
        if let Some(session) = self.session.get_mut().take() {
            let _ = self.worker.send(Command::State(session.pipeline, gst::State::Null));
        }
    }
}

/// Connects decoded streams to the outputs as they appear. Runs on
/// GStreamer's threads.
struct Linker {
    pipeline: gst::glib::WeakRef<gst::Pipeline>,
    video_sink: gst::Element,
    audio_sink: String,
    has_video: Arc<AtomicBool>,
    has_audio: Arc<AtomicBool>,
    volume: Arc<Mutex<f64>>,
    volume_element: Arc<Mutex<Option<gst::Element>>>,
    exposed: Arc<AtomicUsize>,
    /// No stream of this decoder has been seen yet.
    first: AtomicBool,
}

impl Linker {
    fn pad_added(&self, pad: &gst::Pad) {
        let Some(pipeline) = self.pipeline.upgrade() else { return };
        let caps = pad.current_caps().unwrap_or_else(|| pad.query_caps(None));
        let kind = caps.structure(0).map(|s| s.name().to_string()).unwrap_or_default();
        let make = |name: &str| gst::ElementFactory::make(name).build().expect(name);
        let chain: Vec<gst::Element> = if kind.starts_with("video/") && !self.has_video.swap(true, Ordering::SeqCst) {
            vec![make("queue"), make("videoconvert"), self.video_sink.clone()]
        } else if kind.starts_with("audio/") && !self.has_audio.swap(true, Ordering::SeqCst) {
            let volume = make("volume");
            volume.set_property("volume", *self.volume.lock().unwrap());
            *self.volume_element.lock().unwrap() = Some(volume.clone());
            let sink = gst::parse::bin_from_description(&self.audio_sink, true).expect("audio sink").upcast();
            vec![make("queue"), make("audioconvert"), make("audioresample"), volume, sink]
        } else {
            // A stream nobody wants still has to flow somewhere.
            vec![make("fakesink")]
        };
        pipeline.add_many(&chain).expect("add outputs");
        gst::Element::link_many(&chain).expect("link outputs");
        for element in &chain {
            let _ = element.sync_state_with_parent();
        }
        let _ = pad.link(&chain[0].static_pad("sink").expect("sink pad"));
        if self.first.swap(false, Ordering::SeqCst) {
            self.exposed.fetch_add(1, Ordering::SeqCst);
            // Wakes the main thread, in case the pipeline prerolled without us.
            let _ = pipeline.post_message(gst::message::Application::new(gst::Structure::new_empty("gnube-exposed")));
        }
    }
}
