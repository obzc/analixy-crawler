//! Single request, size limit, bounded retries. Redirects are not followed.

use super::limiter::Limiter;
use crate::model::CrawlSettings;
use anyhow::Result;
use reqwest::header::{CONTENT_TYPE, LOCATION, RETRY_AFTER};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};
use url::Url;

const MAX_RETRY_AFTER: Duration = Duration::from_secs(300);

#[derive(Debug)]
pub struct Fetched {
    pub status: u16,
    pub content_type: String,
    pub location: Option<String>,
    pub headers: Vec<(String, String)>,
    pub x_robots: Vec<String>,
    pub body: Vec<u8>,
    pub truncated: bool,
    pub duration: Duration,
}

#[derive(Clone)]
pub struct Http {
    client: reqwest::Client,
    limiter: Arc<Limiter>,
    paused: Arc<AtomicBool>,
    max_retries: u32,
}

impl Http {
    pub fn new(settings: &CrawlSettings, paused: Arc<AtomicBool>) -> Result<Self> {
        let client = reqwest::Client::builder()
            .user_agent(&settings.user_agent)
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(settings.timeout_secs.max(1)))
            .build()?;
        Ok(Self {
            client,
            limiter: Arc::new(Limiter::new(
                settings.concurrency,
                settings.requests_per_second,
            )),
            paused,
            max_retries: settings.max_retries,
        })
    }

    /// Retries a limited number of times on 429/502/503/504, timeouts and connection errors.
    pub async fn get(&self, url: &Url, max_bytes: usize) -> Result<Fetched, String> {
        let host = format!(
            "{}:{}",
            url.host_str().unwrap_or_default(),
            url.port_or_known_default().unwrap_or(0)
        );
        let mut attempt = 0;
        loop {
            while self.paused.load(Ordering::Relaxed) {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            let permit = self.limiter.acquire(&host).await;
            let result = self.once(url, max_bytes).await;
            drop(permit);
            let backoff = Duration::from_millis(500 << attempt.min(5));
            let (retry, delay) = match &result {
                Ok(f) if matches!(f.status, 429 | 502 | 503 | 504) => {
                    let delay = retry_after(&f.headers).unwrap_or(backoff);
                    if f.status == 429 || delay > backoff {
                        self.limiter.penalize(&host, delay);
                    }
                    (true, delay)
                }
                Ok(_) => (false, backoff),
                Err((transient, _)) => (*transient, backoff),
            };
            if !retry || attempt >= self.max_retries {
                return result.map_err(|(_, message)| message);
            }
            attempt += 1;
            tokio::time::sleep(delay).await;
        }
    }

    async fn once(&self, url: &Url, max_bytes: usize) -> Result<Fetched, (bool, String)> {
        let started = Instant::now();
        let mut response = self
            .client
            .get(url.clone())
            .send()
            .await
            .map_err(describe)?;
        let status = response.status().as_u16();
        let text =
            |v: &reqwest::header::HeaderValue| String::from_utf8_lossy(v.as_bytes()).into_owned();
        let content_type = response
            .headers()
            .get(CONTENT_TYPE)
            .map(text)
            .unwrap_or_default();
        let location = response.headers().get(LOCATION).map(text);
        let x_robots = response
            .headers()
            .get_all("x-robots-tag")
            .iter()
            .map(text)
            .collect();
        let headers = response
            .headers()
            .iter()
            .filter(|(k, _)| k.as_str() != "set-cookie")
            .map(|(k, v)| (k.as_str().to_owned(), text(v)))
            .collect();
        let mut body = Vec::new();
        let mut truncated = false;
        while let Some(chunk) = response.chunk().await.map_err(describe)? {
            let room = max_bytes.saturating_sub(body.len());
            if chunk.len() > room {
                body.extend_from_slice(&chunk[..room]);
                truncated = true;
                break;
            }
            body.extend_from_slice(&chunk);
        }
        Ok(Fetched {
            status,
            content_type,
            location,
            headers,
            x_robots,
            body,
            truncated,
            duration: started.elapsed(),
        })
    }
}

fn describe(error: reqwest::Error) -> (bool, String) {
    let mut message = error.to_string();
    let mut source = std::error::Error::source(&error);
    while let Some(s) = source {
        message = format!("{message}: {s}");
        source = s.source();
    }
    if error.is_timeout() {
        (true, format!("Timeout: {message}"))
    } else {
        (
            error.is_connect() || error.is_body(),
            format!("Connection error: {message}"),
        )
    }
}

fn retry_after(headers: &[(String, String)]) -> Option<Duration> {
    let value = &headers.iter().find(|(k, _)| k == RETRY_AFTER.as_str())?.1;
    let delay = match value.trim().parse::<u64>() {
        Ok(secs) => Duration::from_secs(secs),
        Err(_) => httpdate::parse_http_date(value.trim())
            .ok()?
            .duration_since(SystemTime::now())
            .unwrap_or_default(),
    };
    Some(delay.min(MAX_RETRY_AFTER))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_after_seconds_is_capped() {
        let h = |v: &str| vec![("retry-after".to_owned(), v.to_owned())];
        assert_eq!(retry_after(&h("3")), Some(Duration::from_secs(3)));
        assert_eq!(retry_after(&h("99999")), Some(MAX_RETRY_AFTER));
        assert_eq!(
            retry_after(&h("Wed, 21 Oct 2015 07:28:00 GMT")),
            Some(Duration::ZERO)
        );
        assert_eq!(retry_after(&h("abc")), None);
    }
}
