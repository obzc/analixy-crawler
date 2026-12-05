//! URL parsing, normalization and scope.

use crate::model::{CrawlSettings, Mode, Scope};
use url::Url;

/// Accepts only http(s) URLs.
pub fn parse(input: &str) -> Option<Url> {
    let url = Url::parse(input.trim()).ok()?;
    (matches!(url.scheme(), "http" | "https") && url.host_str().is_some()).then_some(url)
}

/// User input: https is assumed when there is no scheme.
pub fn parse_user_input(input: &str) -> Option<Url> {
    let input = input.trim();
    if input.is_empty() {
        None
    } else if input.contains("://") {
        parse(input)
    } else {
        parse(&format!("https://{input}"))
    }
}

pub fn resolve(base: &Url, href: &str) -> Option<Url> {
    let url = base.join(href.trim()).ok()?;
    (matches!(url.scheme(), "http" | "https") && url.host_str().is_some()).then_some(url)
}

/// Deduplication key. Lowercasing scheme/host, default port and dot segments
/// are handled by the `url` crate. The fragment is dropped and hex digits of
/// percent escapes are uppercased. The query and trailing `/` are kept.
pub fn normalize(url: &Url) -> String {
    let mut url = url.clone();
    url.set_fragment(None);
    uppercase_escapes(url.as_str())
}

fn uppercase_escapes(s: &str) -> String {
    let mut out: Vec<u8> = s.as_bytes().to_vec();
    let mut i = 0;
    while i + 2 < out.len() {
        if out[i] == b'%' && out[i + 1].is_ascii_hexdigit() && out[i + 2].is_ascii_hexdigit() {
            out[i + 1] = out[i + 1].to_ascii_uppercase();
            out[i + 2] = out[i + 2].to_ascii_uppercase();
            i += 3;
        } else {
            i += 1;
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_owned())
}

#[derive(Clone, Debug)]
struct Root {
    host: String,
    port: Option<u16>,
    dir: String,
}

#[derive(Clone, Debug)]
pub struct ScopeRules {
    scope: Scope,
    roots: Vec<Root>,
}

impl ScopeRules {
    pub fn new(settings: &CrawlSettings) -> Self {
        let seeds: Vec<Url> = match settings.mode {
            Mode::List => settings
                .url_list
                .iter()
                .filter_map(|u| parse_user_input(u))
                .collect(),
            _ => parse_user_input(&settings.start_url).into_iter().collect(),
        };
        let roots = seeds
            .iter()
            .map(|u| {
                let path = u.path();
                Root {
                    host: u.host_str().unwrap_or_default().to_owned(),
                    port: u.port(),
                    dir: path[..=path.rfind('/').unwrap_or(0)].to_owned(),
                }
            })
            .collect();
        // A directory restriction is meaningless in list mode.
        let scope = match (settings.mode, settings.scope) {
            (Mode::List | Mode::Sitemap, Scope::Path) => Scope::Host,
            (_, s) => s,
        };
        Self { scope, roots }
    }

    pub fn contains(&self, url: &Url) -> bool {
        let host = url.host_str().unwrap_or_default();
        self.roots.iter().any(|r| {
            let same = host == r.host && url.port() == r.port;
            match self.scope {
                Scope::Host => same,
                Scope::Subdomains => {
                    same || (url.port() == r.port && host.ends_with(&format!(".{}", r.host)))
                }
                Scope::Path => same && url.path().starts_with(&r.dir),
            }
        })
    }
}

/// Whether two URLs share the same registrable domain (subdomains included). Uses the
/// public suffix list; for IPs and single-label names the host must match exactly.
pub fn same_site(a: &str, b: &str) -> bool {
    fn key(value: &str) -> Option<String> {
        let url = url::Url::parse(value).ok()?;
        Some(match url.host()? {
            url::Host::Domain(host) => {
                let host = host.trim_end_matches('.');
                psl::domain_str(host).unwrap_or(host).to_owned()
            }
            host => host.to_string(),
        })
    }
    key(a).is_some_and(|a| key(b) == Some(a))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn norm(s: &str) -> String {
        normalize(&parse(s).unwrap())
    }

    #[test]
    fn normalization_keeps_query_and_trailing_slash() {
        assert_eq!(
            norm("HTTP://Example.COM:80/a/./b/../c#x"),
            "http://example.com/a/c"
        );
        assert_eq!(norm("https://example.com"), "https://example.com/");
        assert_ne!(
            norm("https://example.com/a"),
            norm("https://example.com/a/")
        );
        assert_ne!(
            norm("https://example.com/a?b=1&a=2"),
            norm("https://example.com/a?a=2&b=1")
        );
        assert_eq!(norm("https://example.com/a?"), "https://example.com/a?");
        assert_eq!(
            norm("https://example.com/%c3%a9"),
            norm("https://example.com/é")
        );
    }

    #[test]
    fn rejects_non_http() {
        assert!(parse("mailto:a@b.com").is_none());
        let base = parse("https://example.com/").unwrap();
        assert!(resolve(&base, "javascript:void(0)").is_none());
        assert!(resolve(&base, "tel:+90").is_none());
    }

    fn rules(scope: Scope, start: &str) -> ScopeRules {
        ScopeRules::new(&CrawlSettings {
            start_url: start.into(),
            scope,
            ..Default::default()
        })
    }

    #[test]
    fn scope_rules() {
        let u = |s: &str| parse(s).unwrap();
        let host = rules(Scope::Host, "https://example.com/blog/");
        assert!(host.contains(&u("http://example.com/x")));
        assert!(!host.contains(&u("https://www.example.com/")));
        assert!(!host.contains(&u("https://example.com:8443/")));
        let sub = rules(Scope::Subdomains, "https://example.com");
        assert!(sub.contains(&u("https://shop.example.com/")));
        assert!(!sub.contains(&u("https://notexample.com/")));
        let path = rules(Scope::Path, "https://example.com/blog/index.html");
        assert!(path.contains(&u("https://example.com/blog/post")));
        assert!(!path.contains(&u("https://example.com/shop")));
    }
}

#[cfg(test)]
mod same_site_tests {
    use super::same_site;

    #[test]
    fn compares_registrable_domains() {
        let page = "https://example.net/a";
        assert!(same_site(page, "https://en.example.net/"));
        assert!(same_site(page, "http://www.example.net/x"));
        assert!(!same_site(page, "https://quranenc.com/"));
        assert!(!same_site(page, "https://example.net.evil.com/"));
        assert!(!same_site("https://a.com.tr/", "https://b.com.tr/"));
        assert!(!same_site("https://a.github.io/", "https://b.github.io/"));
        assert!(!same_site("http://127.0.0.1/", "http://10.0.0.1/"));
        assert!(!same_site(page, "mailto:x@example.net"));
    }
}
