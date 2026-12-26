//! `hub-console` — the fleet console: dials `hub` as a `ConsumerApiClient`,
//! follows `fleet.` retained events and topology into a shared [`FleetStore`],
//! dispatches fleet actions and `moco-job` log reads over routed RPCs, and
//! serves `tsui-web`.
//!
//! Zero `kudo` dependency.
//!
//! implements: 37ef18047916b2072666d2d3fd6265987957ef748049a99ba17e022ab3a85e8f@37ef18047916b2072666d2d3fd6265987957ef748049a99ba17e022ab3a85e8f
//! implements: c93df334c916701b616af68104ea153266eb7e15deaee667f0e484c60b340e19@c93df334c916701b616af68104ea153266eb7e15deaee667f0e484c60b340e19
//! task: 864cdeebb1e3523efb4b0016c5ada14b8a6f95ab29cb3b70ffb61c25e63b66f4@864cdeebb1e3523efb4b0016c5ada14b8a6f95ab29cb3b70ffb61c25e63b66f4
//! task: 8b7e716b4410992ed5ee4be761bf0b63cbff8f73061f8ea187486592f5263bb4@8b7e716b4410992ed5ee4be761bf0b63cbff8f73061f8ea187486592f5263bb4
//! implements: cfbe65370ed2d90c29bdafb85751b042af46cb7e2b25938b0cbbf88a3e46a56a@cfbe65370ed2d90c29bdafb85751b042af46cb7e2b25938b0cbbf88a3e46a56a
//! task: a853e5055f4a4e47940074b0104796117be9f2aa03ebfdddd3d84913b997eab3@a853e5055f4a4e47940074b0104796117be9f2aa03ebfdddd3d84913b997eab3
//! implements: 9a395e15b917ebe4cabe84cb43b9a102f4bc1d7be91f8e2a39fda59fb7408ba0@9a395e15b917ebe4cabe84cb43b9a102f4bc1d7be91f8e2a39fda59fb7408ba0
//! task: 7611607e225eb220a0b41ed4151d67fa9d240c3754e12cae2196ec934bf3aacb@7611607e225eb220a0b41ed4151d67fa9d240c3754e12cae2196ec934bf3aacb
//! implements: 56001c2402c7110c4d340038898b6006a6bf9ddac92bde838fee15af2dfeea96@56001c2402c7110c4d340038898b6006a6bf9ddac92bde838fee15af2dfeea96
//! task: a3fb6ee4bfc727cd2d4dae1dad48582f28d2aa1f59d950200e99dbfb20e3a971@a3fb6ee4bfc727cd2d4dae1dad48582f28d2aa1f59d950200e99dbfb20e3a971

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub mod actions;

pub use actions::{HubActionHandler, SharedHubClient};

use hub_protocol::service::ConsumerApiClient;
use hub_protocol::{HubEvent, TopologyEvent as HubTopologyEvent, TopologySnapshot};
use tokio::net::TcpStream;
use tokio::sync::{RwLock, broadcast};
use tsui_core::fleet::{FleetStore, NodeRef, TopologyChange};

/// Environment configuration for the console binary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// Hub address (`HUB_ADDR`, required), e.g. `127.0.0.1:15400` or
    /// `tcp://127.0.0.1:15400`.
    pub hub_addr: String,
    /// Optional `HUB_AUTH_TOKEN`.
    pub auth_token: Option<String>,
    /// Listen address (`HUB_CONSOLE_LISTEN`, default `127.0.0.1:8090`).
    pub listen: String,
}

/// Default listen address when `HUB_CONSOLE_LISTEN` is unset.
pub const DEFAULT_LISTEN: &str = "127.0.0.1:8090";

/// Default interval for periodic topology reconciliation (`ConsumerApi::topology`).
pub const DEFAULT_TOPOLOGY_REFRESH_INTERVAL: Duration = Duration::from_secs(30);

/// Default minimum interval between on-demand topology refreshes triggered by a
/// live `fleet.` event naming a node currently marked offline.
pub const DEFAULT_OFFLINE_REFRESH_DEBOUNCE: Duration = Duration::from_secs(2);

impl Config {
    /// Load configuration from a lookup function (environment).
    ///
    /// Returns a descriptive error string when `HUB_ADDR` is missing.
    pub fn from_env(lookup: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        let hub_addr = lookup("HUB_ADDR")
            .filter(|v| !v.trim().is_empty())
            .ok_or_else(|| "HUB_ADDR is required (e.g. 127.0.0.1:15400)".to_string())?;
        let listen = lookup("HUB_CONSOLE_LISTEN")
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_LISTEN.to_string());
        let auth_token = lookup("HUB_AUTH_TOKEN").filter(|v| !v.trim().is_empty());
        Ok(Self {
            hub_addr,
            auth_token,
            listen,
        })
    }
}

/// Strip an optional `tcp://` scheme from an address so `TcpStream::connect`
/// accepts either form.
pub fn dial_addr(hub_addr: &str) -> &str {
    hub_addr.strip_prefix("tcp://").unwrap_or(hub_addr)
}

/// Current time in Unix milliseconds (0 if the clock is before the epoch).
pub fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Connect to `hub` over TCP and open one `ConsumerApiClient` lane.
pub async fn connect_consumer(hub_addr: &str) -> Result<ConsumerApiClient, String> {
    let socket = TcpStream::connect(dial_addr(hub_addr))
        .await
        .map_err(|e| format!("connect {hub_addr}: {e}"))?;
    let connection = vox::initiator_on(vox::transport::tcp::StreamLink::tcp(socket))
        .establish_connection()
        .await
        .map_err(|e| format!("establish {hub_addr}: {e:?}"))?;
    connection
        .open_lane()
        .await
        .map_err(|e| format!("open ConsumerApi lane: {e:?}"))
}

/// Convert one hub topology event into the `tsui-core` topology change.
pub fn topology_change(event: &HubTopologyEvent) -> TopologyChange {
    match event {
        HubTopologyEvent::NodeConnected(info) => TopologyChange::NodeConnected(node_ref(info)),
        HubTopologyEvent::NodeDisconnected(node) => {
            TopologyChange::NodeDisconnected(node.0.clone())
        }
        HubTopologyEvent::LinkConnected(node, link) => TopologyChange::LinkConnected {
            node_id: node.0.clone(),
            link: link.link.0.clone(),
        },
        HubTopologyEvent::LinkDisconnected(node_link) => TopologyChange::LinkDisconnected {
            node_id: node_link.node.0.clone(),
            link: node_link.link.0.clone(),
        },
    }
}

fn node_ref(info: &hub_protocol::NodeInfo) -> NodeRef {
    NodeRef {
        node_id: info.node.0.clone(),
        links: info
            .links
            .iter()
            .map(|l| l.link.0.clone())
            .collect::<Vec<_>>(),
    }
}

/// Convert a topology snapshot into node refs for the store.
pub fn snapshot_refs(snapshot: &TopologySnapshot) -> Vec<NodeRef> {
    snapshot.nodes.iter().map(node_ref).collect()
}

/// Apply one hub event directly to the store (returns whether the topic was a
/// known fleet cell).
///
/// A publisher label of the form `<peer>::...` carries a node's event from a
/// peered hub; an unqualified `fleet.<node>.<cell>` topic is qualified with
/// `<peer>::` before it reaches the store, for both snapshots and deletes.
pub fn apply_event(store: &mut FleetStore, event: &HubEvent) -> bool {
    let topic = correlated_topic(event);
    store.apply_fleet_event(&topic, &event.payload, event.ts_unix_ms, event.retained)
}

fn correlated_topic(event: &HubEvent) -> String {
    let Some(publisher) = event.publisher.as_deref() else {
        return event.topic.clone();
    };
    let Some((peer, _)) = publisher.split_once("::") else {
        return event.topic.clone();
    };
    if peer.is_empty() {
        return event.topic.clone();
    }
    let Some(rest) = event.topic.strip_prefix("fleet.") else {
        return event.topic.clone();
    };
    let Some((node_id, cell)) = rest.rsplit_once('.') else {
        return event.topic.clone();
    };
    if node_id.is_empty() || node_id.contains("::") {
        return event.topic.clone();
    }
    format!("fleet.{peer}::{node_id}.{cell}")
}

/// The node id a `fleet.<node>.<cell>` event correlates to (after peer
/// qualification), or `None` when the topic is not a correlated fleet cell.
fn correlated_node_id(event: &HubEvent) -> Option<String> {
    let topic = correlated_topic(event);
    let rest = topic.strip_prefix("fleet.")?;
    let (node_id, cell) = rest.rsplit_once('.')?;
    if node_id.is_empty() || cell.is_empty() {
        return None;
    }
    Some(node_id.to_string())
}

/// Publish a refresh notification on the broadcast channel (ignores no
/// receivers).
pub fn notify(updates: &broadcast::Sender<()>) {
    let _ = updates.send(());
}

/// The long-lived subscriber: connect, authenticate, ingest topology and
/// `fleet.` events into `store`, reconnecting with backoff when the hub link
/// drops.
///
/// Never returns; abort the task to stop it.
pub async fn run_subscriber(
    hub_addr: String,
    auth_token: Option<String>,
    store: Arc<RwLock<FleetStore>>,
    updates: broadcast::Sender<()>,
) {
    let shared_client = Arc::new(RwLock::new(None));
    run_subscriber_with_client(hub_addr, auth_token, store, updates, shared_client).await;
}

/// Same as [`run_subscriber`], publishing the active [`ConsumerApiClient`] into
/// `shared_client` while connected so [`HubActionHandler`] can route RPCs.
pub async fn run_subscriber_with_client(
    hub_addr: String,
    auth_token: Option<String>,
    store: Arc<RwLock<FleetStore>>,
    updates: broadcast::Sender<()>,
    shared_client: SharedHubClient,
) {
    run_subscriber_with_refresh(
        hub_addr,
        auth_token,
        store,
        updates,
        shared_client,
        DEFAULT_TOPOLOGY_REFRESH_INTERVAL,
        DEFAULT_OFFLINE_REFRESH_DEBOUNCE,
    )
    .await;
}

/// Same as [`run_subscriber_with_client`], with explicit topology refresh
/// timing: `refresh_interval` is the periodic reconciliation period and
/// `offline_debounce` is the minimum gap between on-demand refreshes triggered
/// when a live `fleet.` event names an offline node.
pub async fn run_subscriber_with_refresh(
    hub_addr: String,
    auth_token: Option<String>,
    store: Arc<RwLock<FleetStore>>,
    updates: broadcast::Sender<()>,
    shared_client: SharedHubClient,
    refresh_interval: Duration,
    offline_debounce: Duration,
) {
    let mut failures: u32 = 0;
    loop {
        let outcome = connect_and_subscribe(
            &hub_addr,
            auth_token.as_deref(),
            &store,
            &updates,
            &shared_client,
            refresh_interval,
            offline_debounce,
        )
        .await;
        *shared_client.write().await = None;
        match outcome {
            Ok(()) => {
                failures = 0;
                eprintln!("hub-console: hub connection closed; reconnecting");
            }
            Err(err) => {
                failures = failures.saturating_add(1);
                eprintln!("hub-console: {err}; reconnecting");
            }
        }
        let delay = backoff_delay(failures);
        tokio::time::sleep(delay).await;
    }
}

/// Backoff schedule for reconnects: 200ms doubling to a 5s ceiling.
pub fn backoff_delay(failures: u32) -> Duration {
    let millis = 200u64.saturating_mul(1u64 << failures.min(5));
    Duration::from_millis(millis.min(5_000))
}

struct ClearClientOnDrop(SharedHubClient);

impl Drop for ClearClientOnDrop {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.0.try_write() {
            *guard = None;
        } else {
            let client = Arc::clone(&self.0);
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(async move {
                    *client.write().await = None;
                });
            }
        }
    }
}

async fn connect_and_subscribe(
    hub_addr: &str,
    auth_token: Option<&str>,
    store: &Arc<RwLock<FleetStore>>,
    updates: &broadcast::Sender<()>,
    shared_client: &SharedHubClient,
    refresh_interval: Duration,
    offline_debounce: Duration,
) -> Result<(), String> {
    let client = connect_consumer(hub_addr).await?;
    if let Some(token) = auth_token {
        client
            .authenticate(token.to_string())
            .await
            .map_err(|e| format!("authenticate: {e:?}"))?;
    }
    *shared_client.write().await = Some(client.clone());
    let _clear_guard = ClearClientOnDrop(Arc::clone(shared_client));

    // Initial topology snapshot.
    let snapshot = client
        .topology()
        .await
        .map_err(|e| format!("topology: {e:?}"))?;
    {
        let mut s = store.write().await;
        s.apply_topology_snapshot(&snapshot_refs(&snapshot), now_unix_ms());
    }
    notify(updates);

    // Periodic topology reconciliation: the initial snapshot just ran, so the
    // immediate first tick is consumed and refreshes start one interval later.
    let mut refresh_tick = tokio::time::interval(refresh_interval);
    refresh_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    refresh_tick.tick().await;
    let mut last_refresh = tokio::time::Instant::now();

    // Live topology tail, owned by a per-connection task that ends with it.
    let (topo_tx, mut topo_rx) = vox::channel::<HubTopologyEvent>();
    {
        let client = client.clone();
        tokio::spawn(async move {
            let _ = client.subscribe_topology(topo_tx).await;
        });
    }
    let topology_task = {
        let store = Arc::clone(store);
        let updates = updates.clone();
        tokio::spawn(async move {
            while let Some(event) = recv_vox(&mut topo_rx).await {
                let mut s = store.write().await;
                s.apply_topology_event(&topology_change(&event));
                drop(s);
                notify(&updates);
            }
        })
    };

    // Fleet retained events, drained inline so the reconnect loop owns the
    // subscription for this connection's lifetime.
    let (fleet_tx, mut fleet_rx) = vox::channel::<HubEvent>();
    {
        let client = client.clone();
        tokio::spawn(async move {
            let _ = client
                .subscribe_events("fleet.".to_string(), fleet_tx)
                .await;
        });
    }
    loop {
        tokio::select! {
            got = recv_vox(&mut fleet_rx) => {
                let Some(event) = got else {
                    break;
                };
                let trigger_refresh = {
                    let mut s = store.write().await;
                    apply_event(&mut s, &event);
                    let correlated = correlated_node_id(&event);
                    let is_offline = correlated
                        .as_deref()
                        .is_some_and(|id| {
                            s.node_state(id).is_some_and(|state| !state.online)
                        });
                    !event.retained && !event.payload.is_empty() && is_offline
                };
                notify(updates);
                if trigger_refresh && last_refresh.elapsed() >= offline_debounce {
                    refresh_topology(&client, store, updates).await;
                    last_refresh = tokio::time::Instant::now();
                }
            }
            _ = refresh_tick.tick() => {
                refresh_topology(&client, store, updates).await;
                last_refresh = tokio::time::Instant::now();
            }
        }
    }
    topology_task.abort();
    // The fleet subscription ended: return so the caller reconnects.
    Ok(())
}

/// Reconcile `FleetStore` presence from a fresh topology snapshot. Transient
/// errors are logged and skipped: the active `fleet.` subscription stays alive
/// and connection loss still drives reconnects.
async fn refresh_topology(
    client: &ConsumerApiClient,
    store: &Arc<RwLock<FleetStore>>,
    updates: &broadcast::Sender<()>,
) {
    match client.topology().await {
        Ok(snapshot) => {
            let mut s = store.write().await;
            s.apply_topology_snapshot(&snapshot_refs(&snapshot), now_unix_ms());
            drop(s);
            notify(updates);
        }
        Err(err) => {
            eprintln!("hub-console: topology refresh failed: {err:?}");
        }
    }
}

async fn recv_vox<T: facet::Facet<'static>>(rx: &mut vox::Rx<T>) -> Option<T> {
    let got = rx.recv().await.ok()??;
    let mut slot = None;
    let _ = got.map(|value| slot = Some(value));
    slot
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use moco_nix::schema::{GenInfo, NixStatus, Platform};
    use tsui_core::fleet::{CellKind, FleetStore, NodeRef};

    fn nix_payload(generation: u64) -> Vec<u8> {
        let status = NixStatus {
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
        };
        moco_nix::wire::encode(&status).expect("encode nix status")
    }

    fn nix_generation(store: &FleetStore, node_id: &str) -> Option<u64> {
        store
            .node_state(node_id)?
            .cells
            .get(&CellKind::Nix)?
            .nix
            .as_ref()?
            .system
            .as_ref()
            .map(|g| g.generation)
    }

    #[test]
    fn carried_fleet_hub_nix_correlates_with_peered_topology() {
        let mut store = FleetStore::new();
        store.apply_topology_snapshot(
            &[NodeRef {
                node_id: "hub::hub".to_string(),
                links: vec!["stable".to_string()],
            }],
            100,
        );
        let event = HubEvent::retained("fleet.hub.nix", nix_payload(7)).with_publisher("hub::hub");
        assert!(apply_event(&mut store, &event));
        assert!(store.node_state("hub").is_none());
        let state = store.node_state("hub::hub").expect("peered hub node");
        assert!(state.online);
        assert_eq!(nix_generation(&store, "hub::hub"), Some(7));
    }

    #[test]
    fn carried_yolo_events_from_two_peers_stay_distinct() {
        let mut store = FleetStore::new();
        assert!(apply_event(
            &mut store,
            &HubEvent::retained("fleet.yolo.nix", nix_payload(1)).with_publisher("edger::yolo"),
        ));
        assert!(apply_event(
            &mut store,
            &HubEvent::retained("fleet.yolo.nix", nix_payload(2)).with_publisher("pc::yolo"),
        ));
        assert!(store.node_state("yolo").is_none());
        assert_eq!(nix_generation(&store, "edger::yolo"), Some(1));
        assert_eq!(nix_generation(&store, "pc::yolo"), Some(2));
    }

    #[test]
    fn carried_delete_clears_only_the_originating_peers_node() {
        let mut store = FleetStore::new();
        store.apply_topology_snapshot(
            &[
                NodeRef {
                    node_id: "edger::yolo".to_string(),
                    links: vec!["stable".to_string()],
                },
                NodeRef {
                    node_id: "pc::yolo".to_string(),
                    links: vec!["stable".to_string()],
                },
            ],
            100,
        );
        assert!(apply_event(
            &mut store,
            &HubEvent::retained("fleet.yolo.nix", nix_payload(1)).with_publisher("edger::yolo"),
        ));
        assert!(apply_event(
            &mut store,
            &HubEvent::retained("fleet.yolo.nix", nix_payload(2)).with_publisher("pc::yolo"),
        ));
        assert!(apply_event(
            &mut store,
            &HubEvent::delete_retained("fleet.yolo.nix").with_publisher("edger::yolo"),
        ));
        assert_eq!(nix_generation(&store, "edger::yolo"), None);
        assert_eq!(nix_generation(&store, "pc::yolo"), Some(2));
    }

    #[test]
    fn local_publisher_or_no_publisher_stays_unqualified() {
        let mut store = FleetStore::new();
        assert!(apply_event(
            &mut store,
            &HubEvent::retained("fleet.edger.nix", nix_payload(1)).with_publisher("edger"),
        ));
        assert_eq!(nix_generation(&store, "edger"), Some(1));
        assert!(store.node_state("edger::edger").is_none());

        let mut store = FleetStore::new();
        assert!(apply_event(
            &mut store,
            &HubEvent::retained("fleet.edger.nix", nix_payload(2)),
        ));
        assert_eq!(nix_generation(&store, "edger"), Some(2));
        assert!(store.node_state("edger::edger").is_none());
    }

    #[test]
    fn already_qualified_topic_is_not_double_prefixed() {
        let mut store = FleetStore::new();
        assert!(apply_event(
            &mut store,
            &HubEvent::retained("fleet.edger::yolo.nix", nix_payload(3))
                .with_publisher("edger::edger"),
        ));
        assert_eq!(nix_generation(&store, "edger::yolo"), Some(3));
        assert!(store.node_state("edger::edger::yolo").is_none());
    }

    #[test]
    fn correlated_node_id_reads_local_and_peered_fleet_topics() {
        let local = HubEvent::retained("fleet.p2.nix", nix_payload(1));
        assert_eq!(correlated_node_id(&local).as_deref(), Some("p2"));
        let peered =
            HubEvent::retained("fleet.p2.nix", nix_payload(1)).with_publisher("remote::p2");
        assert_eq!(correlated_node_id(&peered).as_deref(), Some("remote::p2"));
        let other = HubEvent::retained("other.p2.nix", nix_payload(1));
        assert_eq!(correlated_node_id(&other), None);
        assert_eq!(
            correlated_node_id(&HubEvent::retained("fleet.p2", nix_payload(1))),
            None
        );
    }
}
