//! HTML renderer for the generic `tsui-core` [`View`] IR.
//!
//! Emits one complete, dark-mode HTML document. Every value from the view is
//! escaped (`&`, `<`, `>`, `"`, `'`) so untrusted fleet data — repo subjects,
//! container names, decode errors — can never inject markup.
//!
//! implements: 1883cbf4100f87096e5c7c99cea2ee950adb71bb3e46f2aea041e2667556cc64@1883cbf4100f87096e5c7c99cea2ee950adb71bb3e46f2aea041e2667556cc64
//! task: 864cdeebb1e3523efb4b0016c5ada14b8a6f95ab29cb3b70ffb61c25e63b66f4@864cdeebb1e3523efb4b0016c5ada14b8a6f95ab29cb3b70ffb61c25e63b66f4

use tsui_core::ui::{Block, Cell, Section, StatusTone, Table, View};

/// Escape text for safe interpolation into HTML text and attribute contexts.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}

fn tone_class(tone: StatusTone) -> &'static str {
    match tone {
        StatusTone::Neutral => "neutral",
        StatusTone::Ok => "ok",
        StatusTone::Warn => "warn",
        StatusTone::Danger => "danger",
    }
}

/// Render a [`View`] as a complete HTML document.
pub fn render_html(view: &View) -> String {
    let mut out = String::new();
    out.push_str("<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n");
    out.push_str("<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n");
    out.push_str("<title>");
    out.push_str(&escape(&view.title));
    out.push_str("</title>\n<style>\n");
    out.push_str(CSS);
    out.push_str("</style>\n</head>\n<body>\n<header><h1>");
    out.push_str(&escape(&view.title));
    out.push_str("</h1></header>\n<main>\n");
    for section in &view.sections {
        render_section(&mut out, section);
    }
    out.push_str("</main>\n<script>\n");
    out.push_str(EVENT_SOURCE_JS);
    out.push_str("</script>\n</body>\n</html>\n");
    out
}

fn render_section(out: &mut String, section: &Section) {
    out.push_str("<section id=\"");
    out.push_str(&escape(&section.id));
    out.push_str("\">\n");
    out.push_str("<h2>");
    out.push_str(&escape(&section.title));
    out.push_str("</h2>\n");

    let badges: Vec<&Block> = section
        .blocks
        .iter()
        .filter(|b| matches!(b, Block::Badge(_)))
        .collect();
    if !badges.is_empty() {
        out.push_str("<div class=\"badges\">\n");
        for block in badges {
            if let Block::Badge(badge) = block {
                out.push_str("<span class=\"badge ");
                out.push_str(tone_class(badge.tone));
                out.push_str("\">");
                out.push_str(&escape(&badge.label));
                out.push_str("</span>\n");
            }
        }
        out.push_str("</div>\n");
    }

    // Emit KeyValue blocks as a definition list, preserving order.
    let has_kv = section
        .blocks
        .iter()
        .any(|b| matches!(b, Block::KeyValue(_)));
    if has_kv {
        out.push_str("<dl class=\"kv\">\n");
        for block in &section.blocks {
            if let Block::KeyValue(kv) = block {
                out.push_str("<dt>");
                out.push_str(&escape(&kv.key));
                out.push_str("</dt><dd");
                if let Some(tone) = kv.tone {
                    out.push_str(" class=\"");
                    out.push_str(tone_class(tone));
                    out.push('"');
                }
                out.push('>');
                out.push_str(&escape(&kv.value));
                out.push_str("</dd>\n");
            }
        }
        out.push_str("</dl>\n");
    }

    for block in &section.blocks {
        match block {
            Block::Badge(_) | Block::KeyValue(_) => {}
            Block::Table(table) => render_table(out, table),
            Block::Paragraph(text) => {
                out.push_str("<p class=\"para\">");
                out.push_str(&escape(text));
                out.push_str("</p>\n");
            }
            Block::Actions { .. } => {}
        }
    }
    out.push_str("</section>\n");
}

fn render_table(out: &mut String, table: &Table) {
    out.push_str("<table>\n");
    if !table.caption.is_empty() {
        out.push_str("<caption>");
        out.push_str(&escape(&table.caption));
        out.push_str("</caption>\n");
    }
    if !table.columns.is_empty() {
        out.push_str("<thead><tr>");
        for column in &table.columns {
            out.push_str("<th>");
            out.push_str(&escape(column));
            out.push_str("</th>");
        }
        out.push_str("</tr></thead>\n");
    }
    out.push_str("<tbody>\n");
    for row in &table.rows {
        out.push_str("<tr>");
        for cell in &row.cells {
            out.push_str("<td>");
            render_cell(out, cell);
            out.push_str("</td>");
        }
        out.push_str("</tr>\n");
    }
    out.push_str("</tbody>\n</table>\n");
}

fn render_cell(out: &mut String, cell: &Cell) {
    match cell.tone {
        Some(tone) => {
            out.push_str("<span class=\"badge ");
            out.push_str(tone_class(tone));
            out.push_str("\">");
            out.push_str(&escape(&cell.value));
            out.push_str("</span>");
        }
        None => out.push_str(&escape(&cell.value)),
    }
}

const CSS: &str = "\
:root { color-scheme: dark; }
* { box-sizing: border-box; }
body { margin: 0; padding: 24px; background: #0d1117; color: #c9d1d9;
  font-family: ui-sans-serif, system-ui, -apple-system, 'Segoe UI', sans-serif;
  font-size: 14px; line-height: 1.5; }
header h1 { margin: 0 0 20px; font-size: 22px; font-weight: 600; color: #f0f6fc; }
main { display: flex; flex-direction: column; gap: 20px; max-width: 1100px; }
section { background: #161b22; border: 1px solid #30363d; border-radius: 6px;
  padding: 16px 20px; }
section h2 { margin: 0 0 12px; font-size: 16px; font-weight: 600; color: #f0f6fc; }
.badges { display: flex; flex-wrap: wrap; gap: 8px; margin-bottom: 12px; }
.badge { display: inline-block; padding: 2px 8px; border-radius: 999px;
  font-size: 12px; font-weight: 600; }
.badge.neutral { background: #30363d; color: #c9d1d9; }
.badge.ok { background: #1f6f3a; color: #dcffe4; }
.badge.warn { background: #8a6d1a; color: #fff8c5; }
.badge.danger { background: #8b2332; color: #ffdce0; }
dl.kv { display: grid; grid-template-columns: max-content 1fr;
  gap: 4px 16px; margin: 0 0 12px; }
dl.kv dt { color: #8b949e; }
dl.kv dd { margin: 0; }
table { width: 100%; border-collapse: collapse; margin: 8px 0 16px; }
caption { text-align: left; color: #8b949e; padding-bottom: 6px; font-size: 12px;
  text-transform: uppercase; letter-spacing: 0.04em; }
th, td { text-align: left; padding: 6px 10px; border-bottom: 1px solid #21262d;
  vertical-align: top; }
th { color: #8b949e; font-weight: 600; font-size: 12px; }
p.para { margin: 8px 0; color: #c9d1d9; }
";

const EVENT_SOURCE_JS: &str = "\
(function () {
  if (!window.EventSource) { return; }
  var es = new EventSource('/events');
  es.addEventListener('refresh', function () {
    if (document.visibilityState === 'visible') { location.reload(); }
  });
})();
";
