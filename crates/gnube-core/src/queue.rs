//! The download queue: which jobs run, how far along they are, how they
//! ended. Running the processes is the UI's business; this decides.

use std::path::PathBuf;

use crate::download::{Event, Kind};
use crate::model::VideoSummary;

#[derive(Debug, Clone, PartialEq)]
pub enum State {
    Queued,
    Downloading,
    /// Streams are in; yt-dlp is merging or converting.
    Processing,
    Done(PathBuf),
    Failed(String),
    Cancelled,
}

impl State {
    pub fn is_finished(&self) -> bool {
        matches!(self, State::Done(_) | State::Failed(_) | State::Cancelled)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Job {
    pub id: u64,
    pub video: VideoSummary,
    pub kind: Kind,
    pub state: State,
    /// 0.0 to 1.0 over all streams of the job.
    pub fraction: f64,
    pub speed: Option<f64>,
    pub eta: Option<u64>,
    parts_done: u32,
    file: Option<PathBuf>,
    error: Option<String>,
}

#[derive(Debug)]
pub struct Queue {
    jobs: Vec<Job>,
    max_running: usize,
    next_id: u64,
}

impl Queue {
    pub fn new(max_running: usize) -> Self {
        Queue { jobs: Vec::new(), max_running, next_id: 1 }
    }

    pub fn jobs(&self) -> &[Job] {
        &self.jobs
    }

    pub fn job(&self, id: u64) -> Option<&Job> {
        self.jobs.iter().find(|j| j.id == id)
    }

    /// Adds a job at the end; returns its id.
    pub fn add(&mut self, video: VideoSummary, kind: Kind) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.jobs.push(Job {
            id,
            video,
            kind,
            state: State::Queued,
            fraction: 0.0,
            speed: None,
            eta: None,
            parts_done: 0,
            file: None,
            error: None,
        });
        id
    }

    /// Marks as many queued jobs as allowed as downloading, and returns
    /// them for the caller to start.
    pub fn start_ready(&mut self) -> Vec<u64> {
        let free = self.max_running.saturating_sub(self.running());
        let ready: Vec<u64> = self
            .jobs
            .iter_mut()
            .filter(|j| j.state == State::Queued)
            .take(free)
            .map(|j| {
                j.state = State::Downloading;
                j.id
            })
            .collect();
        ready
    }

    /// Applies one line of output from a job's process.
    pub fn apply(&mut self, id: u64, event: Event) {
        let Some(job) = self.active(id) else { return };
        match event {
            Event::Progress { downloaded, total, speed, eta, finished } => {
                let mut part = match total {
                    Some(t) if t > 0 => (downloaded as f64 / t as f64).min(1.0),
                    _ => 0.0,
                };
                if finished {
                    job.parts_done += 1;
                    part = 0.0;
                }
                let parts = job.kind.parts();
                job.fraction = ((job.parts_done as f64 + part) / parts as f64).min(1.0);
                if job.parts_done >= parts {
                    job.state = State::Processing;
                    (job.speed, job.eta) = (None, None);
                } else {
                    (job.speed, job.eta) = (speed, eta);
                }
            }
            Event::File(path) => job.file = Some(path),
            Event::Error(message) => job.error = Some(message),
        }
    }

    /// The job's process ended.
    pub fn exited(&mut self, id: u64, success: bool) {
        let Some(job) = self.active(id) else { return };
        job.state = match (success, job.file.take()) {
            (true, Some(path)) => {
                job.fraction = 1.0;
                State::Done(path)
            }
            (true, None) => State::Failed("yt-dlp did not say where the file went".into()),
            (false, _) => State::Failed(job.error.take().unwrap_or_else(|| "Download failed".into())),
        };
        (job.speed, job.eta) = (None, None);
    }

    /// Cancels a job. Returns true when it was running, so its process
    /// must be stopped.
    pub fn cancel(&mut self, id: u64) -> bool {
        let Some(job) = self.jobs.iter_mut().find(|j| j.id == id) else { return false };
        let running = matches!(job.state, State::Downloading | State::Processing);
        if running || job.state == State::Queued {
            job.state = State::Cancelled;
        }
        running
    }

    /// Forgets finished jobs.
    pub fn clear_finished(&mut self) {
        self.jobs.retain(|j| !j.state.is_finished());
    }

    pub fn running(&self) -> usize {
        self.jobs.iter().filter(|j| matches!(j.state, State::Downloading | State::Processing)).count()
    }

    fn active(&mut self, id: u64) -> Option<&mut Job> {
        self.jobs.iter_mut().find(|j| j.id == id && matches!(j.state, State::Downloading | State::Processing))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::download::AudioFormat;

    fn video(id: &str) -> VideoSummary {
        VideoSummary { id: id.into(), title: format!("Video {id}"), ..Default::default() }
    }

    fn progress(downloaded: u64, total: u64, finished: bool) -> Event {
        Event::Progress { downloaded, total: Some(total), speed: Some(1000.0), eta: Some(5), finished }
    }

    const HD: Kind = Kind::Video { height: 1080 };
    const MP3: Kind = Kind::Audio(AudioFormat::Mp3);

    #[test]
    fn new_jobs_wait_their_turn() {
        let mut q = Queue::new(2);
        let a = q.add(video("a"), HD);
        let b = q.add(video("b"), MP3);
        let c = q.add(video("c"), HD);
        assert_ne!(a, b);
        assert!(q.jobs().iter().all(|j| j.state == State::Queued));
        assert_eq!(q.start_ready(), [a, b]);
        assert_eq!(q.start_ready(), Vec::<u64>::new());
        assert_eq!(q.running(), 2);
        assert_eq!(q.job(c).unwrap().state, State::Queued);
        assert_eq!(q.job(b).unwrap().kind, MP3);
        assert_eq!(q.job(99), None);
    }

    #[test]
    fn progress_spans_video_and_audio_streams() {
        let mut q = Queue::new(1);
        let id = q.add(video("a"), HD);
        q.start_ready();
        q.apply(id, progress(50, 100, false));
        let j = q.job(id).unwrap();
        assert_eq!(j.state, State::Downloading);
        assert_eq!(j.fraction, 0.25);
        assert_eq!((j.speed, j.eta), (Some(1000.0), Some(5)));
        q.apply(id, progress(100, 100, true));
        assert_eq!(q.job(id).unwrap().fraction, 0.5);
        q.apply(id, progress(10, 40, false));
        assert_eq!(q.job(id).unwrap().fraction, 0.625);
        q.apply(id, progress(40, 40, true));
        let j = q.job(id).unwrap();
        assert_eq!(j.state, State::Processing);
        assert_eq!(j.fraction, 1.0);
        assert_eq!((j.speed, j.eta), (None, None));
    }

    #[test]
    fn unknown_sizes_and_extra_streams_never_overshoot() {
        let mut q = Queue::new(1);
        let id = q.add(video("a"), MP3);
        q.start_ready();
        q.apply(id, Event::Progress { downloaded: 5, total: None, speed: None, eta: None, finished: false });
        assert_eq!(q.job(id).unwrap().fraction, 0.0);
        q.apply(id, progress(10, 10, true));
        q.apply(id, progress(5, 10, false));
        assert_eq!(q.job(id).unwrap().fraction, 1.0);
    }

    #[test]
    fn success_needs_a_file() {
        let mut q = Queue::new(2);
        let a = q.add(video("a"), MP3);
        let b = q.add(video("b"), MP3);
        q.start_ready();
        q.apply(a, Event::File("/v/a.mp3".into()));
        q.exited(a, true);
        assert_eq!(q.job(a).unwrap().state, State::Done("/v/a.mp3".into()));
        assert_eq!(q.job(a).unwrap().fraction, 1.0);
        q.exited(b, true);
        assert_eq!(q.job(b).unwrap().state, State::Failed("yt-dlp did not say where the file went".into()));
        assert_eq!(q.running(), 0);
    }

    #[test]
    fn failures_keep_the_reason() {
        let mut q = Queue::new(2);
        let a = q.add(video("a"), HD);
        let b = q.add(video("b"), HD);
        q.start_ready();
        q.apply(a, Event::Error("This video is unavailable".into()));
        q.exited(a, false);
        assert_eq!(q.job(a).unwrap().state, State::Failed("This video is unavailable".into()));
        q.exited(b, false);
        assert_eq!(q.job(b).unwrap().state, State::Failed("Download failed".into()));
    }

    #[test]
    fn cancelling() {
        let mut q = Queue::new(1);
        let a = q.add(video("a"), HD);
        let b = q.add(video("b"), HD);
        q.start_ready();
        assert!(!q.cancel(b), "queued job had no process");
        assert_eq!(q.job(b).unwrap().state, State::Cancelled);
        assert!(q.cancel(a), "running job must be stopped");
        assert_eq!(q.job(a).unwrap().state, State::Cancelled);
        // The killed process exits afterwards; that changes nothing.
        q.exited(a, false);
        q.apply(a, progress(1, 2, false));
        assert_eq!(q.job(a).unwrap().state, State::Cancelled);
        assert!(!q.cancel(a));
        assert!(!q.cancel(42));
        assert!(q.start_ready().is_empty());
    }

    #[test]
    fn finished_jobs_can_be_cleared() {
        let mut q = Queue::new(1);
        let a = q.add(video("a"), HD);
        let b = q.add(video("b"), HD);
        q.start_ready();
        q.cancel(a);
        assert!(State::Cancelled.is_finished() && !State::Processing.is_finished());
        q.clear_finished();
        assert_eq!(q.jobs().len(), 1);
        assert_eq!(q.jobs()[0].id, b);
        // Ids are never reused.
        assert!(q.add(video("c"), HD) > b);
    }

    #[test]
    fn events_for_unknown_jobs_are_ignored() {
        let mut q = Queue::new(1);
        q.apply(7, progress(1, 2, false));
        q.exited(7, true);
        assert!(q.jobs().is_empty());
    }
}
