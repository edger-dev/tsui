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
    let state = ConsoleState {
        store: Arc::clone(&store),
        updates: tx.clone(),
    };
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
    let state = ConsoleState {
        store: Arc::clone(&store),
        updates: tx.clone(),
    };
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
