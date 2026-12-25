#![allow(clippy::unwrap_used, clippy::expect_used)]
//! TDD tests for `tsui-core`'s `FleetStore` reducer and `render_view` projection.
//!
//! implements: 1883cbf4100f87096e5c7c99cea2ee950adb71bb3e46f2aea041e2667556cc64@1883cbf4100f87096e5c7c99cea2ee950adb71bb3e46f2aea041e2667556cc64
//! implements: 37ef18047916b2072666d2d3fd6265987957ef748049a99ba17e022ab3a85e8f@37ef18047916b2072666d2d3fd6265987957ef748049a99ba17e022ab3a85e8f
//! task: 864cdeebb1e3523efb4b0016c5ada14b8a6f95ab29cb3b70ffb61c25e63b66f4@864cdeebb1e3523efb4b0016c5ada14b8a6f95ab29cb3b70ffb61c25e63b66f4

mod common;

use common::{container, incus_payload, nix_payload, nix_status, repo_payload, repo_status};
use moco_incus::schema::{ContainerKind, ContainerState};
use tsui_core::fleet::{
    CellKind, FleetStore, NodeOverview, NodeRef, TopologyChange, render_view, stale_nodes,
};
use tsui_core::ui::{Block, StatusTone, View};

const NOW: u64 = 1_700_000_010_000;

fn node<'a>(overview: &'a tsui_core::fleet::FleetOverview, id: &str) -> &'a NodeOverview {
    overview
        .nodes
        .iter()
        .find(|n| n.node_id == id)
        .unwrap_or_else(|| panic!("node `{id}` missing from overview"))
}

#[test]
fn retained_fleet_events_decode_into_per_node_cells() {
    let mut store = FleetStore::new();
    store.apply_fleet_event(
        "fleet.edger.repo",
        &repo_payload(vec![repo_status("tsui", true), repo_status("moco", false)]),
        100,
        true,
    );
    store.apply_fleet_event("fleet.edger.nix", &nix_payload(&nix_status(36)), 200, true);
    store.apply_fleet_event(
        "fleet.edger.incus",
        &incus_payload(vec![
            container(
                "yolo",
                ContainerState::Running,
                ContainerKind::NixOS,
                Some("edger-yolo"),
            ),
            container("proxy", ContainerState::Running, ContainerKind::OCI, None),
        ]),
        300,
        true,
    );

    let overview = store.overview();
    let edger = node(&overview, "edger");
    let repos = edger.repos.as_ref().expect("repos decoded");
    assert_eq!(repos.len(), 2);
    assert_eq!(repos[0].name, "tsui");
    assert!(repos[0].dirty);
    assert_eq!(repos[1].name, "moco");
    assert!(!repos[1].dirty);

    let nix = edger.nix.as_ref().expect("nix decoded");
    assert_eq!(nix.system.as_ref().map(|g| g.generation), Some(36));

    let incus = edger.incus.as_ref().expect("incus decoded");
    assert_eq!(incus.len(), 2);
    assert_eq!(incus[0].self_node_id.as_deref(), Some("edger-yolo"));
    assert_eq!(incus[1].self_node_id, None);

    // last_seen advances to the newest event for the node.
    assert_eq!(
        store.node_state("edger").and_then(|s| s.last_seen_unix_ms),
        Some(300)
    );
    assert!(overview.nodes.iter().all(|n| n.decode_error.is_none()));
}

#[test]
fn empty_payload_deletes_only_that_cell_snapshot() {
    let mut store = FleetStore::new();
    store.apply_fleet_event(
        "fleet.edger.repo",
        &repo_payload(vec![repo_status("tsui", false)]),
        100,
        true,
    );
    store.apply_fleet_event("fleet.edger.nix", &nix_payload(&nix_status(1)), 100, true);
    store.apply_fleet_event("fleet.edger.repo", &[], 150, false);

    let overview = store.overview();
    let edger = node(&overview, "edger");
    assert!(edger.repos.is_none(), "deleted repo cell is gone");
    assert!(edger.nix.is_some(), "sibling nix cell survives");
}

#[test]
fn undecodable_payload_records_decode_error_without_disturbing_other_cells() {
    let mut store = FleetStore::new();
    store.apply_fleet_event(
        "fleet.edger.repo",
        &repo_payload(vec![repo_status("tsui", false)]),
        100,
        true,
    );
    store.apply_fleet_event("fleet.edger.nix", b"not styx {{{", 120, false);

    let overview = store.overview();
    let edger = node(&overview, "edger");
    assert!(
        edger.repos.is_some(),
        "healthy repos survive a broken sibling"
    );
    assert!(edger.nix.is_none(), "broken nix payload is not stored");
    let error = edger
        .decode_error
        .as_deref()
        .expect("decode error recorded");
    assert!(!error.is_empty());
    let state = store.node_state("edger").expect("edger tracked");
    let recorded = state
        .cells
        .get(&CellKind::Nix)
        .and_then(|c| c.decode_error.as_deref());
    assert_eq!(recorded, Some(error));
}

#[test]
fn topology_snapshot_and_events_track_online_links_and_last_seen() {
    let mut store = FleetStore::new();
    store.apply_topology_snapshot(
        &[
            NodeRef {
                node_id: "edger".into(),
                links: vec!["stable".into()],
            },
            NodeRef {
                node_id: "pc".into(),
                links: vec!["stable".into()],
            },
        ],
        1_000,
    );
    assert!(store.node_state("edger").expect("edger tracked").online);
    assert_eq!(
        store.node_state("pc").expect("pc tracked").links,
        vec!["stable"]
    );

    // A link drops on pc.
    store.apply_topology_event(&TopologyChange::LinkDisconnected {
        node_id: "pc".into(),
        link: "stable".into(),
    });
    assert!(store.node_state("pc").expect("pc tracked").online);
    assert!(store.node_state("pc").expect("pc tracked").links.is_empty());

    // The last link drops: node goes offline but keeps last_seen.
    store.apply_topology_event(&TopologyChange::NodeDisconnected("pc".into()));
    let pc = store.node_state("pc").expect("pc tracked");
    assert!(!pc.online);
    assert_eq!(pc.last_seen_unix_ms, Some(1_000));

    // edger's snapshot is retained even after it disconnects.
    store.apply_fleet_event(
        "fleet.edger.nix",
        &nix_payload(&nix_status(7)),
        2_000,
        false,
    );
    store.apply_topology_event(&TopologyChange::NodeDisconnected("edger".into()));
    let edger = store.node_state("edger").expect("edger tracked");
    assert!(!edger.online);
    assert_eq!(edger.last_seen_unix_ms, Some(2_000));
    assert!(edger.cells.contains_key(&CellKind::Nix));

    // Reconnecting marks online again.
    store.apply_topology_event(&TopologyChange::NodeConnected(NodeRef {
        node_id: "edger".into(),
        links: vec!["stable".into()],
    }));
    assert!(store.node_state("edger").expect("edger tracked").online);
}

#[test]
fn overview_nests_self_node_id_containers_under_their_host_without_duplication() {
    let mut store = FleetStore::new();
    store.apply_topology_snapshot(
        &[
            NodeRef {
                node_id: "edger".into(),
                links: vec!["stable".into()],
            },
            NodeRef {
                node_id: "edger-yolo".into(),
                links: vec!["stable".into()],
            },
            NodeRef {
                node_id: "sora".into(),
                links: vec!["stable".into()],
            },
        ],
        100,
    );
    store.apply_fleet_event(
        "fleet.edger.incus",
        &incus_payload(vec![
            container(
                "yolo",
                ContainerState::Running,
                ContainerKind::NixOS,
                Some("edger-yolo"),
            ),
            container("proxy", ContainerState::Running, ContainerKind::OCI, None),
        ]),
        100,
        true,
    );
    store.apply_fleet_event(
        "fleet.edger-yolo.repo",
        &repo_payload(vec![repo_status("tsui", false)]),
        110,
        true,
    );
    store.apply_fleet_event(
        "fleet.edger.repo",
        &repo_payload(vec![repo_status("moco", true)]),
        110,
        true,
    );
    store.apply_fleet_event("fleet.sora.nix", &nix_payload(&nix_status(3)), 120, true);

    let overview = store.overview();
    let ids: Vec<&str> = overview.nodes.iter().map(|n| n.node_id.as_str()).collect();
    assert!(ids.contains(&"edger"), "host edger stays top-level");
    assert!(ids.contains(&"sora"), "unrelated node sora stays top-level");
    assert!(
        !ids.contains(&"edger-yolo"),
        "container node must not be duplicated at top level: {ids:?}"
    );

    let edger = node(&overview, "edger");
    let incus = edger
        .incus
        .as_ref()
        .expect("incus replaced by nested entries");
    assert_eq!(incus.len(), 2);
    let yolo = incus.iter().find(|c| c.name == "yolo").expect("yolo entry");
    let nested = yolo
        .nested
        .as_ref()
        .expect("self_node_id container carries the nested node");
    assert_eq!(nested.node_id, "edger-yolo");
    assert!(nested.online);
    assert_eq!(
        nested
            .repos
            .as_ref()
            .and_then(|r| r.first())
            .map(|r| r.name.as_str()),
        Some("tsui")
    );
    let proxy = incus
        .iter()
        .find(|c| c.name == "proxy")
        .expect("proxy entry");
    assert!(
        proxy.nested.is_none(),
        "lightweight container has no nested node"
    );

    // Only the host carries repos at top level; the nested node's repo is only
    // visible nested under the container.
    let top_repo_nodes: Vec<&str> = overview
        .nodes
        .iter()
        .filter(|n| n.repos.is_some())
        .map(|n| n.node_id.as_str())
        .collect();
    assert_eq!(top_repo_nodes, vec!["edger"]);
}

#[test]
fn render_view_projects_summary_badges_and_per_host_sections() {
    let mut store = FleetStore::new();
    store.apply_topology_snapshot(
        &[
            NodeRef {
                node_id: "edger".into(),
                links: vec!["stable".into()],
            },
            NodeRef {
                node_id: "sora".into(),
                links: vec!["stable".into()],
            },
        ],
        100,
    );
    store.apply_fleet_event(
        "fleet.edger.repo",
        &repo_payload(vec![repo_status("tsui", true)]),
        100,
        true,
    );
    store.apply_fleet_event("fleet.edger.nix", &nix_payload(&nix_status(36)), 100, true);
    store.apply_fleet_event(
        "fleet.edger.incus",
        &incus_payload(vec![container(
            "yolo",
            ContainerState::Running,
            ContainerKind::NixOS,
            Some("edger-yolo"),
        )]),
        100,
        true,
    );
    store.apply_fleet_event("fleet.sora.nix", &nix_payload(&nix_status(3)), 100, true);
    store.apply_topology_event(&TopologyChange::NodeDisconnected("sora".into()));

    let overview = store.overview();
    let view = render_view(&overview);

    // Summary badges: online/offline/dirty/containers.
    let summary_badges: Vec<(&str, StatusTone)> = view
        .sections
        .iter()
        .flat_map(|s| s.blocks.iter())
        .filter_map(|b| match b {
            Block::Badge(badge) => Some((badge.label.as_str(), badge.tone)),
            _ => None,
        })
        .collect();
    assert!(
        summary_badges
            .iter()
            .any(|(label, _)| label.contains("online")),
        "summary has an online badge: {summary_badges:?}"
    );
    assert!(
        summary_badges
            .iter()
            .any(|(label, _)| label.contains("offline")),
        "summary has an offline badge: {summary_badges:?}"
    );
    assert!(
        summary_badges
            .iter()
            .any(|(label, tone)| *tone == StatusTone::Warn && label.contains("dirty")),
        "summary has a warn dirty badge: {summary_badges:?}"
    );
    assert!(
        summary_badges
            .iter()
            .any(|(label, _)| label.contains("container")),
        "summary has a containers badge: {summary_badges:?}"
    );

    let edger_section = view
        .sections
        .iter()
        .find(|s| s.title.contains("edger"))
        .expect("edger section rendered");
    let has_repo_table = edger_section.blocks.iter().any(|b| {
        matches!(b, Block::Table(t) if t.rows.iter().any(|r| r.cells.iter().any(|c| c.value == "tsui")))
    });
    assert!(has_repo_table, "edger section renders the repos table");
    let has_nix_kv = edger_section.blocks.iter().any(|b| match b {
        Block::KeyValue(kv) => kv.key.contains("generation"),
        _ => false,
    });
    assert!(
        has_nix_kv,
        "edger section renders nix generation key-values"
    );
    let has_container_table = edger_section.blocks.iter().any(|b| {
        matches!(b, Block::Table(t) if t.rows.iter().any(|r| r.cells.iter().any(|c| c.value.contains("yolo"))))
    });
    assert!(
        has_container_table,
        "edger section renders nested incus table"
    );

    let sora_section = view
        .sections
        .iter()
        .find(|s| s.title.contains("sora"))
        .expect("offline sora still rendered");
    assert!(
        sora_section.blocks.iter().any(|b| matches!(b, Block::Badge(badge) if badge.tone == StatusTone::Danger || badge.label.to_lowercase().contains("offline"))),
        "offline node shows an offline badge"
    );
}

#[test]
fn empty_payload_delete_prunes_an_offline_node_with_no_remaining_cells() {
    let mut store = FleetStore::new();

    // Deleting a cell for an unknown node must not create a brand-new node.
    store.apply_fleet_event("fleet.ghost.repo", &[], 50, false);
    assert!(
        store.node_ids().is_empty(),
        "deleting an unknown node's cell must not insert the node: {:?}",
        store.node_ids()
    );

    // An offline node whose only retained cell is deleted is pruned from the
    // overview entirely instead of lingering as an empty entry.
    store.apply_topology_snapshot(
        &[
            NodeRef {
                node_id: "sora".into(),
                links: vec!["stable".into()],
            },
            NodeRef {
                node_id: "edger".into(),
                links: vec!["stable".into()],
            },
        ],
        1_000,
    );
    store.apply_fleet_event("fleet.sora.nix", &nix_payload(&nix_status(3)), 1_000, true);
    store.apply_fleet_event(
        "fleet.edger.repo",
        &repo_payload(vec![repo_status("tsui", false)]),
        1_000,
        true,
    );
    store.apply_topology_event(&TopologyChange::NodeDisconnected("sora".into()));

    // The node still has its snapshot while offline.
    assert!(node(&store.overview(), "sora").nix.is_some());

    store.apply_fleet_event("fleet.sora.nix", &[], 2_000, false);
    let overview = store.overview();
    let ids: Vec<&str> = overview.nodes.iter().map(|n| n.node_id.as_str()).collect();
    assert!(
        !ids.contains(&"sora"),
        "pruned offline node must not linger in overview: {ids:?}"
    );
    assert!(ids.contains(&"edger"), "other nodes survive: {ids:?}");
    assert!(store.node_state("sora").is_none(), "node state is pruned");
    assert!(
        ids.contains(&"edger"),
        "online host with its repo cell survives"
    );
}

#[test]
fn overview_never_drops_both_hosts_of_a_mutual_self_node_id_cycle() {
    let mut store = FleetStore::new();
    store.apply_topology_snapshot(
        &[
            NodeRef {
                node_id: "host-a".into(),
                links: vec!["stable".into()],
            },
            NodeRef {
                node_id: "host-b".into(),
                links: vec!["stable".into()],
            },
        ],
        100,
    );
    // host-a claims host-b as its container; host-b claims host-a right back.
    store.apply_fleet_event(
        "fleet.host-a.incus",
        &incus_payload(vec![container(
            "b-box",
            ContainerState::Running,
            ContainerKind::NixOS,
            Some("host-b"),
        )]),
        100,
        true,
    );
    store.apply_fleet_event(
        "fleet.host-b.incus",
        &incus_payload(vec![container(
            "a-box",
            ContainerState::Running,
            ContainerKind::NixOS,
            Some("host-a"),
        )]),
        100,
        true,
    );

    let overview = store.overview();
    let ids: Vec<&str> = overview.nodes.iter().map(|n| n.node_id.as_str()).collect();
    assert!(
        !ids.is_empty(),
        "a self_node_id cycle must not drop both hosts from the top level"
    );
    assert!(
        ids.len() <= 2 && ids.iter().all(|id| *id == "host-a" || *id == "host-b"),
        "only the cycle's hosts are rendered at top level: {ids:?}"
    );
    // Count each node id across top level and nested entries: a node is
    // rendered exactly once, never duplicated and never lost.
    let mut counts: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    for top in &overview.nodes {
        *counts.entry(top.node_id.clone()).or_default() += 1;
        if let Some(containers) = &top.incus {
            for container in containers {
                if let Some(nested) = &container.nested {
                    *counts.entry(nested.node_id.clone()).or_default() += 1;
                }
            }
        }
    }
    assert_eq!(
        counts.get("host-a").copied(),
        Some(1),
        "host-a rendered exactly once: {counts:?}"
    );
    assert_eq!(
        counts.get("host-b").copied(),
        Some(1),
        "host-b rendered exactly once: {counts:?}"
    );
}

#[test]
fn dotted_node_ids_parse_from_fleet_topics() {
    let mut store = FleetStore::new();
    assert!(store.apply_fleet_event(
        "fleet.edger.eu-west.repo",
        &repo_payload(vec![repo_status("tsui", false)]),
        100,
        true,
    ));
    let overview = store.overview();
    let dotted = node(&overview, "edger.eu-west");
    assert_eq!(
        dotted
            .repos
            .as_ref()
            .and_then(|r| r.first())
            .map(|r| r.name.as_str()),
        Some("tsui")
    );
    // The cell is the final segment; unknown suffixes are ignored.
    assert!(!store.apply_fleet_event("fleet.edger.eu-west.other", b"x", 100, true));
}

#[test]
fn stale_nodes_lists_offline_nodes_and_view_default_is_empty() {
    let mut store = FleetStore::new();
    store.apply_topology_snapshot(
        &[NodeRef {
            node_id: "sora".into(),
            links: vec!["stable".into()],
        }],
        1_000,
    );
    store.apply_topology_event(&TopologyChange::NodeDisconnected("sora".into()));
    let overview = store.overview();
    let stale: Vec<&NodeOverview> = stale_nodes(&overview.nodes, NOW);
    assert_eq!(stale.len(), 1);
    assert_eq!(stale[0].node_id, "sora");

    let view = View::default();
    assert!(view.sections.is_empty());
}

#[test]
fn render_view_emits_declarative_actions_for_repos_nix_and_incus() {
    use tsui_core::ui::{ActionFieldKind, ActionKind, ActionSpec};

    let mut store = FleetStore::new();
    store.apply_topology_snapshot(
        &[
            NodeRef {
                node_id: "edger".into(),
                links: vec!["stable".into()],
            },
            NodeRef {
                node_id: "sora".into(),
                links: vec!["stable".into()],
            },
        ],
        100,
    );
    store.apply_fleet_event(
        "fleet.edger.repo",
        &repo_payload(vec![repo_status("tsui", true)]),
        100,
        true,
    );
    let mut edger_nix = nix_status(36);
    edger_nix.auto_update = true;
    edger_nix.active_job_id = Some("job-42".into());
    store.apply_fleet_event("fleet.edger.nix", &nix_payload(&edger_nix), 100, true);
    store.apply_fleet_event(
        "fleet.edger.incus",
        &incus_payload(vec![container(
            "yolo",
            ContainerState::Running,
            ContainerKind::NixOS,
            Some("edger-yolo"),
        )]),
        100,
        true,
    );
    // sora has no active job id, so it must NOT emit an OpenJobLogs control.
    store.apply_fleet_event("fleet.sora.nix", &nix_payload(&nix_status(3)), 100, true);

    let view = render_view(&store.overview());

    let edger = view
        .sections
        .iter()
        .find(|s| s.id == "node-edger")
        .expect("edger section");
    let actions: Vec<&ActionSpec> = edger
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::Actions { actions, .. } => Some(actions.iter()),
            _ => None,
        })
        .flatten()
        .collect();
    assert!(
        !actions.is_empty(),
        "edger section must emit declarative actions"
    );

    // Per-repo actions: Fetch, Sync (optional target_sha), Auto-Sync toggle.
    let fetch = actions
        .iter()
        .find(|a| a.action == "fetch")
        .expect("repo fetch action");
    assert_eq!(fetch.kind, ActionKind::Trigger);
    assert!(
        fetch
            .fields
            .iter()
            .any(|f| f.name == "node" && f.value == "edger")
    );
    assert!(
        fetch
            .fields
            .iter()
            .any(|f| f.name == "name" && f.value == "tsui")
    );

    let sync = actions
        .iter()
        .find(|a| a.action == "sync")
        .expect("repo sync action");
    assert!(sync.opens_drawer, "sync opens the job log drawer");
    assert!(
        sync.fields.iter().any(|f| f.name == "target_sha"
            && matches!(f.kind, ActionFieldKind::Text { .. })
            && !f.required),
        "sync carries optional target_sha input"
    );

    let auto_sync = actions
        .iter()
        .find(|a| a.action == "auto-sync")
        .expect("repo auto-sync toggle");
    assert_eq!(auto_sync.kind, ActionKind::Toggle { enabled: false });

    // Per-node Nix actions: Dry Build, Update to SHA (scope + optional SHA),
    // Auto-Update toggle, and View Job Logs for active_job_id.
    let dry_build = actions
        .iter()
        .find(|a| {
            a.action == "nix-update"
                && a.fields
                    .iter()
                    .any(|f| f.name == "dry_build_only" && f.value == "true")
        })
        .expect("nix dry build action");
    assert!(dry_build.opens_drawer);
    assert!(
        dry_build
            .fields
            .iter()
            .any(|f| f.name == "scope" && matches!(f.kind, ActionFieldKind::Select { .. }))
    );

    let nix_update = actions
        .iter()
        .find(|a| {
            a.action == "nix-update"
                && a.fields
                    .iter()
                    .any(|f| f.name == "dry_build_only" && f.value == "false")
        })
        .expect("nix update action");
    assert!(nix_update.opens_drawer);
    assert!(
        nix_update
            .fields
            .iter()
            .any(|f| f.name == "target_sha" && matches!(f.kind, ActionFieldKind::Text { .. }))
    );
    assert!(
        nix_update
            .fields
            .iter()
            .any(|f| f.name == "scope" && matches!(f.kind, ActionFieldKind::Select { .. }))
    );

    let auto_update = actions
        .iter()
        .find(|a| a.action == "auto-update")
        .expect("nix auto-update toggle");
    assert_eq!(auto_update.kind, ActionKind::Toggle { enabled: true });

    let view_logs = actions
        .iter()
        .find(|a| a.kind == ActionKind::OpenJobLogs)
        .expect("View Job Logs button when active_job_id is Some");
    assert!(view_logs.opens_drawer);
    assert!(
        view_logs
            .fields
            .iter()
            .any(|f| f.name == "job_id" && f.value == "job-42")
    );

    // Per-container Incus actions: Snapshot, Restore, Update.
    let snap = actions
        .iter()
        .find(|a| a.action == "incus-snapshot")
        .expect("incus snapshot action");
    assert!(snap.opens_drawer);
    assert!(
        snap.fields
            .iter()
            .any(|f| f.name == "name" && f.value == "yolo")
    );
    assert!(snap.fields.iter().any(|f| f.name == "label" && f.required));

    let restore = actions
        .iter()
        .find(|a| a.action == "incus-restore")
        .expect("incus restore action");
    assert!(restore.opens_drawer);
    assert!(
        restore
            .fields
            .iter()
            .any(|f| f.name == "snapshot" && f.required)
    );

    let incus_update = actions
        .iter()
        .find(|a| a.action == "incus-update")
        .expect("incus update action");
    assert!(incus_update.opens_drawer);
    assert!(
        incus_update
            .fields
            .iter()
            .any(|f| f.name == "target_sha" && !f.required)
    );

    // sora has active_job_id == None -> no OpenJobLogs control.
    let sora = view
        .sections
        .iter()
        .find(|s| s.id == "node-sora")
        .expect("sora section");
    let sora_has_open_logs = sora.blocks.iter().any(|b| {
        matches!(b, Block::Actions { actions, .. } if actions.iter().any(|a| a.kind == ActionKind::OpenJobLogs))
    });
    assert!(
        !sora_has_open_logs,
        "node without active_job_id must not emit View Job Logs button"
    );
}

fn pending_rollback_info() -> moco_nix::schema::PendingRollbackInfo {
    moco_nix::schema::PendingRollbackInfo {
        timer_unit: "moco-nix-rollback-1234-0".into(),
        deadline_unix_secs: 1_800_000_000,
        require_external_confirm: true,
        previous_system: "/nix/store/previous-nixos-system".into(),
    }
}

#[test]
fn fleet_store_retains_and_clears_pending_rollback() {
    // implements: cfbe65370ed2d90c29bdafb85751b042af46cb7e2b25938b0cbbf88a3e46a56a@cfbe65370ed2d90c29bdafb85751b042af46cb7e2b25938b0cbbf88a3e46a56a
    // task: a853e5055f4a4e47940074b0104796117be9f2aa03ebfdddd3d84913b997eab3@a853e5055f4a4e47940074b0104796117be9f2aa03ebfdddd3d84913b997eab3
    let mut store = FleetStore::new();
    let mut nix = nix_status(36);
    nix.pending_rollback = Some(pending_rollback_info());
    store.apply_fleet_event("fleet.edger.nix", &nix_payload(&nix), 100, true);

    let overview = store.overview();
    let edger = node(&overview, "edger");
    let pending = edger
        .nix
        .as_ref()
        .and_then(|n| n.pending_rollback.clone())
        .expect("pending_rollback retained from fleet.<node>.nix");
    assert_eq!(pending.timer_unit, "moco-nix-rollback-1234-0");
    assert_eq!(pending.deadline_unix_secs, 1_800_000_000);
    assert!(pending.require_external_confirm);
    assert_eq!(pending.previous_system, "/nix/store/previous-nixos-system");

    // A later snapshot without pending_rollback clears it.
    store.apply_fleet_event("fleet.edger.nix", &nix_payload(&nix_status(36)), 200, true);
    let overview = store.overview();
    assert!(
        node(&overview, "edger")
            .nix
            .as_ref()
            .and_then(|n| n.pending_rollback.clone())
            .is_none(),
        "snapshot without pending_rollback clears retained pending rollback"
    );
}

#[test]
fn render_view_emits_pending_rollback_banner_and_confirm_update_action() {
    // implements: cfbe65370ed2d90c29bdafb85751b042af46cb7e2b25938b0cbbf88a3e46a56a@cfbe65370ed2d90c29bdafb85751b042af46cb7e2b25938b0cbbf88a3e46a56a
    // task: a853e5055f4a4e47940074b0104796117be9f2aa03ebfdddd3d84913b997eab3@a853e5055f4a4e47940074b0104796117be9f2aa03ebfdddd3d84913b997eab3
    use tsui_core::ui::{ActionFieldKind, ActionKind};

    let mut store = FleetStore::new();
    store.apply_topology_snapshot(
        &[NodeRef {
            node_id: "edger".into(),
            links: vec!["stable".into()],
        }],
        100,
    );
    let mut nix = nix_status(36);
    nix.pending_rollback = Some(pending_rollback_info());
    store.apply_fleet_event("fleet.edger.nix", &nix_payload(&nix), 100, true);
    // A peer with no pending rollback.
    store.apply_fleet_event("fleet.sora.nix", &nix_payload(&nix_status(3)), 100, true);

    let view = render_view(&store.overview());
    let edger = view
        .sections
        .iter()
        .find(|s| s.id == "node-edger")
        .expect("edger section");

    // Banner: KeyValue entries for timer unit, deadline, previous system, and
    // external-confirm indicator.
    let kvs: Vec<(&str, &str)> = edger
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::KeyValue(kv) => Some((kv.key.as_str(), kv.value.as_str())),
            _ => None,
        })
        .collect();
    assert!(
        kvs.iter()
            .any(|(k, v)| k.contains("rollback timer") && v.contains("moco-nix-rollback-1234-0")),
        "banner names the timer unit: {kvs:?}"
    );
    assert!(
        kvs.iter()
            .any(|(k, v)| k.contains("rollback deadline") && v.contains("1800000000")),
        "banner renders the deadline: {kvs:?}"
    );
    assert!(
        kvs.iter().any(|(k, v)| k.contains("previous system")
            && v.contains("/nix/store/previous-nixos-system")),
        "banner renders the previous system: {kvs:?}"
    );
    assert!(
        kvs.iter()
            .any(|(k, v)| k.contains("external") && v.contains("required")),
        "banner flags external confirm requirement: {kvs:?}"
    );

    // Confirm Update action with token input when external confirm is true.
    let actions: Vec<&tsui_core::ui::ActionSpec> = edger
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::Actions { actions, .. } => Some(actions.iter()),
            _ => None,
        })
        .flatten()
        .collect();
    let confirm = actions
        .iter()
        .find(|a| a.action == "confirm")
        .expect("Confirm Update action emitted");
    assert_eq!(confirm.kind, ActionKind::Trigger);
    assert!(
        confirm
            .fields
            .iter()
            .any(|f| f.name == "node" && f.value == "edger"),
        "confirm targets the node: {:?}",
        confirm.fields
    );
    assert!(
        confirm.fields.iter().any(|f| f.name == "token"
            && matches!(f.kind, ActionFieldKind::Text { .. })
            && f.required),
        "external-confirm confirm carries a required token text input: {:?}",
        confirm.fields
    );

    // Nix Update carries the optional rollback_timeout_secs field.
    let nix_update = actions
        .iter()
        .find(|a| {
            a.action == "nix-update"
                && a.fields
                    .iter()
                    .any(|f| f.name == "dry_build_only" && f.value == "false")
        })
        .expect("nix update action");
    assert!(
        nix_update
            .fields
            .iter()
            .any(|f| f.name == "rollback_timeout_secs"
                && matches!(f.kind, ActionFieldKind::Text { .. })
                && !f.required),
        "nix update carries optional rollback_timeout_secs: {:?}",
        nix_update.fields
    );

    // sora has no pending rollback -> no Confirm Update action.
    let sora = view
        .sections
        .iter()
        .find(|s| s.id == "node-sora")
        .expect("sora section");
    let sora_confirm = sora.blocks.iter().any(|b| {
        matches!(b, Block::Actions { actions, .. } if actions.iter().any(|a| a.action == "confirm"))
    });
    assert!(
        !sora_confirm,
        "node without pending_rollback must not emit Confirm Update"
    );
}

#[test]
fn render_view_confirm_action_omits_token_input_without_external_confirm() {
    // implements: cfbe65370ed2d90c29bdafb85751b042af46cb7e2b25938b0cbbf88a3e46a56a@cfbe65370ed2d90c29bdafb85751b042af46cb7e2b25938b0cbbf88a3e46a56a
    // task: a853e5055f4a4e47940074b0104796117be9f2aa03ebfdddd3d84913b997eab3@a853e5055f4a4e47940074b0104796117be9f2aa03ebfdddd3d84913b997eab3
    let mut store = FleetStore::new();
    let mut nix = nix_status(36);
    let mut pending = pending_rollback_info();
    pending.require_external_confirm = false;
    nix.pending_rollback = Some(pending);
    store.apply_fleet_event("fleet.edger.nix", &nix_payload(&nix), 100, true);

    let view = render_view(&store.overview());
    let edger = view
        .sections
        .iter()
        .find(|s| s.id == "node-edger")
        .expect("edger section");
    let confirm = edger
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::Actions { actions, .. } => Some(actions.iter()),
            _ => None,
        })
        .flatten()
        .find(|a| a.action == "confirm")
        .expect("Confirm Update action emitted");
    assert!(
        !confirm.fields.iter().any(|f| f.name == "token"),
        "no token input when external confirm is not required: {:?}",
        confirm.fields
    );
}

#[test]
fn local_host_nests_qualified_self_node_id_under_bare_child() {
    let mut store = FleetStore::new();
    store.apply_topology_snapshot(
        &[
            NodeRef {
                node_id: "edger".into(),
                links: vec!["stable".into()],
            },
            NodeRef {
                node_id: "yolo".into(),
                links: vec!["stable".into()],
            },
        ],
        100,
    );
    store.apply_fleet_event(
        "fleet.edger.incus",
        &incus_payload(vec![container(
            "yolo",
            ContainerState::Running,
            ContainerKind::NixOS,
            Some("edger::yolo"),
        )]),
        100,
        true,
    );
    store.apply_fleet_event(
        "fleet.yolo.repo",
        &repo_payload(vec![repo_status("tsui", false)]),
        110,
        true,
    );

    let overview = store.overview();
    let ids: Vec<&str> = overview.nodes.iter().map(|n| n.node_id.as_str()).collect();
    assert_eq!(ids, vec!["edger"], "bare child is nested, not top-level");
    let edger = node(&overview, "edger");
    let incus = edger.incus.as_ref().expect("edger incus entries");
    let yolo = incus.iter().find(|c| c.name == "yolo").expect("yolo entry");
    let nested = yolo
        .nested
        .as_ref()
        .expect("qualified local child nests under its host");
    assert_eq!(nested.node_id, "yolo");
    assert!(nested.online);
    assert_eq!(
        nested
            .repos
            .as_ref()
            .and_then(|r| r.first())
            .map(|r| r.name.as_str()),
        Some("tsui")
    );
}

#[test]
fn peered_host_nests_exact_and_bare_self_node_id_children() {
    let mut store = FleetStore::new();
    store.apply_topology_snapshot(
        &[
            NodeRef {
                node_id: "edger::edger".into(),
                links: vec!["stable".into()],
            },
            NodeRef {
                node_id: "edger::yolo".into(),
                links: vec!["stable".into()],
            },
            NodeRef {
                node_id: "edger::web".into(),
                links: vec!["stable".into()],
            },
        ],
        100,
    );
    store.apply_fleet_event(
        "fleet.edger::edger.incus",
        &incus_payload(vec![
            container(
                "yolo",
                ContainerState::Running,
                ContainerKind::NixOS,
                Some("edger::yolo"),
            ),
            container(
                "web",
                ContainerState::Running,
                ContainerKind::OCI,
                Some("web"),
            ),
        ]),
        100,
        true,
    );

    let overview = store.overview();
    let ids: Vec<&str> = overview.nodes.iter().map(|n| n.node_id.as_str()).collect();
    assert_eq!(ids, vec!["edger::edger"]);
    let host = node(&overview, "edger::edger");
    let incus = host.incus.as_ref().expect("host incus entries");
    let yolo = incus.iter().find(|c| c.name == "yolo").expect("yolo entry");
    assert_eq!(
        yolo.nested.as_ref().map(|n| n.node_id.as_str()),
        Some("edger::yolo"),
        "exact qualified self_node_id matches"
    );
    let web = incus.iter().find(|c| c.name == "web").expect("web entry");
    assert_eq!(
        web.nested.as_ref().map(|n| n.node_id.as_str()),
        Some("edger::web"),
        "bare self_node_id qualifies with the host's peer prefix"
    );
}

#[test]
fn two_peered_hosts_nest_same_container_name_without_collision() {
    let mut store = FleetStore::new();
    store.apply_topology_snapshot(
        &[
            NodeRef {
                node_id: "edger::edger".into(),
                links: vec!["stable".into()],
            },
            NodeRef {
                node_id: "edger::yolo".into(),
                links: vec!["stable".into()],
            },
            NodeRef {
                node_id: "pc::pc".into(),
                links: vec!["stable".into()],
            },
            NodeRef {
                node_id: "pc::yolo".into(),
                links: vec!["stable".into()],
            },
        ],
        100,
    );
    store.apply_fleet_event(
        "fleet.edger::edger.incus",
        &incus_payload(vec![container(
            "yolo",
            ContainerState::Running,
            ContainerKind::NixOS,
            Some("yolo"),
        )]),
        100,
        true,
    );
    store.apply_fleet_event(
        "fleet.pc::pc.incus",
        &incus_payload(vec![container(
            "yolo",
            ContainerState::Running,
            ContainerKind::NixOS,
            Some("yolo"),
        )]),
        100,
        true,
    );
    store.apply_fleet_event(
        "fleet.edger::yolo.repo",
        &repo_payload(vec![repo_status("edger-work", false)]),
        110,
        true,
    );
    store.apply_fleet_event(
        "fleet.pc::yolo.repo",
        &repo_payload(vec![repo_status("pc-work", false)]),
        110,
        true,
    );

    let overview = store.overview();
    let ids: Vec<&str> = overview.nodes.iter().map(|n| n.node_id.as_str()).collect();
    assert_eq!(ids, vec!["edger::edger", "pc::pc"]);

    let edger_child = node(&overview, "edger::edger")
        .incus
        .as_ref()
        .and_then(|cs| cs.iter().find(|c| c.name == "yolo"))
        .and_then(|c| c.nested.as_ref())
        .expect("edger::yolo nested under edger::edger");
    assert_eq!(edger_child.node_id, "edger::yolo");
    assert_eq!(
        edger_child
            .repos
            .as_ref()
            .and_then(|r| r.first())
            .map(|r| r.name.as_str()),
        Some("edger-work")
    );

    let pc_child = node(&overview, "pc::pc")
        .incus
        .as_ref()
        .and_then(|cs| cs.iter().find(|c| c.name == "yolo"))
        .and_then(|c| c.nested.as_ref())
        .expect("pc::yolo nested under pc::pc");
    assert_eq!(pc_child.node_id, "pc::yolo");
    assert_eq!(
        pc_child
            .repos
            .as_ref()
            .and_then(|r| r.first())
            .map(|r| r.name.as_str()),
        Some("pc-work")
    );
}
