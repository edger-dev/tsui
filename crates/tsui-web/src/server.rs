//! Minimal async HTTP/1.1 server over `tokio::net::TcpListener`.
//!
//! One request per connection (`Connection: close`), except `/events`, which
//! upgrades to a Server-Sent Events stream and forwards `refresh` events from
//! the shared `tokio::sync::broadcast` channel until the client disconnects.
//!
//! implements: 1883cbf4100f87096e5c7c99cea2ee950adb71bb3e46f2aea041e2667556cc64@1883cbf4100f87096e5c7c99cea2ee950adb71bb3e46f2aea041e2667556cc64
//! task: 864cdeebb1e3523efb4b0016c5ada14b8a6f95ab29cb3b70ffb61c25e63b66f4@864cdeebb1e3523efb4b0016c5ada14b8a6f95ab29cb3b70ffb61c25e63b66f4

use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{RwLock, broadcast};
use tsui_core::fleet::FleetStore;

use crate::actions::{ActionHandler, ReadOnlyActions};
use crate::{fleet_json, render_html};

/// Maximum accepted HTTP POST body size (64 KiB).
pub const MAX_BODY_BYTES: usize = 64 * 1024;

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

async fn handle_connection(mut stream: TcpStream, state: Arc<ConsoleState>) {
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    // Read until the end of the request head (`\r\n\r\n`), bounded so a huge
    // or slow request cannot exhaust memory.
    let head_end = loop {
        if let Some(pos) = find_head_end(&buf) {
            break Some(pos);
        }
        if buf.len() > 16 * 1024 {
            break None;
        }
        match tokio::time::timeout(Duration::from_secs(5), stream.read(&mut chunk)).await {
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
    let Some((method, target)) = request_line(&head) else {
        let _ = write_response(&mut stream, 400, "text/plain; charset=utf-8", "bad request").await;
        return;
    };
    if method != "GET" {
        let _ = write_response(
            &mut stream,
            405,
            "text/plain; charset=utf-8",
            "method not allowed",
        )
        .await;
        return;
    }
    match Some(target.as_str()) {
        Some("/") => {
            let html = {
                let store = state.store.read().await;
                render_html(&tsui_core::fleet::render_view(&store.overview()))
            };
            let _ = write_response(&mut stream, 200, "text/html; charset=utf-8", &html).await;
        }
        Some("/api/fleet.json") => {
            let json = {
                let store = state.store.read().await;
                fleet_json(&store.overview())
            };
            let _ = write_response(&mut stream, 200, "application/json", &json).await;
        }
        Some("/healthz") => {
            let _ = write_response(&mut stream, 200, "text/plain; charset=utf-8", "ok").await;
        }
        Some("/events") => {
            let _ = stream_events(&mut stream, &state).await;
        }
        _ => {
            let _ =
                write_response(&mut stream, 404, "text/plain; charset=utf-8", "not found").await;
        }
    }
}

fn find_head_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|pos| pos + 4)
}

/// Extract the method and request target from the request line
/// (`GET <target> HTTP/1.1`), stripping any query string from the target.
fn request_line(head: &str) -> Option<(String, String)> {
    let line = head.lines().next()?;
    let mut parts = line.split_whitespace();
    let method = parts.next()?;
    let target = parts.next()?;
    Some((
        method.to_string(),
        target.split('?').next().unwrap_or(target).to_string(),
    ))
}

async fn write_response(
    stream: &mut TcpStream,
    status: u16,
    content_type: &str,
    body: &str,
) -> std::io::Result<()> {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        404 => "Not Found",
        405 => "Method Not Allowed",
        _ => "OK",
    };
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

    loop {
        match tokio::time::timeout(Duration::from_secs(15), rx.recv()).await {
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
                // Keepalive comment so an idle stream stays open.
                if stream.write_all(b": keepalive\n\n").await.is_err() {
                    break;
                }
                if stream.flush().await.is_err() {
                    break;
                }
            }
        }
    }
    Ok(())
}
