//! Downloads in progress and finished ones.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gnube_core::download::Kind;
use gnube_core::queue::{Job, State};
use gnube_core::store::LibraryItem;
use gnube_core::text;
use gtk::gio;

use crate::app::App;

#[derive(Clone)]
pub struct JobRow {
    pub id: u64,
    pub row: gtk::ListBoxRow,
    pub title: gtk::Label,
    pub status: gtk::Label,
    pub progress: gtk::ProgressBar,
    pub play: gtk::Button,
    pub folder: gtk::Button,
    pub cancel: gtk::Button,
}

#[derive(Clone)]
pub struct DownloadsPage {
    pub widget: gtk::Box,
    /// "empty" or "list".
    pub stack: gtk::Stack,
    pub list: gtk::ListBox,
    pub clear: gtk::Button,
    rows: Rc<RefCell<Vec<JobRow>>>,
    app: App,
}

impl DownloadsPage {
    pub fn new(app: &App) -> DownloadsPage {
        let empty = adw::StatusPage::builder()
            .icon_name("folder-download-symbolic")
            .title("No Downloads")
            .description("Open a video and press the download button.")
            .build();
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .valign(gtk::Align::Start)
            .build();
        let clear = gtk::Button::builder().label("Clear Finished").halign(gtk::Align::End).build();
        let column = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .margin_top(12)
            .margin_bottom(24)
            .margin_start(12)
            .margin_end(12)
            .build();
        column.append(&clear);
        column.append(&list);
        let clamp = adw::Clamp::builder().maximum_size(900).child(&column).build();
        let stack = gtk::Stack::builder().vexpand(true).build();
        stack.add_named(&empty, Some("empty"));
        stack.add_named(&crate::video_grid::scrolled(&clamp), Some("list"));
        let widget = gtk::Box::new(gtk::Orientation::Vertical, 0);
        widget.append(&stack);
        let page = DownloadsPage { widget, stack, list, clear, rows: Rc::default(), app: app.clone() };
        let downloads = app.downloads().clone();
        page.clear.connect_clicked(move |_| downloads.clear_finished());
        let p = page.clone();
        app.downloads().connect_changed(move || p.refresh());
        page.refresh();
        page
    }

    pub fn rows(&self) -> Vec<JobRow> {
        self.rows.borrow().clone()
    }

    fn refresh(&self) {
        let jobs = self.app.downloads().jobs();
        self.rows.borrow_mut().retain(|r| {
            let keep = jobs.iter().any(|j| j.id == r.id);
            if !keep {
                self.list.remove(&r.row);
            }
            keep
        });
        for job in &jobs {
            let existing = self.rows.borrow().iter().find(|r| r.id == job.id).cloned();
            let row = existing.unwrap_or_else(|| self.add_row(job));
            update(&row, job);
        }
        self.stack.set_visible_child_name(if jobs.is_empty() { "empty" } else { "list" });
    }

    fn add_row(&self, job: &Job) -> JobRow {
        let title = gtk::Label::builder()
            .label(&job.video.title)
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["heading"])
            .build();
        let status = gtk::Label::builder()
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["dim-label", "caption", "numeric"])
            .build();
        let kind = gtk::Label::builder().label(job.kind.label()).css_classes(["caption", "dim-label"]).build();
        let progress = gtk::ProgressBar::new();
        let texts = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .hexpand(true)
            .valign(gtk::Align::Center)
            .build();
        let top = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        top.append(&title);
        top.append(&kind);
        texts.append(&top);
        texts.append(&status);
        texts.append(&progress);
        let button = |icon: &str, tip: &str| {
            gtk::Button::builder()
                .icon_name(icon)
                .tooltip_text(tip)
                .valign(gtk::Align::Center)
                .css_classes(["flat", "circular"])
                .build()
        };
        let play = button("media-playback-start-symbolic", "Play");
        let folder = button("folder-open-symbolic", "Show in Folder");
        let cancel = button("process-stop-symbolic", "Cancel");
        let line =
            gtk::Box::builder().spacing(12).margin_top(10).margin_bottom(10).margin_start(12).margin_end(12).build();
        line.append(&texts);
        line.append(&play);
        line.append(&folder);
        line.append(&cancel);
        let row = gtk::ListBoxRow::builder().child(&line).activatable(false).build();
        self.list.append(&row);
        let r = JobRow { id: job.id, row, title, status, progress, play, folder, cancel };

        let (downloads, id) = (self.app.downloads().clone(), job.id);
        r.cancel.connect_clicked(move |_| downloads.cancel(id));
        let (app, id) = (self.app.clone(), job.id);
        r.play.connect_clicked(move |_| {
            if let Some(job) = app.downloads().job(id)
                && let State::Done(path) = job.state
            {
                let audio_only = matches!(job.kind, Kind::Audio(_));
                app.open_file(LibraryItem { video: job.video, path, audio_only, added: 0 });
            }
        });
        let (app, id) = (self.app.clone(), job.id);
        r.folder.connect_clicked(move |_| {
            if let Some(State::Done(path)) = app.downloads().job(id).map(|j| j.state) {
                let a = app.clone();
                gtk::FileLauncher::new(Some(&gio::File::for_path(path))).open_containing_folder(
                    Some(app.window()),
                    gio::Cancellable::NONE,
                    move |result| {
                        if let Err(e) = result {
                            a.toast(&format!("Could not show the folder: {}", e.message()));
                        }
                    },
                );
            }
        });
        self.rows.borrow_mut().push(r.clone());
        r
    }
}

fn update(row: &JobRow, job: &Job) {
    let status = match &job.state {
        State::Queued => "Waiting".to_string(),
        State::Downloading => {
            let mut parts = vec![format!("{}%", (job.fraction * 100.0).round())];
            parts.extend(job.speed.map(|s| format!("{}/s", text::bytes(s as u64))));
            parts.extend(job.eta.map(|e| format!("{} left", text::duration(e))));
            parts.join(" · ")
        }
        State::Processing => "Finishing…".into(),
        State::Done(path) => {
            format!("Saved to {}", path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default())
        }
        State::Failed(message) => message.clone(),
        State::Cancelled => "Cancelled".into(),
    };
    row.status.set_text(&status);
    row.progress.set_fraction(job.fraction);
    let done = matches!(job.state, State::Done(_));
    row.play.set_visible(done);
    row.folder.set_visible(done);
    row.cancel.set_visible(!job.state.is_finished());
}
