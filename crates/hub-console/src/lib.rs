//! STUB hub-console library (tests commit).
use std::sync::Arc;
use tokio::sync::{RwLock, broadcast};
use tsui_core::fleet::FleetStore;

pub async fn run_subscriber(
    _hub_addr: String,
    _auth_token: Option<String>,
    _store: Arc<RwLock<FleetStore>>,
    _updates: broadcast::Sender<()>,
) {
}
