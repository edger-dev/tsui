//! HTML renderer for the generic `tsui-core` [`View`] IR.
//!
//! Emits one complete, dark-mode HTML document with declarative action controls
//! and a slide-out/bottom Job Log Drawer. Every value from the view is escaped
//! (`&`, `<`, `>`, `"`, `'`) so untrusted fleet data — repo subjects, container
//! names, decode errors, action fields — can never inject markup or attributes.
//!
//! implements: 1883cbf4100f87096e5c7c99cea2ee950adb71bb3e46f2aea041e2667556cc64@1883cbf4100f87096e5c7c99cea2ee950adb71bb3e46f2aea041e2667556cc64
//! implements: 2c76289333cf3528feaee872baf0b4e60c99a7e794aa0eda042b14ac640af5b6@2c76289333cf3528feaee872baf0b4e60c99a7e794aa0eda042b14ac640af5b6
//! task: 864cdeebb1e3523efb4b0016c5ada14b8a6f95ab29cb3b70ffb61c25e63b66f4@864cdeebb1e3523efb4b0016c5ada14b8a6f95ab29cb3b70ffb61c25e63b66f4
//! task: 8b7e716b4410992ed5ee4be761bf0b63cbff8f73061f8ea187486592f5263bb4@8b7e716b4410992ed5ee4be761bf0b63cbff8f73061f8ea187486592f5263bb4

use tsui_core::ui::{
    ActionField, ActionFieldKind, ActionKind, ActionSpec, Block, Cell, Section, StatusTone, Table,
    View,
};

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

fn action_kind_attr(kind: ActionKind) -> &'static str {
    match kind {
        ActionKind::Trigger => "trigger",
        ActionKind::Toggle { .. } => "toggle",
        ActionKind::OpenJobLogs => "open-job-logs",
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
    out.push_str("</main>\n");
    out.push_str(JOB_DRAWER_HTML);
    out.push_str("<script>\n");
    out.push_str(CONSOLE_JS);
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
            Block::Actions { title, actions } => render_actions(out, title, actions),
        }
    }
    out.push_str("</section>\n");
}

fn render_actions(out: &mut String, title: &str, actions: &[ActionSpec]) {
    if actions.is_empty() {
        return;
    }
    out.push_str("<div class=\"actions\">\n");
    if !title.is_empty() {
        out.push_str("<div class=\"actions-title\">");
        out.push_str(&escape(title));
        out.push_str("</div>\n");
    }
    out.push_str("<div class=\"actions-row\">\n");
    for spec in actions {
        out.push_str("<form class=\"action-form\" id=\"");
        out.push_str(&escape(&spec.id));
        out.push_str("\" data-action=\"");
        out.push_str(&escape(&spec.action));
        out.push_str("\" data-kind=\"");
        out.push_str(action_kind_attr(spec.kind));
        out.push_str("\" data-opens-drawer=\"");
        out.push_str(if spec.opens_drawer { "true" } else { "false" });
        out.push_str("\">");
        for field in &spec.fields {
            render_action_field(out, field);
        }
        out.push_str("<button type=\"submit\" class=\"btn ");
        out.push_str(tone_class(spec.tone));
        out.push_str("\">");
        out.push_str(&escape(&spec.label));
        out.push_str("</button>");
        out.push_str("<span class=\"action-msg\" aria-live=\"polite\"></span>");
        out.push_str("</form>\n");
    }
    out.push_str("</div>\n</div>\n");
}

fn render_action_field(out: &mut String, field: &ActionField) {
    match &field.kind {
        ActionFieldKind::Hidden => {
            out.push_str("<input type=\"hidden\" name=\"");
            out.push_str(&escape(&field.name));
            out.push_str("\" value=\"");
            out.push_str(&escape(&field.value));
            out.push_str("\">");
        }
        ActionFieldKind::Text { placeholder } => {
            out.push_str("<input type=\"text\" class=\"field-input\" name=\"");
            out.push_str(&escape(&field.name));
            out.push_str("\" value=\"");
            out.push_str(&escape(&field.value));
            out.push_str("\" placeholder=\"");
            out.push_str(&escape(placeholder));
            out.push_str("\" aria-label=\"");
            out.push_str(&escape(&field.label));
            out.push('"');
            if field.required {
                out.push_str(" required");
            }
            out.push('>');
        }
        ActionFieldKind::Select { options } => {
            out.push_str("<select class=\"field-select\" name=\"");
            out.push_str(&escape(&field.name));
            out.push_str("\" aria-label=\"");
            out.push_str(&escape(&field.label));
            out.push_str("\">");
            for (val, label) in options {
                out.push_str("<option value=\"");
                out.push_str(&escape(val));
                out.push('"');
                if val == &field.value {
                    out.push_str(" selected");
                }
                out.push('>');
                out.push_str(&escape(label));
                out.push_str("</option>");
            }
            out.push_str("</select>");
        }
    }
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

const JOB_DRAWER_HTML: &str = "\
<aside id=\"job-drawer\" class=\"drawer\" hidden>
  <div class=\"drawer-header\">
    <div class=\"drawer-meta\">
      <strong id=\"job-drawer-title\">Job Logs</strong>
      <span id=\"job-drawer-status\" class=\"badge neutral\">idle</span>
    </div>
    <div class=\"drawer-controls\">
      <button type=\"button\" id=\"job-drawer-cancel\" class=\"btn danger\">Cancel</button>
      <button type=\"button\" id=\"job-drawer-close\" class=\"btn neutral\">Close</button>
    </div>
  </div>
  <pre id=\"job-drawer-log\"></pre>
</aside>
";

const CSS: &str = "\
:root { color-scheme: dark; }
* { box-sizing: border-box; }
body { margin: 0; padding: 24px 24px 96px; background: #0d1117; color: #c9d1d9;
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
.actions { margin: 8px 0 14px; padding: 10px 12px; background: #0d1117;
  border: 1px solid #21262d; border-radius: 6px; }
.actions-title { font-size: 12px; font-weight: 600; color: #8b949e;
  text-transform: uppercase; letter-spacing: 0.04em; margin-bottom: 8px; }
.actions-row { display: flex; flex-wrap: wrap; gap: 10px; align-items: center; }
.action-form { display: inline-flex; flex-wrap: wrap; gap: 6px; align-items: center; }
.field-input, .field-select { background: #161b22; color: #c9d1d9;
  border: 1px solid #30363d; border-radius: 4px; padding: 4px 8px; font-size: 12px; }
.btn { border: 1px solid #30363d; border-radius: 4px; padding: 4px 10px;
  font-size: 12px; font-weight: 600; cursor: pointer; }
.btn.neutral { background: #21262d; color: #c9d1d9; }
.btn.ok { background: #1f6f3a; color: #dcffe4; border-color: #2ea043; }
.btn.warn { background: #8a6d1a; color: #fff8c5; border-color: #bb8009; }
.btn.danger { background: #8b2332; color: #ffdce0; border-color: #f85149; }
.action-msg { font-size: 12px; color: #8b949e; }
.drawer { position: fixed; left: 0; right: 0; bottom: 0; height: 42vh;
  background: #0d1117; border-top: 2px solid #30363d; display: flex;
  flex-direction: column; z-index: 100; box-shadow: 0 -8px 24px rgba(0,0,0,0.6); }
.drawer[hidden] { display: none; }
.drawer-header { display: flex; justify-content: space-between; align-items: center;
  padding: 10px 16px; background: #161b22; border-bottom: 1px solid #30363d; }
.drawer-meta { display: flex; gap: 10px; align-items: center; }
.drawer-controls { display: flex; gap: 8px; }
#job-drawer-log { flex: 1; margin: 0; padding: 12px 16px; overflow: auto;
  font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
  font-size: 12px; line-height: 1.45; white-space: pre-wrap; color: #e6edf3; }
";

const CONSOLE_JS: &str = "\
(function () {
  var drawer = document.getElementById('job-drawer');
  var drawerTitle = document.getElementById('job-drawer-title');
  var drawerStatus = document.getElementById('job-drawer-status');
  var drawerLog = document.getElementById('job-drawer-log');
  var cancelBtn = document.getElementById('job-drawer-cancel');
  var closeBtn = document.getElementById('job-drawer-close');
  var activeStream = null;
  var activeNode = null;
  var activeJob = null;
  var pendingRefresh = false;

  function setStatus(text, tone) {
    if (!drawerStatus) { return; }
    drawerStatus.textContent = text;
    drawerStatus.className = 'badge ' + (tone || 'neutral');
  }

  function closeStream() {
    if (activeStream) {
      activeStream.close();
      activeStream = null;
    }
  }

  function formatDoneStatus(chunk) {
    var base = chunk.status || 'done';
    if (base === 'Done' && typeof chunk.exit_code === 'number' && chunk.exit_code !== 0) {
      return 'Done (exit ' + chunk.exit_code + ')';
    }
    return base;
  }

  function openJobDrawer(node, jobId) {
    closeStream();
    activeNode = node;
    activeJob = jobId;
    if (!drawer) { return; }
    drawer.hidden = false;
    if (drawerTitle) { drawerTitle.textContent = node + ' · job ' + jobId; }
    if (drawerLog) { drawerLog.textContent = ''; }
    setStatus('connecting', 'warn');
    if (cancelBtn) { cancelBtn.disabled = false; }

    var url = '/api/jobs/' + encodeURIComponent(node) + '/' + encodeURIComponent(jobId) + '/stream?offset=0';
    var es = new EventSource(url);
    activeStream = es;
    es.addEventListener('log', function (ev) {
      if (activeStream !== es) { return; }
      try {
        var chunk = JSON.parse(ev.data);
        if (chunk.skipped > 0 && drawerLog) {
          drawerLog.textContent += '[skipped ' + chunk.skipped + ' bytes]\\n';
        }
        if (chunk.text && drawerLog) {
          drawerLog.textContent += chunk.text;
          drawerLog.scrollTop = drawerLog.scrollHeight;
        }
        if (chunk.status) { setStatus(chunk.status, chunk.terminal ? 'ok' : 'warn'); }
      } catch (_e) {}
    });
    es.addEventListener('done', function (ev) {
      if (activeStream !== es) { return; }
      try {
        var chunk = JSON.parse(ev.data);
        var ok = chunk.status === 'Done' && (chunk.exit_code === 0 || chunk.exit_code === null || chunk.exit_code === undefined);
        setStatus(formatDoneStatus(chunk), ok ? 'ok' : 'danger');
      } catch (_e) {
        setStatus('done', 'ok');
      }
      if (cancelBtn) { cancelBtn.disabled = true; }
      closeStream();
    });
    es.addEventListener('stream_error', function (ev) {
      if (activeStream !== es) { return; }
      var msg = 'stream error';
      try {
        var data = JSON.parse(ev.data);
        if (data && data.error) { msg = data.error; }
      } catch (_e) {}
      setStatus(msg, 'danger');
      if (cancelBtn) { cancelBtn.disabled = true; }
      closeStream();
    });
    es.addEventListener('error', function () {
      if (activeStream === es) {
        setStatus('stream closed', 'danger');
        if (cancelBtn) { cancelBtn.disabled = true; }
        closeStream();
      }
    });
  }

  if (closeBtn) {
    closeBtn.addEventListener('click', function () {
      closeStream();
      activeNode = null;
      activeJob = null;
      if (drawer) { drawer.hidden = true; }
      if (pendingRefresh) {
        pendingRefresh = false;
        location.reload();
      }
    });
  }

  if (cancelBtn) {
    cancelBtn.addEventListener('click', function () {
      var targetNode = activeNode;
      var targetJob = activeJob;
      if (!targetNode || !targetJob) { return; }
      cancelBtn.disabled = true;
      var url = '/api/jobs/' + encodeURIComponent(targetNode) + '/' + encodeURIComponent(targetJob) + '/kill';
      fetch(url, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: '{}' })
        .then(function (r) {
          if (activeNode !== targetNode || activeJob !== targetJob) { return; }
          if (!r.ok) {
            setStatus('cancel failed (' + r.status + ')', 'danger');
            cancelBtn.disabled = false;
          }
        })
        .catch(function () {
          if (activeNode !== targetNode || activeJob !== targetJob) { return; }
          setStatus('cancel failed', 'danger');
          cancelBtn.disabled = false;
        });
    });
  }

  document.addEventListener('submit', function (ev) {
    var form = ev.target;
    if (!form || !form.classList || !form.classList.contains('action-form')) { return; }
    ev.preventDefault();
    var action = form.getAttribute('data-action');
    var kind = form.getAttribute('data-kind');
    var msgEl = form.querySelector('.action-msg');
    var submitBtn = form.querySelector('button[type=\"submit\"]');
    if (submitBtn && submitBtn.disabled) { return; }
    var payload = {};
    var elements = form.elements;
    for (var i = 0; i < elements.length; i++) {
      var el = elements[i];
      if (!el.name) { continue; }
      var val = el.value;
      if (el.name === 'enabled' || el.name === 'dry_build_only') {
        payload[el.name] = val === 'true';
      } else if (val !== '' || el.required) {
        payload[el.name] = val;
      }
    }
    if (kind === 'open-job-logs') {
      if (payload.node && payload.job_id) {
        openJobDrawer(payload.node, payload.job_id);
      }
      return;
    }
    if (submitBtn) { submitBtn.disabled = true; }
    if (msgEl) { msgEl.textContent = 'running...'; }
    fetch('/api/actions/' + encodeURIComponent(action), {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload)
    })
      .then(function (res) {
        return res.json().catch(function () { return {}; }).then(function (data) {
          if (!res.ok) {
            if (msgEl) { msgEl.textContent = data.error || ('error ' + res.status); }
            return;
          }
          if (data.job_id && payload.node) {
            if (msgEl) { msgEl.textContent = 'job ' + data.job_id; }
            openJobDrawer(payload.node, data.job_id);
          } else {
            if (msgEl) { msgEl.textContent = 'ok'; }
          }
        });
      })
      .catch(function () {
        if (msgEl) { msgEl.textContent = 'request failed'; }
      })
      .finally(function () {
        if (submitBtn) { submitBtn.disabled = false; }
      });
  });

  if (window.EventSource) {
    var refreshEs = new EventSource('/events');
    refreshEs.addEventListener('refresh', function () {
      if (drawer && !drawer.hidden) {
        pendingRefresh = true;
        return;
      }
      if (document.visibilityState === 'visible') {
        location.reload();
      }
    });
  }
})();
";
