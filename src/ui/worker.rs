//! Veritabanı işleri arayüz iş parçacığının dışında yapılır.

use crate::model::CrawlSettings;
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
    /// Durum sayaçları ve sorun listesi.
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
    },
    Detail(i64, Option<Box<queries::Detail>>),
    External(i64, Vec<queries::ExternalRow>),
    Created {
        project_id: i64,
        crawl_id: i64,
    },
    Message(String),
    Error(String),
}

pub struct Worker {
    requests: Sender<Request>,
    pub responses: Receiver<Response>,
    /// Eski sorgulara ait istekler atlanır.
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
                // Export uzun sürebilir; okuma kuyruğunu bekletmesin.
                if matches!(
                    request,
                    Request::ExportTable(..) | Request::ExportBroken(..)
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
        Request::Overview(crawl_id) => Response::Overview {
            crawl_id,
            summary: queries::summary(conn, crawl_id)?,
            issues: queries::issues(conn, crawl_id)?,
            health: queries::health(conn, crawl_id)?,
        },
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
        Request::ExportBroken(crawl_id, path) => {
            let n = crate::export::broken_links_csv(conn, crawl_id, &path)?;
            Response::Message(format!("{n} broken links written: {}", path.display()))
        }
    })
}
