//! A person and a clock for library level tests.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hsrcpay_cli::clock::Clock;
use hsrcpay_cli::terminal::Terminal;

#[derive(Default)]
pub struct Person {
    pub interactive: bool,
    pub answer: String,
    pub said: Mutex<Vec<String>>,
    pub opened: Mutex<Vec<String>>,
}

impl Person {
    pub fn away() -> Arc<Self> {
        Arc::default()
    }

    pub fn answering(answer: &str) -> Arc<Self> {
        Arc::new(Self { interactive: true, answer: answer.into(), ..Self::default() })
    }

    pub fn heard(&self) -> String {
        self.said.lock().unwrap().join("\n")
    }
}

impl Terminal for Person {
    fn interactive(&self) -> bool {
        self.interactive
    }

    fn note(&self, line: &str) {
        self.said.lock().unwrap().push(line.to_owned());
    }

    fn ask(&self, question: &str) -> std::io::Result<String> {
        self.note(question);
        Ok(self.answer.clone())
    }

    fn open(&self, url: &str) {
        self.opened.lock().unwrap().push(url.to_owned());
    }
}

/// Starts at 2026-01-01T00:00:00Z; sleeping passes the time at once.
pub struct FastClock {
    pub now: Mutex<SystemTime>,
    pub slept: Mutex<Vec<Duration>>,
}

impl FastClock {
    pub fn new() -> Arc<Self> {
        let start = UNIX_EPOCH + Duration::from_secs(1_767_225_600);
        Arc::new(Self { now: Mutex::new(start), slept: Mutex::default() })
    }

    pub fn slept(&self) -> Vec<Duration> {
        self.slept.lock().unwrap().clone()
    }
}

impl Clock for FastClock {
    fn now(&self) -> SystemTime {
        *self.now.lock().unwrap()
    }

    fn sleep(&self, duration: Duration) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        *self.now.lock().unwrap() += duration;
        self.slept.lock().unwrap().push(duration);
        Box::pin(std::future::ready(()))
    }
}
