//! Rule catalogue, indexability and page-level rules.

use super::PageFacts;
use crate::model::Thresholds;

pub const ERROR: i64 = 3;
pub const WARNING: i64 = 2;
pub const INFO: i64 = 1;

/// (id, severity, title)
pub const RULES: &[(&str, i64, &str)] = &[
    ("http_4xx", ERROR, "Client error (4xx)"),
    ("http_5xx", ERROR, "Server error (5xx)"),
    ("connection_error", ERROR, "Connection error or timeout"),
    ("broken_internal_link", ERROR, "Broken internal link"),
    ("broken_image", ERROR, "Broken image"),
    ("redirect_loop", ERROR, "Redirect loop"),
    ("redirect_too_long", ERROR, "Redirect limit exceeded"),
    ("redirect_chain", WARNING, "Redirect chain"),
    ("redirect", INFO, "Redirect"),
    ("redirect_out_of_scope", WARNING, "Redirect out of scope"),
    ("robots_blocked", WARNING, "Blocked by robots.txt"),
    ("title_missing", ERROR, "Missing title"),
    ("title_multiple", WARNING, "Multiple titles"),
    ("title_duplicate", WARNING, "Duplicate title"),
    ("title_short", INFO, "Title too short"),
    ("title_long", INFO, "Title too long"),
    ("description_missing", WARNING, "Missing meta description"),
    (
        "description_multiple",
        WARNING,
        "Multiple meta descriptions",
    ),
    (
        "description_duplicate",
        WARNING,
        "Duplicate meta description",
    ),
    ("description_short", INFO, "Meta description too short"),
    ("description_long", INFO, "Meta description too long"),
    ("h1_missing", WARNING, "Missing H1"),
    ("h1_multiple", INFO, "Multiple H1"),
    ("h1_duplicate", INFO, "Duplicate H1"),
    ("h1_long", INFO, "H1 too long"),
    ("h2_missing", INFO, "Missing H2"),
    ("h2_multiple", INFO, "Multiple H2"),
    ("h2_duplicate", INFO, "Duplicate H2"),
    ("h2_long", INFO, "H2 too long"),
    ("noindex", WARNING, "noindex"),
    ("canonical_other", INFO, "Canonicalised to another URL"),
    ("canonical_multiple", WARNING, "Multiple canonicals"),
    ("canonical_missing", INFO, "Missing canonical"),
    ("image_alt_missing", WARNING, "Image missing alt attribute"),
    ("image_alt_empty", INFO, "Image with empty alt"),
    ("content_duplicate", WARNING, "Exact duplicate content"),
    ("truncated", INFO, "Page only partly analysed (limit)"),
    ("sitemap_3xx", WARNING, "Redirecting URL in sitemap"),
    ("sitemap_4xx", ERROR, "4xx URL in sitemap"),
    ("sitemap_5xx", ERROR, "5xx URL in sitemap"),
    ("sitemap_noindex", WARNING, "noindex URL in sitemap"),
    (
        "sitemap_canonical_other",
        WARNING,
        "Canonicalised URL in sitemap",
    ),
    ("orphan_candidate", WARNING, "Orphan page candidate"),
    ("hreflang_invalid_code", WARNING, "Invalid hreflang code"),
    (
        "hreflang_self_missing",
        WARNING,
        "hreflang missing self-reference",
    ),
    (
        "hreflang_return_missing",
        WARNING,
        "hreflang missing return link",
    ),
    (
        "hreflang_target_not_ok",
        WARNING,
        "hreflang target not an indexable 200 page",
    ),
    ("og_title_missing", INFO, "Missing Open Graph title"),
    (
        "og_description_missing",
        INFO,
        "Missing Open Graph description",
    ),
    ("og_image_missing", INFO, "Missing Open Graph image"),
    ("json_ld_invalid", WARNING, "Invalid JSON-LD"),
    ("json_ld_no_type", INFO, "JSON-LD without @type"),
];

pub fn rule_title(id: &str) -> &str {
    RULES.iter().find(|r| r.0 == id).map_or(id, |r| r.2)
}

pub fn severity(id: &str) -> i64 {
    RULES.iter().find(|r| r.0 == id).map_or(INFO, |r| r.1)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    pub rule: &'static str,
    pub evidence: String,
    pub target: String,
}

impl Finding {
    pub fn new(rule: &'static str, evidence: impl Into<String>) -> Self {
        Self {
            rule,
            evidence: evidence.into(),
            target: String::new(),
        }
    }
}

/// A hreflang value: `x-default`, or a language (2-3 letters) with an optional script
/// (4 letters) and an optional region (2 letters or 3 digits). Case-insensitive.
pub fn valid_hreflang(value: &str) -> bool {
    let value = value.trim().to_ascii_lowercase();
    if value == "x-default" {
        return true;
    }
    let letters = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_lowercase());
    let mut parts = value.split('-').peekable();
    let Some(language) = parts.next() else {
        return false;
    };
    if !(letters(language, 2) || letters(language, 3)) {
        return false;
    }
    // An optional script subtag (4 letters) sits between language and region.
    parts.next_if(|p| letters(p, 4));
    if let Some(region) = parts.next()
        && !(letters(region, 2)
            || (region.len() == 3 && region.bytes().all(|b| b.is_ascii_digit())))
    {
        return false;
    }
    parts.next().is_none()
}

/// The `noindex`/`none` directive. X-Robots-Tag values prefixed with `botname:`
/// belong only to that bot, so they are not counted.
pub fn has_noindex(value: &str) -> bool {
    let value = value.to_ascii_lowercase();
    if let Some((prefix, _)) = value.split_once(':')
        && !prefix.contains(',')
        && prefix.trim() != "unavailable_after"
        && !prefix.trim().starts_with("max-")
    {
        return false;
    }
    value
        .split(',')
        .any(|d| matches!(d.trim(), "noindex" | "none"))
}

/// Based on the crawled response; this is not Google's actual index status.
pub fn indexability(
    status: u16,
    page_url: &str,
    meta_robots: &str,
    x_robots: &[String],
    canonicals: &[String],
) -> (bool, String) {
    if !(200..300).contains(&status) {
        return (false, format!("HTTP status code {status}"));
    }
    if has_noindex(meta_robots) {
        return (false, format!("meta robots: {meta_robots}"));
    }
    if let Some(v) = x_robots.iter().find(|v| has_noindex(v)) {
        return (false, format!("X-Robots-Tag: {v}"));
    }
    if let Some(c) = other_canonical(page_url, canonicals) {
        return (false, format!("Canonical points to another URL: {c}"));
    }
    let canonical = if canonicals.is_empty() {
        "no canonical"
    } else {
        "self canonical"
    };
    (true, format!("HTTP {status}, no noindex, {canonical}"))
}

pub fn other_canonical<'a>(page_url: &str, canonicals: &'a [String]) -> Option<&'a String> {
    canonicals.iter().find(|c| {
        crate::crawler::urls::parse(c)
            .map(|u| crate::crawler::urls::normalize(&u))
            .is_some_and(|n| n != page_url)
    })
}

pub fn page_findings(
    page_url: &str,
    facts: &PageFacts,
    x_robots: &[String],
    t: &Thresholds,
) -> Vec<Finding> {
    let mut out = Vec::new();
    let mut add = |rule, evidence: String| out.push(Finding::new(rule, evidence));

    let mut field = |values: &[String],
                     name: &str,
                     rules: [Option<&'static str>; 4],
                     min: usize,
                     max: usize| {
        let [missing, multiple, short, long] = rules;
        let present: Vec<&String> = values.iter().filter(|v| !v.is_empty()).collect();
        if present.is_empty() {
            if let Some(r) = missing {
                add(r, format!("No non-empty {name} found"));
            }
            return;
        }
        if values.len() > 1
            && let Some(r) = multiple
        {
            add(r, format!("{} found: {}", values.len(), values.join(" | ")));
        }
        let first = present[0];
        let len = first.chars().count();
        if len < min
            && let Some(r) = short
        {
            add(r, format!("{len} characters (minimum {min}): {first}"));
        }
        if len > max
            && let Some(r) = long
        {
            add(r, format!("{len} characters (maximum {max}): {first}"));
        }
    };
    field(
        &facts.titles,
        "title",
        [
            Some("title_missing"),
            Some("title_multiple"),
            Some("title_short"),
            Some("title_long"),
        ],
        t.title_min,
        t.title_max,
    );
    field(
        &facts.descriptions,
        "meta description",
        [
            Some("description_missing"),
            Some("description_multiple"),
            Some("description_short"),
            Some("description_long"),
        ],
        t.description_min,
        t.description_max,
    );
    field(
        &facts.h1,
        "H1",
        [
            Some("h1_missing"),
            Some("h1_multiple"),
            None,
            Some("h1_long"),
        ],
        0,
        t.h1_max,
    );
    field(
        &facts.h2,
        "H2",
        [
            Some("h2_missing"),
            Some("h2_multiple"),
            None,
            Some("h2_long"),
        ],
        0,
        t.h2_max,
    );

    if has_noindex(&facts.meta_robots) {
        add("noindex", format!("meta robots: {}", facts.meta_robots));
    } else if let Some(v) = x_robots.iter().find(|v| has_noindex(v)) {
        add("noindex", format!("X-Robots-Tag: {v}"));
    }
    if facts.canonicals.is_empty() {
        add("canonical_missing", "No link[rel=canonical]".into());
    } else if facts.canonicals.len() > 1 {
        add("canonical_multiple", facts.canonicals.join(" | "));
    }
    if let Some(c) = other_canonical(page_url, &facts.canonicals) {
        add("canonical_other", format!("canonical: {c}"));
    }

    // hreflang: each (code, target) pair once; the page must list itself.
    let norm =
        |url: &str| crate::crawler::urls::parse(url).map(|u| crate::crawler::urls::normalize(&u));
    let mut seen: Vec<(String, Option<String>)> = Vec::new();
    for (lang, href) in &facts.alternates {
        let key = (lang.to_ascii_lowercase(), norm(href));
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        if !valid_hreflang(lang) {
            add(
                "hreflang_invalid_code",
                format!("hreflang=\"{lang}\" on {href}"),
            );
        }
    }
    if let Some(own) = norm(page_url)
        && !seen.is_empty()
        && !seen
            .iter()
            .any(|(_, target)| target.as_deref() == Some(own.as_str()))
    {
        add(
            "hreflang_self_missing",
            "Alternates are listed, but none points to this page".into(),
        );
    }
    for (property, rule) in [
        ("og:title", "og_title_missing"),
        ("og:description", "og_description_missing"),
        ("og:image", "og_image_missing"),
    ] {
        if !facts.og.iter().any(|p| p == property) {
            add(rule, format!("No non-empty {property} meta tag"));
        }
    }
    let invalid = facts.json_ld.iter().filter(|b| !b.valid).count();
    if invalid > 0 {
        add(
            "json_ld_invalid",
            format!("{invalid} JSON-LD block(s) are not valid JSON"),
        );
    }
    if facts.json_ld.iter().any(|b| b.valid && !b.has_type) {
        add("json_ld_no_type", "A JSON-LD block has no @type".into());
    }

    for (rule, wanted) in [("image_alt_missing", None), ("image_alt_empty", Some(""))] {
        let images: Vec<String> = facts
            .links
            .iter()
            .filter(|l| l.kind == "img" && l.alt.as_deref() == wanted)
            .map(|l| format!("{} ({})", l.url, l.position))
            .collect();
        if !images.is_empty() {
            let sample = images
                .iter()
                .take(5)
                .cloned()
                .collect::<Vec<_>>()
                .join("\n");
            add(rule, format!("{} images:\n{sample}", images.len()));
        }
    }
    if facts.links_truncated {
        add("truncated", "Per-page link limit exceeded".into());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noindex_detection() {
        assert!(has_noindex("NOINDEX, follow"));
        assert!(has_noindex("none"));
        assert!(!has_noindex("index, follow"));
        assert!(!has_noindex("otherbot: noindex"));
        assert!(has_noindex("max-snippet:5, noindex"));
    }

    fn findings_for(html: &str) -> Vec<(&'static str, String)> {
        let page = url::Url::parse("https://e.com/en").unwrap();
        let facts = crate::audit::extract(html, &page, 100);
        page_findings(page.as_str(), &facts, &[], &Thresholds::default())
            .into_iter()
            // Only the checks under test; the pages here have no title, H1 and so on.
            .filter(|f| {
                ["hreflang_", "og_", "json_ld_"]
                    .iter()
                    .any(|p| f.rule.starts_with(p))
            })
            .map(|f| (f.rule, f.evidence))
            .collect()
    }

    fn rules_for(html: &str) -> Vec<&'static str> {
        findings_for(html).into_iter().map(|f| f.0).collect()
    }

    const OG: &str = "<meta property='og:title' content='t'><meta property='og:description' \
        content='d'><meta property='og:image' content='https://e.com/i.png'>";

    #[test]
    fn hreflang_code_validation() {
        for ok in [
            "en",
            "en-US",
            "tr-TR",
            "x-default",
            "EN",
            "zh-Hant-TW",
            "es-419",
            " fr ",
        ] {
            assert!(valid_hreflang(ok), "{ok}");
        }
        for bad in [
            "",
            "english",
            "en_US",
            "e",
            "en-",
            "en-USA",
            "-en",
            "x-defaults",
        ] {
            assert!(!valid_hreflang(bad), "{bad}");
        }
    }

    #[test]
    fn hreflang_invalid_code_and_duplicates() {
        let html = format!(
            "<head>{OG}<link rel=alternate hreflang=en href=/en>\
             <link rel=alternate hreflang=english href=/x>\
             <link rel=alternate hreflang=english href=/x></head>"
        );
        let found = findings_for(&html);
        let invalid: Vec<_> = found
            .iter()
            .filter(|f| f.0 == "hreflang_invalid_code")
            .collect();
        assert_eq!(invalid.len(), 1, "{found:?}");
        assert!(invalid[0].1.contains("english"));
    }

    #[test]
    fn hreflang_self_missing() {
        let other = format!(
            "<head>{OG}<link rel=alternate hreflang=tr href=/tr>\
             <link rel=alternate hreflang=en href=/other></head>"
        );
        assert_eq!(rules_for(&other), ["hreflang_self_missing"]);
        let with_self = format!(
            "<head>{OG}<link rel=alternate hreflang=en href=/en#top>\
             <link rel=alternate hreflang=tr href=/tr></head>"
        );
        assert!(rules_for(&with_self).is_empty());
        assert!(rules_for(&format!("<head>{OG}</head>")).is_empty());
    }

    #[test]
    fn open_graph_rules() {
        let none = rules_for("<head></head>");
        for rule in [
            "og_title_missing",
            "og_description_missing",
            "og_image_missing",
        ] {
            assert!(none.contains(&rule), "{rule}");
        }
        // An empty content attribute counts as missing.
        let empty = rules_for(
            "<head><meta property='og:title' content=' '><meta property='og:description' \
             content='d'><meta property='og:image' content='i'></head>",
        );
        assert_eq!(empty, ["og_title_missing"]);
        assert!(rules_for(&format!("<head>{OG}</head>")).is_empty());
    }

    #[test]
    fn json_ld_rules() {
        let page = |script: &str| {
            format!("<head>{OG}<script type='application/ld+json'>{script}</script></head>")
        };
        assert!(rules_for(&page(r#"{"@type":"Article"}"#)).is_empty());
        assert!(rules_for(&page(r#"{"@graph":[{"@type":"WebSite"}]}"#)).is_empty());
        assert!(rules_for(&page(r#"[{"@type":"Thing"}]"#)).is_empty());
        assert_eq!(rules_for(&page("{not json")), ["json_ld_invalid"]);
        assert_eq!(rules_for(&page(r#"{"name":"x"}"#)), ["json_ld_no_type"]);
        // Other script types are ignored.
        assert!(rules_for(&format!("<head>{OG}<script>var a = {{</script></head>")).is_empty());
    }

    #[test]
    fn indexability_reasons() {
        let url = "https://e.com/a";
        assert!(indexability(200, url, "", &[], &[format!("{url}#x")]).0);
        assert!(!indexability(404, url, "", &[], &[]).0);
        assert!(!indexability(200, url, "", &["noindex".into()], &[]).0);
        assert!(!indexability(200, url, "", &[], &["https://e.com/b".into()]).0);
    }
}
