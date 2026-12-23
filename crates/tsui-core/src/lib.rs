//! `tsui-core` — the data-driven UI IR and fleet state projection for `tsui`.
//!
//! Zero network dependencies: [`ui`] is the generic, transport-agnostic
//! `View` model, and [`fleet`] projects hub fleet snapshots into it.
//!
//! implements: 1883cbf4100f87096e5c7c99cea2ee950adb71bb3e46f2aea041e2667556cc64@1883cbf4100f87096e5c7c99cea2ee950adb71bb3e46f2aea041e2667556cc64
//! implements: 37ef18047916b2072666d2d3fd6265987957ef748049a99ba17e022ab3a85e8f@37ef18047916b2072666d2d3fd6265987957ef748049a99ba17e022ab3a85e8f
//! implements: 2c76289333cf3528feaee872baf0b4e60c99a7e794aa0eda042b14ac640af5b6@2c76289333cf3528feaee872baf0b4e60c99a7e794aa0eda042b14ac640af5b6
//! task: 864cdeebb1e3523efb4b0016c5ada14b8a6f95ab29cb3b70ffb61c25e63b66f4@864cdeebb1e3523efb4b0016c5ada14b8a6f95ab29cb3b70ffb61c25e63b66f4
//! task: 8b7e716b4410992ed5ee4be761bf0b63cbff8f73061f8ea187486592f5263bb4@8b7e716b4410992ed5ee4be761bf0b63cbff8f73061f8ea187486592f5263bb4

pub mod fleet;
pub mod ui;

pub use fleet::{
    CellKind, CellState, ContainerEntry, FleetOverview, FleetStore, NodeOverview, NodeRef,
    NodeState, TopologyChange, online_nodes, render_view, stale_nodes,
};
pub use ui::{
    ActionField, ActionFieldKind, ActionKind, ActionSpec, Badge, Block, Cell, KeyValue, Row,
    Section, StatusTone, Table, View,
};
