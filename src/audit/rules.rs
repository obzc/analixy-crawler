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

    #[test]
    fn indexability_reasons() {
        let url = "https://e.com/a";
        assert!(indexability(200, url, "", &[], &[format!("{url}#x")]).0);
        assert!(!indexability(404, url, "", &[], &[]).0);
        assert!(!indexability(200, url, "", &["noindex".into()], &[]).0);
        assert!(!indexability(200, url, "", &[], &["https://e.com/b".into()]).0);
    }
}
