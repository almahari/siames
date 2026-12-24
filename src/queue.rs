use crate::download::Options;
use std::{
    collections::{HashMap, VecDeque},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

const LIMIT: usize = 2;

#[derive(Clone)]
pub struct Job {
    pub id: u32,
    pub url: String,
    pub options: Options,
    pub folder: PathBuf,
    pub position: Option<usize>,
}

#[derive(Default)]
pub struct Queue {
    waiting: VecDeque<Job>,
    running: HashMap<u32, (Job, Arc<AtomicBool>)>,
    failed: HashMap<u32, Job>,
    pub paused: bool,
}

impl Queue {
    pub fn add(&mut self, job: Job) {
        self.waiting.push_back(job);
    }

    pub fn start(&mut self) -> Option<(Job, Arc<AtomicBool>)> {
        if self.paused || self.running.len() >= LIMIT {
            return None;
        }
        let job = self.waiting.pop_front()?;
        let flag = Arc::new(AtomicBool::new(false));
        self.running.insert(job.id, (job.clone(), flag.clone()));
        Some((job, flag))
    }

    pub fn finish(&mut self, id: u32, failed: bool) -> bool {
        let Some((job, flag)) = self.running.remove(&id) else {
            return false;
        };
        let cancelled = flag.load(Ordering::Relaxed);
        if failed && !cancelled {
            self.failed.insert(id, job);
        }
        cancelled
    }

    pub fn retry(&mut self, id: u32) {
        if let Some(job) = self.failed.remove(&id) {
            self.add(job);
        }
    }

    // A running job still occupies its slot until the process tree exits.
    pub fn cancel(&mut self, id: u32) -> bool {
        if let Some((_, flag)) = self.running.get(&id) {
            flag.store(true, Ordering::Relaxed);
            return false;
        }
        self.waiting.retain(|job| job.id != id);
        self.failed.remove(&id);
        true
    }

    pub fn stop(&mut self) {
        self.waiting.clear();
        for (_, flag) in self.running.values() {
            flag.store(true, Ordering::Relaxed);
        }
    }

    pub fn active(&self) -> bool {
        !self.running.is_empty()
    }
    pub fn busy(&self) -> bool {
        self.active() || !self.waiting.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn job(id: u32) -> Job {
        Job {
            id,
            url: format!("video-{id}"),
            position: Some(id as usize),
            folder: "original".into(),
            options: serde_json::from_str(r#"{"format":"video","quality":"720"}"#).unwrap(),
        }
    }

    #[test]
    fn bounded_fifo_cancellation_and_retry() {
        let mut q = Queue::default();
        for n in 1..=5 {
            q.add(job(n));
        }
        let (first, flag1) = q.start().unwrap();
        let (second, flag2) = q.start().unwrap();
        assert_eq!((first.id, second.id), (1, 2));
        assert!(!q.cancel(1));
        assert!(flag1.load(Ordering::Relaxed));
        assert!(!flag2.load(Ordering::Relaxed));
        assert!(q.cancel(3));
        assert!(q.start().is_none());
        assert!(q.finish(1, true));
        assert_eq!(q.start().unwrap().0.id, 4);
        assert!(!q.finish(2, true));
        q.paused = true;
        assert!(q.start().is_none());
        q.retry(2);
        q.paused = false;
        assert_eq!(q.start().unwrap().0.id, 5);
        q.finish(4, false);
        let retry = q.start().unwrap().0;
        assert_eq!(retry.id, 2);
        assert_eq!(retry.folder, PathBuf::from("original"));
        assert_eq!(retry.options.quality, crate::download::Quality::P720);
        q.stop();
        assert!(q.finish(5, true));
        assert!(q.finish(2, true));
        assert!(!q.busy());
    }
}
