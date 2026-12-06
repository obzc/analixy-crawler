-- The robots.txt of the start origin: state is '' (not fetched), 'found', 'missing' or 'unreachable'.
ALTER TABLE crawls ADD COLUMN robots_txt TEXT NOT NULL DEFAULT '';
ALTER TABLE crawls ADD COLUMN robots_state TEXT NOT NULL DEFAULT '';

-- hreflang alternates of each crawled page, for the return-link and target checks.
CREATE TABLE alternates (
    url_id INTEGER NOT NULL REFERENCES crawl_urls(id) ON DELETE CASCADE,
    lang TEXT NOT NULL,
    target_norm TEXT NOT NULL
);
CREATE INDEX alternates_url ON alternates (url_id);
