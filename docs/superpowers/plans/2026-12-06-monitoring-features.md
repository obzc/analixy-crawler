# Monitoring and Fix-Planning Features Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add ignore rules, crawl comparison, report options, dashboard "fix first" blocks, a sitemap/robots view, and hreflang / Open Graph / JSON-LD checks.

**Architecture:** Findings stay stored as today. Ignore rules are rows in a new table and are applied by one shared SQL fragment wherever findings are read. Comparison, top-N and sitemap queries run in SQL on the existing worker thread (`src/ui/worker.rs`) and reach the UI as new `Request`/`Response` variants. New checks extend `PageFacts` and `rules.rs`; the site-wide hreflang rules run in `audit::site::analyze`.

**Tech Stack:** Rust, egui/eframe, rusqlite (bundled SQLite), scraper, serde_json (already a dependency).

**Spec:** `docs/superpowers/specs/2026-12-06-monitoring-features-design.md`

## Global Constraints

- All repo content (code, comments, UI text, docs) is English.
- The core (`crawler`, `audit`, `storage`, `export`) must not depend on egui.
- Schema changes are new numbered files in `src/storage/`, appended to `MIGRATIONS` in `src/storage/mod.rs`. Task 1 adds `003_ignore_rules.sql`; Task 6 adds `004_sitemap_robots_hreflang.sql`. Never edit existing migrations.
- Existing crawls keep working; new checks apply only to new crawls.
- Heavy queries run on the worker thread, never in the UI thread.
- Ignored findings stay in the database; only reads filter them.
- JSON-LD checks are shallow: valid JSON and an `@type`. No full Schema.org validation.
- Commit steps: commit only if the user has asked for commits in this session; otherwise skip the commit step and leave changes in the working tree.
- Gate for every task: `cargo fmt`, `cargo clippy` clean, `cargo test` green.

## Review Focus

- Glob characters (`[`, `?`) in a user-entered ignore pattern must not break the query or match unintended rows; a pattern equal to a literal URL must match exactly that URL. Pinned in Task 1.
- Deleting an ignore rule restores the findings and the per-URL issue counts. Pinned in Task 1.
- Comparing a crawl with itself, or the first crawl of a project (no baseline), must not crash and must say there is nothing to compare. Pinned in Task 2.
- A crawl with zero findings must produce valid dashboard blocks, report and comparison (empty, not an error). Pinned in Tasks 2, 3, 4.
- A site with no robots.txt (404) or an unreachable one must show a clear state, not an empty confusing panel. Pinned in Task 6.
- Malformed hreflang values (empty, `x-default`, uppercase region, trailing spaces) and a page listing the same alternate twice. Pinned in Task 7.

## File Structure

- Create `src/storage/ignore.rs`: ignore rule CRUD, SQL fragment, issue count refresh.
- Create `src/storage/compare.rs`: crawl comparison queries and types.
- Create `src/storage/003_ignore_rules.sql`, `src/storage/004_sitemap_robots_hreflang.sql`.
- Create `src/ui/compare.rs`: comparison screen. Create `src/ui/sitemap.rs`: sitemap/robots screen.
- Modify `src/storage/queries.rs`, `src/storage/write.rs`, `src/audit/site.rs`, `src/audit/extract.rs`, `src/audit/rules.rs`, `src/export.rs`, `src/ui/{mod,worker,dashboard,findings,detail}.rs`, `src/crawler/mod.rs`.
- Tests: extend `tests/crawl.rs`; add `tests/common/mod.rs` routes where noted.

---

### Task 1: Ignore rules — storage, query fragment, issue counts

**Files:**
- Create: `src/storage/003_ignore_rules.sql`, `src/storage/ignore.rs`
- Modify: `src/storage/mod.rs` (add `pub mod ignore;`, append migration), `src/storage/queries.rs` (`issues`, `health`, rule filter in `GridQuery`, `detail` findings), `src/audit/site.rs` (`analyze` issue_count update), `src/export.rs` (report findings query)
- Test: `tests/crawl.rs`

**Interfaces:**
- Produces:
  - `pub struct IgnoreRule { pub id: i64, pub rule: String, pub url_pattern: String, pub target_pattern: String }`
  - `pub fn add(conn: &Connection, project_id: i64, rule: &str, url_pattern: &str, target_pattern: &str) -> Result<i64>`
  - `pub fn list(conn: &Connection, project_id: i64) -> Result<Vec<IgnoreRule>>`
  - `pub fn delete(conn: &Connection, project_id: i64, rule_id: i64) -> Result<()>`
  - `pub const VISIBLE: &str` — SQL boolean expression for a findings row aliased `f`, true when no ignore rule of the finding's project matches. Use as `WHERE … AND {VISIBLE}`.
  - `pub fn refresh_issue_counts(conn: &Connection, crawl_id: i64) -> Result<()>` — recomputes `url_grid.issue_count` as the count of visible findings; `add` and `delete` call it for every crawl of the project.

- [ ] **Step 1: Write failing tests** in `tests/crawl.rs`, using the existing `crawl` helper on the local test site:
  - `ignore_rule_hides_findings_everywhere`: after a crawl, `queries::issues` contains `broken_internal_link`; add `ignore::add(conn, project, "broken_internal_link", "", "")`; assert `issues()` no longer lists it, `health().errors` drops accordingly, `url_grid.issue_count` of the affected page decreases, and the finding is absent from `detail().findings`. Then `delete` the rule and assert all four values are back to the originals.
  - `ignore_rule_matches_patterns`: rule with `target_pattern = "*/missing"` hides only findings whose target ends in `/missing`; a rule with `url_pattern` equal to one literal page URL hides findings for that page only.
  - `ignore_pattern_special_characters`: a pattern containing `[` or `?` does not error and matches only as SQLite `GLOB` defines.
- [ ] **Step 2: Run** `cargo test --test crawl ignore_` — expect FAIL (module missing).
- [ ] **Step 3: Migration `003_ignore_rules.sql`:** `CREATE TABLE ignore_rules (id INTEGER PRIMARY KEY, project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE, rule TEXT NOT NULL DEFAULT '', url_pattern TEXT NOT NULL DEFAULT '', target_pattern TEXT NOT NULL DEFAULT '', created_at INTEGER NOT NULL); CREATE INDEX ignore_rules_project ON ignore_rules (project_id);`
- [ ] **Step 4: Implement `ignore.rs`.** `VISIBLE` is a `NOT EXISTS` over `ignore_rules r` joined to `crawls c ON c.id = f.crawl_id` and `crawl_urls u ON u.id = f.url_id`, matching `r.project_id = c.project_id` and, for each of rule / url_pattern / target_pattern, "empty or equal / `u.norm GLOB` / `f.target GLOB`". Apply `VISIBLE` in `issues`, `health`, the `GridQuery.rule` subquery (alias the findings table `f`), `detail` findings, the `analyze` issue_count subquery and the report query in `export.rs`. `refresh_issue_counts` replaces the raw count in `analyze` too.
- [ ] **Step 5: Run** `cargo test` — expect all PASS.
- [ ] **Step 6: Commit** `feat: project-level ignore rules for findings`.

### Task 2: Ignore rules — UI

**Files:**
- Modify: `src/ui/worker.rs` (`Request::AddIgnore { project_id: i64, rule: String, url_pattern: String, target_pattern: String }`, `Request::DeleteIgnore { project_id: i64, rule_id: i64 }`, `Request::ListIgnore(i64)`; `Response::Ignore(Vec<IgnoreRule>)`), `src/ui/findings.rs` (`card` gains an "Ignore…" button), `src/ui/detail.rs`, `src/ui/dashboard.rs` (rules list with delete), `src/ui/mod.rs` (dialog state, refresh of overview/results after a change)
- Test: `tests/ui.rs`

**Interfaces:**
- Consumes: Task 1 `ignore::{add, list, delete}`.
- Produces: `findings::card` returns a `CardAction` enum `{ Inspect(i64), Ignore { rule: String, url: String, target: String } }` (replacing the current `Option<i64>`); `detail::show` forwards it as `Action::Ignore(...)`.

- [ ] **Step 1: Failing UI test** `ignore_from_finding_card` in `tests/ui.rs` following the existing kittest flow: open a finding, click "Ignore…", confirm the dialog (prefilled with rule, page URL, target), assert the finding disappears from the sidebar issue list and the "Ignore rules" list shows one entry; delete it and assert the issue returns.
- [ ] **Step 2: Run** `cargo test --test ui ignore_from_finding_card` — expect FAIL.
- [ ] **Step 3: Implement** the dialog as an `egui::Window` with three editable text fields (rule shown read-only, URL pattern, target pattern; hint text says `*` matches any text) and Ignore/Cancel. After add/delete the app re-requests `Overview` and invalidates the results grid like a crawl update does.
- [ ] **Step 4: Run** `cargo test` — expect PASS.
- [ ] **Step 5: Commit** `feat: ignore dialog and rule list`.

### Task 3: Compare crawls

**Files:**
- Create: `src/storage/compare.rs`, `src/ui/compare.rs`
- Modify: `src/storage/mod.rs`, `src/ui/{mod,worker}.rs` (`View::Compare`, `Request::Compare { baseline: i64, current: i64 }`, `Response::Compare(Box<Comparison>)`)
- Test: `tests/crawl.rs`, `tests/ui.rs`

**Interfaces:**
- Produces:
  - `pub struct FindingKey { pub rule: String, pub url: String, pub target: String }`
  - `pub struct Comparison { pub baseline: i64, pub current: i64, pub new: Vec<FindingKey>, pub resolved: Vec<FindingKey>, pub ongoing: usize, pub rule_deltas: Vec<(String, i64, i64)>, pub new_urls: Vec<String>, pub removed_urls: Vec<String> }` — lists are capped at 500 entries; add `pub new_total: usize, pub resolved_total: usize` for the uncapped counts. `rule_deltas` is `(rule, baseline_count, current_count)` of affected URLs.
  - `pub fn compare(conn: &Connection, baseline: i64, current: i64) -> Result<Comparison>` — key is `(rule, page normalized URL, target)`; ignore rules (`VISIBLE`) apply on both sides; URLs compared by `crawl_urls.norm`.
  - `pub fn previous_crawl(conn: &Connection, crawl_id: i64) -> Result<Option<i64>>` — latest completed crawl of the same project with a smaller id.

- [ ] **Step 1: Failing tests:**
  - `compare_classifies_new_resolved_ongoing`: two crawls of the local test site where the second differs (use `site.hits` / a route toggled between runs, or insert crafted `findings` rows through `write::insert_finding` for determinism); assert one new, one resolved, the rest ongoing, and a rule delta.
  - `compare_with_itself_is_empty`: `compare(c, c)` returns no new/resolved.
  - `previous_crawl_none_for_first`: returns `None` for a project's only crawl; returns the earlier completed crawl otherwise.
  - `compare_zero_findings`: two crawls with no findings yield empty lists, no error.
  - UI `compare_screen_shows_groups` in `tests/ui.rs`.
- [ ] **Step 2: Run** the new tests — expect FAIL.
- [ ] **Step 3: Implement** `compare` with SQL over `findings` joined to `crawl_urls`: two `EXCEPT` queries for new/resolved, an `INTERSECT` count for ongoing, `GROUP BY rule` counts for deltas, `EXCEPT` on `crawl_urls.norm` for URL diffs.
- [ ] **Step 4: UI.** A "Compare with previous crawl" button in the crawl header (disabled with hover text when `previous_crawl` is `None`; enabled only on completed crawls) opens `View::Compare` with a baseline `ComboBox` listing the project's other completed crawls. The screen shows counter deltas, then New / Resolved lists (rule title, page URL, target) with a note when capped, then new/removed URLs.
- [ ] **Step 5: Run** `cargo test` — expect PASS.
- [ ] **Step 6: Commit** `feat: compare two crawls`.

### Task 4: Report options

**Files:**
- Modify: `src/export.rs`, `src/ui/{worker,mod}.rs`
- Test: `tests/crawl.rs`

**Interfaces:**
- Consumes: Task 1 `VISIBLE`; Task 3 `compare::{compare, previous_crawl}`.
- Produces:
  - `pub struct ReportOptions { pub min_severity: i64, pub urls_per_rule: usize, pub compare_with: Option<i64> }` with `Default` = `{ 1, 25, None }`.
  - `pub fn markdown_report(conn: &Connection, crawl_id: i64, options: &ReportOptions, path: &Path) -> Result<usize>` (adds the options parameter).
  - `Request::ExportReport(i64, ReportOptions, PathBuf)`.

- [ ] **Step 1: Failing tests:** `report_min_severity_filters` (`min_severity = 3` omits notice sections and the summary rows for them), `report_urls_per_rule_caps` (`urls_per_rule = 1` shows one URL and the "… and N more" line), `report_states_filters` (the report contains a line naming the severity filter and URL cap), `report_includes_changes_section` (`compare_with: Some(previous)` adds a "Changes since previous crawl" section with new/resolved items; `None` omits it). Update the existing report test to the new signature.
- [ ] **Step 2: Run** — expect FAIL.
- [ ] **Step 3: Implement** filters in the summary and per-rule loops (`severity >= min_severity`); write a "Filters: …" line in the header; the changes section lists counts and up to `urls_per_rule` new and resolved items from `compare`.
- [ ] **Step 4: UI.** The "Export markdown report…" button first opens a small `egui::Window`: severity radio (Errors / Errors and warnings / All → 3 / 2 / 1), URLs per finding (10 / 25 / 100), checkbox "Include changes since previous crawl" (disabled when `previous_crawl` is `None`). Choices live in app state for the session. "Export…" then opens the save dialog.
- [ ] **Step 5: Run** `cargo test` — expect PASS.
- [ ] **Step 6: Commit** `feat: markdown report options`.

### Task 5: Dashboard blocks

**Files:**
- Modify: `src/storage/queries.rs`, `src/ui/dashboard.rs`, `src/ui/{mod,worker}.rs` (`Response::Overview` gains two fields)
- Test: `tests/crawl.rs`

**Interfaces:**
- Consumes: Task 1 `VISIBLE`.
- Produces:
  - `pub struct TopPage { pub url_id: i64, pub url: String, pub findings: usize, pub errors: usize }`
  - `pub fn top_pages(conn: &Connection, crawl_id: i64, limit: usize) -> Result<Vec<TopPage>>` — order: errors desc, then findings desc, then url.
  - `pub fn fix_first(conn: &Connection, crawl_id: i64, limit: usize) -> Result<Vec<IssueRow>>` — order: severity desc, affected URLs desc, rule; same row type as `issues`.
  - `dashboard::Action` gains `OpenPage(i64)` and `Rule(String)` variants.

- [ ] **Step 1: Failing tests:** `top_pages_orders_by_errors_then_count` and `fix_first_orders_by_severity_then_urls` on the test-site crawl (assert the first entries and that `limit` is honoured); `dashboard_queries_empty_crawl` asserts both return empty vectors for a crawl without findings.
- [ ] **Step 2: Run** — expect FAIL.
- [ ] **Step 3: Implement** queries (`GROUP BY` over visible findings) and add them to the `Overview` request handling. In `dashboard.rs` render "Fix first" (rule title, affected count, the suggested fix from `findings::hint`; click → `Action::Rule`) and "Most affected pages" (URL, counts; click → `Action::OpenPage`). Show a quiet "Nothing to fix" line when both are empty.
- [ ] **Step 4: Run** `cargo test` — expect PASS.
- [ ] **Step 5: Commit** `feat: dashboard fix-first and top pages`.

### Task 6: Sitemap and robots view

**Files:**
- Create: `src/storage/004_sitemap_robots_hreflang.sql`, `src/ui/sitemap.rs`
- Modify: `src/storage/mod.rs` (append migration), `src/crawler/mod.rs` (persist robots.txt), `src/storage/write.rs`, `src/storage/queries.rs`, `src/ui/{mod,worker}.rs` (`View::Sitemap`, `Request::Sitemap(i64)`, `Response::Sitemap(Box<SitemapView>)`)
- Test: `tests/crawl.rs`, `tests/common/mod.rs` (a robots.txt route returning text; the site already serves a sitemap)

**Interfaces:**
- Produces:
  - Migration: `ALTER TABLE crawls ADD COLUMN robots_txt TEXT NOT NULL DEFAULT ''; ALTER TABLE crawls ADD COLUMN robots_state TEXT NOT NULL DEFAULT '';` (`robots_state` is one of `''` not fetched, `found`, `missing`, `unreachable`). Task 7 appends its `alternates` table to this same file.
  - `pub struct SitemapRow { pub url: String, pub state: String }` where `state` is one of `crawled`, `redirect`, `client_error`, `server_error`, `noindex`, `blocked`, `not_crawled`.
  - `pub struct SitemapView { pub robots_state: String, pub robots_txt: String, pub rows: Vec<SitemapRow>, pub missing_from_sitemap: usize }`
  - `pub fn sitemap_view(conn: &Connection, crawl_id: i64) -> Result<SitemapView>` — rows from `seeds` with `origin = 'sitemap'` joined to `url_grid` on `normalized = norm`; `missing_from_sitemap` counts indexable 200 pages (`kind = 'page'`, `indexable = 'Yes'`) with no sitemap seed.

- [ ] **Step 1: Failing tests:** `robots_text_is_stored` (crawl a site whose `/robots.txt` returns known text; assert `robots_state = 'found'` and the text equals it), `robots_missing_and_unreachable_states` (404 → `missing`, 5xx → `unreachable`; text empty), `sitemap_view_classifies_rows` (sitemap entries covering a crawled page, a 404 and a noindex page map to the right `state`; `missing_from_sitemap` counts a page absent from the sitemap).
- [ ] **Step 2: Run** — expect FAIL.
- [ ] **Step 3: Implement.** Where `Shared::load_robots` finishes for the start origin, record text and state through the crawler's existing DB write path (`src/crawler/mod.rs` already writes through `write::`; add `write::set_robots(conn, crawl_id, state, text)` and call it once per crawl for the start origin only). Implement `sitemap_view`.
- [ ] **Step 4: UI.** Sidebar entry "Sitemap & robots" under "External links". Screen: robots section (state sentence — "No robots.txt (404)", "robots.txt could not be fetched; everything was treated as blocked", or the text in a monospace scroll area), then the sitemap table (URL, state, sorted with problems first) and the `missing_from_sitemap` count.
- [ ] **Step 5: Run** `cargo test` — expect PASS.
- [ ] **Step 6: Commit** `feat: sitemap and robots view`.

### Task 7: hreflang, Open Graph, JSON-LD checks

**Files:**
- Modify: `src/audit/extract.rs`, `src/audit/rules.rs` (rule catalogue entries + `page_findings`), `src/audit/site.rs` (`analyze` gains `hreflang`), `src/storage/004_sitemap_robots_hreflang.sql` (append `alternates` table), `src/storage/write.rs` (save alternates), `src/ui/findings.rs` (`hint` entries), `src/ui/dashboard.rs` (add a "International & social" category listing the new rule ids)
- Test: unit tests in `src/audit/extract.rs` and `src/audit/rules.rs`; integration in `tests/crawl.rs`, routes in `tests/common/mod.rs`

**Interfaces:**
- Produces:
  - `PageFacts` gains `pub alternates: Vec<(String, String)>` (`(hreflang value as written, href resolved to absolute)`), `pub og: Vec<String>` (lowercased `property` values present, e.g. `og:title`), `pub json_ld: Vec<JsonLdBlock>`; `pub struct JsonLdBlock { pub valid: bool, pub has_type: bool }`.
  - Table `alternates (url_id INTEGER NOT NULL REFERENCES crawl_urls(id) ON DELETE CASCADE, lang TEXT NOT NULL, target_norm TEXT NOT NULL)` with index on `(url_id)`.
  - Rules (id, severity, title): `hreflang_invalid_code` WARNING "Invalid hreflang code"; `hreflang_self_missing` WARNING "hreflang missing self-reference"; `hreflang_return_missing` WARNING "hreflang missing return link" (site-wide, target = the alternate); `hreflang_target_not_ok` WARNING "hreflang target not indexable 200 page" (site-wide, target = the alternate); `og_title_missing`, `og_description_missing`, `og_image_missing` INFO "Missing Open Graph title/description/image"; `json_ld_invalid` WARNING "Invalid JSON-LD"; `json_ld_no_type` INFO "JSON-LD without @type". Every rule needs a `hint` string.

- [ ] **Step 1: Failing unit tests** (extraction and page rules):
  - `extracts_alternates_og_and_json_ld`: HTML with two `link[rel=alternate][hreflang]`, three `meta[property^="og:"]`, one valid and one broken `application/ld+json` block → expected `alternates`, `og`, `json_ld` values.
  - `hreflang_code_validation`: `en`, `en-US`, `tr-TR`, `x-default` valid; `english`, `en_US`, `` (empty) invalid; whitespace trimmed; uppercase language (`EN`) accepted (case-insensitive).
  - `hreflang_duplicate_alternate_reported_once`: the same alternate listed twice yields one finding, not two.
  - `og_missing_rules` and `json_ld_rules`: each missing/invalid case yields exactly its rule and a clean page yields none.
  - `hreflang_self_missing`: a page with alternates that does not include itself (compared by normalized URL) yields `hreflang_self_missing`; a page with no alternates yields none.
- [ ] **Step 2: Run** `cargo test -p analixy-crawler --lib` — expect FAIL.
- [ ] **Step 3: Implement extraction** (`scraper` selectors; JSON via `serde_json::from_str`, `has_type` = object (or any element of an array / `@graph`) with an `@type` key) and the page rules. Language validation is a small function `valid_hreflang(&str) -> bool` (`x-default`, or 2–3 letter language, optional `-` 2-letter region or 4-letter script, case-insensitive).
- [ ] **Step 4: Failing integration test** `hreflang_site_rules` in `tests/crawl.rs` with routes in `tests/common/mod.rs`: page A lists A and B as alternates; B lists only B (no return link to A); a third alternate C returns 404. Assert `hreflang_return_missing` (on A, target B) and `hreflang_target_not_ok` (on A, target C), and no finding for the valid self-references.
- [ ] **Step 5: Implement** saving alternates in `write::save_outcome` and the site-wide `hreflang(conn, crawl_id)` in `analyze` (inserted before the issue-count refresh): return link = target's `alternates` contains the source's normalized URL; not OK = target not `state = 'done'` with 2xx or `indexable <> 'Yes'`.
- [ ] **Step 6: Run** `cargo test` — expect PASS. Re-crawl the rastgele example manually (`cargo run`) and confirm the new findings appear in the sidebar without errors.
- [ ] **Step 7: Commit** `feat: hreflang, Open Graph and JSON-LD checks`.

---

## Self-Review Notes

- Spec coverage: ignore rules → Tasks 1–2; compare → 3; report options → 4; dashboard → 5; sitemap/robots → 6; new checks → 7. Spec "left to the builder" items are decided: `issue_count` is recomputed by `refresh_issue_counts` on rule changes and at the end of `analyze` (during a running crawl, page counts ignore rules until the crawl finishes); robots text needs two new `crawls` columns.
- Names used across tasks: `ignore::VISIBLE`, `ignore::refresh_issue_counts`, `compare::compare`, `compare::previous_crawl`, `ReportOptions`, `fix_first`, `top_pages`, `sitemap_view` are defined in the task that produces them.
- Task 4 depends on Tasks 1 and 3; Task 5 on 1; Task 7 appends to the migration created in Task 6, so run 6 before 7.
