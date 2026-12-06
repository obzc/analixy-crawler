use crate::crawler::urls;
use scraper::{ElementRef, Html, Node, Selector};
use sha2::{Digest, Sha256};
use url::Url;

const MAX_FIELD_CHARS: usize = 1000;

#[derive(Clone, Debug, Default)]
pub struct LinkFact {
    /// Resolved target; the fragment is kept.
    pub url: String,
    pub norm: String,
    /// "a" or "img".
    pub kind: &'static str,
    pub anchor: String,
    pub rel: String,
    /// For images, `None` = no alt, `Some("")` = empty alt.
    pub alt: Option<String>,
    pub position: String,
}

#[derive(Clone, Debug, Default)]
pub struct PageFacts {
    pub titles: Vec<String>,
    pub descriptions: Vec<String>,
    pub h1: Vec<String>,
    pub h2: Vec<String>,
    /// Canonical values resolved to absolute URLs.
    pub canonicals: Vec<String>,
    pub meta_robots: String,
    pub word_count: usize,
    pub content_hash: String,
    pub links: Vec<LinkFact>,
    pub links_truncated: bool,
    /// `link[rel=alternate][hreflang]` as `(hreflang as written, href resolved)`.
    pub alternates: Vec<(String, String)>,
    /// Lowercased `og:*` properties that have a non-empty content.
    pub og: Vec<String>,
    pub json_ld: Vec<JsonLdBlock>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct JsonLdBlock {
    pub valid: bool,
    pub has_type: bool,
}

/// An object (or array / `@graph` of them) that declares an `@type`.
fn json_has_type(value: &serde_json::Value) -> bool {
    use serde_json::Value;
    match value {
        Value::Object(map) => {
            map.contains_key("@type") || map.get("@graph").is_some_and(json_has_type)
        }
        Value::Array(items) => items.iter().any(json_has_type),
        _ => false,
    }
}

/// Character encoding: HTTP header, then <meta>, otherwise UTF-8.
pub fn decode(body: &[u8], content_type: &str) -> String {
    let from_label = |s: &str| {
        let lower = s.to_ascii_lowercase();
        let rest = &lower[lower.find("charset=")? + 8..];
        let label: String = rest
            .trim_start_matches(['"', '\''])
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || "-_:.".contains(*c))
            .collect();
        encoding_rs::Encoding::for_label(label.as_bytes())
    };
    let encoding = from_label(content_type)
        .or_else(|| from_label(&String::from_utf8_lossy(&body[..body.len().min(2048)])))
        .unwrap_or(encoding_rs::UTF_8);
    encoding.decode(body).0.into_owned()
}

fn selector(s: &str) -> Selector {
    Selector::parse(s).expect("constant selector")
}

fn collapse(s: &str) -> String {
    let mut out = String::new();
    for word in s.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
        if out.len() > MAX_FIELD_CHARS * 4 {
            break;
        }
    }
    out.chars().take(MAX_FIELD_CHARS).collect()
}

fn text_of(element: ElementRef) -> String {
    collapse(&element.text().collect::<Vec<_>>().join(" "))
}

/// Element position: "html > body > nav > a:nth-of-type(2)".
fn position(element: ElementRef) -> String {
    let mut parts = Vec::new();
    let mut current = Some(element);
    while let Some(el) = current {
        let name = el.value().name();
        let same =
            |n: &ego_tree::NodeRef<Node>| n.value().as_element().is_some_and(|e| e.name() == name);
        let before = el.prev_siblings().filter(same).count();
        let mut part = name.to_owned();
        if let Some(id) = el.value().id() {
            part = format!("{name}#{id}");
        } else if before > 0 || el.next_siblings().any(|n| same(&n)) {
            part = format!("{name}:nth-of-type({})", before + 1);
        }
        parts.push(part);
        current = el.parent().and_then(ElementRef::wrap);
    }
    parts.reverse();
    parts.join(" > ")
}

/// Visible body text (excluding script/style/noscript/template).
fn visible_text(document: &Html) -> String {
    let mut out = String::new();
    let Some(body) = document.select(&selector("body")).next() else {
        return out;
    };
    let mut stack = vec![*body];
    while let Some(node) = stack.pop() {
        match node.value() {
            Node::Text(t) => {
                for word in t.split_whitespace() {
                    out.push_str(word);
                    out.push(' ');
                }
            }
            Node::Element(e)
                if matches!(
                    e.name(),
                    "script" | "style" | "noscript" | "template" | "svg"
                ) => {}
            _ => {
                // Push in reverse order so document order is kept.
                let mut child = node.last_child();
                while let Some(c) = child {
                    stack.push(c);
                    child = c.prev_sibling();
                }
            }
        }
    }
    out.trim_end().to_owned()
}

pub fn extract(html: &str, page_url: &Url, max_links: usize) -> PageFacts {
    let document = Html::parse_document(html);
    let base = document
        .select(&selector("base[href]"))
        .next()
        .and_then(|e| page_url.join(e.value().attr("href")?).ok())
        .unwrap_or_else(|| page_url.clone());

    let mut facts = PageFacts {
        // A <title> inside SVG is not the page title.
        titles: document
            .select(&selector("title"))
            .filter(|e| &*e.value().name.ns == "http://www.w3.org/1999/xhtml")
            .map(text_of)
            .collect(),
        h1: document.select(&selector("h1")).map(text_of).collect(),
        h2: document.select(&selector("h2")).map(text_of).collect(),
        ..Default::default()
    };

    let mut robots = Vec::new();
    for meta in document.select(&selector("meta[name]")) {
        let name = meta.value().attr("name").unwrap_or_default();
        let content = collapse(meta.value().attr("content").unwrap_or_default());
        if name.eq_ignore_ascii_case("description") {
            facts.descriptions.push(content);
        } else if name.eq_ignore_ascii_case("robots") {
            robots.push(content);
        }
    }
    facts.meta_robots = robots.join(", ");

    for link in document.select(&selector("link[rel][href]")) {
        let rel = link.value().attr("rel").unwrap_or_default();
        if rel
            .split_whitespace()
            .any(|r| r.eq_ignore_ascii_case("canonical"))
            && let Some(url) = urls::resolve(&base, link.value().attr("href").unwrap_or_default())
        {
            facts.canonicals.push(url.to_string());
        }
    }

    for link in document.select(&selector("link[rel][hreflang][href]")) {
        let rel = link.value().attr("rel").unwrap_or_default();
        if rel
            .split_whitespace()
            .any(|r| r.eq_ignore_ascii_case("alternate"))
            && let Some(url) = urls::resolve(&base, link.value().attr("href").unwrap_or_default())
        {
            let lang = link.value().attr("hreflang").unwrap_or_default().trim();
            facts.alternates.push((lang.to_owned(), url.to_string()));
        }
    }
    for meta in document.select(&selector("meta[property]")) {
        let property = meta
            .value()
            .attr("property")
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        let content = collapse(meta.value().attr("content").unwrap_or_default());
        if property.starts_with("og:") && !content.is_empty() && !facts.og.contains(&property) {
            facts.og.push(property);
        }
    }
    for script in document.select(&selector("script[type]")) {
        let kind = script.value().attr("type").unwrap_or_default().trim();
        if kind.eq_ignore_ascii_case("application/ld+json") {
            let text: String = script.text().collect();
            let parsed = serde_json::from_str::<serde_json::Value>(text.trim());
            facts.json_ld.push(JsonLdBlock {
                valid: parsed.is_ok(),
                has_type: parsed.as_ref().is_ok_and(json_has_type),
            });
        }
    }

    let image = selector("img");
    for element in document.select(&selector("a[href], area[href], img")) {
        if facts.links.len() >= max_links {
            facts.links_truncated = true;
            break;
        }
        let value = element.value();
        let is_image = value.name() == "img";
        let href = value.attr(if is_image { "src" } else { "href" });
        let Some(url) = href
            .filter(|h| !h.trim().is_empty())
            .and_then(|h| urls::resolve(&base, h))
            // Cloudflare's own endpoints (e.g. obfuscated e-mail links) are not site pages.
            .filter(|u| !u.path().starts_with("/cdn-cgi/"))
        else {
            continue;
        };
        let alt = is_image.then(|| value.attr("alt").map(collapse)).flatten();
        let anchor = if is_image {
            alt.clone().unwrap_or_default()
        } else {
            let text = text_of(element);
            if text.is_empty() {
                element
                    .select(&image)
                    .find_map(|i| i.value().attr("alt"))
                    .or_else(|| value.attr("aria-label"))
                    .or_else(|| value.attr("alt"))
                    .map(collapse)
                    .unwrap_or_default()
            } else {
                text
            }
        };
        facts.links.push(LinkFact {
            norm: urls::normalize(&url),
            url: url.to_string(),
            kind: if is_image { "img" } else { "a" },
            anchor,
            rel: collapse(value.attr("rel").unwrap_or_default()),
            alt,
            position: position(element),
        });
    }

    let text = visible_text(&document);
    facts.word_count = text
        .split(' ')
        .filter(|w| w.chars().any(char::is_alphanumeric))
        .count();
    if !text.is_empty() {
        facts.content_hash = Sha256::digest(text.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
    }
    facts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_alternates_og_and_json_ld() {
        let html = r#"<html><head>
            <link rel="alternate" hreflang="tr" href="/tr">
            <link rel="ALTERNATE" hreflang=" en-US " href="https://e.com/en">
            <link rel="alternate" href="/feed.xml" type="application/rss+xml">
            <link rel="stylesheet" hreflang="de" href="/x.css">
            <meta property="og:title" content="T"><meta property="OG:Image" content="i.png">
            <meta property="og:description" content="  ">
            <meta property="article:author" content="a">
            <script type="application/ld+json">{"@type":"Article"}</script>
            <script type="application/ld+json">{broken</script>
            <script type="application/ld+json">{"name":"no type"}</script>
            <script>var x = 1;</script></head><body></body></html>"#;
        let page = Url::parse("https://e.com/x/y").unwrap();
        let facts = extract(html, &page, 100);
        assert_eq!(
            facts.alternates,
            [
                ("tr".to_owned(), "https://e.com/tr".to_owned()),
                ("en-US".to_owned(), "https://e.com/en".to_owned())
            ]
        );
        assert_eq!(facts.og, ["og:title", "og:image"]);
        let blocks: Vec<_> = facts
            .json_ld
            .iter()
            .map(|b| (b.valid, b.has_type))
            .collect();
        assert_eq!(blocks, [(true, true), (false, false), (true, false)]);
    }

    #[test]
    fn skips_cloudflare_internal_links() {
        let html = r#"<body><a href="/cdn-cgi/l/email-protection#abc">[email protected]</a>
            <a href="/about">About</a></body>"#;
        let page = Url::parse("https://e.com/").unwrap();
        let facts = extract(html, &page, 100);
        assert_eq!(facts.links.len(), 1);
        assert_eq!(facts.links[0].url, "https://e.com/about");
    }

    #[test]
    fn extracts_fields_with_base_url_and_alt_states() {
        let html = r#"<html><head><base href="/dir/"><title> A  B </title>
            <meta name="Description" content="d"><meta name="robots" content="noindex">
            <link rel="canonical" href="c"></head><body><h1>H</h1>
            <script>var x = "hidden";</script>
            <nav><a href="p#s" rel="nofollow">Text</a></nav>
            <img src="a.png"><img src="b.png" alt=""><svg><title>icon</title></svg>
            <p>one two three</p></body></html>"#;
        let page = Url::parse("https://e.com/x/y").unwrap();
        let facts = extract(html, &page, 100);
        assert_eq!(facts.titles, ["A B"]);
        assert_eq!(facts.descriptions, ["d"]);
        assert_eq!(facts.meta_robots, "noindex");
        assert_eq!(facts.canonicals, ["https://e.com/dir/c"]);
        assert_eq!(facts.links[0].url, "https://e.com/dir/p#s");
        assert_eq!(facts.links[0].norm, "https://e.com/dir/p");
        assert_eq!(facts.links[0].anchor, "Text");
        assert!(facts.links[0].position.ends_with("nav > a"));
        assert_eq!(facts.links[1].alt, None);
        assert_eq!(facts.links[2].alt.as_deref(), Some(""));
        assert_eq!(facts.word_count, 5);
    }

    #[test]
    fn decodes_windows_1254() {
        let body = b"<meta charset=windows-1254><title>\xfe\xf0\xfd</title>";
        assert!(decode(body, "text/html").contains("şğı"));
    }
}
