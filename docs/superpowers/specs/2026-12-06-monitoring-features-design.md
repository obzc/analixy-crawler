# Monitoring and fix-planning features — design

Status: draft, awaiting approval. Scope: items 1–6 below. JavaScript rendering (item 9 of the earlier list) is a separate project and is out of scope.

## Intent

Analixy Crawler is a one-shot audit tool today. The goal is to make it a tool for repeated checks and for planning fixes: see what changed between two crawls, silence known false positives for good, see what to fix first, hand a tailored report to an AI assistant, and cover more of the SEO surface (sitemap/robots, hreflang, Open Graph, structured data).

## Goals

1. Compare two crawls of the same project: new, resolved and ongoing findings; new and removed URLs; counter deltas.
2. Markdown report options: severity filter, URLs per finding, optional "changes since previous crawl" section.
3. Project-level ignore rules for findings, with a one-click "ignore this" from a finding.
4. Dashboard: top affected pages and "fix first" finding types.
5. Sitemap and robots.txt view.
6. New checks: hreflang, Open Graph, JSON-LD (parseable and typed).

## Non-goals and anti-goals

- No JavaScript rendering, no headless browser.
- No full Schema.org validation; JSON-LD is checked for valid JSON and a present `@type` only.
- No scheduling, notifications or AI/API calls.
- Anti-goal: ignoring must never silently lose data. An ignored finding stays in the database and can come back by deleting the rule.
- Anti-goal: all repo content stays English (see repo convention).

## Constraints

- The core (`crawler`, `audit`, `storage`, `export`) stays independent of egui.
- Schema changes go through numbered SQL migrations (`PRAGMA user_version`), as in `src/storage/00x_*.sql`.
- Existing crawls must keep working; new checks only apply to new crawls.
- Large crawls (100,000 URLs) must stay responsive: comparison and top-N queries run in SQL on the worker thread, never on the UI thread.

## Approaches considered

**Ignore rules.** (A1) Filter at display time; findings are stored as before and rules hide them from counters, lists, reports and comparison. (A2) Filter at creation time; ignored findings are never stored. (A3) Both.
Chosen: **A1** — reversible, also fixes old crawls (for example old Cloudflare findings). Chosen by the designer as the recommendation; the owner did not answer, so this is the call to confirm.

**Comparison matching.** (B1) Match a finding across crawls by `(rule, page URL, target)`. (B2) Compare per-rule counts only.
Chosen: **B1** (owner's choice). It distinguishes "5 new, 5 fixed" from "unchanged".

## Design

### 3. Ignore rules (first: it adds the migration)

Table `ignore_rules(id, project_id, rule, url_pattern, target_pattern, created_at)`; `ON DELETE CASCADE` from projects. Empty pattern means "any". Patterns are simple globs where `*` matches any run of characters, compared against the normalized page URL and the finding's `target`.

A single SQL fragment (`NOT EXISTS (SELECT 1 FROM ignore_rules …)`) is applied wherever findings are read: `issues()`, `health()`, per-URL issue counts in `url_grid`, the findings tab, the report, and comparison. Glob matching is done with SQLite `GLOB`, translating nothing (SQLite's `*`/`?` semantics are the contract; `?` also works).

UI: a finding card gets an "Ignore…" button opening a small dialog prefilled with the finding's rule, page URL and target; the user can widen the patterns. A "Ignore rules" list per project (in the sidebar project entry or the dashboard) shows rules and lets the user delete them. `url_grid.issue_count` is currently materialised, so it must either be recomputed on rule changes or replaced by a query-time count; the builder decides, preferring recompute-on-change for a single project's latest crawls.

### 1. Compare crawls

Entry point: a "Compare with previous crawl" action on a completed crawl; the default baseline is the previous completed crawl of the same project, selectable if more exist.

Finding key: `(rule, source normalized URL, target normalized URL or '')`. Classification: new (only in current), resolved (only in baseline), ongoing (both). URLs: new and removed by normalized URL. Counter deltas per rule. Ignore rules apply to both sides.

Result is a screen with the three groups, plus a markdown section (see 2). Computation is SQL over `findings` joined to `crawl_urls`, with an attached index on the key if needed.

### 2. Report options

"Export markdown report…" opens a dialog: severity (errors / errors and warnings / all, default all), URLs per finding (default 25, options 10/25/100), include "changes since previous crawl" (only enabled when a baseline exists). Choices are remembered in the app session, not persisted. Output format is unchanged except the optional section and the filters. The report also states the filters used, so an AI reader knows what is omitted.

### 4. Dashboard

Two blocks computed from `findings` (ignore rules applied): the 5 pages with the most findings (ties broken by severity weight), and the 3 finding types to fix first (ordered by severity, then affected URL count) each with its suggested fix. Clicking a page opens its detail; clicking a finding type opens the existing finding filter.

### 5. Sitemap and robots view

New sidebar entry. Shows the robots.txt text that was fetched (stored in the crawl; if it is not stored today, store it in `crawls`/a small table) and a table of sitemap URLs with the crawl status of each (crawled OK, redirect, 4xx/5xx, noindex, blocked by robots, not crawled) plus a count of crawled indexable pages missing from the sitemap. Data comes from `seeds` (sitemap source) joined to `url_grid`; existing sitemap findings are linked, not duplicated.

### 6. New checks

Extraction in `src/audit/extract.rs`, rules in `src/audit/rules.rs`, hints in `src/ui/findings.rs`.

- hreflang (head `link[rel=alternate][hreflang]`): invalid language/region code; missing self-reference; missing return link (A lists B but B does not list A) as a site-wide rule; target not a 200 page.
- Open Graph: missing `og:title`, `og:description`, `og:image` (notice level).
- JSON-LD: a `<script type="application/ld+json">` that is not valid JSON, or has no `@type` (warning/notice).

Each new rule has a unit test on small HTML and, where site-wide, an integration test on the local test site.

## Order of work

3 (migration, ignore rules) → 1 (compare) → 2 (report options, uses 1) → 4 (dashboard) → 5 (sitemap/robots) → 6 (checks). Each step is shippable and tested on its own.

## Left to the builder

Glob edge cases, how `issue_count` stays correct under rule changes, dialog layout, exact thresholds for "fix first" ordering, and whether robots.txt text needs a new column.

## Calls made by the designer (to confirm)

- A1 for ignore rules (owner did not answer).
- Patterns are globs, per project, not per crawl.
- Report dialog choices are not persisted.
- Reports and comparison honour ignore rules.
- Dashboard "top 5 pages / fix first 3" sizes.
- JSON-LD checks stay shallow.
