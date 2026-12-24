#![allow(clippy::unwrap_used, clippy::expect_used)]
//! TDD tests for `tsui-web`: escaping HTML rendering and the live TCP HTTP server.
//!
//! implements: 1883cbf4100f87096e5c7c99cea2ee950adb71bb3e46f2aea041e2667556cc64@1883cbf4100f87096e5c7c99cea2ee950adb71bb3e46f2aea041e2667556cc64
//! task: 864cdeebb1e3523efb4b0016c5ada14b8a6f95ab29cb3b70ffb61c25e63b66f4@864cdeebb1e3523efb4b0016c5ada14b8a6f95ab29cb3b70ffb61c25e63b66f4

use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::RwLock;
use tsui_core::fleet::FleetStore;
use tsui_core::ui::{Badge, Block, Cell, KeyValue, Row, Section, StatusTone, Table, View};
use tsui_web::{ConsoleState, render_html, serve};

fn evil_view() -> View {
    View {
        title: "Fleet <script>alert(1)</script>".into(),
        sections: vec![Section {
            id: "evil".into(),
            title: "Host \"quoted\" & <b>bold</b>".into(),
            blocks: vec![
                Block::Badge(Badge {
                    label: "<img src=x onerror=alert(1)>".into(),
                    tone: StatusTone::Danger,
                }),
                Block::KeyValue(KeyValue {
                    key: "nix <gen>".into(),
                    value: "a & b > c \"quoted\" 'single'".into(),
                    tone: Some(StatusTone::Ok),
                }),
                Block::Table(Table {
                    caption: "Repos <here>".into(),
                    columns: vec!["name & path".into(), "status".into()],
                    rows: vec![Row {
                        cells: vec![
                            Cell::plain("<script>top</script>"),
                            Cell::toned("dirty", StatusTone::Warn),
                        ],
                    }],
                }),
                Block::Paragraph("<script>bottom</script>".into()),
            ],
        }],
    }
}

#[test]
fn render_html_escapes_every_untrusted_value() {
    let html = render_html(&evil_view());
    assert!(html.contains("<!DOCTYPE html>"), "complete HTML document");
    assert!(!html.contains("<script>alert(1)</script>"));
    assert!(!html.contains("<script>top</script>"));
    assert!(!html.contains("<script>bottom</script>"));
    assert!(!html.contains("<img src=x onerror=alert(1)>"));
    assert!(!html.contains("<b>bold</b>"));
    assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
    assert!(html.contains("&lt;img src=x onerror=alert(1)&gt;"));
    assert!(html.contains("&quot;quoted&quot;"), "double quotes escaped");
    assert!(html.contains("&#39;single&#39;"), "single quotes escaped");
    assert!(
        html.contains("a &amp; b &gt; c"),
        "ampersands and > escaped"
    );
    assert!(html.contains("&lt;b&gt;bold&lt;/b&gt;"));
}

#[test]
fn render_html_shows_structure_badges_and_values() {
    let view = View {
        title: "Tsui Fleet".into(),
        sections: vec![Section {
            id: "summary".into(),
            title: "Summary".into(),
            blocks: vec![
                Block::Badge(Badge {
                    label: "2 online".into(),
                    tone: StatusTone::Ok,
                }),
                Block::Table(Table {
                    caption: "Repos".into(),
                    columns: vec!["name".into(), "dirty".into()],
                    rows: vec![Row {
                        cells: vec![Cell::plain("tsui"), Cell::toned("dirty", StatusTone::Warn)],
                    }],
                }),
            ],
        }],
    };
    let html = render_html(&view);
    assert!(html.contains("Tsui Fleet"));
    assert!(html.contains("Summary"));
    assert!(html.contains("2 online"));
    assert!(html.contains("class=\"badge ok\""));
    assert!(html.contains("class=\"badge warn\""));
    assert!(html.contains("<table>"));
    assert!(html.contains("tsui"));
    assert!(html.contains("/events"), "page wires the SSE refresh");
}

async fn raw_request(addr: std::net::SocketAddr, request: &str) -> String {
    let mut stream = TcpStream::connect(addr).await.expect("connect");
    stream
        .write_all(request.as_bytes())
        .await
        .expect("write request");
    let mut response = String::new();
    tokio::time::timeout(Duration::from_secs(5), stream.read_to_string(&mut response))
        .await
        .expect("response in time")
        .expect("read response");
    response
}

fn test_state() -> (Arc<RwLock<FleetStore>>, tokio::sync::broadcast::Sender<()>) {
    let store = Arc::new(RwLock::new(FleetStore::new()));
    let (tx, _rx) = tokio::sync::broadcast::channel(32);
    (store, tx)
}

#[tokio::test(flavor = "multi_thread")]
async fn http_server_serves_root_json_healthz_and_404() {
    let (store, tx) = test_state();
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local addr");
    let state = ConsoleState::new(Arc::clone(&store), tx.clone());
    let server = tokio::spawn(serve(listener, state));

    // `/` renders the stored view (a node with a repo table).
    store.write().await.apply_topology_snapshot(
        &[tsui_core::fleet::NodeRef {
            node_id: "edger".into(),
            links: vec!["stable".into()],
        }],
        100,
    );
    let repo_payload = {
        use moco_repo::schema::RepoStatus;
        moco_repo::wire::encode(&moco_repo::wire::StatusReply {
            repos: vec![RepoStatus {
                name: "tsui".into(),
                path: "/work/tsui".into(),
                branch: "main".into(),
                head_sha: "abc1234".into(),
                head_subject: "work".into(),
                head_ts: 1,
                dirty: false,
                ahead: 0,
                behind: 0,
                auto_sync: false,
                last_error: None,
            }],
        })
        .expect("encode repo")
    };
    store
        .write()
        .await
        .apply_fleet_event("fleet.edger.repo", &repo_payload, 100, true);
    let root = raw_request(
        addr,
        "GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert!(root.starts_with("HTTP/1.1 200"), "root status: {root}");
    assert!(
        root.contains("content-type: text/html; charset=utf-8")
            || root.contains("Content-Type: text/html; charset=utf-8")
    );
    assert!(root.contains("<table>"), "root body renders the view");
    assert!(root.contains("edger"), "stored node visible");

    // `/healthz`.
    let health = raw_request(
        addr,
        "GET /healthz HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert!(health.starts_with("HTTP/1.1 200"));
    assert!(health.ends_with("ok"));
    assert!(health.to_lowercase().contains("text/plain"));

    // `/api/fleet.json`.
    let json = raw_request(
        addr,
        "GET /api/fleet.json HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert!(json.starts_with("HTTP/1.1 200"));
    assert!(json.to_lowercase().contains("application/json"));
    let body = json.split("\r\n\r\n").nth(1).expect("json body");
    let parsed: serde_json::Value = serde_json::from_str(body).expect("valid JSON");
    assert_eq!(parsed["nodes"][0]["node_id"], "edger");
    assert_eq!(parsed["nodes"][0]["online"], true);

    // Unknown path → 404.
    let missing = raw_request(
        addr,
        "GET /nope HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert!(
        missing.starts_with("HTTP/1.1 404"),
        "unknown path 404: {missing}"
    );

    // Non-GET requests are refused with 405, even for a valid path.
    let post = raw_request(
        addr,
        "POST / HTTP/1.1\r\nHost: localhost\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert!(
        post.starts_with("HTTP/1.1 405"),
        "non-GET must be 405: {post}"
    );

    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn events_route_streams_sse_headers_and_refreshes_on_update() {
    let (store, tx) = test_state();
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local addr");
    let state = ConsoleState::new(Arc::clone(&store), tx.clone());
    let server = tokio::spawn(serve(listener, state));

    let mut stream = TcpStream::connect(addr).await.expect("connect");
    stream
        .write_all(b"GET /events HTTP/1.1\r\nHost: localhost\r\n\r\n")
        .await
        .expect("write");
    let mut buf = vec![0u8; 4096];
    let n = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut buf))
        .await
        .expect("headers in time")
        .expect("read");
    let head = String::from_utf8_lossy(&buf[..n]);
    assert!(head.starts_with("HTTP/1.1 200"));
    assert!(head.to_lowercase().contains("text/event-stream"));

    // Trigger an update; the stream must carry a refresh event.
    tx.send(()).expect("notify");
    let mut seen = String::from_utf8_lossy(&buf[..n]).into_owned();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while !seen.contains("event: refresh") {
        assert!(
            tokio::time::Instant::now() < deadline,
            "no refresh event: {seen}"
        );
        let n = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut buf))
            .await
            .expect("read in time")
            .expect("read");
        if n == 0 {
            break;
        }
        seen.push_str(&String::from_utf8_lossy(&buf[..n]));
    }
    assert!(seen.contains("event: refresh"), "SSE refresh: {seen}");

    server.abort();
}

#[test]
fn render_html_escapes_action_attributes_and_includes_job_drawer() {
    use tsui_core::ui::{ActionField, ActionKind, ActionSpec};

    let view = View {
        title: "Tsui Fleet".into(),
        sections: vec![Section {
            id: "node-evil".into(),
            title: "evil".into(),
            blocks: vec![Block::Actions {
                title: "Repo \"<script>x</script>\"".into(),
                actions: vec![ActionSpec {
                    id: "act-\"bad\"".into(),
                    label: "Sync <img src=x onerror=alert(1)>".into(),
                    action: "sync\" onclick=\"alert(1)".into(),
                    kind: ActionKind::Trigger,
                    tone: StatusTone::Warn,
                    fields: vec![
                        ActionField::hidden("node", "edger\"<script>"),
                        ActionField::text("target_sha", "SHA <tag>", "sha \"placeholder\"", false),
                        ActionField::select(
                            "scope",
                            "Scope",
                            vec![("both\"x".into(), "Both <all>".into())],
                            "both\"x",
                        ),
                    ],
                    opens_drawer: true,
                }],
            }],
        }],
    };

    let html = render_html(&view);
    assert!(
        !html.contains("<script>x</script>"),
        "action group title escaped"
    );
    assert!(
        !html.contains("<img src=x onerror=alert(1)>"),
        "action label escaped"
    );
    assert!(
        !html.contains("onclick=\"alert(1)"),
        "action attribute escaped"
    );
    assert!(
        html.contains("&quot;placeholder&quot;"),
        "placeholder quotes escaped"
    );
    assert!(html.contains("&lt;all&gt;"), "select option label escaped");
    assert!(
        html.contains("id=\"job-drawer\""),
        "Job Log Drawer container present"
    );
    assert!(
        html.contains("/api/jobs/"),
        "JS wires job log streaming endpoint"
    );
    assert!(
        html.contains("/kill"),
        "Job Log Drawer wires Cancel /kill endpoint"
    );
}

#[derive(Default)]
struct MockState {
    calls: Vec<String>,
    tail_calls: usize,
    killed: Vec<(String, String)>,
}

struct MockActionHandler {
    state: Arc<std::sync::Mutex<MockState>>,
}

impl MockActionHandler {
    fn new() -> (Self, Arc<std::sync::Mutex<MockState>>) {
        let state = Arc::new(std::sync::Mutex::new(MockState::default()));
        (
            Self {
                state: Arc::clone(&state),
            },
            state,
        )
    }
}

impl tsui_web::ActionHandler for MockActionHandler {
    fn fetch(
        &self,
        req: tsui_web::FetchActionRequest,
    ) -> tsui_web::BoxFuture<'_, Result<tsui_web::FetchActionReply, tsui_web::ActionError>> {
        self.state
            .lock()
            .unwrap()
            .calls
            .push(format!("fetch:{}:{:?}", req.node, req.name));
        Box::pin(async {
            Ok(tsui_web::FetchActionReply {
                repos: serde_json::json!([]),
            })
        })
    }

    fn sync(
        &self,
        req: tsui_web::SyncActionRequest,
    ) -> tsui_web::BoxFuture<'_, Result<tsui_web::JobStarted, tsui_web::ActionError>> {
        self.state.lock().unwrap().calls.push(format!(
            "sync:{}:{}:{:?}",
            req.node, req.name, req.target_sha
        ));
        Box::pin(async {
            Ok(tsui_web::JobStarted {
                job_id: "job-sync-1".into(),
            })
        })
    }

    fn set_auto_sync(
        &self,
        req: tsui_web::AutoSyncRequest,
    ) -> tsui_web::BoxFuture<'_, Result<tsui_web::AutoSyncReply, tsui_web::ActionError>> {
        self.state.lock().unwrap().calls.push(format!(
            "auto-sync:{}:{}:{}",
            req.node, req.name, req.enabled
        ));
        Box::pin(async move {
            Ok(tsui_web::AutoSyncReply {
                repo: serde_json::json!({ "name": req.name, "auto_sync": req.enabled }),
            })
        })
    }

    fn nix_update(
        &self,
        req: tsui_web::NixUpdateRequest,
    ) -> tsui_web::BoxFuture<'_, Result<tsui_web::JobStarted, tsui_web::ActionError>> {
        self.state.lock().unwrap().calls.push(format!(
            "nix-update:{}:{:?}:{}:{:?}:{:?}",
            req.node, req.scope, req.dry_build_only, req.target_sha, req.rollback_timeout_secs
        ));
        Box::pin(async {
            Ok(tsui_web::JobStarted {
                job_id: "job-nix-1".into(),
            })
        })
    }

    fn set_auto_update(
        &self,
        req: tsui_web::AutoUpdateRequest,
    ) -> tsui_web::BoxFuture<'_, Result<tsui_web::AutoUpdateReply, tsui_web::ActionError>> {
        self.state
            .lock()
            .unwrap()
            .calls
            .push(format!("auto-update:{}:{}", req.node, req.enabled));
        Box::pin(async move {
            Ok(tsui_web::AutoUpdateReply {
                nix: serde_json::json!({ "auto_update": req.enabled }),
            })
        })
    }

    fn confirm(
        &self,
        req: tsui_web::ConfirmRequest,
    ) -> tsui_web::BoxFuture<'_, Result<tsui_web::ConfirmReply, tsui_web::ActionError>> {
        self.state
            .lock()
            .unwrap()
            .calls
            .push(format!("confirm:{}:{}", req.node, req.token));
        Box::pin(async {
            Ok(tsui_web::ConfirmReply {
                nix: serde_json::json!({ "pending_rollback": null }),
            })
        })
    }

    fn incus_snapshot(
        &self,
        req: tsui_web::IncusSnapshotRequest,
    ) -> tsui_web::BoxFuture<'_, Result<tsui_web::JobStarted, tsui_web::ActionError>> {
        self.state.lock().unwrap().calls.push(format!(
            "incus-snapshot:{}:{}:{}",
            req.node, req.name, req.label
        ));
        Box::pin(async {
            Ok(tsui_web::JobStarted {
                job_id: "job-snap-1".into(),
            })
        })
    }

    fn incus_restore(
        &self,
        req: tsui_web::IncusRestoreRequest,
    ) -> tsui_web::BoxFuture<'_, Result<tsui_web::JobStarted, tsui_web::ActionError>> {
        self.state.lock().unwrap().calls.push(format!(
            "incus-restore:{}:{}:{}",
            req.node, req.name, req.snapshot
        ));
        Box::pin(async {
            Ok(tsui_web::JobStarted {
                job_id: "job-rest-1".into(),
            })
        })
    }

    fn incus_update(
        &self,
        req: tsui_web::IncusUpdateRequest,
    ) -> tsui_web::BoxFuture<'_, Result<tsui_web::JobStarted, tsui_web::ActionError>> {
        self.state.lock().unwrap().calls.push(format!(
            "incus-update:{}:{}:{:?}",
            req.node, req.name, req.target_sha
        ));
        Box::pin(async {
            Ok(tsui_web::JobStarted {
                job_id: "job-upd-1".into(),
            })
        })
    }

    fn list_jobs(
        &self,
        node: String,
    ) -> tsui_web::BoxFuture<'_, Result<tsui_web::JobListReply, tsui_web::ActionError>> {
        self.state
            .lock()
            .unwrap()
            .calls
            .push(format!("list-jobs:{node}"));
        Box::pin(async {
            Ok(tsui_web::JobListReply {
                jobs: vec![tsui_web::JobListItem {
                    id: "job-1".into(),
                    name: "sync".into(),
                    status: "Running".into(),
                    terminal: false,
                    argv: vec!["git".into(), "pull".into()],
                    cwd: "/work/tsui".into(),
                }],
            })
        })
    }

    fn tail_job(
        &self,
        _node: String,
        _job_id: String,
        offset: u64,
    ) -> tsui_web::BoxFuture<'_, Result<tsui_web::JobLogChunk, tsui_web::ActionError>> {
        let mut st = self.state.lock().unwrap();
        st.tail_calls += 1;
        let chunk = if offset == 0 {
            tsui_web::JobLogChunk {
                text: "line 1\n".into(),
                next_offset: 7,
                skipped: 0,
                status: "Running".into(),
                terminal: false,
                exit_code: None,
            }
        } else {
            tsui_web::JobLogChunk {
                text: "line 2\n".into(),
                next_offset: 14,
                skipped: 0,
                status: "Done".into(),
                terminal: true,
                exit_code: Some(0),
            }
        };
        Box::pin(async move { Ok(chunk) })
    }

    fn kill_job(
        &self,
        node: String,
        job_id: String,
    ) -> tsui_web::BoxFuture<'_, Result<tsui_web::JobKilled, tsui_web::ActionError>> {
        self.state
            .lock()
            .unwrap()
            .killed
            .push((node, job_id.clone()));
        Box::pin(async move { Ok(tsui_web::JobKilled { id: job_id }) })
    }
}

async fn post_json(addr: std::net::SocketAddr, path: &str, body: &str) -> String {
    let request = format!(
        "POST {path} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    raw_request(addr, &request).await
}

fn response_body(raw: &str) -> &str {
    raw.split("\r\n\r\n").nth(1).unwrap_or("")
}

#[tokio::test(flavor = "multi_thread")]
async fn action_routes_dispatch_to_handler_and_enforce_method_json_and_body_limits() {
    let (store, tx) = test_state();
    let (mock, mock_state) = MockActionHandler::new();
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local addr");
    let state = ConsoleState::with_actions(Arc::clone(&store), tx, Arc::new(mock));
    let server = tokio::spawn(serve(listener, state));

    // Valid POST /api/actions/sync.
    let res = post_json(
        addr,
        "/api/actions/sync",
        r#"{"node":"edger","name":"tsui","target_sha":"abc1234"}"#,
    )
    .await;
    assert!(res.starts_with("HTTP/1.1 200"), "sync status: {res}");
    let json: serde_json::Value = serde_json::from_str(response_body(&res)).expect("json");
    assert_eq!(json["job_id"], "job-sync-1");

    // Valid POST /api/actions/nix-update.
    let res = post_json(
        addr,
        "/api/actions/nix-update",
        r#"{"node":"edger","scope":"system","dry_build_only":true}"#,
    )
    .await;
    assert!(res.starts_with("HTTP/1.1 200"), "nix-update status: {res}");
    let json: serde_json::Value = serde_json::from_str(response_body(&res)).expect("json");
    assert_eq!(json["job_id"], "job-nix-1");

    // Valid POST /api/actions/incus-snapshot.
    let res = post_json(
        addr,
        "/api/actions/incus-snapshot",
        r#"{"node":"edger","name":"yolo","label":"pre-upgrade"}"#,
    )
    .await;
    assert!(
        res.starts_with("HTTP/1.1 200"),
        "incus-snapshot status: {res}"
    );
    let json: serde_json::Value = serde_json::from_str(response_body(&res)).expect("json");
    assert_eq!(json["job_id"], "job-snap-1");

    // Valid POST /api/actions/auto-update.
    let res = post_json(
        addr,
        "/api/actions/auto-update",
        r#"{"node":"edger","enabled":true}"#,
    )
    .await;
    assert!(res.starts_with("HTTP/1.1 200"), "auto-update status: {res}");

    // Valid POST /api/actions/fetch, auto-sync, incus-restore, incus-update.
    for (path, body) in [
        ("/api/actions/fetch", r#"{"node":"edger","name":"tsui"}"#),
        (
            "/api/actions/auto-sync",
            r#"{"node":"edger","name":"tsui","enabled":true}"#,
        ),
        (
            "/api/actions/incus-restore",
            r#"{"node":"edger","name":"yolo","snapshot":"snap0"}"#,
        ),
        (
            "/api/actions/incus-update",
            r#"{"node":"edger","name":"yolo"}"#,
        ),
    ] {
        let res = post_json(addr, path, body).await;
        assert!(res.starts_with("HTTP/1.1 200"), "{path} status: {res}");
    }

    // Invalid JSON -> 400.
    let bad_json = post_json(addr, "/api/actions/sync", "{not-json").await;
    assert!(
        bad_json.starts_with("HTTP/1.1 400"),
        "invalid json must be 400: {bad_json}"
    );

    // Missing required field -> 400.
    let missing_field = post_json(
        addr,
        "/api/actions/incus-snapshot",
        r#"{"node":"edger","name":"yolo"}"#,
    )
    .await;
    assert!(
        missing_field.starts_with("HTTP/1.1 400"),
        "missing label must be 400: {missing_field}"
    );

    // Missing required `dry_build_only` on nix-update -> 400 (must never silently default to live switch).
    let missing_dry_build = post_json(
        addr,
        "/api/actions/nix-update",
        r#"{"node":"edger","scope":"system"}"#,
    )
    .await;
    assert!(
        missing_dry_build.starts_with("HTTP/1.1 400"),
        "missing dry_build_only must be 400: {missing_dry_build}"
    );

    // Invalid offset query param -> 400.
    let bad_offset = raw_request(
        addr,
        "GET /api/jobs/edger/job-1/logs?offset HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert!(
        bad_offset.starts_with("HTTP/1.1 400"),
        "bare offset query must be 400: {bad_offset}"
    );

    // Oversized body (> 64 KiB) -> 413.
    let huge_len = tsui_web::MAX_BODY_BYTES + 1;
    let huge_req = format!(
        "POST /api/actions/sync HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {huge_len}\r\nConnection: close\r\n\r\n"
    );
    let too_large = raw_request(addr, &huge_req).await;
    assert!(
        too_large.starts_with("HTTP/1.1 413"),
        "oversized body must be 413: {too_large}"
    );

    // Wrong HTTP method -> 405.
    let wrong_get = raw_request(
        addr,
        "GET /api/actions/sync HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert!(
        wrong_get.starts_with("HTTP/1.1 405"),
        "GET on POST action must be 405: {wrong_get}"
    );
    let wrong_post_jobs = post_json(addr, "/api/jobs/edger", "{}").await;
    assert!(
        wrong_post_jobs.starts_with("HTTP/1.1 405"),
        "POST on GET jobs list must be 405: {wrong_post_jobs}"
    );

    let calls = mock_state.lock().unwrap().calls.clone();
    assert!(calls.iter().any(|c| c.starts_with("sync:edger:tsui:")));
    assert!(
        calls
            .iter()
            .any(|c| c.starts_with("nix-update:edger:System:true:"))
    );
    assert!(calls.contains(&"incus-snapshot:edger:yolo:pre-upgrade".to_string()));
    assert!(calls.contains(&"auto-update:edger:true".to_string()));

    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn job_routes_list_tail_stream_sse_and_kill() {
    let (store, tx) = test_state();
    let (mock, mock_state) = MockActionHandler::new();
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local addr");
    let state = ConsoleState::with_actions(Arc::clone(&store), tx, Arc::new(mock));
    let server = tokio::spawn(serve(listener, state));

    // GET /api/jobs/<node>.
    let list_res = raw_request(
        addr,
        "GET /api/jobs/edger HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert!(list_res.starts_with("HTTP/1.1 200"), "list: {list_res}");
    let list_json: serde_json::Value =
        serde_json::from_str(response_body(&list_res)).expect("list json");
    assert_eq!(list_json["jobs"][0]["id"], "job-1");

    // GET /api/jobs/<node>/<job_id>/logs?offset=0.
    let logs_res = raw_request(
        addr,
        "GET /api/jobs/edger/job-1/logs?offset=0 HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert!(logs_res.starts_with("HTTP/1.1 200"), "logs: {logs_res}");
    let logs_json: serde_json::Value =
        serde_json::from_str(response_body(&logs_res)).expect("logs json");
    assert_eq!(logs_json["text"], "line 1\n");
    assert_eq!(logs_json["next_offset"], 7);
    assert_eq!(logs_json["terminal"], false);

    // GET /api/jobs/<node>/<job_id>/stream?offset=0 streams chunks and closes on terminal.
    let stream_res = raw_request(
        addr,
        "GET /api/jobs/edger/job-1/stream?offset=0 HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert!(
        stream_res.starts_with("HTTP/1.1 200"),
        "stream status: {stream_res}"
    );
    assert!(
        stream_res.to_lowercase().contains("text/event-stream"),
        "stream content-type: {stream_res}"
    );
    assert!(
        stream_res.contains("event: log") && stream_res.contains("line 1\\n"),
        "first chunk streamed: {stream_res}"
    );
    assert!(
        stream_res.contains("line 2\\n"),
        "second chunk streamed: {stream_res}"
    );
    assert!(
        stream_res.contains("event: done"),
        "terminal done event emitted: {stream_res}"
    );

    // POST /api/jobs/<node>/<job_id>/kill.
    let kill_res = post_json(addr, "/api/jobs/edger/job-1/kill", "{}").await;
    assert!(kill_res.starts_with("HTTP/1.1 200"), "kill: {kill_res}");
    let kill_json: serde_json::Value =
        serde_json::from_str(response_body(&kill_res)).expect("kill json");
    assert_eq!(kill_json["id"], "job-1");
    assert_eq!(
        mock_state.lock().unwrap().killed,
        vec![("edger".to_string(), "job-1".to_string())]
    );

    server.abort();
}

#[test]
fn render_html_renders_pending_rollback_banner_and_confirm_form_xss_safe() {
    // implements: cfbe65370ed2d90c29bdafb85751b042af46cb7e2b25938b0cbbf88a3e46a56a@cfbe65370ed2d90c29bdafb85751b042af46cb7e2b25938b0cbbf88a3e46a56a
    // task: a853e5055f4a4e47940074b0104796117be9f2aa03ebfdddd3d84913b997eab3@a853e5055f4a4e47940074b0104796117be9f2aa03ebfdddd3d84913b997eab3
    use tsui_core::ui::{ActionField, ActionKind, ActionSpec};

    let view = View {
        title: "Tsui Fleet".into(),
        sections: vec![Section {
            id: "node-edger".into(),
            title: "edger".into(),
            blocks: vec![
                Block::KeyValue(KeyValue {
                    key: "rollback timer".into(),
                    value: "<script>timer</script>".into(),
                    tone: Some(StatusTone::Warn),
                }),
                Block::KeyValue(KeyValue {
                    key: "previous system".into(),
                    value: "/nix/store/<img src=x onerror=alert(1)>".into(),
                    tone: None,
                }),
                Block::Actions {
                    title: "Pending rollback".into(),
                    actions: vec![ActionSpec {
                        id: "nix-confirm-edger".into(),
                        label: "Confirm Update".into(),
                        action: "confirm".into(),
                        kind: ActionKind::Trigger,
                        tone: StatusTone::Warn,
                        fields: vec![
                            ActionField::hidden("node", "edger"),
                            ActionField::text("token", "Confirmation token", "enter token", true),
                        ],
                        opens_drawer: false,
                    }],
                },
            ],
        }],
    };
    let html = render_html(&view);
    assert!(
        !html.contains("<script>timer</script>"),
        "timer XSS escaped"
    );
    assert!(
        !html.contains("<img src=x onerror=alert(1)>"),
        "prev system XSS escaped"
    );
    assert!(html.contains("rollback timer"), "banner key rendered");
    assert!(
        html.contains("data-action=\"confirm\""),
        "confirm form rendered"
    );
    assert!(
        html.contains("Confirm Update"),
        "Confirm Update button rendered"
    );
    assert!(html.contains("name=\"token\""), "token input rendered");
    assert!(html.contains("required"), "token input required");
}

#[tokio::test(flavor = "multi_thread")]
async fn confirm_action_and_rollback_timeout_secs_dispatch_to_handler() {
    // implements: cfbe65370ed2d90c29bdafb85751b042af46cb7e2b25938b0cbbf88a3e46a56a@cfbe65370ed2d90c29bdafb85751b042af46cb7e2b25938b0cbbf88a3e46a56a
    // task: a853e5055f4a4e47940074b0104796117be9f2aa03ebfdddd3d84913b997eab3@a853e5055f4a4e47940074b0104796117be9f2aa03ebfdddd3d84913b997eab3
    let (store, tx) = test_state();
    let (mock, mock_state) = MockActionHandler::new();
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local addr");
    let state = ConsoleState::with_actions(Arc::clone(&store), tx, Arc::new(mock));
    let server = tokio::spawn(serve(listener, state));

    // POST /api/actions/confirm with a token.
    let res = post_json(
        addr,
        "/api/actions/confirm",
        r#"{"node":"edger","token":"secret-token"}"#,
    )
    .await;
    assert!(res.starts_with("HTTP/1.1 200"), "confirm status: {res}");
    let json: serde_json::Value = serde_json::from_str(response_body(&res)).expect("json");
    assert_eq!(json["ok"], true);
    assert!(
        !response_body(&res).contains("secret-token"),
        "token must never be echoed in the reply: {}",
        response_body(&res)
    );

    // Missing token -> 400.
    let missing = post_json(addr, "/api/actions/confirm", r#"{"node":"edger"}"#).await;
    assert!(
        missing.starts_with("HTTP/1.1 400"),
        "missing token must be 400: {missing}"
    );

    // Oversized confirm body -> 413.
    let huge_len = tsui_web::MAX_BODY_BYTES + 1;
    let huge_req = format!(
        "POST /api/actions/confirm HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {huge_len}\r\nConnection: close\r\n\r\n"
    );
    let too_large = raw_request(addr, &huge_req).await;
    assert!(
        too_large.starts_with("HTTP/1.1 413"),
        "oversized confirm body must be 413: {too_large}"
    );

    // POST /api/actions/nix-update with rollback_timeout_secs.
    let res = post_json(
        addr,
        "/api/actions/nix-update",
        r#"{"node":"edger","scope":"system","dry_build_only":false,"rollback_timeout_secs":120}"#,
    )
    .await;
    assert!(res.starts_with("HTTP/1.1 200"), "nix-update status: {res}");

    let calls = mock_state.lock().unwrap().calls.clone();
    assert!(
        calls.contains(&"confirm:edger:secret-token".to_string()),
        "confirm handler received node+token: {calls:?}"
    );
    assert!(
        calls
            .iter()
            .any(|c| c.contains("nix-update:edger:System:false:None:Some(120)")),
        "nix-update handler received rollback_timeout_secs: {calls:?}"
    );

    server.abort();
}
