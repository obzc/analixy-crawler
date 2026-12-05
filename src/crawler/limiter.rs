//! Per-host concurrency, request rate and 429 back-off.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::Instant;

struct Host {
    slots: Arc<Semaphore>,
    next: Mutex<Instant>,
}

pub struct Limiter {
    hosts: Mutex<HashMap<String, Arc<Host>>>,
    concurrency: usize,
    interval: Duration,
}

impl Limiter {
    pub fn new(concurrency: usize, requests_per_second: f64) -> Self {
        let interval = if requests_per_second > 0.0 {
            Duration::from_secs_f64((1.0 / requests_per_second).min(60.0))
        } else {
            Duration::ZERO
        };
        Self {
            hosts: Mutex::new(HashMap::new()),
            concurrency: concurrency.max(1),
            interval,
        }
    }

    fn host(&self, name: &str) -> Arc<Host> {
        let mut hosts = self.hosts.lock().unwrap();
        hosts
            .entry(name.to_owned())
            .or_insert_with(|| {
                Arc::new(Host {
                    slots: Arc::new(Semaphore::new(self.concurrency)),
                    next: Mutex::new(Instant::now()),
                })
            })
            .clone()
    }

    /// Waits for the request's turn; the permit must be held until the request ends.
    pub async fn acquire(&self, name: &str) -> OwnedSemaphorePermit {
        let host = self.host(name);
        let permit = host
            .slots
            .clone()
            .acquire_owned()
            .await
            .expect("semaphore is never closed");
        loop {
            let wait_until = {
                let mut next = host.next.lock().unwrap();
                let now = Instant::now();
                if *next <= now {
                    *next = now + self.interval;
                    None
                } else {
                    Some(*next)
                }
            };
            match wait_until {
                Some(t) => tokio::time::sleep_until(t).await,
                None => return permit,
            }
        }
    }

    /// Retry-After: no new request to the host is started during this period.
    pub fn penalize(&self, name: &str, delay: Duration) {
        let host = self.host(name);
        let mut next = host.next.lock().unwrap();
        *next = (*next).max(Instant::now() + delay);
    }
}
