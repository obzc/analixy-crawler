CREATE TABLE projects (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    start_url TEXT NOT NULL,
    created_at INTEGER NOT NULL
);
CREATE TABLE crawls (
    id INTEGER PRIMARY KEY,
    project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    created_at INTEGER NOT NULL,
    finished_at INTEGER,
    status TEXT NOT NULL,
    settings TEXT NOT NULL,
    url_limit_hit INTEGER NOT NULL DEFAULT 0,
    depth_limit_hit INTEGER NOT NULL DEFAULT 0,
    prepared INTEGER NOT NULL DEFAULT 0,
    note TEXT NOT NULL DEFAULT ''
);
CREATE TABLE crawl_urls (
    id INTEGER PRIMARY KEY,
    crawl_id INTEGER NOT NULL REFERENCES crawls(id) ON DELETE CASCADE,
    url TEXT NOT NULL,
    norm TEXT NOT NULL,
    source TEXT NOT NULL,
    discovered_from TEXT NOT NULL DEFAULT '',
    kind TEXT NOT NULL,
    depth INTEGER NOT NULL,
    priority INTEGER NOT NULL,
    state TEXT NOT NULL DEFAULT 'pending',
    redirect_hops INTEGER NOT NULL DEFAULT 0,
    last_error TEXT NOT NULL DEFAULT '',
    UNIQUE (crawl_id, norm)
);
CREATE INDEX crawl_urls_queue ON crawl_urls (crawl_id, state, priority, id);

CREATE TABLE seeds (
    crawl_id INTEGER NOT NULL REFERENCES crawls(id) ON DELETE CASCADE,
    url TEXT NOT NULL,
    norm TEXT NOT NULL,
    origin TEXT NOT NULL,
    detail TEXT NOT NULL DEFAULT '',
    UNIQUE (crawl_id, norm, origin)
);

CREATE TABLE responses (
    url_id INTEGER PRIMARY KEY REFERENCES crawl_urls(id) ON DELETE CASCADE,
    status INTEGER NOT NULL,
    content_type TEXT NOT NULL,
    duration_ms INTEGER NOT NULL,
    size INTEGER NOT NULL,
    result_url TEXT NOT NULL,
    headers TEXT NOT NULL,
    truncated INTEGER NOT NULL
);
CREATE TABLE page_facts (
    url_id INTEGER PRIMARY KEY REFERENCES crawl_urls(id) ON DELETE CASCADE,
    titles TEXT NOT NULL,
    descriptions TEXT NOT NULL,
    h1 TEXT NOT NULL,
    h2 TEXT NOT NULL,
    canonicals TEXT NOT NULL,
    meta_robots TEXT NOT NULL,
    x_robots TEXT NOT NULL,
    word_count INTEGER NOT NULL,
    content_hash TEXT NOT NULL
);
CREATE TABLE links (
    id INTEGER PRIMARY KEY,
    crawl_id INTEGER NOT NULL REFERENCES crawls(id) ON DELETE CASCADE,
    source_id INTEGER NOT NULL REFERENCES crawl_urls(id) ON DELETE CASCADE,
    target_url TEXT NOT NULL,
    target_norm TEXT NOT NULL,
    kind TEXT NOT NULL,
    anchor TEXT NOT NULL,
    rel TEXT NOT NULL,
    alt TEXT,
    position TEXT NOT NULL,
    internal INTEGER NOT NULL
);
CREATE INDEX links_source ON links (source_id);
CREATE INDEX links_target ON links (crawl_id, target_norm);

CREATE TABLE redirects (
    url_id INTEGER NOT NULL REFERENCES crawl_urls(id) ON DELETE CASCADE,
    step INTEGER NOT NULL,
    status INTEGER NOT NULL,
    from_url TEXT NOT NULL,
    location TEXT NOT NULL,
    target_norm TEXT NOT NULL,
    in_scope INTEGER NOT NULL,
    PRIMARY KEY (url_id, step)
);
CREATE TABLE findings (
    id INTEGER PRIMARY KEY,
    crawl_id INTEGER NOT NULL REFERENCES crawls(id) ON DELETE CASCADE,
    url_id INTEGER NOT NULL REFERENCES crawl_urls(id) ON DELETE CASCADE,
    rule TEXT NOT NULL,
    severity INTEGER NOT NULL,
    evidence TEXT NOT NULL,
    target TEXT NOT NULL DEFAULT '',
    site_wide INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX findings_rule ON findings (crawl_id, rule, url_id);
CREATE INDEX findings_url ON findings (url_id);

-- Tablo için okuma modeli: sıralama/filtre tek tabloda, NULL yok (anahtar tabanlı sayfalama).
CREATE TABLE url_grid (
    url_id INTEGER PRIMARY KEY REFERENCES crawl_urls(id) ON DELETE CASCADE,
    crawl_id INTEGER NOT NULL,
    url TEXT NOT NULL,
    normalized TEXT NOT NULL,
    kind TEXT NOT NULL,
    state TEXT NOT NULL DEFAULT 'pending',
    status INTEGER NOT NULL DEFAULT 0,
    content_type TEXT NOT NULL DEFAULT '',
    response_ms INTEGER NOT NULL DEFAULT 0,
    size INTEGER NOT NULL DEFAULT 0,
    depth INTEGER NOT NULL DEFAULT -1,
    source TEXT NOT NULL DEFAULT '',
    indexable TEXT NOT NULL DEFAULT '',
    index_reason TEXT NOT NULL DEFAULT '',
    title TEXT NOT NULL DEFAULT '',
    title_len INTEGER NOT NULL DEFAULT 0,
    description TEXT NOT NULL DEFAULT '',
    description_len INTEGER NOT NULL DEFAULT 0,
    h1 TEXT NOT NULL DEFAULT '',
    h1_count INTEGER NOT NULL DEFAULT 0,
    h2 TEXT NOT NULL DEFAULT '',
    h2_count INTEGER NOT NULL DEFAULT 0,
    canonical TEXT NOT NULL DEFAULT '',
    meta_robots TEXT NOT NULL DEFAULT '',
    x_robots TEXT NOT NULL DEFAULT '',
    word_count INTEGER NOT NULL DEFAULT 0,
    inlinks INTEGER NOT NULL DEFAULT 0,
    outlinks INTEGER NOT NULL DEFAULT 0,
    external_outlinks INTEGER NOT NULL DEFAULT 0,
    redirect_target TEXT NOT NULL DEFAULT '',
    final_status INTEGER NOT NULL DEFAULT 0,
    issue_count INTEGER NOT NULL DEFAULT 0,
    content_hash TEXT NOT NULL DEFAULT '',
    error TEXT NOT NULL DEFAULT ''
);
CREATE INDEX grid_id ON url_grid (crawl_id, url_id);
CREATE INDEX grid_url ON url_grid (crawl_id, url, url_id);
CREATE INDEX grid_status ON url_grid (crawl_id, status, url_id);
CREATE INDEX grid_depth ON url_grid (crawl_id, depth, url_id);
CREATE INDEX grid_title ON url_grid (crawl_id, title, url_id);
CREATE INDEX grid_ms ON url_grid (crawl_id, response_ms, url_id);
CREATE INDEX grid_inlinks ON url_grid (crawl_id, inlinks, url_id);
CREATE INDEX grid_words ON url_grid (crawl_id, word_count, url_id);
CREATE INDEX grid_issues ON url_grid (crawl_id, issue_count, url_id);
CREATE INDEX grid_normalized ON url_grid (crawl_id, normalized);
