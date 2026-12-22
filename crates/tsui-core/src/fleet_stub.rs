//! STUB types for the fleet module so the tests commit compiles.
#![allow(dead_code)]
use crate::ui::{StatusTone, View};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CellKind {
    Repo,
    Nix,
    Incus,
}
#[derive(Debug, Clone)]
pub struct NodeRef {
    pub node_id: String,
    pub links: Vec<String>,
}
#[derive(Debug, Clone)]
pub enum TopologyChange {
    NodeConnected(NodeRef),
    NodeDisconnected(NodeIdStub),
    LinkConnected { node_id: String, link: String },
    LinkDisconnected { node_id: String, link: String },
}
pub type NodeIdStub = String;
#[derive(Debug, Clone, Default)]
pub struct NodeState {
    pub online: bool,
    pub last_seen_unix_ms: Option<u64>,
    pub links: Vec<String>,
    pub cells: std::collections::BTreeMap<CellKind, CellState>,
    pub nix: Option<moco_nix::NixStatus>,
}
#[derive(Debug, Clone, Default)]
pub struct CellState {
    pub decode_error: Option<String>,
}
#[derive(Debug, Clone, Default)]
pub struct FleetStore;
impl FleetStore {
    pub fn new() -> Self { Self }
    pub fn apply_fleet_event(&mut self, _topic: &str, _payload: &[u8], _ts: u64, _retained: bool) {}
    pub fn apply_topology_snapshot(&mut self, _nodes: &[NodeRef], _ts: u64) {}
    pub fn apply_topology_event(&mut self, _event: &TopologyChange) {}
    pub fn node_state(&self, _id: &str) -> Option<NodeState> { None }
    pub fn overview(&self) -> FleetOverview { FleetOverview::default() }
}
#[derive(Debug, Clone, Default)]
pub struct FleetOverview {
    pub nodes: Vec<NodeOverview>,
}
#[derive(Debug, Clone, Default)]
pub struct NodeOverview {
    pub node_id: String,
    pub online: bool,
    pub repos: Option<Vec<moco_repo::RepoStatus>>,
    pub nix: Option<moco_nix::NixStatus>,
    pub incus: Option<Vec<ContainerEntry>>,
    pub decode_error: Option<String>,
}
#[derive(Debug, Clone, Default)]
pub struct ContainerEntry {
    pub name: String,
    pub self_node_id: Option<String>,
    pub nested: Option<Box<NodeOverview>>,
}
pub fn render_view(_overview: &FleetOverview) -> View { View::default() }
pub fn stale_nodes(_nodes: &[NodeOverview], _now_ms: u64) -> Vec<&NodeOverview> { Vec::new() }
