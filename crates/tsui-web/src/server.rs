//! Minimal async HTTP/1.1 server over `tokio::net::TcpListener`.
//!
//! One request per connection (`Connection: close`), except SSE routes
//! (`/events` and `/api/jobs/<node>/<job_id>/stream`), which stream
//! `text/event-stream` updates until closed or terminal.
//!
//! implements: 1883cbf4100f87096e5c7c99cea2ee950adb71bb3e46f2aea041e2667556cc64@1883cbf4100f87096e5c7c99cea2ee950adb71bb3e46f2aea041e2667556cc64
//! implements: 2c76289333cf3528feaee872baf0b4e60c99a7e794aa0eda042b14ac640af5b6@2c76289333cf3528feaee872baf0b4e60c99a7e794aa0eda042b14ac640af5b6
//! task: 864cdeebb1e3523efb4b0016c5ada14b8a6f95ab29cb3b70ffb61c25e63b66f4@864cdeebb1e3523efb4b0016c5ada14b8a6f95ab29cb3b70ffb61c25e63b66f4
//! task: 8b7e716b4410992ed5ee4be761bf0b63cbff8f73061f8ea187486592f5263bb4@8b7e716b4410992ed5ee4be761bf0b63cbff8f73061f8ea187486592f5263bb4
//! implements: cfbe65370ed2d90c29bdafb85751b042af46cb7e2b25938b0cbbf88a3e46a56a@cfbe65370ed2d90c29bdafb85751b042af46cb7e2b25938b0cbbf88a3e46a56a
//! task: a853e5055f4a4e47940074b0104796117be9f2aa03ebfdddd3d84913b997eab3@a853e5055f4a4e47940074b0104796117be9f2aa03ebfdddd3d84913b997eab3

use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{RwLock, broadcast};
use tsui_core::fleet::FleetStore;

use crate::actions::{
    ActionError, ActionHandler, AutoSyncRequest, AutoUpdateRequest, ConfirmRequest,
    FetchActionRequest, IncusRestoreRequest, IncusSnapshotRequest, IncusUpdateRequest, JobLogChunk,
    NixUpdateRequest, NixUpdateScope, ReadOnlyActions, SyncActionRequest,
};
use crate::{fleet_json, render_html};

/// Maximum accepted HTTP POST body size (64 KiB).
pub const MAX_BODY_BYTES: usize = 64 * 1024;

const MAX_HEAD_BYTES: usize = 16 * 1024;
const STREAM_POLL_INTERVAL: Duration = Duration::from_millis(50);

/// Shared state for the HTTP server: the fleet store, update channel, and action handler.
pub struct ConsoleState {
    /// The current fleet state, updated by the hub subscriber.
    pub store: Arc<RwLock<FleetStore>>,
    /// Broadcast notifications whenever the store changes (SSE refresh).
    pub updates: broadcast::Sender<()>,
    /// Handler invoked for fleet action and job log HTTP routes.
    pub actions: Arc<dyn ActionHandler>,
}

impl ConsoleState {
    /// Create a read-only console state (actions return `501 Not Implemented`).
    pub fn new(store: Arc<RwLock<FleetStore>>, updates: broadcast::Sender<()>) -> Self {
        Self {
            store,
            updates,
            actions: Arc::new(ReadOnlyActions),
        }
    }

    /// Create a console state with an injectable [`ActionHandler`].
    pub fn with_actions(
        store: Arc<RwLock<FleetStore>>,
        updates: broadcast::Sender<()>,
        actions: Arc<dyn ActionHandler>,
    ) -> Self {
        Self {
            store,
            updates,
            actions,
        }
    }
}

/// Serve HTTP/1.1 on `listener` until it errors or the task is aborted.
pub async fn serve(listener: TcpListener, state: ConsoleState) {
    let state = Arc::new(state);
    loop {
        let Ok((stream, _peer)) = listener.accept().await else {
            break;
        };
        let state = Arc::clone(&state);
        tokio::spawn(async move {
            let _ = handle_connection(stream, state).await;
        });
    }
}

enum Route {
    Root,
    FleetJson,
    Healthz,
    Events,
    ActionFetch,
    ActionSync,
    ActionAutoSync,
    ActionNixUpdate,
    ActionAutoUpdate,
    ActionConfirm,
    ActionIncusSnapshot,
    ActionIncusRestore,
    ActionIncusUpdate,
    JobsList { node: String },
    JobLogs { node: String, job_id: String },
    JobStream { node: String, job_id: String },
    JobKill { node: String, job_id: String },
}

impl Route {
    fn allowed_method(&self) -> &'static str {
        match self {
            Self::Root
            | Self::FleetJson
            | Self::Healthz
            | Self::Events
            | Self::JobsList { .. }
            | Self::JobLogs { .. }
            | Self::JobStream { .. } => "GET",
            Self::ActionFetch
            | Self::ActionSync
            | Self::ActionAutoSync
            | Self::ActionNixUpdate
            | Self::ActionAutoUpdate
            | Self::ActionConfirm
            | Self::ActionIncusSnapshot
            | Self::ActionIncusRestore
            | Self::ActionIncusUpdate
            | Self::JobKill { .. } => "POST",
        }
    }
}

fn parse_route(path: &str) -> Option<Route> {
    match path {
        "/" => Some(Route::Root),
        "/api/fleet.json" => Some(Route::FleetJson),
        "/healthz" => Some(Route::Healthz),
        "/events" => Some(Route::Events),
        "/api/actions/fetch" => Some(Route::ActionFetch),
        "/api/actions/sync" => Some(Route::ActionSync),
        "/api/actions/auto-sync" => Some(Route::ActionAutoSync),
        "/api/actions/nix-update" => Some(Route::ActionNixUpdate),
        "/api/actions/auto-update" => Some(Route::ActionAutoUpdate),
        "/api/actions/confirm" => Some(Route::ActionConfirm),
        "/api/actions/incus-snapshot" => Some(Route::ActionIncusSnapshot),
        "/api/actions/incus-restore" => Some(Route::ActionIncusRestore),
        "/api/actions/incus-update" => Some(Route::ActionIncusUpdate),
        other => {
            let rest = other.strip_prefix("/api/jobs/")?;
            let segments: Vec<&str> = rest.split('/').collect();
            match segments.as_slice() {
                [raw_node] if !raw_node.is_empty() => {
                    let node = percent_decode(raw_node)?;
                    if node.is_empty() {
                        return None;
                    }
                    Some(Route::JobsList { node })
                }
                [raw_node, raw_job, action] if !raw_node.is_empty() && !raw_job.is_empty() => {
                    let node = percent_decode(raw_node)?;
                    let job_id = percent_decode(raw_job)?;
                    if node.is_empty() || job_id.is_empty() {
                        return None;
                    }
                    match *action {
                        "logs" => Some(Route::JobLogs { node, job_id }),
                        "stream" => Some(Route::JobStream { node, job_id }),
                        "kill" => Some(Route::JobKill { node, job_id }),
                        _ => None,
                    }
                }
                _ => None,
            }
        }
    }
}

enum BodyReadError {
    BadRequest(&'static str),
    TooLarge,
}

async fn handle_connection(mut stream: TcpStream, state: Arc<ConsoleState>) {
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    let head_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    // Read until the end of the request head (`\r\n\r\n`), bounded by both size
    // and a single total deadline so slow or huge requests cannot stall memory.
    let head_end = loop {
        if let Some(pos) = find_head_end(&buf) {
            break Some(pos);
        }
        if buf.len() > MAX_HEAD_BYTES {
            break None;
        }
        match tokio::time::timeout_at(head_deadline, stream.read(&mut chunk)).await {
            Ok(Ok(0)) | Err(_) => break None,
            Ok(Ok(n)) => buf.extend_from_slice(&chunk[..n]),
            Ok(Err(_)) => break None,
        }
    };
    let Some(head_end) = head_end else {
        let _ = write_response(&mut stream, 400, "text/plain; charset=utf-8", "bad request").await;
        return;
    };

    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    let Some((method, path, query)) = request_line(&head) else {
        let _ = write_response(&mut stream, 400, "text/plain; charset=utf-8", "bad request").await;
        return;
    };

    let Some(route) = parse_route(&path) else {
        let _ = write_response(&mut stream, 404, "text/plain; charset=utf-8", "not found").await;
        return;
    };

    let allowed = route.allowed_method();
    if method != allowed {
        let _ = write_method_not_allowed(&mut stream, allowed).await;
        return;
    }

    match route {
        Route::Root => {
            let html = {
                let store = state.store.read().await;
                render_html(&tsui_core::fleet::render_view(&store.overview()))
            };
            let _ = write_response(&mut stream, 200, "text/html; charset=utf-8", &html).await;
        }
        Route::FleetJson => {
            let json = {
                let store = state.store.read().await;
                fleet_json(&store.overview())
            };
            let _ = write_response(&mut stream, 200, "application/json", &json).await;
        }
        Route::Healthz => {
            let _ = write_response(&mut stream, 200, "text/plain; charset=utf-8", "ok").await;
        }
        Route::Events => {
            let _ = stream_events(&mut stream, &state).await;
        }
        Route::JobsList { node } => match state.actions.list_jobs(node).await {
            Ok(reply) => {
                let jobs: Vec<serde_json::Value> = reply
                    .jobs
                    .into_iter()
                    .map(|j| {
                        serde_json::json!({
                            "id": j.id,
                            "name": j.name,
                            "status": j.status,
                            "terminal": j.terminal,
                            "argv": j.argv,
                            "cwd": j.cwd,
                        })
                    })
                    .collect();
                let body = serde_json::json!({ "jobs": jobs }).to_string();
                let _ = write_response(&mut stream, 200, "application/json", &body).await;
            }
            Err(err) => {
                let _ = write_action_error(&mut stream, &err).await;
            }
        },
        Route::JobLogs { node, job_id } => {
            let offset = match parse_offset_query(query.as_deref()) {
                Ok(off) => off,
                Err(msg) => {
                    let _ = write_json_error(&mut stream, 400, msg).await;
                    return;
                }
            };
            match state.actions.tail_job(node, job_id, offset).await {
                Ok(chunk) => {
                    let body = chunk_json(&chunk).to_string();
                    let _ = write_response(&mut stream, 200, "application/json", &body).await;
                }
                Err(err) => {
                    let _ = write_action_error(&mut stream, &err).await;
                }
            }
        }
        Route::JobStream { node, job_id } => {
            let offset = match parse_offset_query(query.as_deref()) {
                Ok(off) => off,
                Err(msg) => {
                    let _ = write_json_error(&mut stream, 400, msg).await;
                    return;
                }
            };
            let _ = stream_job_logs(&mut stream, &state, node, job_id, offset).await;
        }
        Route::JobKill { node, job_id } => {
            if let Err(err) = read_bounded_body(&mut stream, &head, &buf[head_end..]).await {
                let _ = write_body_error(&mut stream, err).await;
                return;
            }
            match state.actions.kill_job(node, job_id).await {
                Ok(killed) => {
                    let body = serde_json::json!({ "id": killed.id }).to_string();
                    let _ = write_response(&mut stream, 200, "application/json", &body).await;
                }
                Err(err) => {
                    let _ = write_action_error(&mut stream, &err).await;
                }
            }
        }
        action_route => {
            let body = match read_bounded_body(&mut stream, &head, &buf[head_end..]).await {
                Ok(bytes) => bytes,
                Err(err) => {
                    let _ = write_body_error(&mut stream, err).await;
                    return;
                }
            };
            let value: serde_json::Value = match serde_json::from_slice(&body) {
                Ok(v) => v,
                Err(_) => {
                    let _ = write_json_error(&mut stream, 400, "invalid JSON body").await;
                    return;
                }
            };
            let outcome = dispatch_action(&state, action_route, &value).await;
            match outcome {
                Ok(json_body) => {
                    let _ = write_response(&mut stream, 200, "application/json", &json_body).await;
                }
                Err(err) => {
                    let _ = write_action_error(&mut stream, &err).await;
                }
            }
        }
    }
}

async fn dispatch_action(
    state: &ConsoleState,
    route: Route,
    body: &serde_json::Value,
) -> Result<String, ActionError> {
    match route {
        Route::ActionFetch => {
            let node = required_string(body, "node")?;
            let name = optional_string(body, "name")?;
            let reply = state
                .actions
                .fetch(FetchActionRequest { node, name })
                .await?;
            Ok(serde_json::json!({ "ok": true, "repos": reply.repos }).to_string())
        }
        Route::ActionSync => {
            let node = required_string(body, "node")?;
            let name = required_string(body, "name")?;
            let target_sha = optional_string(body, "target_sha")?;
            let reply = state
                .actions
                .sync(SyncActionRequest {
                    node,
                    name,
                    target_sha,
                })
                .await?;
            Ok(serde_json::json!({ "job_id": reply.job_id }).to_string())
        }
        Route::ActionAutoSync => {
            let node = required_string(body, "node")?;
            let name = required_string(body, "name")?;
            let enabled = required_bool(body, "enabled")?;
            let reply = state
                .actions
                .set_auto_sync(AutoSyncRequest {
                    node,
                    name,
                    enabled,
                })
                .await?;
            Ok(serde_json::json!({ "ok": true, "repo": reply.repo }).to_string())
        }
        Route::ActionNixUpdate => {
            let node = required_string(body, "node")?;
            let target_sha = optional_string(body, "target_sha")?;
            let scope_raw = required_string(body, "scope")?;
            let scope = NixUpdateScope::parse(&scope_raw).ok_or_else(|| {
                ActionError::BadRequest(format!(
                    "invalid scope `{scope_raw}`; expected system, home_manager, or both"
                ))
            })?;
            let dry_build_only = required_bool(body, "dry_build_only")?;
            let rollback_timeout_secs = optional_u64(body, "rollback_timeout_secs")?;
            let reply = state
                .actions
                .nix_update(NixUpdateRequest {
                    node,
                    target_sha,
                    scope,
                    dry_build_only,
                    rollback_timeout_secs,
                })
                .await?;
            Ok(serde_json::json!({ "job_id": reply.job_id }).to_string())
        }
        Route::ActionConfirm => {
            let node = required_string(body, "node")?;
            let token = required_string(body, "token")?;
            let reply = state
                .actions
                .confirm(ConfirmRequest { node, token })
                .await?;
            Ok(serde_json::json!({ "ok": true, "nix": reply.nix }).to_string())
        }
        Route::ActionAutoUpdate => {
            let node = required_string(body, "node")?;
            let enabled = required_bool(body, "enabled")?;
            let reply = state
                .actions
                .set_auto_update(AutoUpdateRequest { node, enabled })
                .await?;
            Ok(serde_json::json!({ "ok": true, "nix": reply.nix }).to_string())
        }
        Route::ActionIncusSnapshot => {
            let node = required_string(body, "node")?;
            let name = required_string(body, "name")?;
            let label = required_string(body, "label")?;
            let reply = state
                .actions
                .incus_snapshot(IncusSnapshotRequest { node, name, label })
                .await?;
            Ok(serde_json::json!({ "job_id": reply.job_id }).to_string())
        }
        Route::ActionIncusRestore => {
            let node = required_string(body, "node")?;
            let name = required_string(body, "name")?;
            let snapshot = required_string(body, "snapshot")?;
            let reply = state
                .actions
                .incus_restore(IncusRestoreRequest {
                    node,
                    name,
                    snapshot,
                })
                .await?;
            Ok(serde_json::json!({ "job_id": reply.job_id }).to_string())
        }
        Route::ActionIncusUpdate => {
            let node = required_string(body, "node")?;
            let name = required_string(body, "name")?;
            let target_sha = optional_string(body, "target_sha")?;
            let reply = state
                .actions
                .incus_update(IncusUpdateRequest {
                    node,
                    name,
                    target_sha,
                })
                .await?;
            Ok(serde_json::json!({ "job_id": reply.job_id }).to_string())
        }
        _ => Err(ActionError::NotFound("unknown action".to_string())),
    }
}

fn required_string(body: &serde_json::Value, key: &str) -> Result<String, ActionError> {
    let val = body
        .get(key)
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ActionError::BadRequest(format!("missing or empty `{key}`")))?;
    Ok(val.to_string())
}

fn optional_string(body: &serde_json::Value, key: &str) -> Result<Option<String>, ActionError> {
    match body.get(key) {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(serde_json::Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                Ok(None)
            } else {
                Ok(Some(trimmed.to_string()))
            }
        }
        Some(_) => Err(ActionError::BadRequest(format!("`{key}` must be a string"))),
    }
}

fn required_bool(body: &serde_json::Value, key: &str) -> Result<bool, ActionError> {
    body.get(key)
        .and_then(serde_json::Value::as_bool)
        .ok_or_else(|| ActionError::BadRequest(format!("missing boolean `{key}`")))
}

fn optional_u64(body: &serde_json::Value, key: &str) -> Result<Option<u64>, ActionError> {
    match body.get(key) {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(value) => value.as_u64().map(Some).ok_or_else(|| {
            ActionError::BadRequest(format!("`{key}` must be a non-negative integer"))
        }),
    }
}

fn parse_content_length(head: &str) -> Result<usize, BodyReadError> {
    let mut found: Option<usize> = None;
    for line in head.split("\r\n").skip(1) {
        if line.is_empty() {
            break;
        }
        let Some((name, val)) = line.split_once(':') else {
            continue;
        };
        let name = name.trim();
        let val = val.trim();
        if name.eq_ignore_ascii_case("transfer-encoding") {
            return Err(BodyReadError::BadRequest(
                "transfer-encoding is not supported",
            ));
        }
        if name.eq_ignore_ascii_case("content-length") {
            if val.is_empty() || !val.bytes().all(|b| b.is_ascii_digit()) {
                return Err(BodyReadError::BadRequest("invalid content-length"));
            }
            let parsed = val
                .parse::<usize>()
                .map_err(|_| BodyReadError::BadRequest("invalid content-length"))?;
            if let Some(prev) = found
                && prev != parsed
            {
                return Err(BodyReadError::BadRequest("conflicting content-length"));
            }
            if parsed > MAX_BODY_BYTES {
                return Err(BodyReadError::TooLarge);
            }
            found = Some(parsed);
        }
    }
    Ok(found.unwrap_or(0))
}

async fn read_bounded_body(
    stream: &mut TcpStream,
    head: &str,
    already_read: &[u8],
) -> Result<Vec<u8>, BodyReadError> {
    let content_length = parse_content_length(head)?;
    if content_length == 0 {
        return Ok(Vec::new());
    }
    let mut body = Vec::with_capacity(content_length);
    let take = already_read.len().min(content_length);
    body.extend_from_slice(&already_read[..take]);
    let mut chunk = [0u8; 4096];
    let body_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while body.len() < content_length {
        let remaining = content_length - body.len();
        let slice_len = remaining.min(chunk.len());
        match tokio::time::timeout_at(body_deadline, stream.read(&mut chunk[..slice_len])).await {
            Ok(Ok(0)) | Err(_) | Ok(Err(_)) => {
                return Err(BodyReadError::BadRequest("incomplete request body"));
            }
            Ok(Ok(n)) => body.extend_from_slice(&chunk[..n]),
        }
    }
    Ok(body)
}

fn find_head_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|pos| pos + 4)
}

/// Extract `(method, path, optional_query)` from the HTTP request line.
fn request_line(head: &str) -> Option<(String, String, Option<String>)> {
    let line = head.split("\r\n").next()?;
    let mut parts = line.split_whitespace();
    let method = parts.next()?;
    let target = parts.next()?;
    let version = parts.next()?;
    if !version.starts_with("HTTP/") || parts.next().is_some() {
        return None;
    }
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), Some(q.to_string())),
        None => (target.to_string(), None),
    };
    Some((method.to_string(), path, query))
}

fn parse_offset_query(query: Option<&str>) -> Result<u64, &'static str> {
    let Some(q) = query else {
        return Ok(0);
    };
    for pair in q.split('&') {
        if pair.is_empty() {
            continue;
        }
        if pair == "offset" {
            return Err("invalid offset query param");
        }
        if let Some((k, v)) = pair.split_once('=')
            && k == "offset"
        {
            if v.is_empty() || !v.bytes().all(|b| b.is_ascii_digit()) {
                return Err("invalid offset query param");
            }
            return v.parse::<u64>().map_err(|_| "invalid offset query param");
        }
    }
    Ok(0)
}

fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return None;
            }
            let hi = hex_nibble(bytes[i + 1])?;
            let lo = hex_nibble(bytes[i + 2])?;
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn chunk_json(chunk: &JobLogChunk) -> serde_json::Value {
    serde_json::json!({
        "text": chunk.text,
        "next_offset": chunk.next_offset,
        "skipped": chunk.skipped,
        "status": chunk.status,
        "terminal": chunk.terminal,
        "exit_code": chunk.exit_code,
    })
}

fn status_reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Payload Too Large",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        _ => "Error",
    }
}

async fn write_response(
    stream: &mut TcpStream,
    status: u16,
    content_type: &str,
    body: &str,
) -> std::io::Result<()> {
    let reason = status_reason(status);
    let response = format!(
        "HTTP/1.1 {status} {reason}\r\n\
         Content-Type: {content_type}\r\n\
         Content-Length: {}\r\n\
         Cache-Control: no-store\r\n\
         Connection: close\r\n\
         \r\n",
        body.len()
    );
    stream.write_all(response.as_bytes()).await?;
    stream.write_all(body.as_bytes()).await?;
    stream.flush().await
}

async fn write_method_not_allowed(stream: &mut TcpStream, allow: &str) -> std::io::Result<()> {
    let body = "method not allowed";
    let response = format!(
        "HTTP/1.1 405 Method Not Allowed\r\n\
         Allow: {allow}\r\n\
         Content-Type: text/plain; charset=utf-8\r\n\
         Content-Length: {}\r\n\
         Cache-Control: no-store\r\n\
         Connection: close\r\n\
         \r\n",
        body.len()
    );
    stream.write_all(response.as_bytes()).await?;
    stream.write_all(body.as_bytes()).await?;
    stream.flush().await
}

async fn write_json_error(
    stream: &mut TcpStream,
    status: u16,
    message: &str,
) -> std::io::Result<()> {
    let body = serde_json::json!({ "error": message }).to_string();
    write_response(stream, status, "application/json", &body).await
}

async fn write_action_error(stream: &mut TcpStream, err: &ActionError) -> std::io::Result<()> {
    write_json_error(stream, err.status_code(), err.message()).await
}

async fn write_body_error(stream: &mut TcpStream, err: BodyReadError) -> std::io::Result<()> {
    match err {
        BodyReadError::BadRequest(msg) => write_json_error(stream, 400, msg).await,
        BodyReadError::TooLarge => write_json_error(stream, 413, "payload too large").await,
    }
}

async fn stream_job_logs(
    stream: &mut TcpStream,
    state: &ConsoleState,
    node: String,
    job_id: String,
    mut offset: u64,
) -> std::io::Result<()> {
    let first = match state
        .actions
        .tail_job(node.clone(), job_id.clone(), offset)
        .await
    {
        Ok(chunk) => chunk,
        Err(err) => return write_action_error(stream, &err).await,
    };

    let headers = "HTTP/1.1 200 OK\r\n\
                   Content-Type: text/event-stream\r\n\
                   Cache-Control: no-cache\r\n\
                   Connection: close\r\n\
                   \r\n";
    stream.write_all(headers.as_bytes()).await?;
    stream.flush().await?;

    let mut current = first;
    let mut last_status: Option<String> = None;
    let mut idle_ticks: u32 = 0;
    let mut scratch = [0u8; 64];
    loop {
        let status_changed = last_status.as_deref() != Some(current.status.as_str());
        if !current.text.is_empty() || current.skipped > 0 || status_changed {
            let data = chunk_json(&current).to_string();
            let frame = format!("event: log\ndata: {data}\n\n");
            stream.write_all(frame.as_bytes()).await?;
            stream.flush().await?;
            last_status = Some(current.status.clone());
            idle_ticks = 0;
        }
        offset = current.next_offset;
        if current.terminal {
            let data = chunk_json(&current).to_string();
            let frame = format!("event: done\ndata: {data}\n\n");
            stream.write_all(frame.as_bytes()).await?;
            stream.flush().await?;
            break;
        }
        idle_ticks = idle_ticks.saturating_add(1);
        if idle_ticks >= 300 {
            idle_ticks = 0;
            stream.write_all(b": keepalive\n\n").await?;
            stream.flush().await?;
        }
        tokio::select! {
            _ = tokio::time::sleep(STREAM_POLL_INTERVAL) => {}
            read_res = stream.read(&mut scratch) => {
                if matches!(read_res, Ok(0) | Err(_)) {
                    break;
                }
            }
        }
        match state
            .actions
            .tail_job(node.clone(), job_id.clone(), offset)
            .await
        {
            Ok(next) => current = next,
            Err(err) => {
                let data = serde_json::json!({ "error": err.message() }).to_string();
                let frame = format!("event: stream_error\ndata: {data}\n\n");
                let _ = stream.write_all(frame.as_bytes()).await;
                let _ = stream.flush().await;
                break;
            }
        }
    }
    Ok(())
}

async fn stream_events(stream: &mut TcpStream, state: &ConsoleState) -> std::io::Result<()> {
    let mut rx = state.updates.subscribe();
    let headers = "HTTP/1.1 200 OK\r\n\
                   Content-Type: text/event-stream\r\n\
                   Cache-Control: no-cache\r\n\
                   Connection: keep-alive\r\n\
                   \r\n";
    stream.write_all(headers.as_bytes()).await?;
    stream.write_all(b"event: hello\ndata: ready\n\n").await?;
    stream.flush().await?;

    let mut scratch = [0u8; 64];
    loop {
        tokio::select! {
            recv = tokio::time::timeout(Duration::from_secs(15), rx.recv()) => {
                match recv {
                    Ok(Ok(())) => {
                        if stream
                            .write_all(b"event: refresh\ndata: update\n\n")
                            .await
                            .is_err()
                        {
                            break;
                        }
                        if stream.flush().await.is_err() {
                            break;
                        }
                    }
                    Ok(Err(broadcast::error::RecvError::Lagged(_))) => continue,
                    Ok(Err(broadcast::error::RecvError::Closed)) => break,
                    Err(_) => {
                        if stream.write_all(b": keepalive\n\n").await.is_err() {
                            break;
                        }
                        if stream.flush().await.is_err() {
                            break;
                        }
                    }
                }
            }
            read_res = stream.read(&mut scratch) => {
                if matches!(read_res, Ok(0) | Err(_)) {
                    break;
                }
            }
        }
    }
    Ok(())
}
