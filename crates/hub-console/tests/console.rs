#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Real end-to-end test: spin up an in-process `hub::ServedHub` + `HubListener`,
//! publish retained fleet snapshots before the console subscribes, run
//! `hub-console`'s subscriber + HTTP server, and assert the rendered fleet.
//!
//! implements: 37ef18047916b2072666d2d3fd6265987957ef748049a99ba17e022ab3a85e8f@37ef18047916b2072666d2d3fd6265987957ef748049a99ba17e022ab3a85e8f
//! task: 864cdeebb1e3523efb4b0016c5ada14b8a6f95ab29cb3b70ffb61c25e63b66f4@864cdeebb1e3523efb4b0016c5ada14b8a6f95ab29cb3b70ffb61c25e63b66f4

use std::sync::Arc;
use std::time::{Duration, Instant};

use hub::{HubListener, ServedHub};
use hub_protocol::service::ConsumerApiClient;
use hub_protocol::HubEvent;
use moco_incus::schema::{ContainerGenInfo, ContainerKind, ContainerState, ContainerStatus};
use moco_incus::wire::StatusReply as IncusReply;
use moco_nix::schema::{GenInfo, NixStatus, Platform};
use moco_repo::schema::RepoStatus;
use moco_repo::wire::StatusReply as RepoReply;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tsui_core::fleet::{FleetStore, NodeRef, TopologyChange};
use tsui_web::ConsoleState;

fn repo(name: &str, dirty: bool) -> RepoStatus {
    RepoStatus {
        name: name.to_string(),
        path: format!("/work/{name}"),
        branch: "main".to_string(),
        head_sha: "abc1234".to_string(),
        head_subject: format!("{name} work"),
        head_ts: 1_700_000_000,
        dirty,
        ahead: 0,
        behind: 0,
        auto_sync: false,
        last_error: None,
    }
}

fn nix(generation: u64) -> NixStatus {
    NixStatus {
        platform: Platform::NixOS,
        system: Some(GenInfo {
            generation,
            label: format!("nixos-system-{generation}"),
            store_path: format!("/nix/store/0000-nixos-system-{generation}"),
            activated_at: Some(1_700_000_000),
            rev: Some("deadbeef".to_string()),
        }),
        home_manager: None,
        auto_update: false,
        active_job_id: None,
    }
}

fn container(name: &str, self_node_id: Option<&str>) -> ContainerStatus {
    ContainerStatus {
        name: name.to_string(),
        state: ContainerState::Running,
        ips: vec!["10.0.10.20".to_string()],
        kind: ContainerKind::NixOS,
        self_node_id: self_node_id.map(str::to_string),
        nixos_gen: Some(ContainerGenInfo {
            generation: 36,
            label: "nixos-system-yolo-lxc".to_string(),
            store_path: "/nix/store/yolo-nixos-system".to_string(),
            activated_at: Some(1_700_000_000),
            rev: Some("a349d4b".to_string()),
        }),
        snapshots: vec![],
    }
}

async fn consumer(addr: &str) -> ConsumerApiClient {
    let socket = TcpStream::connect(addr).await.expect("connect");
    vox::initiator_on(vox::transport::tcp::StreamLink::tcp(socket))
        .establish_connection()
        .await
        .expect("establish")
        .open_lane()
        .await
        .expect("open lane")
}

async fn eventually<F, Fut>(mut check: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if check().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("condition never held before deadline");
}

async fn get(addr: std::net::SocketAddr, path: &str) -> String {
    let mut stream = TcpStream::connect(addr).await.expect("connect console");
    let request = format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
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

#[tokio::test(flavor = "multi_thread")]
async fn console_renders_fleet_from_in_process_hub() {
    // ── the hub binds a real port and serves an in-process ServedHub ──────────
    let listener = HubListener::bind("127.0.0.1:0").await.expect("bind hub");
    let hub_addr = listener.local_addr().to_string();
    let _serving = tokio::spawn(listener.serve(ServedHub::new()));

    // ── a publisher client connects to the hub ────────────────────────────────
    let publisher = consumer(&hub_addr).await;

    // Publish retained fleet snapshots before the console starts, so the
    // console receives them on subscribe as replays.
    publisher
        .publish(HubEvent::retained(
            "fleet.edger.repo",
            moco_repo::wire::encode(&RepoReply {
                repos: vec![repo("tsui", true)],
            })
            .unwrap(),
        ))
        .await
        .expect("publish edger repo");
    publisher
        .publish(HubEvent::retained(
            "fleet.edger.nix",
            moco_nix::wire::encode(&nix(36)).unwrap(),
        ))
        .await
        .expect("publish edger nix");
    publisher
        .publish(HubEvent::retained(
            "fleet.edger.incus",
            moco_incus::wire::encode(&IncusReply {
                containers: vec![
                    container("yolo", Some("edger-yolo")),
                    container("proxy", None),
                ],
            })
            .unwrap(),
        ))
        .await
        .expect("publish edger incus");
    publisher
        .publish(HubEvent::retained(
            "fleet.edger-yolo.repo",
            moco_repo::wire::encode(&RepoReply {
                repos: vec![repo("yolo", false)],
            })
            .unwrap(),
        ))
        .await
        .expect("publish edger-yolo repo");
    publisher
        .publish(HubEvent::retained(
            "fleet.sora.nix",
            moco_nix::wire::encode(&nix(3)).unwrap(),
        ))
        .await
        .expect("publish sora nix");

    // ── start hub-console's subscriber + HTTP server ──────────────────────────
    let store = Arc::new(tokio::sync::RwLock::new(FleetStore::new()));
    let (updates, _rx) = tokio::sync::broadcast::channel(64);
    let state = ConsoleState {
        store: Arc::clone(&store),
        updates: updates.clone(),
    };
    let console_listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind console");
    let console_addr = console_listener.local_addr().expect("console addr");
    let _console_server = tokio::spawn(tsui_web::serve(console_listener, state));

    let subscriber = tokio::spawn(hub_console::run_subscriber(
        hub_addr.clone(),
        None,
        Arc::clone(&store),
        updates.clone(),
    ));

    // Wait for the console subscriber to replay every retained fleet snapshot.
    eventually(|| {
        let store = Arc::clone(&store);
        async move {
            let s = store.read().await;
            let overview = s.overview();
            let has = |id: &str| overview.nodes.iter().any(|n| n.node_id == id);
            has("edger") && has("edger-yolo") && has("sora")
                && s.node_state("edger").is_some_and(|n| n.cells.contains_key(&tsui_core::fleet::CellKind::Nix))
        }
    })
    .await;

    // Seed topology: edger + edger-yolo online, sora disconnected (offline but
    // with its last-seen snapshot retained).
    {
        let mut s = store.write().await;
        s.apply_topology_snapshot(
            &[
                NodeRef {
                    node_id: "edger".into(),
                    links: vec!["stable".into()],
                },
                NodeRef {
                    node_id: "edger-yolo".into(),
                    links: vec!["stable".into()],
                },
                NodeRef {
                    node_id: "sora".into(),
                    links: vec!["stable".into()],
                },
            ],
            100,
        );
        s.apply_topology_event(&TopologyChange::NodeDisconnected("sora".into()));
    }

    // ── GET /api/fleet.json shows the correlated fleet ────────────────────────
    let json_text = get(console_addr, "/api/fleet.json").await;
    assert!(json_text.starts_with("HTTP/1.1 200"), "{json_text}");
    let body = json_text.split("\r\n\r\n").nth(1).expect("json body");
    let parsed: serde_json::Value = serde_json::from_str(body).expect("valid json");
    let nodes = parsed["nodes"].as_array().expect("nodes array");
    let ids: Vec<&str> = nodes
        .iter()
        .map(|n| n["node_id"].as_str().unwrap_or_default())
        .collect();
    assert!(ids.contains(&"edger"), "edger present: {ids:?}");
    assert!(ids.contains(&"sora"), "offline sora present: {ids:?}");
    assert!(
        !ids.contains(&"edger-yolo"),
        "container node nested, not duplicated: {ids:?}"
    );
    let edger = nodes
        .iter()
        .find(|n| n["node_id"] == "edger")
        .expect("edger node");
    assert_eq!(edger["online"], true);
    assert_eq!(edger["repos"][0]["name"], "tsui");
    assert_eq!(edger["nix"]["system"]["generation"], 36);
    let incus = edger["incus"].as_array().expect("edger incus");
    let yolo = incus
        .iter()
        .find(|c| c["name"] == "yolo")
        .expect("yolo entry");
    assert_eq!(yolo["nested"]["node_id"], "edger-yolo");
    assert_eq!(yolo["nested"]["repos"][0]["name"], "yolo");
    let proxy = incus
        .iter()
        .find(|c| c["name"] == "proxy")
        .expect("proxy entry");
    assert!(proxy["nested"].is_null(), "service container has no nested node");
    let sora = nodes
        .iter()
        .find(|n| n["node_id"] == "sora")
        .expect("sora node");
    assert_eq!(sora["online"], false);
    assert!(sora["last_seen_unix_ms"].as_u64().is_some());
    assert_eq!(sora["nix"]["system"]["generation"], 3);

    // ── GET / renders the HTML overview ───────────────────────────────────────
    let html = get(console_addr, "/").await;
    assert!(html.starts_with("HTTP/1.1 200"));
    assert!(html.contains("text/html"));
    assert!(html.contains("edger"), "host rendered");
    assert!(html.contains("sora"), "offline node rendered");
    assert!(html.contains("yolo"), "nested container rendered");
    assert!(html.contains("proxy"), "service container rendered");
    assert!(html.contains("tsui"), "repo rendered");

    subscriber.abort();
}
