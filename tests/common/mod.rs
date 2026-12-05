//! Testler ve `examples/test_site.rs` için küçük yerel HTTP sunucusu.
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

/// `port` 0 ise boş bir port seçilir. `delay` yalnızca /p/ sayfalarına uygulanır.
pub fn start(port: u16, delay: Duration) -> Site {
    let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
    let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let hits: Arc<Mutex<HashMap<String, usize>>> = Default::default();
    let (shared_hits, shared_base) = (hits.clone(), base.clone());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (hits, base) = (shared_hits.clone(), shared_base.clone());
            std::thread::spawn(move || serve(stream, &base, &hits, delay));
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
            format!("User-agent: *\nDisallow: /gizli\nSitemap: {base}/sitemap.xml\n").into_bytes(),
        ),
        "/" => html(page(
            "Ana sayfa",
            "<meta name=description content='Test sitesi'>",
            "<nav><a href='/a'>Sayfa A</a> <a href='a#bolum'>A bölümü</a> <a href='/b'>Sayfa B</a></nav>\
             <a href='/yok' rel='nofollow'>Kayıp sayfa</a> <a href='/r1'>Zincir</a>\
             <a href='/dongu1'>Döngü</a> <a href='/noindex'>Noindex</a> <a href='/kanonik'>Kanonik</a>\
             <a href='/gizli/x'>Gizli</a> <a href='https://example.invalid/'>Dış</a>\
             <a href='/disari'>Dışarı yönlenen</a> <a href='/xrobots'>X</a> <a href='/hata'>500</a>\
             <img src='/ok.png' alt='Tamam'><img src='/kayip.png'><img src='/ok.png' alt=''>\
             <a href='/p/0'>Liste</a>",
        )),
        "/a" => html(page(
            "Aynı Başlık",
            "",
            "<p>A içeriği</p><a href='/derin'>Derin</a>",
        )),
        "/b" => html(page(
            "Aynı Başlık",
            "",
            "<p>B içeriği</p><a href='/yok'>Yine kayıp</a>",
        )),
        "/derin" => html(page("Derin sayfa", "", "<a href='/'>Ana</a>")),
        "/r1" => redirect(301, "/r2"),
        "/r2" => redirect(302, "/son"),
        "/son" => html(page("Son hedef", "", "")),
        "/dongu1" => redirect(301, "/dongu2"),
        "/dongu2" => redirect(301, "/dongu1"),
        "/disari" => redirect(301, "http://example.invalid/hedef"),
        "/noindex" => html(page("Gizlenen", "<meta name=robots content=noindex>", "")),
        "/xrobots" => {
            let mut reply = html(page("Başlık X", "", ""));
            reply.1.push(("X-Robots-Tag", "noindex".into()));
            reply
        }
        "/kanonik" => html(page("Kanonik", "<link rel=canonical href='/a'>", "")),
        "/yetim" => html(page("Yetim", "", "<a href='/yetim-alt'>alt</a>")),
        "/yetim-alt" => html(page("Yetim alt", "", "")),
        "/hata" => (500, vec![], b"x".to_vec()),
        "/bekle429" if hit == 1 => (429, vec![("Retry-After", "1".into())], Vec::new()),
        "/bekle429" => html(page("Sonunda", "", "")),
        "/ok.png" => (
            200,
            vec![("Content-Type", "image/png".into())],
            vec![0x89; 64],
        ),
        "/sitemap.xml" => xml(format!(
            "<sitemapindex><sitemap><loc>{base}/sm1.xml.gz</loc></sitemap>\
             <sitemap><loc>{base}/sm2.xml</loc></sitemap></sitemapindex>"
        )),
        "/sm1.xml.gz" => {
            let mut gz = GzEncoder::new(Vec::new(), Compression::default());
            gz.write_all(urlset(base, &["/a", "/yetim", "/yok", "/noindex"]).as_bytes())
                .unwrap();
            (
                200,
                vec![("Content-Type", "application/gzip".into())],
                gz.finish().unwrap(),
            )
        }
        "/sm2.xml" => xml(urlset(base, &["/r1", "/kanonik", "/hata"])),
        // 0..60 arası zincir sayfaları: duraklatma testleri için.
        p => match p.strip_prefix("/p/").and_then(|n| n.parse::<u32>().ok()) {
            Some(n) if n < 60 => {
                let next = if n < 59 {
                    format!("<a href='/p/{}'>sonraki</a>", n + 1)
                } else {
                    String::new()
                };
                html(page(&format!("Parça {n}"), "", &next))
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
    let (status, headers, body) = route(&path, base, hit);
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
