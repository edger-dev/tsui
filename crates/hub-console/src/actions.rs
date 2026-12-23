//! Routed hub RPC [`tsui_web::ActionHandler`] implementation for `hub-console`.
//!
//! implements: c93df334c916701b616af68104ea153266eb7e15deaee667f0e484c60b340e19@c93df334c916701b616af68104ea153266eb7e15deaee667f0e484c60b340e19
//! task: 8b7e716b4410992ed5ee4be761bf0b63cbff8f73061f8ea187486592f5263bb4@8b7e716b4410992ed5ee4be761bf0b63cbff8f73061f8ea187486592f5263bb4

use std::sync::Arc;

use hub_protocol::service::ConsumerApiClient;
use tokio::sync::RwLock;
use tsui_web::{
    ActionError, ActionHandler, AutoSyncReply, AutoSyncRequest, AutoUpdateReply, AutoUpdateRequest,
    BoxFuture, FetchActionReply, FetchActionRequest, IncusRestoreRequest, IncusSnapshotRequest,
    IncusUpdateRequest, JobKilled, JobListReply, JobLogChunk, JobStarted, NixUpdateRequest,
    SyncActionRequest,
};

/// Active hub consumer client shared between the subscriber and action handler.
pub type SharedHubClient = Arc<RwLock<Option<ConsumerApiClient>>>;

/// Dispatches `tsui-web` actions and `moco-job` log reads over `hub` routed RPCs.
pub struct HubActionHandler {
    _client: SharedHubClient,
}

impl HubActionHandler {
    /// Construct a handler backed by the shared active hub consumer client.
    pub fn new(client: SharedHubClient) -> Self {
        Self { _client: client }
    }

    fn not_ready<T>() -> BoxFuture<'static, Result<T, ActionError>> {
        Box::pin(async {
            Err(ActionError::NotImplemented(
                "hub action handler not yet implemented".to_string(),
            ))
        })
    }
}

impl ActionHandler for HubActionHandler {
    fn fetch(
        &self,
        _req: FetchActionRequest,
    ) -> BoxFuture<'_, Result<FetchActionReply, ActionError>> {
        Self::not_ready()
    }

    fn sync(&self, _req: SyncActionRequest) -> BoxFuture<'_, Result<JobStarted, ActionError>> {
        Self::not_ready()
    }

    fn set_auto_sync(
        &self,
        _req: AutoSyncRequest,
    ) -> BoxFuture<'_, Result<AutoSyncReply, ActionError>> {
        Self::not_ready()
    }

    fn nix_update(&self, _req: NixUpdateRequest) -> BoxFuture<'_, Result<JobStarted, ActionError>> {
        Self::not_ready()
    }

    fn set_auto_update(
        &self,
        _req: AutoUpdateRequest,
    ) -> BoxFuture<'_, Result<AutoUpdateReply, ActionError>> {
        Self::not_ready()
    }

    fn incus_snapshot(
        &self,
        _req: IncusSnapshotRequest,
    ) -> BoxFuture<'_, Result<JobStarted, ActionError>> {
        Self::not_ready()
    }

    fn incus_restore(
        &self,
        _req: IncusRestoreRequest,
    ) -> BoxFuture<'_, Result<JobStarted, ActionError>> {
        Self::not_ready()
    }

    fn incus_update(
        &self,
        _req: IncusUpdateRequest,
    ) -> BoxFuture<'_, Result<JobStarted, ActionError>> {
        Self::not_ready()
    }

    fn list_jobs(&self, _node: String) -> BoxFuture<'_, Result<JobListReply, ActionError>> {
        Self::not_ready()
    }

    fn tail_job(
        &self,
        _node: String,
        _job_id: String,
        _offset: u64,
    ) -> BoxFuture<'_, Result<JobLogChunk, ActionError>> {
        Self::not_ready()
    }

    fn kill_job(
        &self,
        _node: String,
        _job_id: String,
    ) -> BoxFuture<'_, Result<JobKilled, ActionError>> {
        Self::not_ready()
    }
}
