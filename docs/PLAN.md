# Analixy Crawler — Phase 1 implementation plan

A single Cargo project; the core (`crawler`, `audit`, `storage`, `export`) is independent of egui.

1. Storage: SQLite (WAL) + `PRAGMA user_version` migrations; persistent queue.
2. Crawler: URL normalization, scope, robots.txt, rate limit, manual redirects, sitemap.
3. Analysis: page rules during the crawl, site-wide rules at the end.
4. Export: CSV using the same query as the table; broken link report.
5. Interface: egui/eframe, egui_extras virtual table, background read thread.
6. Verification: local test site, tests, fmt/clippy, 100,000 row measurement.

## Decisions
- Each redirect step is its own queue record: the same URL is never requested twice; chains are built from the records.
- `url_grid` is the read model for table sorting/filtering; the authoritative records are in the specification's tables.
- In site mode, sitemap/extra list URLs are added once the link queue is empty (link discovery uses the URL limit first).
- Only in-scope URLs are requested. External links are recorded and not requested.
