//! Small local HTTP server for the tests and `examples/test_site.rs`.
#![allow(dead_code)]

use flate2::{Compression, write::GzEncoder};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub struct Site {
    pub base: String,
    hits: Arc<Mutex<HashMap<String, usize>>>,
}

impl Site {
    pub fn hits(&self, path: &str) -> usize {
        self.hits.lock().unwrap().get(path).copied().unwrap_or(0)
    }
    pub fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }
    pub fn all_hits(&self) -> HashMap<String, usize> {
        self.hits.lock().unwrap().clone()
    }
}

/// If `port` is 0 a free port is chosen. `delay` applies only to /p/ pages.
pub fn start(port: u16, delay: Duration) -> Site {
    start_with(port, delay, None)
}

/// Like `start`; `robots` replaces the /robots.txt response with an empty one of that status.
pub fn start_with(port: u16, delay: Duration, robots: Option<u16>) -> Site {
    let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
    let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let hits: Arc<Mutex<HashMap<String, usize>>> = Default::default();
    let (shared_hits, shared_base) = (hits.clone(), base.clone());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (hits, base) = (shared_hits.clone(), shared_base.clone());
            std::thread::spawn(move || serve(stream, &base, &hits, delay, robots));
        }
    });
    Site { base, hits }
}

fn page(title: &str, head: &str, body: &str) -> String {
    format!(
        "<!doctype html><html><head><meta charset=utf-8><title>{title}</title>{head}</head>\
         <body><h1>{title}</h1>{body}</body></html>"
    )
}

type Reply = (u16, Vec<(&'static str, String)>, Vec<u8>);

fn html(body: String) -> Reply {
    (
        200,
        vec![("Content-Type", "text/html; charset=utf-8".into())],
        body.into_bytes(),
    )
}

fn redirect(status: u16, to: &str) -> Reply {
    (status, vec![("Location", to.into())], Vec::new())
}

fn xml(body: String) -> Reply {
    (
        200,
        vec![("Content-Type", "application/xml".into())],
        body.into_bytes(),
    )
}

fn urlset(base: &str, paths: &[&str]) -> String {
    let urls: String = paths
        .iter()
        .map(|p| format!("<url><loc>{base}{p}</loc></url>"))
        .collect();
    format!("<?xml version=\"1.0\"?><urlset>{urls}</urlset>")
}

fn route(path: &str, base: &str, hit: usize) -> Reply {
    match path {
        "/robots.txt" => (
            200,
            vec![("Content-Type", "text/plain".into())],
            format!("User-agent: *\nDisallow: /private\nSitemap: {base}/sitemap.xml\n")
                .into_bytes(),
        ),
        "/" => html(page(
            "Home page",
            "<meta name=description content='Test site'>",
            "<nav><a href='/a'>Page A</a> <a href='a#section'>Section A</a> <a href='/b'>Page B</a></nav>\
             <a href='/missing' rel='nofollow'>Missing page</a> <a href='/r1'>Chain</a>\
             <a href='/loop1'>Loop</a> <a href='/noindex'>Noindex</a> <a href='/canonical'>Canonical</a>\
             <a href='/private/x'>Private</a> <a href='https://example.invalid/'>External</a>\
             <a href='/outside'>Redirects outside</a> <a href='/xrobots'>X</a> <a href='/error'>500</a>\
             <img src='/ok.png' alt='OK'><img src='/missing.png'><img src='/ok.png' alt=''>\
             <a href='/p/0'>List</a>",
        )),
        "/a" => html(page(
            "Same Title",
            "",
            "<p>A content</p><a href='/deep'>Deep</a>",
        )),
        "/b" => html(page(
            "Same Title",
            "",
            "<p>B content</p><a href='/missing'>Missing again</a>",
        )),
        "/deep" => html(page("Deep page", "", "<a href='/'>Home</a>")),
        "/r1" => redirect(301, "/r2"),
        "/r2" => redirect(302, "/final"),
        "/final" => html(page("Final target", "", "")),
        "/loop1" => redirect(301, "/loop2"),
        "/loop2" => redirect(301, "/loop1"),
        "/outside" => redirect(301, "http://example.invalid/target"),
        "/noindex" => html(page("Hidden", "<meta name=robots content=noindex>", "")),
        "/xrobots" => {
            let mut reply = html(page("Title X", "", ""));
            reply.1.push(("X-Robots-Tag", "noindex".into()));
            reply
        }
        "/canonical" => html(page("Canonical", "<link rel=canonical href='/a'>", "")),
        "/orphan" => html(page("Orphan", "", "<a href='/orphan-child'>child</a>")),
        "/orphan-child" => html(page("Orphan child", "", "")),
        "/error" => (500, vec![], b"x".to_vec()),
        "/wait429" if hit == 1 => (429, vec![("Retry-After", "1".into())], Vec::new()),
        "/wait429" => html(page("Finally", "", "")),
        "/ok.png" => (
            200,
            vec![("Content-Type", "image/png".into())],
            vec![0x89; 64],
        ),
        // hreflang cluster: A lists A, B and C; B lists only itself; C does not exist.
        "/i18n/a" => html(page(
            "Alt A",
            &format!(
                "<link rel=alternate hreflang=en href='{base}/i18n/a'>\
                 <link rel=alternate hreflang=tr href='{base}/i18n/b'>\
                 <link rel=alternate hreflang=de href='{base}/i18n/c'>"
            ),
            "",
        )),
        "/i18n/b" => html(page(
            "Alt B",
            &format!("<link rel=alternate hreflang=tr href='{base}/i18n/b'>"),
            "",
        )),
        "/sitemap.xml" => xml(format!(
            "<sitemapindex><sitemap><loc>{base}/sm1.xml.gz</loc></sitemap>\
             <sitemap><loc>{base}/sm2.xml</loc></sitemap></sitemapindex>"
        )),
        "/sm1.xml.gz" => {
            let mut gz = GzEncoder::new(Vec::new(), Compression::default());
            gz.write_all(urlset(base, &["/a", "/orphan", "/missing", "/noindex"]).as_bytes())
                .unwrap();
            (
                200,
                vec![("Content-Type", "application/gzip".into())],
                gz.finish().unwrap(),
            )
        }
        "/sm2.xml" => xml(urlset(base, &["/r1", "/canonical", "/error"])),
        // Chain of pages 0..60, used by the pause tests.
        p => match p.strip_prefix("/p/").and_then(|n| n.parse::<u32>().ok()) {
            Some(n) if n < 60 => {
                let next = if n < 59 {
                    format!("<a href='/p/{}'>next</a>", n + 1)
                } else {
                    String::new()
                };
                html(page(&format!("Part {n}"), "", &next))
            }
            _ => (
                404,
                vec![("Content-Type", "text/html".into())],
                b"<h1>404</h1>".to_vec(),
            ),
        },
    }
}

fn serve(
    stream: TcpStream,
    base: &str,
    hits: &Mutex<HashMap<String, usize>>,
    delay: Duration,
    robots: Option<u16>,
) -> Option<()> {
    let mut reader = BufReader::new(stream.try_clone().ok()?);
    let mut stream = stream;
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let path = line.split_whitespace().nth(1)?.to_owned();
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).ok()? == 0 || header == "\r\n" {
            break;
        }
    }
    let hit = {
        let mut hits = hits.lock().unwrap();
        let n = hits.entry(path.clone()).or_default();
        *n += 1;
        *n
    };
    if path.starts_with("/p/") {
        std::thread::sleep(delay);
    }
    let (status, headers, body) = match (path.as_str(), robots) {
        ("/robots.txt", Some(code)) => (code, vec![("Content-Type", "text/plain".into())], vec![]),
        _ => route(&path, base, hit),
    };
    let mut out = format!(
        "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    for (k, v) in headers {
        out.push_str(&format!("{k}: {v}\r\n"));
    }
    out.push_str("\r\n");
    stream.write_all(out.as_bytes()).ok()?;
    stream.write_all(&body).ok()
}
