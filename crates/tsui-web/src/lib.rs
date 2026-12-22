//! STUB web crate (tests commit).
use std::sync::Arc;
use tokio::sync::{RwLock, broadcast};

pub struct ConsoleState {
    pub store: Arc<RwLock<tsui_core::fleet::FleetStore>>,
    pub updates: broadcast::Sender<()>,
}
pub fn render_html(_view: &tsui_core::ui::View) -> String { String::new() }
pub async fn serve(_listener: tokio::net::TcpListener, _state: ConsoleState) {}
