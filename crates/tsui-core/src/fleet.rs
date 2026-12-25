//! Fleet state reducer for `tsui-core`.
//!
//! [`FleetStore`] is a pure, transport-agnostic projection of what the hub
//! reports: who is connected right now (`apply_topology_*`) and the latest
//! retained `fleet.<node>.<cell>` snapshots (`apply_fleet_event`).
//!
//! [`overview`](FleetStore::overview) correlates hosts and containers
//! client-side: whenever a host's Incus list names a container with
//! `self_node_id: Some(child_id)`, that child node is nested under the
//! container entry and omitted from the top-level host list — never duplicated.
//!
//! [`render_view`] projects the [`FleetOverview`] into the generic [`View`] IR.
//!
//! implements: 1883cbf4100f87096e5c7c99cea2ee950adb71bb3e46f2aea041e2667556cc64@1883cbf4100f87096e5c7c99cea2ee950adb71bb3e46f2aea041e2667556cc64
//! implements: 37ef18047916b2072666d2d3fd6265987957ef748049a99ba17e022ab3a85e8f@37ef18047916b2072666d2d3fd6265987957ef748049a99ba17e022ab3a85e8f
//! implements: 2c76289333cf3528feaee872baf0b4e60c99a7e794aa0eda042b14ac640af5b6@2c76289333cf3528feaee872baf0b4e60c99a7e794aa0eda042b14ac640af5b6
//! task: 864cdeebb1e3523efb4b0016c5ada14b8a6f95ab29cb3b70ffb61c25e63b66f4@864cdeebb1e3523efb4b0016c5ada14b8a6f95ab29cb3b70ffb61c25e63b66f4
//! task: 8b7e716b4410992ed5ee4be761bf0b63cbff8f73061f8ea187486592f5263bb4@8b7e716b4410992ed5ee4be761bf0b63cbff8f73061f8ea187486592f5263bb4
//! implements: cfbe65370ed2d90c29bdafb85751b042af46cb7e2b25938b0cbbf88a3e46a56a@cfbe65370ed2d90c29bdafb85751b042af46cb7e2b25938b0cbbf88a3e46a56a
//! task: a853e5055f4a4e47940074b0104796117be9f2aa03ebfdddd3d84913b997eab3@a853e5055f4a4e47940074b0104796117be9f2aa03ebfdddd3d84913b997eab3
//! implements: 9a395e15b917ebe4cabe84cb43b9a102f4bc1d7be91f8e2a39fda59fb7408ba0@9a395e15b917ebe4cabe84cb43b9a102f4bc1d7be91f8e2a39fda59fb7408ba0
//! task: 7611607e225eb220a0b41ed4151d67fa9d240c3754e12cae2196ec934bf3aacb@7611607e225eb220a0b41ed4151d67fa9d240c3754e12cae2196ec934bf3aacb

use std::collections::{BTreeMap, BTreeSet};

use moco_incus::schema::{ContainerKind, ContainerState, ContainerStatus};
use moco_nix::schema::NixStatus;
use moco_repo::schema::RepoStatus;

use crate::ui::{
    ActionField, ActionKind, ActionSpec, Badge, Block, Cell, KeyValue, Row, Section, StatusTone,
    Table, View,
};

/// The fleet cell kinds `hub-console` knows how to decode from
/// `fleet.<node>.<cell>` topics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CellKind {
    /// `moco-repo` git status snapshot.
    Repo,
    /// `moco-nix` Nix generation snapshot.
    Nix,
    /// `moco-incus` host-side Incus container snapshot.
    Incus,
}

impl CellKind {
    /// Parse the `<cell>` suffix of a `fleet.<node>.<cell>` topic.
    pub fn from_topic_suffix(suffix: &str) -> Option<Self> {
        match suffix {
            "repo" => Some(CellKind::Repo),
            "nix" => Some(CellKind::Nix),
            "incus" => Some(CellKind::Incus),
            _ => None,
        }
    }
}

/// A connected node as reported by the hub topology (or the console's seed).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeRef {
    /// Stable node id.
    pub node_id: String,
    /// Link labels currently connected for the node.
    pub links: Vec<String>,
}

/// One change to the live topology, mirroring `hub_protocol::TopologyEvent`
/// without depending on the hub protocol crate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TopologyChange {
    /// A node's first link connected: the node is visible.
    NodeConnected(NodeRef),
    /// A node's last link dropped: the node is offline.
    NodeDisconnected(String),
    /// An additional link connected under an already-visible node.
    LinkConnected {
        /// The node the link belongs to.
        node_id: String,
        /// The link label.
        link: String,
    },
    /// One link of a still-connected node dropped.
    LinkDisconnected {
        /// The node the link belongs to.
        node_id: String,
        /// The link label.
        link: String,
    },
}

/// Decoded snapshot state for one cell of one node.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CellState {
    /// The decoded repos snapshot (repo cell only).
    pub repos: Option<Vec<RepoStatus>>,
    /// The decoded Nix snapshot (nix cell only).
    pub nix: Option<NixStatus>,
    /// The decoded containers snapshot (incus cell only).
    pub incus: Option<Vec<ContainerStatus>>,
    /// Why the last payload for this cell could not be decoded.
    pub decode_error: Option<String>,
}

impl CellState {
    /// Whether any payload has ever been stored for this cell.
    pub fn is_present(&self) -> bool {
        self.repos.is_some()
            || self.nix.is_some()
            || self.incus.is_some()
            || self.decode_error.is_some()
    }
}

/// All tracked state for one node id.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NodeState {
    /// Whether the node currently has at least one connected link.
    pub online: bool,
    /// The most recent event timestamp seen for this node (Unix ms).
    pub last_seen_unix_ms: Option<u64>,
    /// The links currently connected for this node.
    pub links: Vec<String>,
    /// Per-cell decoded snapshots (and decode errors).
    pub cells: BTreeMap<CellKind, CellState>,
}

/// A container entry in a node's overview, with its correlated child node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerEntry {
    /// The container name.
    pub name: String,
    /// Running / stopped / frozen / other.
    pub state: ContainerState,
    /// Container IPs as reported by Incus.
    pub ips: Vec<String>,
    /// The container's workload kind.
    pub kind: ContainerKind,
    /// The node id this container correlates to, when reported.
    pub self_node_id: Option<String>,
    /// The correlated child node overview, when the container names one.
    pub nested: Option<Box<NodeOverview>>,
}

/// The correlated view of one node: its presence plus its decoded snapshots.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NodeOverview {
    /// The node id.
    pub node_id: String,
    /// Whether the node is currently connected.
    pub online: bool,
    /// The most recent event timestamp seen for this node (Unix ms).
    pub last_seen_unix_ms: Option<u64>,
    /// Connected link labels.
    pub links: Vec<String>,
    /// The latest repos snapshot, if any.
    pub repos: Option<Vec<RepoStatus>>,
    /// The latest Nix snapshot, if any.
    pub nix: Option<NixStatus>,
    /// The latest containers, with any correlated child nodes nested under
    /// their `self_node_id` entries.
    pub incus: Option<Vec<ContainerEntry>>,
    /// The most recent decode error across this node's cells, if any.
    pub decode_error: Option<String>,
}

/// The whole fleet: top-level hosts, with container nodes nested under their
/// parent host.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FleetOverview {
    /// Top-level host nodes, sorted by node id.
    pub nodes: Vec<NodeOverview>,
}

/// The pure fleet state reducer.
#[derive(Debug, Clone, Default)]
pub struct FleetStore {
    nodes: BTreeMap<String, NodeState>,
}

impl FleetStore {
    /// An empty store.
    pub fn new() -> Self {
        Self::default()
    }

    /// Read-only access to one node's tracked state.
    pub fn node_state(&self, node_id: &str) -> Option<&NodeState> {
        self.nodes.get(node_id)
    }

    /// Every tracked node id, sorted.
    pub fn node_ids(&self) -> Vec<&str> {
        self.nodes.keys().map(String::as_str).collect()
    }

    /// Replace presence with a topology snapshot: listed nodes become online
    /// with those links; unlisted nodes become offline while keeping their
    /// last-seen timestamp and snapshots.
    pub fn apply_topology_snapshot(&mut self, nodes: &[NodeRef], ts_unix_ms: u64) {
        for state in self.nodes.values_mut() {
            state.online = false;
            state.links.clear();
        }
        for node in nodes {
            let state = self.nodes.entry(node.node_id.clone()).or_default();
            state.online = true;
            state.links = dedup_links(&node.links);
            stamp(&mut state.last_seen_unix_ms, ts_unix_ms);
        }
    }

    /// Apply one live topology change.
    pub fn apply_topology_event(&mut self, event: &TopologyChange) {
        match event {
            TopologyChange::NodeConnected(node) => {
                let state = self.nodes.entry(node.node_id.clone()).or_default();
                state.online = true;
                state.links = dedup_links(&node.links);
            }
            TopologyChange::NodeDisconnected(node_id) => {
                if let Some(state) = self.nodes.get_mut(node_id) {
                    state.online = false;
                    state.links.clear();
                }
            }
            TopologyChange::LinkConnected { node_id, link } => {
                let state = self.nodes.entry(node_id.clone()).or_default();
                state.online = true;
                if !state.links.iter().any(|l| l == link) {
                    state.links.push(link.clone());
                    state.links.sort();
                }
            }
            TopologyChange::LinkDisconnected { node_id, link } => {
                if let Some(state) = self.nodes.get_mut(node_id) {
                    state.links.retain(|l| l != link);
                    // The hub only emits NodeDisconnected when a node's last
                    // link drops; a single link drop keeps the node visible.
                }
            }
        }
    }

    /// Apply one `fleet.<node>.<cell>` event.
    ///
    /// - An empty payload deletes that cell's snapshot (retained delete).
    /// - A non-empty payload decodes with the owning `moco-*` cell's
    ///   `wire::decode`; a decode failure records a `decode_error` on that
    ///   cell without disturbing sibling cells or the previous value.
    /// - `last_seen_unix_ms` advances to the newest timestamp seen.
    ///
    /// Returns `true` when the topic named a known fleet cell.
    pub fn apply_fleet_event(
        &mut self,
        topic: &str,
        payload: &[u8],
        ts_unix_ms: u64,
        _retained: bool,
    ) -> bool {
        let Some((node_id, cell)) = parse_fleet_topic(topic) else {
            return false;
        };

        // A delete for a node we have never seen must not materialise a new
        // node: nothing is there to clear.
        if payload.is_empty() && !self.nodes.contains_key(node_id) {
            return true;
        }

        let state = self.nodes.entry(node_id.to_string()).or_default();
        let entry = state.cells.entry(cell).or_default();

        if payload.is_empty() {
            match cell {
                CellKind::Repo => entry.repos = None,
                CellKind::Nix => entry.nix = None,
                CellKind::Incus => entry.incus = None,
            }
            entry.decode_error = None;
            stamp(&mut state.last_seen_unix_ms, ts_unix_ms);
            // Bring an offline node back to nothing once its last snapshot is
            // gone: no cells to render means no node to show.
            self.prune_if_empty(node_id);
            return true;
        }

        let result: Result<(), String> = match cell {
            CellKind::Repo => {
                moco_repo::wire::decode::<moco_repo::wire::StatusReply>(payload).map(|reply| {
                    entry.repos = Some(reply.repos);
                })
            }
            CellKind::Nix => {
                moco_nix::wire::decode::<moco_nix::wire::StatusReply>(payload).map(|nix| {
                    entry.nix = Some(nix);
                })
            }
            CellKind::Incus => moco_incus::wire::decode::<moco_incus::wire::StatusReply>(payload)
                .map(|reply| {
                    entry.incus = Some(reply.containers);
                }),
        };
        match result {
            Ok(()) => entry.decode_error = None,
            Err(err) => entry.decode_error = Some(err),
        }
        stamp(&mut state.last_seen_unix_ms, ts_unix_ms);
        true
    }

    /// Remove a node that is offline and has no cell snapshot or decode error
    /// left to show.
    ///
    /// Cancellation of the map entry is checked by re-reading the node after
    /// every mutation, so a node with any remaining cell (or one that is still
    /// online) is kept.
    fn prune_if_empty(&mut self, node_id: &str) {
        let Some(state) = self.nodes.get(node_id) else {
            return;
        };
        let empty = !state.online && state.cells.values().all(|cell| !cell.is_present());
        if empty {
            self.nodes.remove(node_id);
        }
    }

    /// Resolve a container's raw `self_node_id` for the known node ids, from
    /// the perspective of `host_id`.
    ///
    /// A publisher reports the child in its own namespace: an exact known id
    /// matches directly; a local host (no `::`) may report `<host>::<child>`,
    /// whose bare child is a known node; and a peered host (`<peer>::...`) may
    /// report a bare child that qualifies to `<peer>::<child>`. Returns `None`
    /// when nothing known matches or the resolution names the host itself.
    fn resolve_child_node_id(&self, host_id: &str, raw_child: &str) -> Option<String> {
        if raw_child != host_id && self.nodes.contains_key(raw_child) {
            return Some(raw_child.to_string());
        }
        if !host_id.contains("::") {
            let prefix = format!("{host_id}::");
            if let Some(local_child) = raw_child.strip_prefix(&prefix)
                && local_child != host_id
                && self.nodes.contains_key(local_child)
            {
                return Some(local_child.to_string());
            }
        }
        if let Some((peer, _)) = host_id.split_once("::")
            && !raw_child.contains("::")
        {
            let qualified = format!("{peer}::{raw_child}");
            if qualified != host_id && self.nodes.contains_key(&qualified) {
                return Some(qualified);
            }
        }
        None
    }

    /// Build the correlated fleet overview: top-level hosts plus nested
    /// container nodes.
    ///
    /// Any node named by a host's `incus` container `self_node_id` is attached
    /// to that container and removed from the top-level list, so a dev/agent
    /// container is never shown twice.
    pub fn overview(&self) -> FleetOverview {
        // Child node id -> host node id that names it in a container. A host
        // that is itself claimed as a child never claims someone in turn: that
        // keeps a mutual `self_node_id` cycle from hiding both nodes from the
        // top-level list. Nodes are visited in sorted order, so the decision is
        // deterministic.
        let mut child_map: BTreeMap<String, String> = BTreeMap::new();
        for (host_id, state) in &self.nodes {
            if child_map.contains_key(host_id) {
                continue;
            }
            if let Some(cell) = state.cells.get(&CellKind::Incus)
                && let Some(containers) = &cell.incus
            {
                for container in containers {
                    if let Some(child) = container
                        .self_node_id
                        .as_deref()
                        .and_then(|raw| self.resolve_child_node_id(host_id, raw))
                    {
                        child_map.entry(child).or_insert_with(|| host_id.clone());
                    }
                }
            }
        }

        let mut nodes: Vec<NodeOverview> = Vec::new();
        for id in self.nodes.keys() {
            if child_map.contains_key(id) {
                continue;
            }
            let mut overview = self.node_overview(id);
            if let Some(cell) = self
                .nodes
                .get(id)
                .and_then(|s| s.cells.get(&CellKind::Incus))
                && let Some(containers) = &cell.incus
            {
                let entries = containers
                    .iter()
                    .map(|container| {
                        let nested = container
                            .self_node_id
                            .as_deref()
                            .and_then(|raw| self.resolve_child_node_id(id, raw))
                            .map(|child| Box::new(self.node_overview(&child)));
                        ContainerEntry {
                            name: container.name.clone(),
                            state: container.state,
                            ips: container.ips.clone(),
                            kind: container.kind,
                            self_node_id: container.self_node_id.clone(),
                            nested,
                        }
                    })
                    .collect();
                overview.incus = Some(entries);
            }
            nodes.push(overview);
        }
        FleetOverview { nodes }
    }

    fn node_overview(&self, node_id: &str) -> NodeOverview {
        let Some(state) = self.nodes.get(node_id) else {
            return NodeOverview {
                node_id: node_id.to_string(),
                ..NodeOverview::default()
            };
        };
        let mut repos = None;
        let mut nix = None;
        let mut decode_error = None;
        for (kind, cell) in &state.cells {
            match kind {
                CellKind::Repo => {
                    if repos.is_none() {
                        repos = cell.repos.clone();
                    }
                }
                CellKind::Nix => {
                    if nix.is_none() {
                        nix = cell.nix.clone();
                    }
                }
                CellKind::Incus => {}
            }
            if decode_error.is_none()
                && let Some(err) = &cell.decode_error
            {
                decode_error = Some(err.clone());
            }
        }
        NodeOverview {
            node_id: node_id.to_string(),
            online: state.online,
            last_seen_unix_ms: state.last_seen_unix_ms,
            links: state.links.clone(),
            repos,
            nix,
            incus: None,
            decode_error,
        }
    }
}

/// Split a `fleet.<node>.<cell>` topic into its node id and cell kind.
///
/// Node ids may contain dots, so the cell is the final segment and the node id
/// is everything between `fleet.` and the final dot.
fn parse_fleet_topic(topic: &str) -> Option<(&str, CellKind)> {
    let rest = topic.strip_prefix("fleet.")?;
    let (node_id, cell_suffix) = rest.rsplit_once('.')?;
    if node_id.is_empty() {
        return None;
    }
    let cell = CellKind::from_topic_suffix(cell_suffix)?;
    Some((node_id, cell))
}

fn dedup_links(links: &[String]) -> Vec<String> {
    let set: BTreeSet<String> = links.iter().cloned().collect();
    set.into_iter().collect()
}

fn stamp(slot: &mut Option<u64>, ts_unix_ms: u64) {
    if ts_unix_ms == 0 {
        return;
    }
    *slot = Some(slot.map_or(ts_unix_ms, |prev| prev.max(ts_unix_ms)));
}

/// Offline nodes in an overview — useful for a "stale" summary.
pub fn stale_nodes(nodes: &[NodeOverview], _now_ms: u64) -> Vec<&NodeOverview> {
    nodes.iter().filter(|n| !n.online).collect()
}

/// The nodes currently online in an overview.
pub fn online_nodes(nodes: &[NodeOverview]) -> Vec<&NodeOverview> {
    nodes.iter().filter(|n| n.online).collect()
}

/// Project a [`FleetOverview`] into the generic [`View`] IR.
///
/// The first section is a summary of badges (online, offline, dirty repos,
/// containers); each host then gets its own section with its repos table, Nix
/// generation key-values, and containers table (nested child nodes included).
pub fn render_view(overview: &FleetOverview) -> View {
    let mut view = View::new("Tsui Fleet");
    let online = overview.nodes.iter().filter(|n| n.online).count();
    let offline = overview.nodes.len().saturating_sub(online);
    let dirty = overview
        .nodes
        .iter()
        .filter_map(|n| n.repos.as_ref())
        .flatten()
        .filter(|r| r.dirty)
        .count();
    let containers: usize = overview
        .nodes
        .iter()
        .filter_map(|n| n.incus.as_ref())
        .map(Vec::len)
        .sum();

    view.push_section(Section {
        id: "summary".into(),
        title: "Fleet".into(),
        blocks: vec![
            Block::Badge(Badge {
                label: format!("{online} online"),
                tone: if online > 0 {
                    StatusTone::Ok
                } else {
                    StatusTone::Neutral
                },
            }),
            Block::Badge(Badge {
                label: format!("{offline} offline"),
                tone: if offline > 0 {
                    StatusTone::Danger
                } else {
                    StatusTone::Neutral
                },
            }),
            Block::Badge(Badge {
                label: format!("{dirty} dirty"),
                tone: if dirty > 0 {
                    StatusTone::Warn
                } else {
                    StatusTone::Ok
                },
            }),
            Block::Badge(Badge {
                label: format!("{containers} containers"),
                tone: StatusTone::Neutral,
            }),
        ],
    });

    for node in &overview.nodes {
        view.push_section(node_section(node));
    }
    view
}

fn node_section(node: &NodeOverview) -> Section {
    let mut blocks = Vec::new();
    if node.online {
        blocks.push(Block::Badge(Badge {
            label: "online".into(),
            tone: StatusTone::Ok,
        }));
    } else {
        let label = match node.last_seen_unix_ms {
            Some(ts) => format!("offline · last seen {ts}"),
            None => "offline".into(),
        };
        blocks.push(Block::Badge(Badge {
            label,
            tone: StatusTone::Danger,
        }));
    }
    if let Some(err) = &node.decode_error {
        blocks.push(Block::KeyValue(KeyValue {
            key: "decode error".into(),
            value: err.clone(),
            tone: Some(StatusTone::Danger),
        }));
    }
    if !node.links.is_empty() {
        blocks.push(Block::KeyValue(KeyValue {
            key: "links".into(),
            value: node.links.join(", "),
            tone: None,
        }));
    }
    if let Some(repos) = &node.repos {
        blocks.push(Block::Table(Table {
            caption: "Repos".into(),
            columns: vec![
                "name".into(),
                "branch".into(),
                "head".into(),
                "state".into(),
            ],
            rows: repos.iter().map(repo_row).collect(),
        }));
        for repo in repos {
            blocks.push(repo_actions(&node.node_id, repo));
        }
    }
    if let Some(nix) = &node.nix {
        blocks.extend(nix_blocks(nix));
        if let Some(pending) = &nix.pending_rollback {
            blocks.extend(pending_rollback_blocks(pending));
        }
        blocks.push(nix_actions(&node.node_id, nix));
    }
    if let Some(containers) = &node.incus {
        blocks.push(container_table(containers));
        for container in containers {
            blocks.push(container_actions(&node.node_id, container));
        }
    }
    Section {
        id: format!("node-{}", node.node_id),
        title: node.node_id.clone(),
        blocks,
    }
}

fn repo_actions(node_id: &str, repo: &RepoStatus) -> Block {
    let next_auto_sync = (!repo.auto_sync).to_string();
    let auto_sync_label = if repo.auto_sync {
        "Auto-Sync: On"
    } else {
        "Auto-Sync: Off"
    };
    Block::Actions {
        title: format!("Repo: {}", repo.name),
        actions: vec![
            ActionSpec {
                id: format!("repo-fetch-{node_id}-{}", repo.name),
                label: "Fetch".into(),
                action: "fetch".into(),
                kind: ActionKind::Trigger,
                tone: StatusTone::Neutral,
                fields: vec![
                    ActionField::hidden("node", node_id),
                    ActionField::hidden("name", &repo.name),
                ],
                opens_drawer: false,
            },
            ActionSpec {
                id: format!("repo-sync-{node_id}-{}", repo.name),
                label: "Sync".into(),
                action: "sync".into(),
                kind: ActionKind::Trigger,
                tone: StatusTone::Ok,
                fields: vec![
                    ActionField::hidden("node", node_id),
                    ActionField::hidden("name", &repo.name),
                    ActionField::text("target_sha", "Target SHA", "optional SHA", false),
                ],
                opens_drawer: true,
            },
            ActionSpec {
                id: format!("repo-auto-sync-{node_id}-{}", repo.name),
                label: auto_sync_label.into(),
                action: "auto-sync".into(),
                kind: ActionKind::Toggle {
                    enabled: repo.auto_sync,
                },
                tone: if repo.auto_sync {
                    StatusTone::Ok
                } else {
                    StatusTone::Neutral
                },
                fields: vec![
                    ActionField::hidden("node", node_id),
                    ActionField::hidden("name", &repo.name),
                    ActionField::hidden("enabled", next_auto_sync),
                ],
                opens_drawer: false,
            },
        ],
    }
}

fn nix_scope_options() -> Vec<(String, String)> {
    vec![
        ("system".into(), "System".into()),
        ("home_manager".into(), "Home Manager".into()),
        ("both".into(), "Both".into()),
    ]
}

fn nix_actions(node_id: &str, nix: &NixStatus) -> Block {
    let next_auto_update = (!nix.auto_update).to_string();
    let auto_update_label = if nix.auto_update {
        "Auto-Update: On"
    } else {
        "Auto-Update: Off"
    };
    let mut actions = vec![
        ActionSpec {
            id: format!("nix-dry-build-{node_id}"),
            label: "Dry Build".into(),
            action: "nix-update".into(),
            kind: ActionKind::Trigger,
            tone: StatusTone::Neutral,
            fields: vec![
                ActionField::hidden("node", node_id),
                ActionField::hidden("dry_build_only", "true"),
                ActionField::select("scope", "Scope", nix_scope_options(), "system"),
                ActionField::text("target_sha", "Target SHA", "optional SHA", false),
            ],
            opens_drawer: true,
        },
        ActionSpec {
            id: format!("nix-update-{node_id}"),
            label: "Update to SHA".into(),
            action: "nix-update".into(),
            kind: ActionKind::Trigger,
            tone: StatusTone::Warn,
            fields: vec![
                ActionField::hidden("node", node_id),
                ActionField::hidden("dry_build_only", "false"),
                ActionField::select("scope", "Scope", nix_scope_options(), "system"),
                ActionField::text("target_sha", "Target SHA", "optional SHA", false),
                ActionField::text(
                    "rollback_timeout_secs",
                    "Rollback timeout (s)",
                    "optional Tier 2 rollback timeout",
                    false,
                ),
            ],
            opens_drawer: true,
        },
        ActionSpec {
            id: format!("nix-auto-update-{node_id}"),
            label: auto_update_label.into(),
            action: "auto-update".into(),
            kind: ActionKind::Toggle {
                enabled: nix.auto_update,
            },
            tone: if nix.auto_update {
                StatusTone::Ok
            } else {
                StatusTone::Neutral
            },
            fields: vec![
                ActionField::hidden("node", node_id),
                ActionField::hidden("enabled", next_auto_update),
            ],
            opens_drawer: false,
        },
    ];
    if let Some(job_id) = nix
        .active_job_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
    {
        actions.push(ActionSpec {
            id: format!("nix-job-logs-{node_id}"),
            label: "View Job Logs".into(),
            action: "job-logs".into(),
            kind: ActionKind::OpenJobLogs,
            tone: StatusTone::Warn,
            fields: vec![
                ActionField::hidden("node", node_id),
                ActionField::hidden("job_id", job_id),
            ],
            opens_drawer: true,
        });
    }
    if let Some(pending) = &nix.pending_rollback {
        actions.push(confirm_action(node_id, pending));
    }
    Block::Actions {
        title: "Nix".into(),
        actions,
    }
}

fn container_actions(node_id: &str, container: &ContainerEntry) -> Block {
    Block::Actions {
        title: format!("Container: {}", container.name),
        actions: vec![
            ActionSpec {
                id: format!("incus-snapshot-{node_id}-{}", container.name),
                label: "Snapshot".into(),
                action: "incus-snapshot".into(),
                kind: ActionKind::Trigger,
                tone: StatusTone::Neutral,
                fields: vec![
                    ActionField::hidden("node", node_id),
                    ActionField::hidden("name", &container.name),
                    ActionField::text("label", "Label", "snapshot label", true),
                ],
                opens_drawer: true,
            },
            ActionSpec {
                id: format!("incus-restore-{node_id}-{}", container.name),
                label: "Restore".into(),
                action: "incus-restore".into(),
                kind: ActionKind::Trigger,
                tone: StatusTone::Warn,
                fields: vec![
                    ActionField::hidden("node", node_id),
                    ActionField::hidden("name", &container.name),
                    ActionField::text("snapshot", "Snapshot", "snapshot name", true),
                ],
                opens_drawer: true,
            },
            ActionSpec {
                id: format!("incus-update-{node_id}-{}", container.name),
                label: "Update".into(),
                action: "incus-update".into(),
                kind: ActionKind::Trigger,
                tone: StatusTone::Ok,
                fields: vec![
                    ActionField::hidden("node", node_id),
                    ActionField::hidden("name", &container.name),
                    ActionField::text("target_sha", "Target SHA", "optional SHA", false),
                ],
                opens_drawer: true,
            },
        ],
    }
}

fn repo_row(repo: &RepoStatus) -> Row {
    let sha: String = repo.head_sha.chars().take(7).collect();
    Row::new(vec![
        Cell::plain(repo.name.clone()),
        Cell::plain(repo.branch.clone()),
        Cell::plain(format!("{sha} {}", repo.head_subject)),
        Cell::toned(
            if repo.dirty { "dirty" } else { "clean" },
            if repo.dirty {
                StatusTone::Warn
            } else {
                StatusTone::Ok
            },
        ),
    ])
}

fn nix_blocks(nix: &NixStatus) -> Vec<Block> {
    let mut blocks = vec![Block::KeyValue(KeyValue {
        key: "platform".into(),
        value: format!("{:?}", nix.platform),
        tone: None,
    })];
    if let Some(system) = &nix.system {
        blocks.push(Block::KeyValue(KeyValue {
            key: "nix generation".into(),
            value: format!("{} ({})", system.generation, system.label),
            tone: Some(StatusTone::Ok),
        }));
    }
    if let Some(hm) = &nix.home_manager {
        blocks.push(Block::KeyValue(KeyValue {
            key: "home manager generation".into(),
            value: format!("{} ({})", hm.generation, hm.label),
            tone: Some(StatusTone::Ok),
        }));
    }
    blocks.push(Block::KeyValue(KeyValue {
        key: "auto update".into(),
        value: if nix.auto_update { "on" } else { "off" }.into(),
        tone: None,
    }));
    if let Some(job) = &nix.active_job_id {
        blocks.push(Block::KeyValue(KeyValue {
            key: "active job".into(),
            value: job.clone(),
            tone: Some(StatusTone::Warn),
        }));
    }
    blocks
}

fn pending_rollback_blocks(pending: &moco_nix::schema::PendingRollbackInfo) -> Vec<Block> {
    vec![
        Block::KeyValue(KeyValue {
            key: "rollback timer".into(),
            value: pending.timer_unit.clone(),
            tone: Some(StatusTone::Warn),
        }),
        Block::KeyValue(KeyValue {
            key: "rollback deadline".into(),
            value: pending.deadline_unix_secs.to_string(),
            tone: Some(StatusTone::Warn),
        }),
        Block::KeyValue(KeyValue {
            key: "previous system".into(),
            value: pending.previous_system.clone(),
            tone: None,
        }),
        Block::KeyValue(KeyValue {
            key: "external confirm".into(),
            value: if pending.require_external_confirm {
                "required".into()
            } else {
                "auto".into()
            },
            tone: if pending.require_external_confirm {
                Some(StatusTone::Warn)
            } else {
                Some(StatusTone::Ok)
            },
        }),
    ]
}

fn confirm_action(node_id: &str, pending: &moco_nix::schema::PendingRollbackInfo) -> ActionSpec {
    let mut fields = vec![ActionField::hidden("node", node_id)];
    if pending.require_external_confirm {
        fields.push(ActionField::text(
            "token",
            "Confirmation token",
            "enter token",
            true,
        ));
    }
    ActionSpec {
        id: format!("nix-confirm-{node_id}"),
        label: "Confirm Update".into(),
        action: "confirm".into(),
        kind: ActionKind::Trigger,
        tone: StatusTone::Warn,
        fields,
        opens_drawer: false,
    }
}

fn container_table(containers: &[ContainerEntry]) -> Block {
    let rows = containers
        .iter()
        .map(|container| {
            let state_label = format!("{:?}", container.state).to_lowercase();
            let tone = match container.state {
                ContainerState::Running => StatusTone::Ok,
                ContainerState::Stopped => StatusTone::Neutral,
                ContainerState::Frozen | ContainerState::Other => StatusTone::Warn,
            };
            let mut cells = vec![
                Cell::plain(container.name.clone()),
                Cell::toned(state_label, tone),
                Cell::plain(container.ips.join(", ")),
            ];
            if let Some(nested) = &container.nested {
                let mut summary = format!("{} node", nested.node_id);
                if let Some(repos) = &nested.repos {
                    let dirty = repos.iter().filter(|r| r.dirty).count();
                    summary.push_str(&format!(" · {} repos", repos.len()));
                    if dirty > 0 {
                        summary.push_str(&format!(" ({dirty} dirty)"));
                    }
                }
                if let Some(nix) = &nested.nix
                    && let Some(system) = &nix.system
                {
                    summary.push_str(&format!(" · gen {}", system.generation));
                }
                if let Some(nested_containers) = &nested.incus {
                    summary.push_str(&format!(" · {} containers", nested_containers.len()));
                }
                summary.push_str(if nested.online {
                    " · online"
                } else {
                    " · offline"
                });
                cells.push(Cell::plain(summary));
            } else {
                cells.push(Cell::plain(""));
            }
            Row::new(cells)
        })
        .collect();
    Block::Table(Table {
        caption: "Containers".into(),
        columns: vec!["name".into(), "state".into(), "ips".into(), "node".into()],
        rows,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_fleet_topic_keeps_qualified_peer_node_ids() {
        assert_eq!(
            parse_fleet_topic("fleet.edger::yolo.nix"),
            Some(("edger::yolo", CellKind::Nix))
        );
    }
}
