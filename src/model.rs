use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    #[default]
    Site,
    List,
    Sitemap,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Scope {
    /// Start host only.
    #[default]
    Host,
    /// Host and its subdomains.
    Subdomains,
    /// Host and the directory of the start path.
    Path,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Thresholds {
    pub title_min: usize,
    pub title_max: usize,
    pub description_min: usize,
    pub description_max: usize,
    pub h1_max: usize,
    pub h2_max: usize,
}

impl Default for Thresholds {
    fn default() -> Self {
        Self {
            title_min: 30,
            title_max: 60,
            description_min: 70,
            description_max: 160,
            h1_max: 70,
            h2_max: 70,
        }
    }
}

/// Settings of one crawl; a copy is stored with the crawl.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CrawlSettings {
    pub mode: Mode,
    /// Start URL in site mode, sitemap URL in sitemap mode.
    pub start_url: String,
    /// URLs to check in list mode; extra sources in site mode.
    pub url_list: Vec<String>,
    pub scope: Scope,
    /// Follow links on pages in list/sitemap mode.
    pub follow_links: bool,
    /// In site mode, read sitemaps via robots.txt and /sitemap.xml.
    pub use_sitemaps: bool,
    pub check_external_images: bool,
    pub max_urls: usize,
    pub max_depth: usize,
    pub concurrency: usize,
    /// Requests per second per host; 0 = unlimited.
    pub requests_per_second: f64,
    pub timeout_secs: u64,
    pub max_retries: u32,
    pub max_redirects: usize,
    pub max_body_bytes: usize,
    pub max_links_per_page: usize,
    pub user_agent: String,
    pub thresholds: Thresholds,
}

impl Default for CrawlSettings {
    fn default() -> Self {
        Self {
            mode: Mode::Site,
            start_url: String::new(),
            url_list: Vec::new(),
            scope: Scope::Host,
            follow_links: false,
            use_sitemaps: true,
            check_external_images: false,
            max_urls: 10_000,
            max_depth: 20,
            concurrency: 4,
            requests_per_second: 5.0,
            timeout_secs: 20,
            max_retries: 2,
            max_redirects: 10,
            max_body_bytes: 5 * 1024 * 1024,
            max_links_per_page: 5_000,
            user_agent: concat!("AnalixyCrawler/", env!("CARGO_PKG_VERSION")).to_owned(),
            thresholds: Thresholds::default(),
        }
    }
}

impl CrawlSettings {
    pub fn follows_links(&self) -> bool {
        self.mode == Mode::Site || self.follow_links
    }
}

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}
