//! `tsui-web` — the HTML renderer and minimal async HTTP/1.1 server for
//! `tsui-core`'s data-driven `View` IR, declarative actions, and live job logs.
//!
//! Routes:
//! - `GET /` → `200 text/html; charset=utf-8` rendering the current `View` and Job Log Drawer
//! - `GET /api/fleet.json` → `200 application/json` with the structured fleet
//! - `GET /healthz` → `200 text/plain` body `ok`
//! - `GET /events` → `200 text/event-stream` pushing `refresh` notifications
//! - `POST /api/actions/{fetch,sync,auto-sync,nix-update,auto-update,confirm,incus-snapshot,incus-restore,incus-update}` → bounded JSON action dispatch
//! - `GET /api/jobs/<node>` → job list JSON
//! - `GET /api/jobs/<node>/<job_id>/{logs,stream}` → incremental job log JSON / SSE
//! - `POST /api/jobs/<node>/<job_id>/kill` → cancel running job
//! - any other path → `404` (`405` on disallowed method for a known route)
//!
//! Built directly on `tokio::net::TcpListener` / `tokio::io`: no web framework
//! dependency, no panics on malformed input.
//!
//! implements: 1883cbf4100f87096e5c7c99cea2ee950adb71bb3e46f2aea041e2667556cc64@1883cbf4100f87096e5c7c99cea2ee950adb71bb3e46f2aea041e2667556cc64
//! implements: 37ef18047916b2072666d2d3fd6265987957ef748049a99ba17e022ab3a85e8f@37ef18047916b2072666d2d3fd6265987957ef748049a99ba17e022ab3a85e8f
//! implements: 2c76289333cf3528feaee872baf0b4e60c99a7e794aa0eda042b14ac640af5b6@2c76289333cf3528feaee872baf0b4e60c99a7e794aa0eda042b14ac640af5b6
//! task: 864cdeebb1e3523efb4b0016c5ada14b8a6f95ab29cb3b70ffb61c25e63b66f4@864cdeebb1e3523efb4b0016c5ada14b8a6f95ab29cb3b70ffb61c25e63b66f4
//! task: 8b7e716b4410992ed5ee4be761bf0b63cbff8f73061f8ea187486592f5263bb4@8b7e716b4410992ed5ee4be761bf0b63cbff8f73061f8ea187486592f5263bb4
//! implements: cfbe65370ed2d90c29bdafb85751b042af46cb7e2b25938b0cbbf88a3e46a56a@cfbe65370ed2d90c29bdafb85751b042af46cb7e2b25938b0cbbf88a3e46a56a
//! task: a853e5055f4a4e47940074b0104796117be9f2aa03ebfdddd3d84913b997eab3@a853e5055f4a4e47940074b0104796117be9f2aa03ebfdddd3d84913b997eab3

pub mod actions;
pub mod html;
pub mod server;

pub use actions::{
    ActionError, ActionHandler, AutoSyncReply, AutoSyncRequest, AutoUpdateReply, AutoUpdateRequest,
    BoxFuture, ConfirmReply, ConfirmRequest, FetchActionReply, FetchActionRequest,
    IncusRestoreRequest, IncusSnapshotRequest, IncusUpdateRequest, JobKilled, JobListItem,
    JobListReply, JobLogChunk, JobStarted, NixUpdateRequest, NixUpdateScope, ReadOnlyActions,
    SyncActionRequest,
};
pub use html::{escape, render_html};
pub use server::{ConsoleState, MAX_BODY_BYTES, serve};

/// Serialize a `FleetOverview` to JSON for `/api/fleet.json`.
///
/// Hand-built so `tsui-core` stays free of `serde` and no serialization path
/// can panic.
pub fn fleet_json(overview: &tsui_core::fleet::FleetOverview) -> String {
    let nodes: Vec<serde_json::Value> = overview.nodes.iter().map(node_json).collect();
    serde_json::json!({ "nodes": nodes }).to_string()
}

fn node_json(node: &tsui_core::fleet::NodeOverview) -> serde_json::Value {
    let repos = match &node.repos {
        Some(repos) => serde_json::Value::Array(
            repos
                .iter()
                .map(|r| {
                    serde_json::json!({
                        "name": r.name,
                        "path": r.path,
                        "branch": r.branch,
                        "head_sha": r.head_sha,
                        "head_subject": r.head_subject,
                        "head_ts": r.head_ts,
                        "dirty": r.dirty,
                        "ahead": r.ahead,
                        "behind": r.behind,
                        "auto_sync": r.auto_sync,
                        "last_error": r.last_error,
                    })
                })
                .collect(),
        ),
        None => serde_json::Value::Null,
    };
    let nix = match &node.nix {
        Some(nix) => {
            let system = match &nix.system {
                Some(info) => serde_json::json!({
                    "generation": info.generation,
                    "label": info.label,
                    "store_path": info.store_path,
                    "activated_at": info.activated_at,
                    "rev": info.rev,
                }),
                None => serde_json::Value::Null,
            };
            let home_manager = match &nix.home_manager {
                Some(info) => serde_json::json!({
                    "generation": info.generation,
                    "label": info.label,
                    "store_path": info.store_path,
                    "activated_at": info.activated_at,
                    "rev": info.rev,
                }),
                None => serde_json::Value::Null,
            };
            let pending_rollback = match &nix.pending_rollback {
                Some(p) => serde_json::json!({
                    "timer_unit": p.timer_unit,
                    "deadline_unix_secs": p.deadline_unix_secs,
                    "require_external_confirm": p.require_external_confirm,
                    "previous_system": p.previous_system,
                }),
                None => serde_json::Value::Null,
            };
            serde_json::json!({
                "platform": format!("{:?}", nix.platform),
                "system": system,
                "home_manager": home_manager,
                "auto_update": nix.auto_update,
                "active_job_id": nix.active_job_id,
                "pending_rollback": pending_rollback,
            })
        }
        None => serde_json::Value::Null,
    };
    let incus = match &node.incus {
        Some(containers) => serde_json::Value::Array(
            containers
                .iter()
                .map(|c| {
                    serde_json::json!({
                        "name": c.name,
                        "state": format!("{:?}", c.state).to_lowercase(),
                        "ips": c.ips,
                        "kind": format!("{:?}", c.kind).to_lowercase(),
                        "self_node_id": c.self_node_id,
                        "nested": c.nested.as_deref().map(node_json),
                    })
                })
                .collect(),
        ),
        None => serde_json::Value::Null,
    };
    serde_json::json!({
        "node_id": node.node_id,
        "online": node.online,
        "last_seen_unix_ms": node.last_seen_unix_ms,
        "links": node.links,
        "repos": repos,
        "nix": nix,
        "incus": incus,
        "decode_error": node.decode_error,
    })
}
