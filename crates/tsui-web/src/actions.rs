//! Injectable async action handler trait and request/response types for `tsui-web`.
//!
//! Keeps `tsui-web` completely free of `hub` or `hub-protocol` dependencies:
//! transports implement [`ActionHandler`] and pass it into [`crate::ConsoleState`].
//!
//! implements: 2c76289333cf3528feaee872baf0b4e60c99a7e794aa0eda042b14ac640af5b6@2c76289333cf3528feaee872baf0b4e60c99a7e794aa0eda042b14ac640af5b6
//! task: 8b7e716b4410992ed5ee4be761bf0b63cbff8f73061f8ea187486592f5263bb4@8b7e716b4410992ed5ee4be761bf0b63cbff8f73061f8ea187486592f5263bb4
//! implements: cfbe65370ed2d90c29bdafb85751b042af46cb7e2b25938b0cbbf88a3e46a56a@cfbe65370ed2d90c29bdafb85751b042af46cb7e2b25938b0cbbf88a3e46a56a
//! task: a853e5055f4a4e47940074b0104796117be9f2aa03ebfdddd3d84913b997eab3@a853e5055f4a4e47940074b0104796117be9f2aa03ebfdddd3d84913b997eab3

use std::future::Future;
use std::pin::Pin;

/// Boxed `Send` future returned by [`ActionHandler`] methods (no extra crate).
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Target profile scope for a Nix update action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NixUpdateScope {
    /// NixOS or Darwin system profile.
    System,
    /// Home Manager profile.
    HomeManager,
    /// Both system and Home Manager profiles.
    Both,
}

impl NixUpdateScope {
    /// Parse a scope string from JSON (`system`, `home_manager`, `both`).
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "system" => Some(Self::System),
            "home_manager" | "home-manager" | "homemanager" => Some(Self::HomeManager),
            "both" => Some(Self::Both),
            _ => None,
        }
    }
}

/// Error returned by an [`ActionHandler`], mapping cleanly to an HTTP status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActionError {
    /// Invalid request or rejected by target (`400 Bad Request`).
    BadRequest(String),
    /// Unknown node, connector, or job (`404 Not Found`).
    NotFound(String),
    /// Actions are not enabled on this console (`501 Not Implemented`).
    NotImplemented(String),
    /// Upstream connector, transport, or wire-codec error (`502 Bad Gateway`).
    Upstream(String),
    /// Upstream hub connection is not currently available (`503 Service Unavailable`).
    Unavailable(String),
}

impl ActionError {
    /// HTTP status code corresponding to this error variant.
    pub fn status_code(&self) -> u16 {
        match self {
            Self::BadRequest(_) => 400,
            Self::NotFound(_) => 404,
            Self::NotImplemented(_) => 501,
            Self::Upstream(_) => 502,
            Self::Unavailable(_) => 503,
        }
    }

    /// Human-readable error detail.
    pub fn message(&self) -> &str {
        match self {
            Self::BadRequest(msg)
            | Self::NotFound(msg)
            | Self::NotImplemented(msg)
            | Self::Upstream(msg)
            | Self::Unavailable(msg) => msg,
        }
    }
}

/// Request for `POST /api/actions/fetch`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchActionRequest {
    /// Target node id.
    pub node: String,
    /// Optional repository name (`None` fetches all configured repos).
    pub name: Option<String>,
}

/// Reply for `POST /api/actions/fetch`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchActionReply {
    /// JSON representation of the refreshed repos list.
    pub repos: serde_json::Value,
}

/// Request for `POST /api/actions/sync`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncActionRequest {
    /// Target node id.
    pub node: String,
    /// Repository name.
    pub name: String,
    /// Optional target commit SHA.
    pub target_sha: Option<String>,
}

/// Request for `POST /api/actions/auto-sync`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoSyncRequest {
    /// Target node id.
    pub node: String,
    /// Repository name.
    pub name: String,
    /// Desired auto-sync flag.
    pub enabled: bool,
}

/// Reply for `POST /api/actions/auto-sync`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoSyncReply {
    /// JSON representation of the updated repo status.
    pub repo: serde_json::Value,
}

/// Request for `POST /api/actions/nix-update`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NixUpdateRequest {
    /// Target node id.
    pub node: String,
    /// Optional expected flake repo HEAD SHA.
    pub target_sha: Option<String>,
    /// Update scope.
    pub scope: NixUpdateScope,
    /// If true, run build only and skip switch.
    pub dry_build_only: bool,
    /// Optional Tier 2 rollback timeout in seconds (0 is rejected upstream).
    pub rollback_timeout_secs: Option<u64>,
}

/// Request for `POST /api/actions/auto-update`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoUpdateRequest {
    /// Target node id.
    pub node: String,
    /// Desired auto-update flag.
    pub enabled: bool,
}

/// Reply for `POST /api/actions/auto-update`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoUpdateReply {
    /// JSON representation of the updated Nix status.
    pub nix: serde_json::Value,
}

/// Request for `POST /api/actions/confirm`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfirmRequest {
    /// Target node id.
    pub node: String,
    /// Confirmation token for the armed Tier 2 rollback timer.
    pub token: String,
}

/// Reply for `POST /api/actions/confirm`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfirmReply {
    /// JSON representation of the updated Nix status.
    pub nix: serde_json::Value,
}

/// Request for `POST /api/actions/incus-snapshot`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncusSnapshotRequest {
    /// Target node id.
    pub node: String,
    /// Container name.
    pub name: String,
    /// Snapshot label.
    pub label: String,
}

/// Request for `POST /api/actions/incus-restore`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncusRestoreRequest {
    /// Target node id.
    pub node: String,
    /// Container name.
    pub name: String,
    /// Snapshot name to restore.
    pub snapshot: String,
}

/// Request for `POST /api/actions/incus-update`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncusUpdateRequest {
    /// Target node id.
    pub node: String,
    /// Container name.
    pub name: String,
    /// Optional target SHA.
    pub target_sha: Option<String>,
}

/// Reply returned by any action that starts an async `moco-job` job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobStarted {
    /// Registry-assigned job id.
    pub job_id: String,
}

/// One job entry returned by `GET /api/jobs/<node>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobListItem {
    /// Job id.
    pub id: String,
    /// Optional recipe/declared name.
    pub name: String,
    /// Human-readable status string.
    pub status: String,
    /// Whether the job has reached a terminal state.
    pub terminal: bool,
    /// Command argv executed by the job.
    pub argv: Vec<String>,
    /// Working directory of the job.
    pub cwd: String,
}

/// Reply for `GET /api/jobs/<node>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobListReply {
    /// Jobs known to the node.
    pub jobs: Vec<JobListItem>,
}

/// Incremental log chunk returned by `GET /api/jobs/<node>/<job_id>/logs`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobLogChunk {
    /// UTF-8 lossy text decoded from the tailed bytes.
    pub text: String,
    /// Next logical byte offset to pass on the subsequent read.
    pub next_offset: u64,
    /// Number of bytes skipped due to scrollback eviction.
    pub skipped: u64,
    /// Human-readable job status (e.g. `Running`, `Done`, `Killed`).
    pub status: String,
    /// Whether the job has reached a terminal state.
    pub terminal: bool,
    /// Exit code when `status` is `Done`.
    pub exit_code: Option<i32>,
}

/// Reply for `POST /api/jobs/<node>/<job_id>/kill`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobKilled {
    /// Killed job id.
    pub id: String,
}

/// Injectable async action handler invoked by `tsui-web`'s HTTP routes.
pub trait ActionHandler: Send + Sync {
    /// Trigger a git fetch on a node.
    fn fetch(
        &self,
        req: FetchActionRequest,
    ) -> BoxFuture<'_, Result<FetchActionReply, ActionError>>;

    /// Start a git sync job on a node.
    fn sync(&self, req: SyncActionRequest) -> BoxFuture<'_, Result<JobStarted, ActionError>>;

    /// Toggle repository auto-sync on a node.
    fn set_auto_sync(
        &self,
        req: AutoSyncRequest,
    ) -> BoxFuture<'_, Result<AutoSyncReply, ActionError>>;

    /// Start a Nix dry-build or update job on a node.
    fn nix_update(&self, req: NixUpdateRequest) -> BoxFuture<'_, Result<JobStarted, ActionError>>;

    /// Toggle Nix auto-update on a node.
    fn set_auto_update(
        &self,
        req: AutoUpdateRequest,
    ) -> BoxFuture<'_, Result<AutoUpdateReply, ActionError>>;

    /// Confirm a pending Tier 2 rollback update on a node.
    fn confirm(&self, req: ConfirmRequest) -> BoxFuture<'_, Result<ConfirmReply, ActionError>> {
        let _ = req;
        Box::pin(async {
            Err(ActionError::NotImplemented(
                "confirm is not implemented".to_string(),
            ))
        })
    }

    /// Start an Incus container snapshot job on a node.
    fn incus_snapshot(
        &self,
        req: IncusSnapshotRequest,
    ) -> BoxFuture<'_, Result<JobStarted, ActionError>>;

    /// Start an Incus container restore job on a node.
    fn incus_restore(
        &self,
        req: IncusRestoreRequest,
    ) -> BoxFuture<'_, Result<JobStarted, ActionError>>;

    /// Start an Incus container update job on a node.
    fn incus_update(
        &self,
        req: IncusUpdateRequest,
    ) -> BoxFuture<'_, Result<JobStarted, ActionError>>;

    /// List jobs on a node.
    fn list_jobs(&self, node: String) -> BoxFuture<'_, Result<JobListReply, ActionError>>;

    /// Tail logs from a job starting at `offset`.
    fn tail_job(
        &self,
        node: String,
        job_id: String,
        offset: u64,
    ) -> BoxFuture<'_, Result<JobLogChunk, ActionError>>;

    /// Cancel/kill a running job on a node.
    fn kill_job(
        &self,
        node: String,
        job_id: String,
    ) -> BoxFuture<'_, Result<JobKilled, ActionError>>;
}

/// Default read-only [`ActionHandler`] that rejects every action with `501 Not Implemented`.
#[derive(Debug, Default, Clone, Copy)]
pub struct ReadOnlyActions;

impl ReadOnlyActions {
    fn disabled<T>() -> BoxFuture<'static, Result<T, ActionError>> {
        Box::pin(async {
            Err(ActionError::NotImplemented(
                "actions are disabled in read-only mode".to_string(),
            ))
        })
    }
}

impl ActionHandler for ReadOnlyActions {
    fn fetch(
        &self,
        _req: FetchActionRequest,
    ) -> BoxFuture<'_, Result<FetchActionReply, ActionError>> {
        Self::disabled()
    }

    fn sync(&self, _req: SyncActionRequest) -> BoxFuture<'_, Result<JobStarted, ActionError>> {
        Self::disabled()
    }

    fn set_auto_sync(
        &self,
        _req: AutoSyncRequest,
    ) -> BoxFuture<'_, Result<AutoSyncReply, ActionError>> {
        Self::disabled()
    }

    fn nix_update(&self, _req: NixUpdateRequest) -> BoxFuture<'_, Result<JobStarted, ActionError>> {
        Self::disabled()
    }

    fn set_auto_update(
        &self,
        _req: AutoUpdateRequest,
    ) -> BoxFuture<'_, Result<AutoUpdateReply, ActionError>> {
        Self::disabled()
    }

    fn incus_snapshot(
        &self,
        _req: IncusSnapshotRequest,
    ) -> BoxFuture<'_, Result<JobStarted, ActionError>> {
        Self::disabled()
    }

    fn incus_restore(
        &self,
        _req: IncusRestoreRequest,
    ) -> BoxFuture<'_, Result<JobStarted, ActionError>> {
        Self::disabled()
    }

    fn incus_update(
        &self,
        _req: IncusUpdateRequest,
    ) -> BoxFuture<'_, Result<JobStarted, ActionError>> {
        Self::disabled()
    }

    fn list_jobs(&self, _node: String) -> BoxFuture<'_, Result<JobListReply, ActionError>> {
        Self::disabled()
    }

    fn tail_job(
        &self,
        _node: String,
        _job_id: String,
        _offset: u64,
    ) -> BoxFuture<'_, Result<JobLogChunk, ActionError>> {
        Self::disabled()
    }

    fn kill_job(
        &self,
        _node: String,
        _job_id: String,
    ) -> BoxFuture<'_, Result<JobKilled, ActionError>> {
        Self::disabled()
    }
}
