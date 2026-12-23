//! `hub-console` — standalone fleet console binary with actions and live job logs.
//!
//! Environment:
//! - `HUB_ADDR` (required) — hub address, e.g. `127.0.0.1:15400`.
//! - `HUB_AUTH_TOKEN` (optional) — consumer authentication token.
//! - `HUB_CONSOLE_LISTEN` (optional, default `127.0.0.1:8090`) — HTTP listen
//!   address for the console UI.
//!
//! Connects to the hub as a `ConsumerApiClient`, follows `fleet.` retained
//! events and topology into a shared `FleetStore`, dispatches fleet actions
//! and `moco-job` log tails over routed RPCs, and serves `tsui-web`.
//!
//! implements: 37ef18047916b2072666d2d3fd6265987957ef748049a99ba17e022ab3a85e8f@37ef18047916b2072666d2d3fd6265987957ef748049a99ba17e022ab3a85e8f
//! implements: c93df334c916701b616af68104ea153266eb7e15deaee667f0e484c60b340e19@c93df334c916701b616af68104ea153266eb7e15deaee667f0e484c60b340e19
//! task: 864cdeebb1e3523efb4b0016c5ada14b8a6f95ab29cb3b70ffb61c25e63b66f4@864cdeebb1e3523efb4b0016c5ada14b8a6f95ab29cb3b70ffb61c25e63b66f4
//! task: 8b7e716b4410992ed5ee4be761bf0b63cbff8f73061f8ea187486592f5263bb4@8b7e716b4410992ed5ee4be761bf0b63cbff8f73061f8ea187486592f5263bb4

use std::sync::Arc;

use hub_console::{Config, HubActionHandler, SharedHubClient, run_subscriber_with_client};
use tokio::net::TcpListener;
use tokio::sync::{RwLock, broadcast};
use tsui_core::fleet::FleetStore;
use tsui_web::ConsoleState;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = Config::from_env(|key| std::env::var(key).ok())?;
    let store = Arc::new(RwLock::new(FleetStore::new()));
    let (updates, _rx) = broadcast::channel(64);
    let shared_client: SharedHubClient = Arc::new(RwLock::new(None));

    let listener = TcpListener::bind(&config.listen).await?;
    let listen_addr = listener.local_addr()?;
    println!(
        "hub-console: dialing hub {} and serving http://{listen_addr}",
        config.hub_addr
    );

    let subscriber = tokio::spawn(run_subscriber_with_client(
        config.hub_addr.clone(),
        config.auth_token.clone(),
        Arc::clone(&store),
        updates.clone(),
        Arc::clone(&shared_client),
    ));
    let actions = Arc::new(HubActionHandler::new(Arc::clone(&shared_client)));
    let state = ConsoleState::with_actions(Arc::clone(&store), updates, actions);
    let server = tokio::spawn(tsui_web::serve(listener, state));

    tokio::select! {
        _ = subscriber => {},
        _ = server => {},
    }
    Ok(())
}
