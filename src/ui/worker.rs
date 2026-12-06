//! Database work runs off the interface thread.

use crate::model::CrawlSettings;
use crate::storage::compare::{self, Comparison};
use crate::storage::ignore::{self, IgnoreRule};
use crate::storage::{self, queries};
use anyhow::Result;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

pub enum Request {
    Projects,
    Count {
        generation: u64,
        query: queries::GridQuery,
    },
    Page {
        generation: u64,
        epoch: u64,
        index: usize,
        query: queries::GridQuery,
        after: Option<queries::Cursor>,
        limit: usize,
    },
    /// Status counters and issue list.
    Overview(i64),
    Detail(i64),
    External(i64),
    CreateCrawl {
        project_id: Option<i64>,
        name: String,
        settings: Box<CrawlSettings>,
    },
    DeleteProject(i64),
    ExportTable(queries::GridQuery, PathBuf),
    ExportBroken(i64, PathBuf),
    ExportReport(i64, crate::export::ReportOptions, PathBuf),
    AddIgnore {
        project_id: i64,
        rule: String,
        url_pattern: String,
        target_pattern: String,
    },
    DeleteIgnore {
        project_id: i64,
        rule_id: i64,
    },
    ListIgnore(i64),
    Sitemap(i64),
    Compare {
        baseline: i64,
        current: i64,
    },
}

pub enum Response {
    Projects(Vec<queries::ProjectRow>),
    Count {
        generation: u64,
        count: usize,
    },
    Page {
        generation: u64,
        epoch: u64,
        index: usize,
        rows: Vec<queries::Row>,
    },
    Overview {
        crawl_id: i64,
        summary: queries::CrawlSummary,
        issues: Vec<queries::IssueRow>,
        health: queries::Health,
        top_pages: Vec<queries::TopPage>,
        fix_first: Vec<queries::IssueRow>,
    },
    Detail(i64, Option<Box<queries::Detail>>),
    External(i64, Vec<queries::ExternalRow>),
    Created {
        project_id: i64,
        crawl_id: i64,
    },
    /// The ignore rules of a project, after a list, add or delete.
    Ignore(i64, Vec<IgnoreRule>),
    Compare(Box<Comparison>),
    Sitemap(i64, Box<queries::SitemapView>),
    Message(String),
    Error(String),
}

pub struct Worker {
    requests: Sender<Request>,
    pub responses: Receiver<Response>,
    /// Requests belonging to old queries are skipped.
    pub generation: Arc<AtomicU64>,
}

impl Worker {
    pub fn new(db: PathBuf, ctx: egui::Context) -> Self {
        let (requests, inbox) = channel::<Request>();
        let (outbox, responses) = channel();
        let generation = Arc::new(AtomicU64::new(0));
        let current = generation.clone();
        std::thread::spawn(move || {
            let mut conn = match storage::open(&db) {
                Ok(c) => c,
                Err(e) => {
                    let _ = outbox.send(Response::Error(format!("{e:#}")));
                    return;
                }
            };
            for request in inbox {
                if let Request::Count { generation, .. } | Request::Page { generation, .. } =
                    &request
                    && *generation < current.load(Ordering::Relaxed)
                {
                    continue;
                }
                // Export can take long; it must not block the read queue.
                if matches!(
                    request,
                    Request::ExportTable(..)
                        | Request::ExportBroken(..)
                        | Request::ExportReport(..)
                ) {
                    let (db, outbox, ctx) = (db.clone(), outbox.clone(), ctx.clone());
                    std::thread::spawn(move || {
                        let response = storage::open(&db)
                            .and_then(|mut c| handle(&mut c, request))
                            .unwrap_or_else(|e| Response::Error(format!("{e:#}")));
                        let _ = outbox.send(response);
                        ctx.request_repaint();
                    });
                    continue;
                }
                let response = handle(&mut conn, request)
                    .unwrap_or_else(|e| Response::Error(format!("{e:#}")));
                if outbox.send(response).is_err() {
                    break;
                }
                ctx.request_repaint();
            }
        });
        Self {
            requests,
            responses,
            generation,
        }
    }

    pub fn send(&self, request: Request) {
        let _ = self.requests.send(request);
    }
}

fn handle(conn: &mut rusqlite::Connection, request: Request) -> Result<Response> {
    Ok(match request {
        Request::Projects => Response::Projects(queries::projects(conn)?),
        Request::Count { generation, query } => Response::Count {
            generation,
            count: queries::count(conn, &query)?,
        },
        Request::Page {
            generation,
            epoch,
            index,
            query,
            after,
            limit,
        } => Response::Page {
            generation,
            epoch,
            index,
            rows: queries::page(conn, &query, after.as_ref(), index * limit, limit)?,
        },
        Request::Overview(crawl_id) => {
            let issues = queries::issues(conn, crawl_id)?;
            Response::Overview {
                crawl_id,
                summary: queries::summary(conn, crawl_id)?,
                fix_first: issues.iter().take(3).cloned().collect(),
                issues,
                health: queries::health(conn, crawl_id)?,
                top_pages: queries::top_pages(conn, crawl_id, 5)?,
            }
        }
        Request::Detail(id) => Response::Detail(id, queries::detail(conn, id)?.map(Box::new)),
        Request::External(id) => Response::External(id, queries::external_links(conn, id)?),
        Request::CreateCrawl {
            project_id,
            name,
            settings,
        } => {
            let tx = conn.transaction()?;
            let project_id = match project_id {
                Some(id) => id,
                None => storage::create_project(&tx, &name, &settings.start_url)?,
            };
            let crawl_id = storage::create_crawl(&tx, project_id, &settings)?;
            tx.commit()?;
            Response::Created {
                project_id,
                crawl_id,
            }
        }
        Request::DeleteProject(id) => {
            storage::delete_project(conn, id)?;
            Response::Projects(queries::projects(conn)?)
        }
        Request::ExportTable(query, path) => {
            let n = crate::export::table_csv(conn, &query, &path)?;
            Response::Message(format!("{n} rows written: {}", path.display()))
        }
        Request::AddIgnore {
            project_id,
            rule,
            url_pattern,
            target_pattern,
        } => {
            ignore::add(conn, project_id, &rule, &url_pattern, &target_pattern)?;
            Response::Ignore(project_id, ignore::list(conn, project_id)?)
        }
        Request::DeleteIgnore {
            project_id,
            rule_id,
        } => {
            ignore::delete(conn, project_id, rule_id)?;
            Response::Ignore(project_id, ignore::list(conn, project_id)?)
        }
        Request::Compare { baseline, current } => {
            Response::Compare(Box::new(compare::compare(conn, baseline, current)?))
        }
        Request::Sitemap(id) => Response::Sitemap(id, Box::new(queries::sitemap_view(conn, id)?)),
        Request::ListIgnore(project_id) => {
            Response::Ignore(project_id, ignore::list(conn, project_id)?)
        }
        Request::ExportReport(crawl_id, options, path) => {
            let n = crate::export::markdown_report(conn, crawl_id, &options, &path)?;
            Response::Message(format!(
                "Report with {n} findings written: {}",
                path.display()
            ))
        }
        Request::ExportBroken(crawl_id, path) => {
            let n = crate::export::broken_links_csv(conn, crawl_id, &path)?;
            Response::Message(format!("{n} broken links written: {}", path.display()))
        }
    })
}
