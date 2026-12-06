//! Crawl engine: discovery, persistent queue, HTTP, scope, robots.txt and rate control.
//! Independent of the interface; `run` is synchronous and can be called from a CLI.

pub mod http;
pub mod limiter;
pub mod robots;
pub mod sitemap;
pub mod urls;

use crate::audit::{self, extract::decode, rules};
use crate::model::{CrawlSettings, Mode};
use crate::storage::{self, status, write};
use anyhow::{Context, Result, bail};
use http::{Fetched, Http};
use robots::Robots;
use rusqlite::Connection;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::OnceCell;
use tokio::task::JoinSet;
use url::Url;
use urls::ScopeRules;
use write::{Job, Limits, NewUrl, Outcome};

const MAX_SITEMAP_FILES: usize = 500;
const MAX_ROBOTS_BYTES: usize = 512 * 1024;
const BATCH_SIZE: usize = 25;
const BATCH_INTERVAL: Duration = Duration::from_millis(250);

#[derive(Default)]
pub struct Control {
    pub paused: Arc<AtomicBool>,
    pub cancelled: AtomicBool,
}

pub struct CrawlHandle {
    pub crawl_id: i64,
    pub control: Arc<Control>,
    thread: std::thread::JoinHandle<()>,
}

impl CrawlHandle {
    pub fn pause(&self) {
        self.control.paused.store(true, Ordering::Relaxed);
    }
    pub fn resume(&self) {
        self.control.paused.store(false, Ordering::Relaxed);
    }
    pub fn cancel(&self) {
        self.control.cancelled.store(true, Ordering::Relaxed);
    }
    pub fn is_paused(&self) -> bool {
        self.control.paused.load(Ordering::Relaxed)
    }
    pub fn is_finished(&self) -> bool {
        self.thread.is_finished()
    }
    pub fn wait(self) {
        let _ = self.thread.join();
    }
}

/// Starts the crawl on its own thread, or resumes it where it stopped.
/// On error the crawl is marked `failed` and the reason is added to its note.
pub fn spawn(db: PathBuf, crawl_id: i64) -> CrawlHandle {
    let control = Arc::new(Control::default());
    let thread_control = control.clone();
    let thread = std::thread::spawn(move || {
        if let Err(error) = run(&db, crawl_id, &thread_control)
            && let Ok(conn) = storage::open(&db)
        {
            let _ = storage::add_note(&conn, crawl_id, &format!("{error:#}"));
            let _ = write::requeue_in_progress(&conn, crawl_id);
            let _ = storage::set_status(&conn, crawl_id, status::FAILED);
        }
    });
    CrawlHandle {
        crawl_id,
        control,
        thread,
    }
}

pub fn run(db: &Path, crawl_id: i64, control: &Control) -> Result<()> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    runtime.block_on(crawl(db, crawl_id, control))
}

struct Shared {
    settings: CrawlSettings,
    scope: ScopeRules,
    http: Http,
    robots: Mutex<HashMap<String, Arc<OnceCell<Arc<Robots>>>>>,
}

impl Shared {
    async fn robots_for(&self, url: &Url) -> Arc<Robots> {
        let origin = url.origin().ascii_serialization();
        let cell = self
            .robots
            .lock()
            .unwrap()
            .entry(origin.clone())
            .or_default()
            .clone();
        cell.get_or_init(|| async { Arc::new(self.load_robots(&origin).await) })
            .await
            .clone()
    }

    /// RFC 9309: 4xx → no restrictions; 5xx or network error → everything blocked.
    async fn load_robots(&self, origin: &str) -> Robots {
        let Some(url) = urls::parse(&format!("{origin}/robots.txt")) else {
            return Robots::default();
        };
        match self.get_following(url, MAX_ROBOTS_BYTES).await {
            Ok(f) if (200..300).contains(&f.status) => {
                let text = String::from_utf8_lossy(&f.body).into_owned();
                let mut robots = Robots::parse(&text, &self.settings.user_agent);
                robots.text = text;
                robots.state = "found";
                robots
            }
            Ok(f) if f.status == 429 || f.status >= 500 => {
                Robots::unreachable(format!("HTTP {}", f.status))
            }
            Ok(_) => Robots::missing(),
            Err(e) => Robots::unreachable(e),
        }
    }

    /// Follows at most 5 redirects for robots.txt and sitemap files.
    async fn get_following(&self, mut url: Url, max_bytes: usize) -> Result<Fetched, String> {
        for _ in 0..=5 {
            let fetched = self.http.get(&url, max_bytes).await?;
            if (300..400).contains(&fetched.status)
                && let Some(next) = fetched
                    .location
                    .as_deref()
                    .and_then(|l| urls::resolve(&url, l))
            {
                url = next;
                continue;
            }
            return Ok(fetched);
        }
        Err("Too many redirects".into())
    }

    async fn process(self: Arc<Self>, job: Job) -> (Job, Outcome) {
        let outcome = self.fetch(&job).await;
        (job, outcome)
    }

    async fn fetch(&self, job: &Job) -> Outcome {
        let Some(url) = urls::parse(&job.norm) else {
            return failure("Invalid URL".into());
        };
        let path = match url.query() {
            Some(q) => format!("{}?{q}", url.path()),
            None => url.path().to_owned(),
        };
        if let Some(reason) = self.robots_for(&url).await.blocked(&path) {
            return Outcome {
                state: "blocked",
                findings: vec![rules::Finding::new("robots_blocked", reason.clone())],
                indexable: Some((false, reason.clone())),
                error: reason,
                ..Default::default()
            };
        }
        let fetched = match self.http.get(&url, self.settings.max_body_bytes).await {
            Ok(f) => f,
            Err(e) => return failure(e),
        };

        let mut outcome = Outcome {
            state: "done",
            response: Some(write::ResponseRow {
                status: fetched.status,
                content_type: fetched.content_type.clone(),
                duration_ms: fetched.duration.as_millis() as u64,
                size: fetched.body.len(),
                result_url: fetched
                    .location
                    .as_deref()
                    .and_then(|l| urls::resolve(&url, l))
                    .map_or_else(|| job.norm.clone(), |u| u.to_string()),
                headers: fetched.headers.clone(),
                truncated: fetched.truncated,
            }),
            x_robots: fetched.x_robots.clone(),
            ..Default::default()
        };
        let status = fetched.status;

        if (300..400).contains(&status) {
            self.redirect(job, &url, &fetched, &mut outcome);
        } else if status >= 400 {
            let rule = if status >= 500 {
                "http_5xx"
            } else {
                "http_4xx"
            };
            outcome
                .findings
                .push(rules::Finding::new(rule, format!("HTTP {status}")));
        }

        let content_type = fetched.content_type.to_ascii_lowercase();
        let is_html = content_type.contains("html")
            || (content_type.is_empty() && fetched.body.trim_ascii_start().starts_with(b"<"));
        outcome.indexable = Some(rules::indexability(
            status,
            &job.norm,
            "",
            &fetched.x_robots,
            &[],
        ));
        if !(200..300).contains(&status) || job.kind != "page" || !is_html {
            return outcome;
        }

        let max_links = self.settings.max_links_per_page;
        let page_url = url.clone();
        let body = fetched.body;
        let parsed = tokio::task::spawn_blocking(move || {
            audit::extract(&decode(&body, &content_type), &page_url, max_links)
        })
        .await;
        let mut facts = match parsed {
            Ok(f) => f,
            Err(e) => return failure(format!("Could not parse HTML: {e}")),
        };
        facts.links_truncated |= fetched.truncated;

        outcome.indexable = Some(rules::indexability(
            status,
            &job.norm,
            &facts.meta_robots,
            &fetched.x_robots,
            &facts.canonicals,
        ));
        outcome.findings.extend(rules::page_findings(
            &job.norm,
            &facts,
            &fetched.x_robots,
            &self.settings.thresholds,
        ));
        for link in &facts.links {
            let Some(target) = urls::parse(&link.norm) else {
                outcome.internal_links.push(false);
                continue;
            };
            let internal = self.scope.contains(&target);
            outcome.internal_links.push(internal);
            let image = link.kind == "img";
            let wanted = internal || (image && self.settings.check_external_images);
            if self.settings.follows_links() && wanted {
                outcome.discovered.push(NewUrl {
                    url: link.url.clone(),
                    norm: link.norm.clone(),
                    source: if image { "image" } else { "link" },
                    from: job.norm.clone(),
                    kind: if image { "image" } else { "page" },
                    depth: if job.depth < 0 { -1 } else { job.depth + 1 },
                    redirect_hops: 0,
                });
            }
        }
        outcome.facts = Some(facts);
        outcome
    }

    fn redirect(&self, job: &Job, url: &Url, fetched: &Fetched, outcome: &mut Outcome) {
        let status = fetched.status;
        let Some(target) = fetched
            .location
            .as_deref()
            .and_then(|l| urls::resolve(url, l))
        else {
            outcome.findings.push(rules::Finding::new(
                "redirect",
                format!("HTTP {status}, no valid Location header"),
            ));
            return;
        };
        let norm = urls::normalize(&target);
        let in_scope = self.scope.contains(&target)
            || (job.kind == "image" && self.settings.check_external_images);
        let evidence = format!("HTTP {status} → {target}");
        let mut finding = rules::Finding::new("redirect", evidence.clone());
        finding.target = norm.clone();
        outcome.findings.push(finding);
        if !in_scope {
            outcome.findings.push(rules::Finding::new(
                "redirect_out_of_scope",
                format!("{evidence} (not followed)"),
            ));
        } else if job.redirect_hops < self.settings.max_redirects {
            outcome.discovered.push(NewUrl {
                url: target.to_string(),
                norm: norm.clone(),
                source: "redirect",
                from: job.norm.clone(),
                kind: if job.kind == "image" { "image" } else { "page" },
                depth: job.depth,
                redirect_hops: job.redirect_hops + 1,
            });
        } else {
            outcome.findings.push(rules::Finding::new(
                "redirect_too_long",
                format!(
                    "Limit of {} hops exceeded: {evidence}",
                    self.settings.max_redirects
                ),
            ));
        }
        outcome.redirect = Some(write::RedirectRow {
            status,
            location: target.to_string(),
            target_norm: norm,
            in_scope,
        });
    }
}

fn failure(error: String) -> Outcome {
    Outcome {
        state: "error",
        findings: vec![rules::Finding::new("connection_error", error.clone())],
        indexable: Some((false, "No response".into())),
        error,
        ..Default::default()
    }
}

async fn crawl(db: &Path, crawl_id: i64, control: &Control) -> Result<()> {
    let mut conn = storage::open(db)?;
    let settings = storage::crawl_settings(&conn, crawl_id)?;
    let shared = Arc::new(Shared {
        scope: ScopeRules::new(&settings),
        http: Http::new(&settings, control.paused.clone())?,
        robots: Mutex::new(HashMap::new()),
        settings,
    });
    write::requeue_in_progress(&conn, crawl_id)?;
    storage::set_status(&conn, crawl_id, status::RUNNING)?;
    let mut limits = Limits {
        max_urls: shared.settings.max_urls,
        max_depth: shared.settings.max_depth,
        url_count: write::url_count(&conn, crawl_id)?,
    };

    let prepared: bool = conn.query_row(
        "SELECT prepared FROM crawls WHERE id = ?1",
        [crawl_id],
        |r| r.get(0),
    )?;
    if !prepared {
        // Allow cancelling while a long sitemap is being read.
        let work = prepare(&mut conn, crawl_id, &shared, &mut limits);
        tokio::select! {
            result = work => result?,
            () = cancelled(control) => {
                storage::set_status(&conn, crawl_id, status::CANCELLED)?;
                return Ok(());
            }
        }
    }

    // Keep the start origin's robots.txt for the sitemap and robots view.
    if let Some(start) = urls::parse_user_input(&shared.settings.start_url) {
        let robots = shared.robots_for(&start).await;
        write::set_robots(&conn, crawl_id, robots.state, &robots.text)?;
    }

    let concurrency = shared.settings.concurrency.clamp(1, 64);
    let mut tasks = JoinSet::new();
    let mut running = HashMap::new();
    let mut done: Vec<(Job, Outcome)> = Vec::new();
    let mut flushed = Instant::now();
    let mut shown_paused = false;

    loop {
        if control.cancelled.load(Ordering::Relaxed) {
            tasks.shutdown().await;
            flush(&mut conn, crawl_id, &mut done, &mut limits)?;
            write::requeue_in_progress(&conn, crawl_id)?;
            audit::site::analyze(&mut conn, crawl_id, &shared.settings, true)?;
            return storage::set_status(&conn, crawl_id, status::CANCELLED);
        }
        let paused = control.paused.load(Ordering::Relaxed);
        if paused != shown_paused {
            shown_paused = paused;
            let value = if paused {
                status::PAUSED
            } else {
                status::RUNNING
            };
            storage::set_status(&conn, crawl_id, value)?;
        }

        let mut queue_empty = false;
        while !paused && tasks.len() < concurrency {
            let Some(job) = write::claim(&conn, crawl_id)? else {
                queue_empty = true;
                break;
            };
            let id = job.id;
            let handle = tasks.spawn(shared.clone().process(job.clone()));
            running.insert(handle.id(), (id, job));
        }

        if queue_empty && tasks.is_empty() {
            if !done.is_empty() {
                flush(&mut conn, crawl_id, &mut done, &mut limits)?;
                continue;
            }
            if promote_seeds(&mut conn, crawl_id, &shared, &mut limits)? > 0 {
                continue;
            }
            break;
        }

        if tasks.is_empty() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        } else {
            // Wait for the first result, then collect the others that are ready.
            let mut next =
                tokio::time::timeout(Duration::from_millis(50), tasks.join_next_with_id())
                    .await
                    .ok()
                    .flatten();
            while let Some(result) = next {
                match result {
                    Ok((task, output)) => {
                        running.remove(&task);
                        done.push(output);
                    }
                    Err(e) => {
                        if let Some((_, job)) = running.remove(&e.id()) {
                            done.push((job, failure(format!("Internal error: {e}"))));
                        }
                    }
                }
                next = tasks.try_join_next_with_id();
            }
        }
        if done.len() >= BATCH_SIZE
            || (!done.is_empty() && (flushed.elapsed() >= BATCH_INTERVAL || tasks.is_empty()))
        {
            flush(&mut conn, crawl_id, &mut done, &mut limits)?;
            flushed = Instant::now();
        }
    }

    let partial: bool = conn.query_row(
        "SELECT url_limit_hit OR depth_limit_hit FROM crawls WHERE id = ?1",
        [crawl_id],
        |r| r.get(0),
    )?;
    audit::site::analyze(&mut conn, crawl_id, &shared.settings, partial)?;
    storage::set_status(&conn, crawl_id, status::COMPLETED)
}

async fn cancelled(control: &Control) {
    while !control.cancelled.load(Ordering::Relaxed) {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn flush(
    conn: &mut Connection,
    crawl_id: i64,
    done: &mut Vec<(Job, Outcome)>,
    limits: &mut Limits,
) -> Result<()> {
    if done.is_empty() {
        return Ok(());
    }
    let tx = conn.transaction()?;
    for (job, outcome) in done.drain(..) {
        write::save_outcome(&tx, crawl_id, &job, &outcome, limits)?;
    }
    tx.commit()?;
    Ok(())
}

/// In site mode, queues sitemap/list URLs once the link queue is empty.
fn promote_seeds(
    conn: &mut Connection,
    crawl_id: i64,
    shared: &Shared,
    limits: &mut Limits,
) -> Result<usize> {
    if shared.settings.mode != Mode::Site {
        return Ok(0);
    }
    let seeds: Vec<(String, String, String, String)> = conn
        .prepare(
            "SELECT url, norm, origin, detail FROM seeds s WHERE crawl_id = ?1 AND NOT EXISTS
                 (SELECT 1 FROM crawl_urls u WHERE u.crawl_id = s.crawl_id AND u.norm = s.norm)",
        )?
        .query_map([crawl_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let before = limits.url_count;
    let tx = conn.transaction()?;
    for (url, norm, origin, detail) in seeds {
        if !urls::parse(&norm).is_some_and(|u| shared.scope.contains(&u)) {
            continue;
        }
        let new = NewUrl {
            url,
            norm,
            source: if origin == "list" { "list" } else { "sitemap" },
            from: detail,
            kind: "page",
            depth: -1,
            redirect_hops: 0,
        };
        write::add_url(&tx, crawl_id, &new, limits)?;
    }
    tx.commit()?;
    Ok(limits.url_count - before)
}

/// Builds the initial queue. Safe to run again if interrupted.
async fn prepare(
    conn: &mut Connection,
    crawl_id: i64,
    shared: &Shared,
    limits: &mut Limits,
) -> Result<()> {
    let settings = &shared.settings;
    let start = urls::parse_user_input(&settings.start_url);
    let new = |url: &Url, source, depth| NewUrl {
        url: url.to_string(),
        norm: urls::normalize(url),
        source,
        from: String::new(),
        kind: "page",
        depth,
        redirect_hops: 0,
    };
    let list: Vec<(String, Url)> = settings
        .url_list
        .iter()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| {
            let url = urls::parse_user_input(l);
            if url.is_none() {
                let _ = storage::add_note(conn, crawl_id, &format!("Skipped invalid URL: {l}"));
            }
            url.map(|u| (l.trim().to_owned(), u))
        })
        .collect();

    match settings.mode {
        Mode::List => {
            if list.is_empty() {
                bail!("No valid URL in the list");
            }
            let tx = conn.transaction()?;
            for (original, url) in &list {
                let mut item = new(url, "list", 0);
                item.url = original.clone();
                write::add_seed(&tx, crawl_id, original, &item.norm, "list", "")?;
                write::add_url(&tx, crawl_id, &item, limits)?;
            }
            tx.commit()?;
        }
        Mode::Site => {
            let start = start.context("Enter a valid site URL")?;
            write::add_url(conn, crawl_id, &new(&start, "start", 0), limits)?;
            for (original, url) in &list {
                write::add_seed(conn, crawl_id, original, &urls::normalize(url), "list", "")?;
            }
            if settings.use_sitemaps {
                let mut files = shared.robots_for(&start).await.sitemaps.clone();
                let declared = !files.is_empty();
                if !declared && let Some(url) = urls::resolve(&start, "/sitemap.xml") {
                    files.push(url.to_string());
                }
                read_sitemaps(conn, crawl_id, shared, files, declared).await?;
            }
        }
        Mode::Sitemap => {
            let sitemap_url = start.context("Enter a valid sitemap URL")?;
            let found =
                read_sitemaps(conn, crawl_id, shared, vec![sitemap_url.to_string()], true).await?;
            if found == 0 {
                bail!("No URL could be read from the sitemap: {sitemap_url}");
            }
            let entries: Vec<(String, String, String)> = conn
                .prepare(
                    "SELECT url, norm, detail FROM seeds
                     WHERE crawl_id = ?1 AND origin = 'sitemap' ORDER BY rowid",
                )?
                .query_map([crawl_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<rusqlite::Result<_>>()?;
            let tx = conn.transaction()?;
            if settings.follow_links
                && let Some(root) = urls::resolve(&sitemap_url, "/")
            {
                write::add_url(&tx, crawl_id, &new(&root, "start", 0), limits)?;
            }
            let mut outside = 0;
            for (url, norm, detail) in entries {
                if !urls::parse(&norm).is_some_and(|u| shared.scope.contains(&u)) {
                    outside += 1;
                    continue;
                }
                let item = NewUrl {
                    url,
                    norm,
                    source: "sitemap",
                    from: detail,
                    kind: "page",
                    depth: if settings.follow_links { -1 } else { 0 },
                    redirect_hops: 0,
                };
                write::add_url(&tx, crawl_id, &item, limits)?;
            }
            if outside > 0 {
                storage::add_note(
                    &tx,
                    crawl_id,
                    &format!("{outside} sitemap URLs are out of scope and were not crawled"),
                )?;
            }
            tx.commit()?;
        }
    }
    conn.execute("UPDATE crawls SET prepared = 1 WHERE id = ?1", [crawl_id])?;
    Ok(())
}

/// Reads the sitemap index and child sitemaps; writes the URLs found into `seeds`.
/// If `report` is false (guessed /sitemap.xml), errors are not added to the note.
async fn read_sitemaps(
    conn: &mut Connection,
    crawl_id: i64,
    shared: &Shared,
    files: Vec<String>,
    report: bool,
) -> Result<usize> {
    let mut queue: VecDeque<String> = files.into();
    let mut seen = HashSet::new();
    let mut total = 0;
    while let Some(file) = queue.pop_front() {
        let Some(url) = urls::parse(&file) else {
            continue;
        };
        if !seen.insert(urls::normalize(&url)) {
            continue;
        }
        if seen.len() > MAX_SITEMAP_FILES {
            storage::add_note(conn, crawl_id, "Sitemap file limit exceeded")?;
            break;
        }
        let parsed = match shared
            .get_following(url.clone(), sitemap::MAX_SITEMAP_BYTES)
            .await
        {
            Ok(f) if !(200..300).contains(&f.status) => Err(format!("HTTP {}", f.status)),
            Ok(f) if f.truncated => Err("exceeds the size limit".into()),
            Ok(f) => sitemap::decompress(f.body).and_then(|b| sitemap::parse(&b)),
            Err(e) => Err(e),
        };
        match parsed {
            Ok(map) => {
                queue.extend(map.children);
                let tx = conn.transaction()?;
                // A reasonable ceiling above the URL limit, for memory and the database.
                let cap = shared.settings.max_urls.saturating_mul(2).max(50_000);
                for entry in map.urls {
                    if total >= cap {
                        break;
                    }
                    if let Some(u) = urls::parse(&entry) {
                        write::add_seed(
                            &tx,
                            crawl_id,
                            &entry,
                            &urls::normalize(&u),
                            "sitemap",
                            url.as_str(),
                        )?;
                        total += 1;
                    }
                }
                tx.commit()?;
            }
            Err(e) if report || seen.len() > 1 => {
                storage::add_note(
                    conn,
                    crawl_id,
                    &format!("Could not read sitemap {url}: {e}"),
                )?;
            }
            Err(_) => {}
        }
    }
    Ok(total)
}
