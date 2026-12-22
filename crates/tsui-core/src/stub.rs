//! STUB types so the tests commit compiles; replaced by the implementation.
#![allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StatusTone {
    #[default]
    Neutral,
    Ok,
    Warn,
    Danger,
}
#[derive(Debug, Clone, Default)]
pub struct View {
    pub title: String,
    pub sections: Vec<Section>,
}
#[derive(Debug, Clone, Default)]
pub struct Section {
    pub id: String,
    pub title: String,
    pub blocks: Vec<Block>,
}
#[derive(Debug, Clone)]
pub enum Block {
    Badge(Badge),
    KeyValue(KeyValue),
    Table(Table),
    Paragraph(String),
}
#[derive(Debug, Clone)]
pub struct Badge {
    pub label: String,
    pub tone: StatusTone,
}
#[derive(Debug, Clone)]
pub struct KeyValue {
    pub key: String,
    pub value: String,
    pub tone: Option<StatusTone>,
}
#[derive(Debug, Clone, Default)]
pub struct Table {
    pub caption: String,
    pub columns: Vec<String>,
    pub rows: Vec<Row>,
}
#[derive(Debug, Clone, Default)]
pub struct Row {
    pub cells: Vec<Cell>,
}
#[derive(Debug, Clone)]
pub struct Cell {
    pub value: String,
    pub tone: Option<StatusTone>,
}
impl Cell {
    pub fn plain(value: impl Into<String>) -> Self {
        Self { value: value.into(), tone: None }
    }
    pub fn toned(value: impl Into<String>, tone: StatusTone) -> Self {
        Self { value: value.into(), tone: Some(tone) }
    }
}
