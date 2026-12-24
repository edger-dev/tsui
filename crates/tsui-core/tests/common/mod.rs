//! Shared fleet-payload fixtures for `tsui-core` tests.
//!
//! Encodes the same `fleet.<node>.<cell>` wire payloads that `moco-repo`,
//! `moco-nix`, and `moco-incus` `wire::dispatch` produce, using the cell
//! crates' own `wire::encode` so the tests exercise the real Styx decoding path.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use moco_incus::schema::{
    ContainerGenInfo, ContainerKind, ContainerState, ContainerStatus, SnapshotInfo,
};
use moco_incus::wire::StatusReply as IncusReply;
use moco_nix::schema::{GenInfo, NixStatus, Platform};
use moco_repo::schema::RepoStatus;
use moco_repo::wire::StatusReply as RepoReply;

/// Encode a `moco_repo::wire::StatusReply` to its Styx wire bytes.
pub fn repo_payload(repos: Vec<RepoStatus>) -> Vec<u8> {
    moco_repo::wire::encode(&RepoReply { repos }).expect("encode repo reply")
}

/// Encode a `NixStatus` (the `moco_nix::wire::StatusReply` alias) to Styx bytes.
pub fn nix_payload(nix: &NixStatus) -> Vec<u8> {
    moco_nix::wire::encode(nix).expect("encode nix reply")
}

/// Encode an `moco_incus::wire::StatusReply` to its Styx wire bytes.
pub fn incus_payload(containers: Vec<ContainerStatus>) -> Vec<u8> {
    moco_incus::wire::encode(&IncusReply { containers }).expect("encode incus reply")
}

pub fn repo_status(name: &str, dirty: bool) -> RepoStatus {
    RepoStatus {
        name: name.to_string(),
        path: format!("/home/yj/agents/{name}"),
        branch: "main".to_string(),
        head_sha: "abc1234".to_string(),
        head_subject: format!("{name} latest work"),
        head_ts: 1_700_000_000,
        dirty,
        ahead: 0,
        behind: 0,
        auto_sync: false,
        last_error: None,
    }
}

pub fn nix_status(generation: u64) -> NixStatus {
    NixStatus {
        platform: Platform::NixOS,
        system: Some(GenInfo {
            generation,
            label: format!("nixos-system-edger-{generation}"),
            store_path: format!(
                "/nix/store/00000000000000000000000000000000-nixos-system-{generation}"
            ),
            activated_at: Some(1_700_000_000),
            rev: Some("deadbeef".to_string()),
        }),
        home_manager: None,
        auto_update: false,
        active_job_id: None,
        pending_rollback: None,
    }
}

pub fn container(
    name: &str,
    state: ContainerState,
    kind: ContainerKind,
    self_node_id: Option<&str>,
) -> ContainerStatus {
    ContainerStatus {
        name: name.to_string(),
        state,
        ips: vec!["10.0.10.20".to_string()],
        kind,
        self_node_id: self_node_id.map(str::to_string),
        nixos_gen: Some(ContainerGenInfo {
            generation: 36,
            label: "nixos-system-yolo-lxc".to_string(),
            store_path: "/nix/store/yolo-nixos-system".to_string(),
            activated_at: Some(1_700_000_000),
            rev: Some("a349d4b".to_string()),
        }),
        snapshots: vec![SnapshotInfo {
            name: "baseline".to_string(),
            created_at: Some("2026-12-01T00:00:00Z".to_string()),
        }],
    }
}
