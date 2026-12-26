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
use hub_protocol::HubEvent;
use hub_protocol::service::ConsumerApiClient;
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
        pending_rollback: None,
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
    let state = ConsoleState::new(Arc::clone(&store), updates.clone());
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

    // Wait for the console subscriber to replay the retained fleet snapshots
    // (sora is published last, so its arrival means all replays landed before
    // the topology seed below overwrites presence).
    eventually(|| {
        let store = Arc::clone(&store);
        async move { store.read().await.node_state("sora").is_some() }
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
    assert!(
        proxy["nested"].is_null(),
        "service container has no nested node"
    );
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

struct TestTempDir(std::path::PathBuf);

impl TestTempDir {
    fn new(prefix: &str) -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "tsui-console-test-{prefix}-{}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TestTempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn run_git(cwd: &std::path::Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .current_dir(cwd)
        .args(args)
        .env("GIT_AUTHOR_NAME", "Test User")
        .env("GIT_AUTHOR_EMAIL", "test@example.com")
        .env("GIT_COMMITTER_NAME", "Test User")
        .env("GIT_COMMITTER_EMAIL", "test@example.com")
        .output()
        .expect("spawn git");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

async fn post_json(addr: std::net::SocketAddr, path: &str, body: &str) -> String {
    let mut stream = TcpStream::connect(addr).await.expect("connect console");
    let request = format!(
        "POST {path} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream
        .write_all(request.as_bytes())
        .await
        .expect("write post request");
    let mut response = String::new();
    tokio::time::timeout(
        Duration::from_secs(10),
        stream.read_to_string(&mut response),
    )
    .await
    .expect("post response in time")
    .expect("read post response");
    response
}

fn json_body(raw: &str) -> serde_json::Value {
    let body = raw.split("\r\n\r\n").nth(1).expect("http body");
    serde_json::from_str(body).unwrap_or_else(|e| panic!("invalid json ({e}): {raw}"))
}

#[tokio::test(flavor = "multi_thread")]
async fn console_executes_actions_and_streams_job_logs_end_to_end() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    use hub_protocol::{LinkLabel, NodeId};
    use moco_hub::{
        FleetStatusPublisher, JobConnector, NixConnector, RepoConnector, SharedConnector,
        status_trigger_channel,
    };
    use moco_job::JobRegistry;
    use moco_nix::{NixCommands, NixConfig, NixEngine};
    use moco_repo::{RepoConfig, RepoEngine};
    use node::{Connectors, HubEndpoint, NodeConfig};

    let tmp = TestTempDir::new("e2e-actions");

    // 1. Bare git remote + local repo on main, plus a peer that pushes a commit.
    let bare = tmp.path().join("remote.git");
    let local = tmp.path().join("moco");
    std::fs::create_dir(&bare).expect("mkdir bare");
    run_git(&bare, &["init", "--bare", "--initial-branch=main"]);
    run_git(
        tmp.path(),
        &[
            "clone",
            bare.to_str().expect("utf8"),
            local.to_str().expect("utf8"),
        ],
    );
    run_git(&local, &["checkout", "-B", "main"]);
    std::fs::write(local.join("README.md"), "v1\n").expect("write readme");
    run_git(&local, &["add", "README.md"]);
    run_git(&local, &["commit", "-m", "initial commit"]);
    run_git(&local, &["push", "-u", "origin", "main"]);

    let peer = tmp.path().join("peer");
    run_git(
        tmp.path(),
        &[
            "clone",
            bare.to_str().expect("utf8"),
            peer.to_str().expect("utf8"),
        ],
    );
    std::fs::write(peer.join("slice3.txt"), "synced\n").expect("write slice3");
    run_git(&peer, &["add", "slice3.txt"]);
    run_git(&peer, &["commit", "-m", "slice 3b commit"]);
    let expected_sha = run_git(&peer, &["rev-parse", "HEAD"]);
    run_git(&peer, &["push", "origin", "main"]);

    // 2. Fake Nix build/switch scripts: switch creates a sentinel file so we
    //    prove `dry_build_only: true` never runs switch.
    let sys_profiles = tmp.path().join("nix-profiles");
    std::fs::create_dir(&sys_profiles).expect("mkdir profiles");
    let store_path =
        "/nix/store/wygfia4srpscy67q3ih1dn5n1b4gbqwl-nixos-system-test-27.05.20261209.a349d4b";
    let current_system = tmp.path().join("current-system");
    symlink(store_path, &current_system).expect("symlink current");
    symlink(store_path, sys_profiles.join("system-36-link")).expect("symlink 36");

    let fake_build = tmp.path().join("fake-nix-build.sh");
    std::fs::write(&fake_build, "#!/bin/sh\necho fake-nix-build-ok\n").expect("write build");
    std::fs::set_permissions(&fake_build, std::fs::Permissions::from_mode(0o755))
        .expect("chmod build");

    let switch_sentinel = tmp.path().join("switch-ran");
    let fake_switch = tmp.path().join("fake-nix-switch.sh");
    std::fs::write(
        &fake_switch,
        format!(
            "#!/bin/sh\ntouch '{}'\necho fake-nix-switch-ran\n",
            switch_sentinel.display()
        ),
    )
    .expect("write switch");
    std::fs::set_permissions(&fake_switch, std::fs::Permissions::from_mode(0o755))
        .expect("chmod switch");

    // 3. Real moco engines backed by an ungoverned JobRegistry.
    let jobs = Arc::new(JobRegistry::ungoverned().expect("job registry"));
    let repo_engine = Arc::new(
        RepoEngine::new(vec![RepoConfig {
            name: "moco".into(),
            path: local.to_string_lossy().into_owned(),
            branch: "main".into(),
            auto_sync: false,
        }])
        .with_jobs(Arc::clone(&jobs)),
    );
    let nix_engine = Arc::new(
        NixEngine::new(NixConfig {
            platform: Platform::NixOS,
            current_system: Some(current_system),
            system_profiles_dir: Some(sys_profiles),
            home_manager_profile: None,
            auto_update: false,
            flake_repo: None,
            commands: Some(NixCommands {
                system_build: vec![fake_build.to_string_lossy().into_owned()],
                system_switch: vec![fake_switch.to_string_lossy().into_owned()],
                home_manager_build: vec![],
                home_manager_switch: vec![],
                ..Default::default()
            }),
            ..Default::default()
        })
        .with_jobs(Arc::clone(&jobs)),
    );

    // 4. Spin up in-process ServedHub + real moco-hub node.
    let hub_listener = HubListener::bind("127.0.0.1:0").await.expect("bind hub");
    let hub_addr = hub_listener.local_addr().to_string();
    let hub_task = tokio::spawn(hub_listener.serve(ServedHub::new()));

    let (trigger, mut trigger_rx) = status_trigger_channel();
    let repo_conn: Arc<dyn node::connector::Connector> =
        Arc::new(RepoConnector::new("repo-0", repo_engine).with_status_trigger(trigger.clone()));
    let nix_conn: Arc<dyn node::connector::Connector> =
        Arc::new(NixConnector::new("nix-0", nix_engine).with_status_trigger(trigger));

    let mut connectors = Connectors::new();
    connectors.register(Box::new(SharedConnector(Arc::clone(&repo_conn))));
    connectors.register(Box::new(SharedConnector(Arc::clone(&nix_conn))));
    connectors.register(Box::new(JobConnector::new("jobs-0", Arc::clone(&jobs))));
    let descriptors = connectors.descriptors();
    let connectors = Arc::new(connectors);

    let node_id = "fleet-e2e";
    let publisher = Arc::new(
        FleetStatusPublisher::new(node_id)
            .with_cell("repo", Arc::clone(&repo_conn))
            .with_cell("nix", Arc::clone(&nix_conn)),
    );

    let endpoint = HubEndpoint(format!("tcp://{hub_addr}"));
    let node_cfg = NodeConfig::new(
        NodeId(node_id.to_string()),
        LinkLabel::stable(),
        Some(endpoint.clone()),
        descriptors,
        "0.1.0-dev".to_string(),
    )
    .expect("node config");

    let link = node::tcp::dial(&endpoint)
        .await
        .expect("dial hub")
        .expect("connected");
    let node_connection = node::serve_and_register_with(link, &node_cfg, Arc::clone(&connectors))
        .await
        .expect("register node");

    let pub_conn = node_connection.clone();
    let pub_cfg = node_cfg.clone();
    let pub_task = tokio::spawn(async move {
        moco_hub::run_connected_session(
            &pub_conn,
            &pub_cfg,
            &publisher,
            Duration::from_secs(60),
            &mut trigger_rx,
        )
        .await
    });

    // 5. Start hub-console subscriber + HubActionHandler + tsui-web server.
    let store = Arc::new(tokio::sync::RwLock::new(FleetStore::new()));
    let (updates, _rx) = tokio::sync::broadcast::channel(64);
    let shared_client: hub_console::SharedHubClient = Arc::new(tokio::sync::RwLock::new(None));
    let action_handler = Arc::new(hub_console::HubActionHandler::new(Arc::clone(
        &shared_client,
    )));
    let state = ConsoleState::with_actions(Arc::clone(&store), updates.clone(), action_handler);

    let console_listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind console");
    let console_addr = console_listener.local_addr().expect("console addr");
    let console_server = tokio::spawn(tsui_web::serve(console_listener, state));

    let subscriber = tokio::spawn(hub_console::run_subscriber_with_client(
        hub_addr.clone(),
        None,
        Arc::clone(&store),
        updates.clone(),
        Arc::clone(&shared_client),
    ));

    // Wait until initial retained repo + nix snapshots and the shared hub client are ready.
    eventually(|| {
        let store = Arc::clone(&store);
        let shared_client = Arc::clone(&shared_client);
        async move {
            let client_ready = shared_client.read().await.is_some();
            let s = store.read().await;
            let has_both = s.node_state(node_id).is_some_and(|n| {
                n.online
                    && n.cells
                        .get(&tsui_core::fleet::CellKind::Repo)
                        .and_then(|c| c.repos.as_ref())
                        .is_some()
                    && n.cells
                        .get(&tsui_core::fleet::CellKind::Nix)
                        .and_then(|c| c.nix.as_ref())
                        .is_some()
            });
            client_ready && has_both
        }
    })
    .await;

    // ── A. POST /api/actions/fetch updates retained fleet.<node>.repo (behind == 1) ──
    let fetch_res = post_json(
        console_addr,
        "/api/actions/fetch",
        &format!(r#"{{"node":"{node_id}","name":"moco"}}"#),
    )
    .await;
    assert!(
        fetch_res.starts_with("HTTP/1.1 200"),
        "fetch must succeed: {fetch_res}"
    );
    eventually(|| async {
        let fleet = json_body(&get(console_addr, "/api/fleet.json").await);
        fleet["nodes"]
            .as_array()
            .and_then(|arr| arr.iter().find(|n| n["node_id"] == node_id))
            .and_then(|n| n["repos"][0]["behind"].as_u64())
            == Some(1)
    })
    .await;

    // ── B. POST /api/actions/sync -> job_id, tail logs to Done, fleet HEAD updated ──
    let sync_res = post_json(
        console_addr,
        "/api/actions/sync",
        &format!(r#"{{"node":"{node_id}","name":"moco"}}"#),
    )
    .await;
    assert!(
        sync_res.starts_with("HTTP/1.1 200"),
        "sync must succeed: {sync_res}"
    );
    let sync_job_id = json_body(&sync_res)["job_id"]
        .as_str()
        .expect("sync job_id")
        .to_string();

    let mut offset = 0u64;
    let mut sync_log = String::new();
    let mut sync_status = String::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        assert!(
            Instant::now() < deadline,
            "sync job did not finish: status={sync_status} log={sync_log:?}"
        );
        let raw = get(
            console_addr,
            &format!("/api/jobs/{node_id}/{sync_job_id}/logs?offset={offset}"),
        )
        .await;
        assert!(raw.starts_with("HTTP/1.1 200"), "logs: {raw}");
        let chunk = json_body(&raw);
        if let Some(t) = chunk["text"].as_str() {
            sync_log.push_str(t);
        }
        offset = chunk["next_offset"].as_u64().unwrap_or(offset);
        sync_status = chunk["status"].as_str().unwrap_or_default().to_string();
        if chunk["terminal"].as_bool() == Some(true) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(sync_status, "Done", "sync job must end Done: {sync_log:?}");
    assert!(
        sync_log.contains("Fast-forward") || sync_log.contains("Updating"),
        "sync log must carry real git output: {sync_log:?}"
    );

    eventually(|| {
        let expected_sha = expected_sha.clone();
        async move {
            let fleet = json_body(&get(console_addr, "/api/fleet.json").await);
            fleet["nodes"]
                .as_array()
                .and_then(|arr| arr.iter().find(|n| n["node_id"] == node_id))
                .is_some_and(|n| {
                    n["repos"][0]["head_sha"].as_str() == Some(expected_sha.as_str())
                        && n["repos"][0]["behind"].as_u64() == Some(0)
                })
        }
    })
    .await;

    // ── C. POST /api/actions/auto-update updates auto_update: true in /api/fleet.json ──
    let toggle_res = post_json(
        console_addr,
        "/api/actions/auto-update",
        &format!(r#"{{"node":"{node_id}","enabled":true}}"#),
    )
    .await;
    assert!(
        toggle_res.starts_with("HTTP/1.1 200"),
        "auto-update must succeed: {toggle_res}"
    );
    eventually(|| async {
        let fleet = json_body(&get(console_addr, "/api/fleet.json").await);
        fleet["nodes"]
            .as_array()
            .and_then(|arr| arr.iter().find(|n| n["node_id"] == node_id))
            .and_then(|n| n["nix"]["auto_update"].as_bool())
            == Some(true)
    })
    .await;

    // ── D. POST /api/actions/nix-update (dry_build_only: true) completes & skips switch ──
    let nix_res = post_json(
        console_addr,
        "/api/actions/nix-update",
        &format!(r#"{{"node":"{node_id}","scope":"system","dry_build_only":true}}"#),
    )
    .await;
    assert!(
        nix_res.starts_with("HTTP/1.1 200"),
        "nix-update must succeed: {nix_res}"
    );
    let nix_job_id = json_body(&nix_res)["job_id"]
        .as_str()
        .expect("nix job_id")
        .to_string();

    let mut nix_offset = 0u64;
    let mut nix_log = String::new();
    let mut nix_status = String::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        assert!(
            Instant::now() < deadline,
            "nix dry build did not finish: status={nix_status} log={nix_log:?}"
        );
        let raw = get(
            console_addr,
            &format!("/api/jobs/{node_id}/{nix_job_id}/logs?offset={nix_offset}"),
        )
        .await;
        assert!(raw.starts_with("HTTP/1.1 200"), "nix logs: {raw}");
        let chunk = json_body(&raw);
        if let Some(t) = chunk["text"].as_str() {
            nix_log.push_str(t);
        }
        nix_offset = chunk["next_offset"].as_u64().unwrap_or(nix_offset);
        nix_status = chunk["status"].as_str().unwrap_or_default().to_string();
        if chunk["terminal"].as_bool() == Some(true) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(
        nix_status, "Done",
        "nix dry build must end Done: {nix_log:?}"
    );
    assert!(
        nix_log.contains("fake-nix-build-ok"),
        "nix log must include build output: {nix_log:?}"
    );
    assert!(
        !switch_sentinel.exists(),
        "dry_build_only=true must NEVER execute switch"
    );

    // ── E. GET /api/jobs/<node> lists our jobs ──
    let list_raw = get(console_addr, &format!("/api/jobs/{node_id}")).await;
    assert!(
        list_raw.starts_with("HTTP/1.1 200"),
        "list jobs: {list_raw}"
    );
    let list_json = json_body(&list_raw);
    let job_ids: Vec<&str> = list_json["jobs"]
        .as_array()
        .expect("jobs array")
        .iter()
        .filter_map(|j| j["id"].as_str())
        .collect();
    assert!(job_ids.contains(&sync_job_id.as_str()));
    assert!(job_ids.contains(&nix_job_id.as_str()));

    let _ = node_connection.shutdown();
    pub_task.abort();
    subscriber.abort();
    console_server.abort();
    hub_task.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn console_renders_pending_rollback_and_confirms_via_nix_rpc() {
    // implements: cfbe65370ed2d90c29bdafb85751b042af46cb7e2b25938b0cbbf88a3e46a56a@cfbe65370ed2d90c29bdafb85751b042af46cb7e2b25938b0cbbf88a3e46a56a
    // task: a853e5055f4a4e47940074b0104796117be9f2aa03ebfdddd3d84913b997eab3@a853e5055f4a4e47940074b0104796117be9f2aa03ebfdddd3d84913b997eab3
    use std::os::unix::fs::{PermissionsExt, symlink};

    use hub_protocol::{LinkLabel, NodeId};
    use moco_hub::{
        FleetStatusPublisher, JobConnector, NixConnector, SharedConnector, status_trigger_channel,
    };
    use moco_job::JobRegistry;
    use moco_nix::wire::UpdateRequest as NixUpdateWire;
    use moco_nix::{NixCommands, NixConfig, NixEngine};
    use node::{Connectors, HubEndpoint, NodeConfig};

    let tmp = TestTempDir::new("e2e-rollback");

    // Fake Tier 2 commands: build, test, boot, arm/cancel rollback.
    let sys_profiles = tmp.path().join("nix-profiles");
    std::fs::create_dir(&sys_profiles).expect("mkdir profiles");
    let store_path =
        "/nix/store/wygfia4srpscy67q3ih1dn5n1b4gbqwl-nixos-system-test-27.05.20261209.a349d4b";
    let current_system = tmp.path().join("current-system");
    symlink(store_path, &current_system).expect("symlink current");
    symlink(store_path, sys_profiles.join("system-36-link")).expect("symlink 36");

    let script = |name: &str, body: &str| -> String {
        let path = tmp.path().join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("write script");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
            .expect("chmod script");
        path.to_string_lossy().into_owned()
    };
    let build_cmd = script("fake-build.sh", "echo fake-tier2-build-ok");
    let test_cmd = script("fake-test.sh", "echo fake-tier2-test-ok");
    let boot_cmd = script("fake-boot.sh", "echo fake-tier2-boot-ok");
    let arm_cmd = script("fake-arm.sh", "echo armed-{timer_unit}-{timeout_secs}");
    let cancel_cmd = script("fake-cancel.sh", "echo cancelled-{timer_unit}");

    let jobs = Arc::new(JobRegistry::ungoverned().expect("job registry"));
    let nix_engine = Arc::new(
        NixEngine::new(NixConfig {
            platform: Platform::NixOS,
            current_system: Some(current_system),
            system_profiles_dir: Some(sys_profiles),
            home_manager_profile: None,
            auto_update: false,
            flake_repo: None,
            commands: Some(NixCommands {
                system_build: vec![build_cmd.clone()],
                system_switch: vec![],
                home_manager_build: vec![],
                home_manager_switch: vec![],
                test_cmd: vec![test_cmd.clone()],
                boot_cmd: vec![boot_cmd.clone()],
                arm_rollback_cmd: vec![arm_cmd.clone()],
                cancel_rollback_cmd: vec![cancel_cmd.clone()],
            }),
            require_external_confirm: true,
            ..Default::default()
        })
        .with_jobs(Arc::clone(&jobs)),
    );

    // Spin up the hub + node.
    let hub_listener = HubListener::bind("127.0.0.1:0").await.expect("bind hub");
    let hub_addr = hub_listener.local_addr().to_string();
    let hub_task = tokio::spawn(hub_listener.serve(ServedHub::new()));

    let (trigger, mut trigger_rx) = status_trigger_channel();
    let nix_conn: Arc<dyn node::connector::Connector> =
        Arc::new(NixConnector::new("nix-0", Arc::clone(&nix_engine)).with_status_trigger(trigger));

    let mut connectors = Connectors::new();
    connectors.register(Box::new(SharedConnector(Arc::clone(&nix_conn))));
    connectors.register(Box::new(JobConnector::new("jobs-0", Arc::clone(&jobs))));
    let descriptors = connectors.descriptors();
    let connectors = Arc::new(connectors);

    let node_id = "fleet-rollback";
    let publisher =
        Arc::new(FleetStatusPublisher::new(node_id).with_cell("nix", Arc::clone(&nix_conn)));

    let endpoint = HubEndpoint(format!("tcp://{hub_addr}"));
    let node_cfg = NodeConfig::new(
        NodeId(node_id.to_string()),
        LinkLabel::stable(),
        Some(endpoint.clone()),
        descriptors,
        "0.1.0-dev".to_string(),
    )
    .expect("node config");

    let link = node::tcp::dial(&endpoint)
        .await
        .expect("dial hub")
        .expect("connected");
    let node_connection = node::serve_and_register_with(link, &node_cfg, Arc::clone(&connectors))
        .await
        .expect("register node");

    let pub_conn = node_connection.clone();
    let pub_cfg = node_cfg.clone();
    let pub_task = tokio::spawn(async move {
        moco_hub::run_connected_session(
            &pub_conn,
            &pub_cfg,
            &publisher,
            Duration::from_secs(60),
            &mut trigger_rx,
        )
        .await
    });

    // Start hub-console with the action handler wired to the shared client.
    let store = Arc::new(tokio::sync::RwLock::new(FleetStore::new()));
    let (updates, _rx) = tokio::sync::broadcast::channel(64);
    let shared_client: hub_console::SharedHubClient = Arc::new(tokio::sync::RwLock::new(None));
    let action_handler = Arc::new(hub_console::HubActionHandler::new(Arc::clone(
        &shared_client,
    )));
    let state = ConsoleState::with_actions(Arc::clone(&store), updates.clone(), action_handler);

    let console_listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind console");
    let console_addr = console_listener.local_addr().expect("console addr");
    let console_server = tokio::spawn(tsui_web::serve(console_listener, state));

    let subscriber = tokio::spawn(hub_console::run_subscriber_with_client(
        hub_addr.clone(),
        None,
        Arc::clone(&store),
        updates.clone(),
        Arc::clone(&shared_client),
    ));

    eventually(|| {
        let shared_client = Arc::clone(&shared_client);
        let store = Arc::clone(&store);
        async move {
            shared_client.read().await.is_some() && store.read().await.node_state(node_id).is_some()
        }
    })
    .await;

    // Arm the Tier 2 rollback through the `nix-0` connector's wire surface
    // (the console discards the confirm token, which must never appear on the
    // wire/HTML/JSON).
    let update_reply = nix_conn
        .call(
            "update",
            &moco_nix::wire::encode(&NixUpdateWire {
                target_sha: None,
                scope: moco_nix::schema::UpdateScope::System,
                dry_build_only: false,
                rollback_timeout_secs: Some(30),
            })
            .expect("encode update request"),
        )
        .expect("arm tier2 update via nix-0 connector");
    let update_reply: moco_nix::wire::UpdateReply =
        moco_nix::wire::decode(&update_reply).expect("decode update reply");
    let confirm_token = update_reply
        .confirm_token
        .expect("external-confirm token issued");

    // Wait for the job to finish and the pending_rollback snapshot to be
    // republished and land in the console store.
    eventually(|| async {
        let fleet = json_body(&get(console_addr, "/api/fleet.json").await);
        fleet["nodes"]
            .as_array()
            .and_then(|arr| arr.iter().find(|n| n["node_id"] == node_id))
            .is_some_and(|n| !n["nix"]["pending_rollback"].is_null())
    })
    .await;

    // /api/fleet.json and / HTML both expose pending_rollback but never the token.
    let fleet_text = get(console_addr, "/api/fleet.json").await;
    let fleet = json_body(&fleet_text);
    let node_json = fleet["nodes"]
        .as_array()
        .and_then(|arr| arr.iter().find(|n| n["node_id"] == node_id))
        .expect("node in fleet");
    assert_eq!(
        node_json["nix"]["pending_rollback"]["require_external_confirm"],
        true
    );
    assert!(
        node_json["nix"]["pending_rollback"]["timer_unit"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
    );
    assert!(
        node_json["nix"]["pending_rollback"]["previous_system"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
    );
    assert!(
        !fleet_text.contains(&confirm_token),
        "fleet.json must never expose the confirm token"
    );
    let html = get(console_addr, "/").await;
    assert!(html.starts_with("HTTP/1.1 200"), "html: {html}");
    assert!(
        html.contains("Confirm Update"),
        "Confirm Update control in HTML"
    );
    assert!(html.contains("name=\"token\""), "token input in HTML");
    assert!(
        !html.contains(&confirm_token),
        "HTML must never expose the confirm token"
    );

    // Wrong token → clean error, pending rollback still present.
    let wrong = post_json(
        console_addr,
        "/api/actions/confirm",
        &format!(r#"{{"node":"{node_id}","token":"definitely-wrong"}}"#),
    )
    .await;
    assert!(
        wrong.starts_with("HTTP/1.1 400"),
        "wrong token must be a clean 400: {wrong}"
    );
    let wrong_body = json_body(&wrong);
    assert!(
        wrong_body["error"].as_str().is_some(),
        "wrong token error is JSON: {wrong}"
    );
    assert!(
        !wrong.contains(&confirm_token),
        "error reply must not echo the real token"
    );

    // Valid token → succeeds via `nix-0 confirm` and clears the pending rollback.
    let ok = post_json(
        console_addr,
        "/api/actions/confirm",
        &format!(r#"{{"node":"{node_id}","token":"{confirm_token}"}}"#),
    )
    .await;
    assert!(
        ok.starts_with("HTTP/1.1 200"),
        "valid confirm must succeed: {ok}"
    );
    let ok_body = json_body(&ok);
    assert_eq!(ok_body["ok"], true);
    assert!(
        !ok.contains(&confirm_token),
        "reply must not echo the token"
    );

    eventually(|| async {
        let fleet = json_body(&get(console_addr, "/api/fleet.json").await);
        fleet["nodes"]
            .as_array()
            .and_then(|arr| arr.iter().find(|n| n["node_id"] == node_id))
            .is_some_and(|n| n["nix"]["pending_rollback"].is_null())
    })
    .await;

    let _ = node_connection.shutdown();
    pub_task.abort();
    subscriber.abort();
    console_server.abort();
    hub_task.abort();
}

// ── Topology refresh: periodic + on-demand presence reconciliation ──────────

fn attach(hub: &ServedHub) -> vox::MemoryLink {
    let (peer, hub_link) = vox::memory_link_pair(64);
    let hub = hub.clone();
    tokio::spawn(async move {
        let _ = hub::serve_connection(hub, hub_link).await;
    });
    peer
}

/// A dialer reaching `remote` in memory and serving `local` on its reverse lane.
fn dialer(remote: &ServedHub, local: &ServedHub) -> hub::Dialer {
    let peer = remote.peers().name().unwrap().to_string();
    let (remote, local) = (remote.clone(), local.clone());
    Arc::new(move || {
        let link = attach(&remote);
        let acceptor = hub::serve::peer_consumer_acceptor(&local, &peer);
        Box::pin(async move {
            vox::initiator_on(link)
                .on_lane(acceptor)
                .establish_connection()
                .await
                .map_err(|e| format!("{e:?}"))
        })
    })
}

/// Two in-process hubs: `local` peers outbound with `remote` (one hop).
fn peered_hubs() -> (ServedHub, ServedHub) {
    let local = ServedHub::new().with_peers(hub::Peers::new("local"));
    let remote = ServedHub::new().with_peers(hub::Peers::new("remote"));
    local
        .peers()
        .add("remote", dialer(&remote, &local))
        .unwrap();
    (local, remote)
}

/// Register a node daemon on `hub`; the returned handle owns the connection
/// (drop it to disconnect the node).
async fn node_on(hub: &ServedHub, name: &str) -> vox::ConnectionHandle {
    let config = node::NodeConfig::new(
        hub_protocol::NodeId(name.to_string()),
        hub_protocol::LinkLabel::stable(),
        Some(node::HubEndpoint("memory://topology-refresh".to_string())),
        Vec::new(),
        "1.0.0".to_string(),
    )
    .expect("node config");
    tokio::time::timeout(
        Duration::from_secs(10),
        node::serve_and_register_with(attach(hub), &config, Arc::new(node::Connectors::new())),
    )
    .await
    .expect("no timeout")
    .expect("node registers")
}

#[tokio::test(flavor = "multi_thread")]
async fn on_demand_refresh_marks_offline_peered_node_online_on_live_fleet_event() {
    // implements: 56001c2402c7110c4d340038898b6006a6bf9ddac92bde838fee15af2dfeea96@56001c2402c7110c4d340038898b6006a6bf9ddac92bde838fee15af2dfeea96
    // task: a3fb6ee4bfc727cd2d4dae1dad48582f28d2aa1f59d950200e99dbfb20e3a971@a3fb6ee4bfc727cd2d4dae1dad48582f28d2aa1f59d950200e99dbfb20e3a971
    let (local, remote) = peered_hubs();
    let listener = HubListener::bind("127.0.0.1:0").await.expect("bind hub");
    let hub_addr = listener.local_addr().to_string();
    let _serving = tokio::spawn(listener.serve(local.clone()));

    let store = Arc::new(tokio::sync::RwLock::new(FleetStore::new()));
    let (updates, _rx) = tokio::sync::broadcast::channel(64);
    let shared_client: hub_console::SharedHubClient = Arc::new(tokio::sync::RwLock::new(None));
    let subscriber = tokio::spawn(hub_console::run_subscriber_with_refresh(
        hub_addr.clone(),
        None,
        Arc::clone(&store),
        updates.clone(),
        Arc::clone(&shared_client),
        Duration::from_secs(3600),
        Duration::from_millis(10),
    ));

    // The subscriber connected and seeded its initial (empty) topology.
    eventually(|| {
        let shared_client = Arc::clone(&shared_client);
        async move { shared_client.read().await.is_some() }
    })
    .await;
    assert!(
        store.read().await.node_ids().is_empty(),
        "no nodes yet in initial snapshot"
    );

    // p2 registers on the peer hub; the console is not told by a topology push.
    let _p2 = node_on(&remote, "p2").await;

    // A live retained fleet event published on the remote hub is carried to
    // the console's `fleet.` subscription. p2 is offline in the store, so the
    // debounced on-demand refresh must reconcile it to online.
    let remote_publisher = consumer(&hub_addr).await;
    remote_publisher
        .publish(
            HubEvent::retained("fleet.p2.nix", moco_nix::wire::encode(&nix(5)).unwrap())
                .with_publisher("remote::p2"),
        )
        .await
        .expect("publish fleet.p2.nix");

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut online = false;
    while Instant::now() < deadline {
        if let Some(state) = store.read().await.node_state("remote::p2")
            && state.online
        {
            online = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(
        online,
        "remote::p2 must become online within 5s of a live fleet event (on-demand refresh)"
    );
    subscriber.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn periodic_refresh_reconciles_peered_node_disconnect_and_keeps_snapshot() {
    // implements: 56001c2402c7110c4d340038898b6006a6bf9ddac92bde838fee15af2dfeea96@56001c2402c7110c4d340038898b6006a6bf9ddac92bde838fee15af2dfeea96
    // task: a3fb6ee4bfc727cd2d4dae1dad48582f28d2aa1f59d950200e99dbfb20e3a971@a3fb6ee4bfc727cd2d4dae1dad48582f28d2aa1f59d950200e99dbfb20e3a971
    let (local, remote) = peered_hubs();
    let listener = HubListener::bind("127.0.0.1:0").await.expect("bind hub");
    let hub_addr = listener.local_addr().to_string();
    let _serving = tokio::spawn(listener.serve(local.clone()));

    let store = Arc::new(tokio::sync::RwLock::new(FleetStore::new()));
    let (updates, _rx) = tokio::sync::broadcast::channel(64);
    let shared_client: hub_console::SharedHubClient = Arc::new(tokio::sync::RwLock::new(None));
    let subscriber = tokio::spawn(hub_console::run_subscriber_with_refresh(
        hub_addr.clone(),
        None,
        Arc::clone(&store),
        updates.clone(),
        Arc::clone(&shared_client),
        Duration::from_millis(100),
        Duration::from_secs(2),
    ));

    eventually(|| {
        let shared_client = Arc::clone(&shared_client);
        async move { shared_client.read().await.is_some() }
    })
    .await;

    // Register p2 on the remote hub; no fleet event is published, so only the
    // periodic topology refresh can make it visible.
    let p2 = node_on(&remote, "p2").await;
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut online = false;
    while Instant::now() < deadline {
        if let Some(state) = store.read().await.node_state("remote::p2")
            && state.online
        {
            online = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(
        online,
        "remote::p2 must become online via periodic refresh (no fleet event published)"
    );

    // Publish p2's nix snapshot so a disconnect must keep it.
    let publisher = consumer(&hub_addr).await;
    publisher
        .publish(
            HubEvent::retained("fleet.p2.nix", moco_nix::wire::encode(&nix(9)).unwrap())
                .with_publisher("remote::p2"),
        )
        .await
        .expect("publish fleet.p2.nix");
    eventually(|| {
        let store = Arc::clone(&store);
        async move {
            store
                .read()
                .await
                .node_state("remote::p2")
                .and_then(|s| s.cells.get(&tsui_core::fleet::CellKind::Nix).cloned())
                .and_then(|c| c.nix)
                .and_then(|n| n.system)
                .map(|g| g.generation)
                == Some(9)
        }
    })
    .await;

    // Disconnect p2 from the remote hub; periodic refresh must flip it offline
    // while preserving last_seen and the nix snapshot. `shutdown()` requests
    // the close and dropping the handle releases the connection's local side
    // so the hub's teardown runs (as in hub's own end-to-end test).
    let _ = p2.shutdown();
    drop(p2);
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut offline = false;
    while Instant::now() < deadline {
        if let Some(state) = store.read().await.node_state("remote::p2")
            && !state.online
        {
            offline = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let state = store.read().await;
    let state = state.node_state("remote::p2").expect("remote::p2 kept");
    assert!(
        offline && !state.online,
        "remote::p2 must transition offline via periodic refresh after disconnect"
    );
    assert!(
        state.last_seen_unix_ms.is_some(),
        "last_seen kept after disconnect"
    );
    assert_eq!(
        state
            .cells
            .get(&tsui_core::fleet::CellKind::Nix)
            .and_then(|c| c.nix.as_ref())
            .and_then(|n| n.system.as_ref())
            .map(|g| g.generation),
        Some(9),
        "nix snapshot kept after disconnect"
    );
    subscriber.abort();
}
