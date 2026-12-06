//! RFC 9309 compliant robots.txt parsing and matching.

#[derive(Clone, Debug)]
struct Rule {
    allow: bool,
    pattern: String,
    line: usize,
}

#[derive(Clone, Debug, Default)]
pub struct Robots {
    rules: Vec<Rule>,
    group: String,
    /// If robots.txt could not be fetched everything is blocked; the reason is kept here.
    unreachable: Option<String>,
    pub sitemaps: Vec<String>,
    /// The file as fetched; empty unless the state is `found`.
    pub text: String,
    /// `found`, `missing`, `unreachable`, or empty when it was not fetched.
    pub state: &'static str,
}

impl Robots {
    /// No robots.txt (a 4xx answer): nothing is restricted.
    pub fn missing() -> Self {
        Self {
            state: "missing",
            ..Default::default()
        }
    }

    pub fn unreachable(reason: impl Into<String>) -> Self {
        Self {
            unreachable: Some(reason.into()),
            state: "unreachable",
            ..Default::default()
        }
    }

    /// `agent` is the User-Agent header; the product name is the part before `/`.
    pub fn parse(text: &str, agent: &str) -> Self {
        let token = agent
            .split(['/', ' '])
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        let mut specific = Vec::new();
        let mut generic = Vec::new();
        let mut sitemaps = Vec::new();
        let (mut is_specific, mut is_generic, mut in_agents) = (false, false, false);
        let mut has_specific_group = false;

        for (index, raw) in text.trim_start_matches('\u{feff}').lines().enumerate() {
            let line = raw.split('#').next().unwrap_or_default();
            let Some((key, value)) = line.split_once(':') else {
                continue;
            };
            let value = value.trim();
            match key.trim().to_ascii_lowercase().as_str() {
                "user-agent" => {
                    if !in_agents {
                        is_specific = false;
                        is_generic = false;
                        in_agents = true;
                    }
                    let name = value.to_ascii_lowercase();
                    if name == "*" {
                        is_generic = true;
                    } else if name == token {
                        is_specific = true;
                        has_specific_group = true;
                    }
                }
                "sitemap" => sitemaps.push(value.to_owned()),
                key @ ("allow" | "disallow") => {
                    in_agents = false;
                    if value.is_empty() {
                        continue;
                    }
                    let rule = Rule {
                        allow: key == "allow",
                        pattern: encode(value),
                        line: index + 1,
                    };
                    if is_specific {
                        specific.push(rule.clone());
                    }
                    if is_generic {
                        generic.push(rule);
                    }
                }
                _ => {}
            }
        }

        let (rules, group) = if has_specific_group {
            (specific, token)
        } else {
            (generic, "*".to_owned())
        };
        Self {
            rules,
            group,
            unreachable: None,
            sitemaps,
            text: String::new(),
            state: "",
        }
    }

    /// Returns the reason if blocked. `path` is path + query.
    pub fn blocked(&self, path: &str) -> Option<String> {
        if let Some(reason) = &self.unreachable {
            return Some(format!("Could not fetch robots.txt: {reason}"));
        }
        if path == "/robots.txt" {
            return None;
        }
        let path = encode(path);
        // The longest pattern wins; on a tie, Allow.
        let best = self
            .rules
            .iter()
            .filter(|r| matches(&r.pattern, &path))
            .max_by_key(|r| (r.pattern.len(), r.allow))?;
        (!best.allow).then(|| {
            format!(
                "robots.txt line {}: Disallow: {} (User-agent: {})",
                best.line, best.pattern, self.group
            )
        })
    }
}

/// Percent-encodes non-ASCII bytes and uppercases hex digits.
fn encode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'%'
            && i + 2 < bytes.len()
            && bytes[i + 1].is_ascii_hexdigit()
            && bytes[i + 2].is_ascii_hexdigit()
        {
            out.push('%');
            out.push(bytes[i + 1].to_ascii_uppercase() as char);
            out.push(bytes[i + 2].to_ascii_uppercase() as char);
            i += 3;
            continue;
        }
        if b.is_ascii() {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
        i += 1;
    }
    out
}

/// `*` is any sequence, a trailing `$` is end of path. Backtracking, linear memory.
fn matches(pattern: &str, path: &str) -> bool {
    let (pattern, anchored) = match pattern.strip_suffix('$') {
        Some(p) => (p, true),
        None => (pattern, false),
    };
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or_default();
    let Some(mut rest) = path.strip_prefix(first) else {
        return false;
    };
    let parts: Vec<&str> = parts.collect();
    let Some((last, middle)) = parts.split_last() else {
        return !anchored || rest.is_empty();
    };
    for part in middle {
        match rest.find(part) {
            Some(i) => rest = &rest[i + part.len()..],
            None => return false,
        }
    }
    if anchored {
        rest.ends_with(last)
    } else {
        rest.contains(last)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TXT: &str = "User-agent: *\nDisallow: /private\nAllow: /private/ok\nDisallow: /*.pdf$\n\n\
                       User-agent: otherbot\nDisallow: /\nSitemap: https://e.com/s.xml\n";

    #[test]
    fn longest_match_and_wildcards() {
        let r = Robots::parse(TXT, "AnalixyCrawler/0.1");
        assert!(r.blocked("/private/x").unwrap().contains("line 2"));
        assert!(r.blocked("/private/ok").is_none());
        assert!(r.blocked("/a/b.pdf").is_some());
        assert!(r.blocked("/a/b.pdf?x=1").is_none());
        assert!(r.blocked("/public").is_none());
        assert_eq!(r.sitemaps, ["https://e.com/s.xml"]);
    }

    #[test]
    fn specific_group_replaces_generic() {
        let r = Robots::parse(TXT, "OtherBot/2");
        assert!(r.blocked("/public").is_some());
    }

    #[test]
    fn empty_disallow_and_unreachable() {
        assert!(
            Robots::parse("User-agent: *\nDisallow:\n", "x")
                .blocked("/a")
                .is_none()
        );
        assert!(Robots::unreachable("HTTP 503").blocked("/a").is_some());
    }
}
