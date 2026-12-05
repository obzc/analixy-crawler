//! Parsing of sitemaps, sitemap indexes and .xml.gz files.

use flate2::read::GzDecoder;
use quick_xml::Reader;
use quick_xml::events::Event;
use std::io::Read;

/// The protocol limit is 50 MB.
pub const MAX_SITEMAP_BYTES: usize = 50 * 1024 * 1024;

#[derive(Debug, Default)]
pub struct Sitemap {
    pub urls: Vec<String>,
    pub children: Vec<String>,
}

pub fn decompress(body: Vec<u8>) -> Result<Vec<u8>, String> {
    if !body.starts_with(&[0x1f, 0x8b]) {
        return Ok(body);
    }
    let mut out = Vec::new();
    GzDecoder::new(body.as_slice())
        .take(MAX_SITEMAP_BYTES as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|e| format!("Could not decompress gzip: {e}"))?;
    if out.len() > MAX_SITEMAP_BYTES {
        return Err("Decompressed sitemap exceeds the size limit".into());
    }
    Ok(out)
}

pub fn parse(bytes: &[u8]) -> Result<Sitemap, String> {
    let text = String::from_utf8_lossy(bytes);
    let mut reader = Reader::from_str(text.trim_start_matches('\u{feff}'));
    let mut out = Sitemap::default();
    // Only <url><loc> and <sitemap><loc>; extensions such as image:loc are skipped.
    let mut stack: Vec<Vec<u8>> = Vec::new();
    let mut loc = String::new();
    let mut root_seen = false;
    loop {
        let event = reader.read_event().map_err(|e| format!("XML error: {e}"))?;
        match event {
            Event::Start(e) => {
                let name = e.name().as_ref().as_bytes().to_vec();
                if !root_seen {
                    root_seen = true;
                    if !name.ends_with(b"urlset") && !name.ends_with(b"sitemapindex") {
                        return Err("Sitemap root element not found".into());
                    }
                }
                if name == b"loc" {
                    loc.clear();
                }
                stack.push(name);
            }
            Event::End(_) => {
                let name = stack.pop().unwrap_or_default();
                if name == b"loc" && !loc.trim().is_empty() {
                    match stack.last().map(Vec::as_slice) {
                        Some(b"url") => out.urls.push(loc.trim().to_owned()),
                        Some(b"sitemap") => out.children.push(loc.trim().to_owned()),
                        _ => {}
                    }
                }
            }
            Event::Text(t) if stack.last().is_some_and(|n| n == b"loc") => {
                loc.push_str(&t.xml10_content());
            }
            Event::CData(t) if stack.last().is_some_and(|n| n == b"loc") => {
                loc.push_str(&t.xml10_content());
            }
            Event::GeneralRef(r) if stack.last().is_some_and(|n| n == b"loc") => {
                let name = r.xml10_content();
                let entity = format!("&{name};");
                let decoded =
                    quick_xml::escape::unescape(&entity).map_err(|e| format!("XML error: {e}"))?;
                loc.push_str(&decoded);
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if !root_seen {
        return Err("Sitemap root element not found".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{Compression, write::GzEncoder};
    use std::io::Write;

    #[test]
    fn parses_urlset_entities_and_gzip() {
        let xml = r#"<?xml version="1.0"?><urlset xmlns:image="x"><url><loc>
            https://e.com/a?x=1&amp;y=2 </loc><image:image><image:loc>https://e.com/i.png</image:loc></image:image></url>
            <url><loc><![CDATA[https://e.com/b]]></loc></url></urlset>"#;
        let mut gz = GzEncoder::new(Vec::new(), Compression::default());
        gz.write_all(xml.as_bytes()).unwrap();
        let parsed = parse(&decompress(gz.finish().unwrap()).unwrap()).unwrap();
        assert_eq!(parsed.urls, ["https://e.com/a?x=1&y=2", "https://e.com/b"]);
    }

    #[test]
    fn parses_index_and_rejects_html() {
        let xml =
            "<sitemapindex><sitemap><loc>https://e.com/s1.xml.gz</loc></sitemap></sitemapindex>";
        assert_eq!(
            parse(xml.as_bytes()).unwrap().children,
            ["https://e.com/s1.xml.gz"]
        );
        assert!(parse(b"<html><body/></html>").is_err());
    }
}
