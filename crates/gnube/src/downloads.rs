//! Runs the download queue: one yt-dlp process per running job.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use gnube_core::download::{self, Event, Kind};
use gnube_core::input::watch_url;
use gnube_core::model::VideoSummary;
use gnube_core::queue::{Job, Queue, State};
use gnube_core::store::{LibraryItem, Store};
use gtk::gio;

use crate::context::Context;

type Listener = Rc<dyn Fn()>;

#[derive(Clone)]
pub struct Downloads(Rc<Inner>);

struct Inner {
    ctx: Context,
    store: Rc<Store>,
    queue: RefCell<Queue>,
    processes: RefCell<HashMap<u64, gio::Subprocess>>,
    changed: RefCell<Vec<Listener>>,
    saved: RefCell<Vec<Listener>>,
}

impl Downloads {
    pub fn new(ctx: Context, store: Rc<Store>) -> Downloads {
        Downloads(Rc::new(Inner {
            queue: RefCell::new(Queue::new(ctx.max_downloads)),
            ctx,
            store,
            processes: RefCell::default(),
            changed: RefCell::default(),
            saved: RefCell::default(),
        }))
    }

    /// Calls `f` whenever a job changes.
    pub fn connect_changed(&self, f: impl Fn() + 'static) {
        self.0.changed.borrow_mut().push(Rc::new(f));
    }

    /// Calls `f` when a download was saved to the library.
    pub fn connect_saved(&self, f: impl Fn() + 'static) {
        self.0.saved.borrow_mut().push(Rc::new(f));
    }

    pub fn jobs(&self) -> Vec<Job> {
        self.0.queue.borrow().jobs().to_vec()
    }

    pub fn job(&self, id: u64) -> Option<Job> {
        self.0.queue.borrow().job(id).cloned()
    }

    pub fn add(&self, video: VideoSummary, kind: Kind) -> u64 {
        let id = self.0.queue.borrow_mut().add(video, kind);
        self.start_ready();
        self.notify(&self.0.changed);
        id
    }

    pub fn cancel(&self, id: u64) {
        if self.0.queue.borrow_mut().cancel(id)
            && let Some(process) = self.0.processes.borrow().get(&id)
        {
            process.force_exit();
        }
        self.start_ready();
        self.notify(&self.0.changed);
    }

    /// Stops everything (when Gnube closes).
    pub fn cancel_all(&self) {
        let ids: Vec<u64> = self.jobs().iter().filter(|j| !j.state.is_finished()).map(|j| j.id).collect();
        for id in ids {
            self.cancel(id);
        }
    }

    pub fn clear_finished(&self) {
        self.0.queue.borrow_mut().clear_finished();
        self.notify(&self.0.changed);
    }

    fn notify(&self, listeners: &RefCell<Vec<Listener>>) {
        let listeners: Vec<Listener> = listeners.borrow().clone();
        for listener in listeners {
            listener();
        }
    }

    fn start_ready(&self) {
        let ready = self.0.queue.borrow_mut().start_ready();
        for id in ready {
            self.start(id);
        }
    }

    fn start(&self, id: u64) {
        let job = self.job(id).expect("job was just started");
        let ctx = &self.0.ctx;
        let _ = std::fs::create_dir_all(&ctx.downloads);
        let mut argv = ctx.ytdlp.clone();
        argv.extend(download::args(&watch_url(&job.video.id), job.kind, &ctx.downloads));
        let (on_line, on_exit) = (Rc::downgrade(&self.0), Rc::downgrade(&self.0));
        let video_id = job.video.id.clone();
        let started = crate::process::spawn_lines(
            &argv,
            move |line| {
                if let Some(this) = upgrade(&on_line)
                    && let Some(event) = download::parse_line(line)
                {
                    this.0.queue.borrow_mut().apply(id, event);
                    this.notify(&this.0.changed);
                }
            },
            move |ok| {
                if let Some(this) = upgrade(&on_exit) {
                    this.exited(id, &video_id, ok);
                }
            },
        );
        match started {
            Ok(process) => {
                self.0.processes.borrow_mut().insert(id, process);
            }
            Err(message) => {
                let mut queue = self.0.queue.borrow_mut();
                queue.apply(id, Event::Error(message));
                queue.exited(id, false);
            }
        }
    }

    fn exited(&self, id: u64, video_id: &str, ok: bool) {
        self.0.processes.borrow_mut().remove(&id);
        self.0.queue.borrow_mut().exited(id, ok);
        // A cancelled job may already be cleared from the list.
        let state = self.job(id).map_or(State::Cancelled, |j| j.state);
        match &state {
            State::Done(path) => {
                let job = self.job(id).expect("finished jobs are still listed");
                let item = LibraryItem {
                    video: job.video.clone(),
                    path: path.clone(),
                    audio_only: matches!(job.kind, Kind::Audio(_)),
                    added: gtk::glib::real_time() / 1_000_000,
                };
                if let Err(e) = self.0.store.add_download(&item) {
                    eprintln!("gnube: {e}");
                }
                self.notify(&self.0.saved);
            }
            State::Cancelled => self.remove_leftovers(video_id),
            _ => {}
        }
        self.start_ready();
        self.notify(&self.0.changed);
    }

    fn remove_leftovers(&self, video_id: &str) {
        let Ok(entries) = std::fs::read_dir(&self.0.ctx.downloads) else { return };
        for entry in entries.flatten() {
            if download::is_leftover(&entry.file_name().to_string_lossy(), video_id) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
}

fn upgrade(weak: &Weak<Inner>) -> Option<Downloads> {
    weak.upgrade().map(Downloads)
}
