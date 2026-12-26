# Task — Fleet console periodic and on-demand topology refresh

Make `hub-console`'s subscriber reconcile `FleetStore` presence from
`ConsumerApi::topology()` periodically and on-demand, so local and peered
(`<peer>::<node>`) nodes converge to accurate online/offline presence even
against hubs that do not forward peer topology events or after peer link
flaps.

## Specs this realizes

- 56001c2402c7110c4d340038898b6006a6bf9ddac92bde838fee15af2dfeea96 — `hub-console-topology-refresh`

## Plan

ac251579eb8a80b9219a0021ec470682c7e45e8926dda6e575bd11e3cb635181

## Done-when

- `hub-console` exposes `DEFAULT_TOPOLOGY_REFRESH_INTERVAL = 30s` and
  `DEFAULT_OFFLINE_REFRESH_DEBOUNCE = 2s`, plus
  `run_subscriber_with_refresh(hub_addr, auth_token, store, updates,
  shared_client, refresh_interval, offline_debounce)`; `run_subscriber` and
  `run_subscriber_with_client` keep their signatures and use the defaults.
- `connect_and_subscribe` runs a `tokio::select!` loop over `recv_vox` and a
  `MissedTickBehavior::Delay` refresh tick; it tracks `last_refresh`, and a
  live non-retained non-empty `fleet.<node>.<cell>` event for an offline
  correlated node triggers a debounced refresh via
  `correlated_node_id(event)`.
- Successful refreshes apply
  `apply_topology_snapshot(&snapshot_refs(&snapshot), now_unix_ms())` and call
  `notify(updates)`; transient `topology()` errors are logged and skipped
  without tearing down the `fleet.` subscription.
- Integration tests (in-process peered `hub::ServedHub`s `local` peer with
  `remote`): on-demand refresh (long periodic interval, short debounce) makes
  `remote::p2` online within 5s of a live `fleet.p2.nix` event; periodic
  refresh makes `remote::p2` online without a fleet event and returns it to
  offline on disconnect while keeping `last_seen` / `nix`.
- `cargo test --workspace` green (including `architecture.rs`), `cargo clippy
  --workspace --all-targets -- -D warnings` clean, `hub` stays at `786b9ed`,
  zero `kudo`, `// implements: <spec-id>@<ver>` cited in
  `crates/hub-console/src/lib.rs`.

## Completion

Implemented and verified: the subscriber reconciles presence from
`topology()` both on a configurable periodic tick and on-demand (debounced)
when a live `fleet.` event names a correlated node that is currently offline;
transient refresh errors are logged without dropping the subscription.
Workspace tests and clippy `-D warnings` pass, `hub` remains at `786b9ed`,
zero `kudo`. Verified end to end against peered in-process hubs where the
remote hub does not forward peer topology events.
