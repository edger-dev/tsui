//! `hub-console` — standalone read-only fleet console binary.
//!
//! Environment:
//! - `HUB_ADDR` (required) — hub address, e.g. `127.0.0.1:15400`.
//! - `HUB_AUTH_TOKEN` (optional) — consumer authentication token.
//! - `HUB_CONSOLE_LISTEN` (optional, default `127.0.0.1:8090`) — HTTP listen
//!   address for the console UI.
//!
//! Connects to the hub as a `ConsumerApiClient`, follows `fleet.` retained
//! events and topology into a shared `FleetStore`, and serves `tsui-web`.
//!
//! implements: 37ef18047916b2072666d2d3fd6265987957ef748049a99ba17e022ab3a85e8f@37ef18047916b2072666d2d3fd6265987957ef748049a99ba17e022ab3a85e8f
//! task: 864cdeebb1e3523efb4b0016c5ada14b8a6f95ab29cb3b70ffb61c25e63b66f4@864cdeebb1e3523efb4b0016c5ada14b8a6f95ab29cb3b70ffb61c25e63b66f4

use std::sync::Arc;

use hub_console::{Config, run_subscriber};
use tokio::net::TcpListener;
use tokio::sync::{RwLock, broadcast};
use tsui_core::fleet::FleetStore;
use tsui_web::ConsoleState;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = Config::from_env(|key| std::env::var(key).ok())?;
    let store = Arc::new(RwLock::new(FleetStore::new()));
    let (updates, _rx) = broadcast::channel(64);

    let listener = TcpListener::bind(&config.listen).await?;
    let listen_addr = listener.local_addr()?;
    println!(
        "hub-console: dialing hub {} and serving http://{listen_addr}",
        config.hub_addr
    );

    let subscriber = tokio::spawn(run_subscriber(
        config.hub_addr.clone(),
        config.auth_token.clone(),
        Arc::clone(&store),
        updates.clone(),
    ));
    let state = ConsoleState {
        store: Arc::clone(&store),
        updates,
    };
    let server = tokio::spawn(tsui_web::serve(listener, state));

    tokio::select! {
        _ = subscriber => {},
        _ = server => {},
    }
    Ok(())
}
