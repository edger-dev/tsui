//! Routed hub RPC [`tsui_web::ActionHandler`] implementation for `hub-console`.
//!
//! Dispatches `tsui-web` action and job log requests over the active
//! `ConsumerApiClient` to `repo-0`, `nix-0` (including `confirm`), `incus-0`,
//! and `jobs-0` using
//! `facet-styx` compact expr encoding/decoding.
//!
//! implements: c93df334c916701b616af68104ea153266eb7e15deaee667f0e484c60b340e19@c93df334c916701b616af68104ea153266eb7e15deaee667f0e484c60b340e19
//! task: 8b7e716b4410992ed5ee4be761bf0b63cbff8f73061f8ea187486592f5263bb4@8b7e716b4410992ed5ee4be761bf0b63cbff8f73061f8ea187486592f5263bb4
//! implements: cfbe65370ed2d90c29bdafb85751b042af46cb7e2b25938b0cbbf88a3e46a56a@cfbe65370ed2d90c29bdafb85751b042af46cb7e2b25938b0cbbf88a3e46a56a
//! task: a853e5055f4a4e47940074b0104796117be9f2aa03ebfdddd3d84913b997eab3@a853e5055f4a4e47940074b0104796117be9f2aa03ebfdddd3d84913b997eab3

use std::fmt::Write as _;
use std::sync::Arc;

use hub_protocol::service::ConsumerApiClient;
use hub_protocol::{HubError, LinkSelector, NodeError, NodeId, RouteError, RoutedCall};
use moco_job::JobStatus;
use moco_nix::schema::UpdateScope;
use moco_repo::schema::RepoStatus;
use tokio::sync::RwLock;
use tsui_web::{
    ActionError, ActionHandler, AutoSyncReply, AutoSyncRequest, AutoUpdateReply, AutoUpdateRequest,
    BoxFuture, ConfirmReply, ConfirmRequest, FetchActionReply, FetchActionRequest,
    IncusRestoreRequest, IncusSnapshotRequest, IncusUpdateRequest, JobKilled, JobListItem,
    JobListReply, JobLogChunk, JobStarted, NixUpdateRequest, NixUpdateScope, SyncActionRequest,
};

/// Active hub consumer client shared between the subscriber and action handler.
pub type SharedHubClient = Arc<RwLock<Option<ConsumerApiClient>>>;

/// Dispatches `tsui-web` actions and `moco-job` log reads over `hub` routed RPCs.
pub struct HubActionHandler {
    client: SharedHubClient,
}

impl HubActionHandler {
    /// Construct a handler backed by the shared active hub consumer client.
    pub fn new(client: SharedHubClient) -> Self {
        Self { client }
    }

    async fn route_bytes(
        &self,
        node: &str,
        connector: &str,
        method: &str,
        payload: Vec<u8>,
    ) -> Result<Vec<u8>, ActionError> {
        let client = { self.client.read().await.clone() };
        let Some(client) = client else {
            return Err(ActionError::Unavailable(
                "hub consumer is not currently connected".to_string(),
            ));
        };
        let target = LinkSelector::node(NodeId(node.to_string()));
        let call = RoutedCall {
            connector: connector.to_string(),
            method: method.to_string(),
            payload,
        };
        match client.route(target, call).await {
            Ok(reply) => Ok(reply.payload),
            Err(vox::VoxError::User(route_err)) => Err(map_route_error(route_err.as_ref())),
            Err(err) => Err(ActionError::Upstream(format!(
                "hub transport error: {err:?}"
            ))),
        }
    }
}

fn map_route_error(err: &RouteError) -> ActionError {
    match err {
        RouteError::Hub(HubError::UnknownNode) => ActionError::NotFound("unknown node".to_string()),
        RouteError::Hub(HubError::UnknownLink) => {
            ActionError::NotFound("no connected link for node".to_string())
        }
        RouteError::Hub(HubError::UnknownSession) => {
            ActionError::NotFound("unknown session".to_string())
        }
        RouteError::Hub(HubError::Rejected(msg) | HubError::Internal(msg)) => {
            ActionError::Upstream(msg.clone())
        }
        RouteError::Node(NodeError::UnknownConnector) => {
            ActionError::NotFound("connector not mounted on target node".to_string())
        }
        RouteError::Node(NodeError::Rejected(msg)) => {
            let lower = msg.to_ascii_lowercase();
            if lower.contains("not found")
                || lower.contains("no such")
                || lower.contains("unknown job")
            {
                ActionError::NotFound(msg.clone())
            } else {
                ActionError::BadRequest(msg.clone())
            }
        }
    }
}

fn encode_err(detail: String) -> ActionError {
    ActionError::Upstream(format!("failed to encode Styx request: {detail}"))
}

fn decode_err(detail: String) -> ActionError {
    ActionError::Upstream(format!("failed to decode Styx reply: {detail}"))
}

fn format_job_status(status: &JobStatus) -> (String, Option<i32>) {
    match status {
        JobStatus::PendingApproval => ("PendingApproval".to_string(), None),
        JobStatus::Running => ("Running".to_string(), None),
        JobStatus::Done { code } => ("Done".to_string(), Some(*code)),
        JobStatus::Killed => ("Killed".to_string(), None),
        JobStatus::TimedOut => ("TimedOut".to_string(), None),
        JobStatus::Failed { error } => (format!("Failed: {error}"), None),
        JobStatus::Denied { reason } => (format!("Denied ({reason:?})"), None),
        JobStatus::OutcomeUnknown => ("OutcomeUnknown".to_string(), None),
    }
}

fn repo_status_json(r: &RepoStatus) -> serde_json::Value {
    serde_json::json!({
        "name": r.name,
        "path": r.path,
        "branch": r.branch,
        "head_sha": r.head_sha,
        "head_subject": r.head_subject,
        "head_ts": r.head_ts,
        "dirty": r.dirty,
        "ahead": r.ahead,
        "behind": r.behind,
        "auto_sync": r.auto_sync,
        "last_error": r.last_error,
    })
}

fn nix_status_json(nix: &moco_nix::schema::NixStatus) -> serde_json::Value {
    let gen_json = |info: &Option<moco_nix::schema::GenInfo>| match info {
        Some(g) => serde_json::json!({
            "generation": g.generation,
            "label": g.label,
            "store_path": g.store_path,
            "activated_at": g.activated_at,
            "rev": g.rev,
        }),
        None => serde_json::Value::Null,
    };
    let rollback_json = |info: &Option<moco_nix::schema::PendingRollbackInfo>| match info {
        Some(r) => serde_json::json!({
            "timer_unit": r.timer_unit,
            "deadline_unix_secs": r.deadline_unix_secs,
            "require_external_confirm": r.require_external_confirm,
            "previous_system": r.previous_system,
        }),
        None => serde_json::Value::Null,
    };
    serde_json::json!({
        "platform": format!("{:?}", nix.platform),
        "system": gen_json(&nix.system),
        "home_manager": gen_json(&nix.home_manager),
        "auto_update": nix.auto_update,
        "active_job_id": nix.active_job_id,
        "pending_rollback": rollback_json(&nix.pending_rollback),
    })
}

impl ActionHandler for HubActionHandler {
    fn fetch(
        &self,
        req: FetchActionRequest,
    ) -> BoxFuture<'_, Result<FetchActionReply, ActionError>> {
        Box::pin(async move {
            let payload =
                moco_repo::wire::encode(&moco_repo::wire::FetchRequest { name: req.name })
                    .map_err(encode_err)?;
            let raw = self
                .route_bytes(&req.node, "repo-0", "fetch", payload)
                .await?;
            let reply: moco_repo::wire::FetchReply =
                decode_styx_reply(&raw, moco_repo::wire::decode).map_err(decode_err)?;
            let repos =
                serde_json::Value::Array(reply.repos.iter().map(repo_status_json).collect());
            Ok(FetchActionReply { repos })
        })
    }

    fn sync(&self, req: SyncActionRequest) -> BoxFuture<'_, Result<JobStarted, ActionError>> {
        Box::pin(async move {
            let payload = moco_repo::wire::encode(&moco_repo::wire::SyncRequest {
                name: req.name,
                target_sha: req.target_sha,
            })
            .map_err(encode_err)?;
            let raw = self
                .route_bytes(&req.node, "repo-0", "sync", payload)
                .await?;
            let reply: moco_repo::wire::SyncReply =
                decode_styx_reply(&raw, moco_repo::wire::decode).map_err(decode_err)?;
            Ok(JobStarted {
                job_id: reply.job_id,
            })
        })
    }

    fn set_auto_sync(
        &self,
        req: AutoSyncRequest,
    ) -> BoxFuture<'_, Result<AutoSyncReply, ActionError>> {
        Box::pin(async move {
            let payload = moco_repo::wire::encode(&moco_repo::wire::SetAutoSyncRequest {
                name: req.name,
                enabled: req.enabled,
            })
            .map_err(encode_err)?;
            let raw = self
                .route_bytes(&req.node, "repo-0", "set_auto_sync", payload)
                .await?;
            let reply: moco_repo::wire::SetAutoSyncReply =
                decode_styx_reply(&raw, moco_repo::wire::decode).map_err(decode_err)?;
            Ok(AutoSyncReply {
                repo: repo_status_json(&reply),
            })
        })
    }

    fn nix_update(&self, req: NixUpdateRequest) -> BoxFuture<'_, Result<JobStarted, ActionError>> {
        Box::pin(async move {
            let scope = match req.scope {
                NixUpdateScope::System => UpdateScope::System,
                NixUpdateScope::HomeManager => UpdateScope::HomeManager,
                NixUpdateScope::Both => UpdateScope::Both,
            };
            let payload = moco_nix::wire::encode(&moco_nix::wire::UpdateRequest {
                target_sha: req.target_sha,
                scope,
                dry_build_only: req.dry_build_only,
                rollback_timeout_secs: req.rollback_timeout_secs,
            })
            .map_err(encode_err)?;
            let raw = self
                .route_bytes(&req.node, "nix-0", "update", payload)
                .await?;
            let reply: moco_nix::wire::UpdateReply =
                decode_styx_reply(&raw, moco_nix::wire::decode).map_err(decode_err)?;
            Ok(JobStarted {
                job_id: reply.job_id,
            })
        })
    }

    fn set_auto_update(
        &self,
        req: AutoUpdateRequest,
    ) -> BoxFuture<'_, Result<AutoUpdateReply, ActionError>> {
        Box::pin(async move {
            let payload = moco_nix::wire::encode(&moco_nix::wire::SetAutoUpdateRequest {
                enabled: req.enabled,
            })
            .map_err(encode_err)?;
            let raw = self
                .route_bytes(&req.node, "nix-0", "set_auto_update", payload)
                .await?;
            let reply: moco_nix::wire::SetAutoUpdateReply =
                decode_styx_reply(&raw, moco_nix::wire::decode).map_err(decode_err)?;
            Ok(AutoUpdateReply {
                nix: nix_status_json(&reply),
            })
        })
    }

    fn confirm(&self, req: ConfirmRequest) -> BoxFuture<'_, Result<ConfirmReply, ActionError>> {
        Box::pin(async move {
            let payload =
                moco_nix::wire::encode(&moco_nix::wire::ConfirmRequest { token: req.token })
                    .map_err(encode_err)?;
            let raw = self
                .route_bytes(&req.node, "nix-0", "confirm", payload)
                .await?;
            let reply: moco_nix::wire::ConfirmReply =
                decode_styx_reply(&raw, moco_nix::wire::decode).map_err(decode_err)?;
            Ok(ConfirmReply {
                nix: nix_status_json(&reply),
            })
        })
    }

    fn incus_snapshot(
        &self,
        req: IncusSnapshotRequest,
    ) -> BoxFuture<'_, Result<JobStarted, ActionError>> {
        Box::pin(async move {
            let payload = moco_incus::wire::encode(&moco_incus::wire::SnapshotRequest {
                name: req.name,
                label: req.label,
            })
            .map_err(encode_err)?;
            let raw = self
                .route_bytes(&req.node, "incus-0", "snapshot", payload)
                .await?;
            let reply: moco_incus::wire::JobReply =
                decode_styx_reply(&raw, moco_incus::wire::decode).map_err(decode_err)?;
            Ok(JobStarted {
                job_id: reply.job_id,
            })
        })
    }

    fn incus_restore(
        &self,
        req: IncusRestoreRequest,
    ) -> BoxFuture<'_, Result<JobStarted, ActionError>> {
        Box::pin(async move {
            let payload = moco_incus::wire::encode(&moco_incus::wire::RestoreRequest {
                name: req.name,
                snapshot: req.snapshot,
            })
            .map_err(encode_err)?;
            let raw = self
                .route_bytes(&req.node, "incus-0", "restore", payload)
                .await?;
            let reply: moco_incus::wire::JobReply =
                decode_styx_reply(&raw, moco_incus::wire::decode).map_err(decode_err)?;
            Ok(JobStarted {
                job_id: reply.job_id,
            })
        })
    }

    fn incus_update(
        &self,
        req: IncusUpdateRequest,
    ) -> BoxFuture<'_, Result<JobStarted, ActionError>> {
        Box::pin(async move {
            let payload = moco_incus::wire::encode(&moco_incus::wire::UpdateRequest {
                name: req.name,
                target_sha: req.target_sha,
            })
            .map_err(encode_err)?;
            let raw = self
                .route_bytes(&req.node, "incus-0", "update", payload)
                .await?;
            let reply: moco_incus::wire::JobReply =
                decode_styx_reply(&raw, moco_incus::wire::decode).map_err(decode_err)?;
            Ok(JobStarted {
                job_id: reply.job_id,
            })
        })
    }

    fn list_jobs(&self, node: String) -> BoxFuture<'_, Result<JobListReply, ActionError>> {
        Box::pin(async move {
            let raw = self
                .route_bytes(&node, "jobs-0", "list", b"{}".to_vec())
                .await?;
            let reply: moco_job::wire::ListReply =
                decode_styx_reply(&raw, moco_job::wire::decode).map_err(decode_err)?;
            let jobs = reply
                .jobs
                .into_iter()
                .map(|j| {
                    let terminal = j.status.is_terminal();
                    let (status, _code) = format_job_status(&j.status);
                    JobListItem {
                        id: j.id,
                        name: j.name,
                        status,
                        terminal,
                        argv: j.argv,
                        cwd: j.cwd,
                    }
                })
                .collect();
            Ok(JobListReply { jobs })
        })
    }

    fn tail_job(
        &self,
        node: String,
        job_id: String,
        offset: u64,
    ) -> BoxFuture<'_, Result<JobLogChunk, ActionError>> {
        Box::pin(async move {
            let payload =
                moco_job::wire::encode(&moco_job::wire::TailRequest { id: job_id, offset })
                    .map_err(encode_err)?;
            let raw = self.route_bytes(&node, "jobs-0", "tail", payload).await?;
            let reply: moco_job::wire::TailReply =
                decode_styx_reply(&raw, moco_job::wire::decode).map_err(decode_err)?;
            let terminal = reply.status.is_terminal();
            let (status, exit_code) = format_job_status(&reply.status);
            Ok(JobLogChunk {
                text: String::from_utf8_lossy(&reply.bytes).into_owned(),
                next_offset: reply.next_offset,
                skipped: reply.skipped,
                status,
                terminal,
                exit_code,
            })
        })
    }

    fn kill_job(
        &self,
        node: String,
        job_id: String,
    ) -> BoxFuture<'_, Result<JobKilled, ActionError>> {
        Box::pin(async move {
            let payload = moco_job::wire::encode(&moco_job::wire::KillRequest {
                id: job_id,
                caller: moco_job::wire::WireCaller::Console,
            })
            .map_err(encode_err)?;
            let raw = self.route_bytes(&node, "jobs-0", "kill", payload).await?;
            let reply: moco_job::wire::KillReply =
                decode_styx_reply(&raw, moco_job::wire::decode).map_err(decode_err)?;
            Ok(JobKilled { id: reply.id })
        })
    }
}

/// Decode a compact Styx wire reply, working around a `styx-format 1.0.1`
/// compact-mode bug where multi-line strings (such as `moco-nix` shell scripts
/// in `argv` or multi-line error strings) are emitted as inline heredocs
/// (`<<TEXT\n...\nTEXT)`) without a trailing newline after the closing delimiter.
fn decode_styx_reply<T>(
    raw: &[u8],
    decode_fn: impl Fn(&[u8]) -> Result<T, String>,
) -> Result<T, String> {
    match decode_fn(raw) {
        Ok(reply) => Ok(reply),
        Err(first_err) => {
            let text = std::str::from_utf8(raw).map_err(|_| first_err.clone())?;
            let repaired = repair_compact_heredocs(text);
            if repaired == text {
                return Err(first_err);
            }
            decode_fn(repaired.as_bytes()).map_err(|_| first_err)
        }
    }
}

fn repair_compact_heredocs(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;

    while i < bytes.len() {
        let b = bytes[i];
        // Skip quoted strings verbatim so `<<` inside quotes is never rewritten.
        if b == b'"' {
            let end = scan_quoted_string(input, i);
            out.push_str(&input[i..end]);
            i = end;
            continue;
        }
        // Skip Styx raw strings (`r"..."`, `r#"..."#`, …) verbatim.
        if b == b'r'
            && let Some(end) = scan_raw_string(input, i)
        {
            out.push_str(&input[i..end]);
            i = end;
            continue;
        }
        if b == b'<'
            && i + 2 < bytes.len()
            && bytes[i + 1] == b'<'
            && let Some((body, next_idx)) = parse_inline_heredoc(input, i)
        {
            write_styx_quoted(&mut out, body);
            i = next_idx;
            continue;
        }
        if let Some(ch) = input[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

fn scan_quoted_string(input: &str, start: usize) -> usize {
    let mut i = start + 1;
    let mut escaped = false;
    while let Some(ch) = input.get(i..).and_then(|s| s.chars().next()) {
        i += ch.len_utf8();
        if escaped {
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == '"' {
            break;
        }
    }
    i
}

/// If `input[start..]` begins a Styx raw string (`r"..."`, `r#"..."#`, …) and
/// is preceded by a delimiter/whitespace (not part of an identifier like `error`),
/// return the byte index immediately past its closing quote + hashes.
fn scan_raw_string(input: &str, start: usize) -> Option<usize> {
    let bytes = input.as_bytes();
    if start > 0 {
        let prev = bytes[start - 1];
        if prev.is_ascii_alphanumeric() || prev == b'_' || prev == b'-' {
            return None;
        }
    }
    let mut hashes = 0usize;
    let mut j = start + 1;
    while j < bytes.len() && bytes[j] == b'#' {
        hashes += 1;
        j += 1;
    }
    if bytes.get(j) != Some(&b'"') {
        return None;
    }
    j += 1;
    while j < bytes.len() {
        if bytes[j] == b'"' {
            let mut matched = 0usize;
            while matched < hashes && bytes.get(j + 1 + matched) == Some(&b'#') {
                matched += 1;
            }
            if matched == hashes {
                return Some(j + 1 + hashes);
            }
        }
        j += 1;
    }
    None
}

fn parse_inline_heredoc(input: &str, start: usize) -> Option<(&str, usize)> {
    let rest = input.get(start + 2..)?;
    let nl = rest.find('\n')?;
    let delim = &rest[..nl];
    if delim.is_empty()
        || !delim
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
    {
        return None;
    }
    let body_start = start + 2 + nl + 1;
    let after = input.get(body_start..)?;
    let mut search = 0;
    while let Some(pos) = after[search..].find(delim) {
        let abs = search + pos;
        let at_line_start = abs == 0 || after.as_bytes()[abs - 1] == b'\n';
        let after_delim = abs + delim.len();
        let boundary_ok = after
            .as_bytes()
            .get(after_delim)
            .is_none_or(|b| matches!(*b, b'\n' | b'\r' | b' ' | b'\t' | b')' | b'}' | b','));
        if at_line_start && boundary_ok {
            let body_end = if abs > 0 { abs - 1 } else { 0 };
            let body = &after[..body_end];
            return Some((body, body_start + after_delim));
        }
        search = abs + 1;
    }
    None
}

fn write_styx_quoted(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_ascii_control() => {
                let _ = write!(out, "\\u{{{:04x}}}", c as u32);
            }
            other => out.push(other),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_list_reply_handles_multiline_argv_heredoc() {
        let reply = moco_job::wire::ListReply {
            jobs: vec![moco_job::wire::JobSummary {
                id: "job-1".into(),
                status: JobStatus::Done { code: 0 },
                scope: moco_job::Scope::System,
                name: String::new(),
                port: 0,
                external: false,
                restarts: 0,
                argv: vec![
                    "/bin/sh".into(),
                    "-eu".into(),
                    "-c".into(),
                    "set -eu\nTEXT=ignored\necho 'line1'\necho 'line2'\nexit 0".into(),
                ],
                cwd: "/tmp".into(),
                verdict: moco_job::Verdict::Ungoverned,
                phase_s: 0,
            }],
        };
        let bytes = moco_job::wire::encode(&reply).unwrap_or_else(|e| panic!("encode: {e}"));
        let decoded: moco_job::wire::ListReply = decode_styx_reply(&bytes, moco_job::wire::decode)
            .unwrap_or_else(|e| panic!("decode: {e}"));
        assert_eq!(decoded.jobs.len(), 1);
        assert_eq!(decoded.jobs[0].id, "job-1");
        assert_eq!(decoded.jobs[0].argv, reply.jobs[0].argv);
    }

    #[test]
    fn decode_styx_reply_handles_raw_strings_and_control_chars_alongside_heredocs() {
        let reply = moco_job::wire::ListReply {
            jobs: vec![moco_job::wire::JobSummary {
                id: "job-raw".into(),
                status: JobStatus::Failed {
                    error: "\x1b[31mboom\x1b[0m\nline 2\nline 3\nline 4".into(),
                },
                scope: moco_job::Scope::System,
                name: r#"a\b\c\d\"#.into(),
                port: 0,
                external: false,
                restarts: 0,
                argv: vec![
                    r#"c:\a\b\c\d\"#.into(),
                    "line 1\nline 2\nline 3\nline 4".into(),
                ],
                cwd: "/tmp".into(),
                verdict: moco_job::Verdict::Ungoverned,
                phase_s: 0,
            }],
        };
        let bytes = moco_job::wire::encode(&reply).unwrap_or_else(|e| panic!("encode: {e}"));
        let decoded: moco_job::wire::ListReply = decode_styx_reply(&bytes, moco_job::wire::decode)
            .unwrap_or_else(|e| panic!("decode: {e}"));
        assert_eq!(decoded, reply);

        let raw_input = "{a r#\"inner \" <<TEXT\nkept\nTEXT\"#, b <<TEXT\nx\ny\nTEXT}";
        let repaired = repair_compact_heredocs(raw_input);
        assert_eq!(
            repaired,
            "{a r#\"inner \" <<TEXT\nkept\nTEXT\"#, b \"x\\ny\"}"
        );
    }
}
