//! Generic, transport-agnostic UI intermediate representation for `tsui`.
//!
//! A [`View`] is an ordered list of [`Section`]s built from [`Block`]s. It
//! carries no HTML, no CSS, and no transport concepts: a backend (HTML today;
//! Bevy, Dioxus, gpui, egui, … later) decides how to draw it.
//!
//! implements: 1883cbf4100f87096e5c7c99cea2ee950adb71bb3e46f2aea041e2667556cc64@1883cbf4100f87096e5c7c99cea2ee950adb71bb3e46f2aea041e2667556cc64
//! implements: 2c76289333cf3528feaee872baf0b4e60c99a7e794aa0eda042b14ac640af5b6@2c76289333cf3528feaee872baf0b4e60c99a7e794aa0eda042b14ac640af5b6
//! task: 864cdeebb1e3523efb4b0016c5ada14b8a6f95ab29cb3b70ffb61c25e63b66f4@864cdeebb1e3523efb4b0016c5ada14b8a6f95ab29cb3b70ffb61c25e63b66f4
//! task: 8b7e716b4410992ed5ee4be761bf0b63cbff8f73061f8ea187486592f5263bb4@8b7e716b4410992ed5ee4be761bf0b63cbff8f73061f8ea187486592f5263bb4

/// Semantic tone attached to a badge or cell, so a backend can style it
/// without knowing what the value means.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StatusTone {
    /// No particular state (default).
    #[default]
    Neutral,
    /// Healthy / positive.
    Ok,
    /// Attention needed.
    Warn,
    /// Error / unhealthy.
    Danger,
}

/// One cell of a table row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cell {
    /// The raw text value; the backend escapes it for its own medium.
    pub value: String,
    /// Optional tone for emphasis.
    pub tone: Option<StatusTone>,
}

impl Cell {
    /// A plain, toneless cell.
    pub fn plain(value: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            tone: None,
        }
    }

    /// A cell with a semantic tone.
    pub fn toned(value: impl Into<String>, tone: StatusTone) -> Self {
        Self {
            value: value.into(),
            tone: Some(tone),
        }
    }
}

/// One table row: an ordered list of [`Cell`]s.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Row {
    /// The cells, in column order.
    pub cells: Vec<Cell>,
}

impl Row {
    /// Build a row from owned cells.
    pub fn new(cells: Vec<Cell>) -> Self {
        Self { cells }
    }
}

/// A data table: a caption, column headers, and rows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Table {
    /// Short caption naming the table.
    pub caption: String,
    /// Column headers, in order.
    pub columns: Vec<String>,
    /// The rows.
    pub rows: Vec<Row>,
}

/// A short status pill.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Badge {
    /// The label text.
    pub label: String,
    /// The semantic tone.
    pub tone: StatusTone,
}

/// A key/value pair shown as a definition-list entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyValue {
    /// The key / label.
    pub key: String,
    /// The value.
    pub value: String,
    /// Optional tone for the value.
    pub tone: Option<StatusTone>,
}

/// Semantic kind of declarative action control.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionKind {
    /// Dispatch a mutating or fetch action.
    Trigger,
    /// Toggle a boolean setting (`enabled` holds the current state).
    Toggle {
        /// Current boolean state of the toggle.
        enabled: bool,
    },
    /// Open the live job log drawer for an active job.
    OpenJobLogs,
}

/// Widget kind for one parameter field of an [`ActionSpec`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActionFieldKind {
    /// Free-text input.
    Text {
        /// Optional placeholder hint shown when empty.
        placeholder: String,
    },
    /// Closed choice selector (`(value, label)` pairs).
    Select {
        /// Allowed `(value, label)` options.
        options: Vec<(String, String)>,
    },
    /// Fixed hidden parameter bound to the action.
    Hidden,
}

/// One parameter field bound to an [`ActionSpec`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionField {
    /// Parameter key sent when the action is invoked.
    pub name: String,
    /// Human-readable label (empty for hidden fields).
    pub label: String,
    /// Input widget kind.
    pub kind: ActionFieldKind,
    /// Initial/default value.
    pub value: String,
    /// Whether a non-empty value is required.
    pub required: bool,
}

impl ActionField {
    /// A fixed hidden field.
    pub fn hidden(name: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            label: String::new(),
            kind: ActionFieldKind::Hidden,
            value: value.into(),
            required: false,
        }
    }

    /// A text input field.
    pub fn text(
        name: impl Into<String>,
        label: impl Into<String>,
        placeholder: impl Into<String>,
        required: bool,
    ) -> Self {
        Self {
            name: name.into(),
            label: label.into(),
            kind: ActionFieldKind::Text {
                placeholder: placeholder.into(),
            },
            value: String::new(),
            required,
        }
    }

    /// A select dropdown field.
    pub fn select(
        name: impl Into<String>,
        label: impl Into<String>,
        options: Vec<(String, String)>,
        default_value: impl Into<String>,
    ) -> Self {
        Self {
            name: name.into(),
            label: label.into(),
            kind: ActionFieldKind::Select { options },
            value: default_value.into(),
            required: true,
        }
    }
}

/// A declarative action control rendered by a backend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionSpec {
    /// Stable identifier for this control.
    pub id: String,
    /// Human-readable control label.
    pub label: String,
    /// Logical action key (e.g. `fetch`, `sync`, `nix-update`, `job-logs`).
    pub action: String,
    /// Semantic kind of action control.
    pub kind: ActionKind,
    /// Semantic tone for emphasis.
    pub tone: StatusTone,
    /// Declarative fields bound to the control.
    pub fields: Vec<ActionField>,
    /// Whether invoking this control opens the job log drawer.
    pub opens_drawer: bool,
}

/// One block inside a section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    /// A short status pill.
    Badge(Badge),
    /// A key/value pair.
    KeyValue(KeyValue),
    /// A data table.
    Table(Table),
    /// A line of prose.
    Paragraph(String),
    /// A group of declarative action controls.
    Actions {
        /// Optional heading describing what these actions target.
        title: String,
        /// The declarative controls in order.
        actions: Vec<ActionSpec>,
    },
}

/// A titled section of a view.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Section {
    /// Stable section id (for anchors / future routing).
    pub id: String,
    /// Human-readable section title.
    pub title: String,
    /// The section's blocks, in order.
    pub blocks: Vec<Block>,
}

/// The root data-driven view: a title and an ordered list of sections.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct View {
    /// Document title.
    pub title: String,
    /// Sections, in order.
    pub sections: Vec<Section>,
}

impl View {
    /// A view with the given title and no sections yet.
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            sections: Vec::new(),
        }
    }

    /// Append a section.
    pub fn push_section(&mut self, section: Section) {
        self.sections.push(section);
    }
}
