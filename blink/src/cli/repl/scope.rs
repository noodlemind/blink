#[cfg(any(unix, windows))]
use std::io;
use std::io::Write;
use std::path::Path;

use chrono::Local;
#[cfg(any(unix, windows))]
use chrono::NaiveDate;

#[cfg(any(unix, windows))]
use crate::adapters::dates;
use crate::adapters::graph::{NodeKind, NodeSummary};
use crate::engine::{Blink, RecallOptions, SearchResult};

use super::super::composer::{SearchItemKind, SearchPopupItem};
use super::{render_todo_list, ReplState, ScopeKind};

#[cfg(any(unix, windows))]
use super::super::composer::{
    ComposerCallbacks, ComposerState, NotebookDashboardInfo, ScopeEditTarget, ScopeItemId,
    ScopeNotebookItem, ScopePanelState, ScopeRows, ScopeTaskItem,
};
#[cfg(any(unix, windows))]
use super::{
    format_rollover_origin, get_or_init, open_inline_edit_from_read, open_inline_edit_range_body,
    InteractiveCallbacks, ReplFocus, UndoEntry,
};
#[cfg(any(unix, windows))]
use crate::adapters::checkbox::{
    compute_ref_id, create_checkbox_ref, normalize_checkbox_capture, parse_checkbox_line_with_ref,
    sort_tasks,
};
#[cfg(any(unix, windows))]
use crate::engine::{CheckboxItem, CheckboxMutationReceipt, NoteRef};
#[cfg(any(unix, windows))]
use blink_core::markdown::file_date;
use blink_core::paths::resolve_blink_home_info;
#[cfg(any(unix, windows))]
use blink_core::{Mutation, ReadPort, ReadRequest};

pub(super) fn print_scope<W: Write>(
    writer: &mut W,
    state: &mut ReplState,
    eng: &Blink,
    kind: ScopeKind,
    query: &str,
    use_color: bool,
) -> std::io::Result<()> {
    match kind {
        ScopeKind::Tasks => match eng.list_all_open_checkboxes() {
            Ok(mut tasks) => {
                let query = query.to_lowercase();
                tasks.retain(|task| {
                    let text = task.text.to_lowercase();
                    query.split_whitespace().all(|word| text.contains(word))
                });
                render_todo_list(writer, state, &tasks, Local::now().date_naive(), use_color)
            }
            Err(err) => writeln!(writer, "error: {err}"),
        },
        ScopeKind::Notes => {
            let notes = if query.is_empty() {
                initial_notes(eng)
            } else {
                search_notes(eng, query, 10, 20)
            };
            state.last_docids.clear();
            if notes.is_empty() {
                writeln!(writer, "no matching notes")?;
            }
            for note in notes {
                match note.kind {
                    SearchItemKind::Node => {
                        writeln!(writer, "  [[{}]]  {}", note.title, note.label)?
                    }
                    SearchItemKind::Block => {
                        state.last_docids.push(note.docid);
                        writeln!(
                            writer,
                            "  [{}] {}  {}",
                            state.last_docids.len(),
                            note.preview,
                            note.label
                        )?;
                    }
                }
            }
            Ok(())
        }
        ScopeKind::Links => unreachable!("line-oriented links use ReplCommand::Links"),
        ScopeKind::Notebooks => {
            let (dim, bold, cyan, reset) = if use_color {
                ("\x1b[2m", "\x1b[1m", "\x1b[36m", "\x1b[0m")
            } else {
                ("", "", "", "")
            };
            let (resolved, source) = resolve_blink_home_info(None);
            let source_label = if eng.paths().root == resolved {
                source.as_str()
            } else {
                "override"
            };
            let doc_count = eng.doctor().map(|r| r.doc_count as usize).unwrap_or(0);
            let cache_dir = eng.paths().cache_dir();
            let filter = query.trim().to_lowercase();
            let entries = eng.list_notebooks().unwrap_or_default();
            writeln!(
                writer,
                "  {bold}home:{reset} {} {dim}({source_label}){reset}",
                eng.paths().root.display()
            )?;
            writeln!(
                writer,
                "  {bold}active:{reset} {cyan}{}{reset}  {dim}({} notebooks \u{00b7} {doc_count} indexed \u{00b7} cache: {}){reset}",
                eng.paths().notebook_name,
                entries.len(),
                cache_dir.display()
            )?;
            let mut matched = 0usize;
            for entry in entries {
                if !filter.is_empty()
                    && !entry.name.to_lowercase().contains(&filter)
                    && !entry
                        .path
                        .to_string_lossy()
                        .to_lowercase()
                        .contains(&filter)
                {
                    continue;
                }
                matched += 1;
                let marker = if entry.active { "*" } else { " " };
                let reg = if entry.registered { " [reg]" } else { "" };
                let md_count = count_markdown_files_in_dir(&entry.path);
                writeln!(
                    writer,
                    "  {cyan}{marker}{reset} {}{dim}{reg}  \u{00b7} {md_count} md  \u{00b7} {}{reset}",
                    entry.name,
                    entry.path.display()
                )?;
            }
            if matched == 0 {
                writeln!(writer, "  {dim}no matching notebooks{reset}")?;
            }
            Ok(())
        }
    }
}

fn count_markdown_files_in_dir(dir: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut count = 0usize;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() {
            if path.extension().and_then(|e| e.to_str()) == Some("md") {
                count += 1;
            }
        } else if path.is_dir() {
            let name = entry.file_name();
            let s = name.to_string_lossy();
            if matches!(s.as_ref(), "notes" | "trails") {
                count += count_markdown_files_in_dir(&path);
            }
        }
    }
    count
}

#[cfg(any(unix, windows))]
fn load_notebook_dashboard(eng: &Blink) -> (NotebookDashboardInfo, Vec<ScopeNotebookItem>) {
    let (resolved, source) = resolve_blink_home_info(None);
    let home_source = if eng.paths().root == resolved {
        source.as_str().to_string()
    } else {
        "override".to_string()
    };
    let entries = eng.list_notebooks().unwrap_or_default();
    let total_notebooks = entries.len();
    let items = entries
        .into_iter()
        .map(|entry| {
            let md_count = count_markdown_files_in_dir(&entry.path);
            ScopeNotebookItem::new(
                entry.name,
                entry.path,
                entry.active,
                entry.registered,
                md_count,
            )
        })
        .collect();
    let indexed_docs = eng.doctor().map(|r| r.doc_count as usize).unwrap_or(0);
    let info = NotebookDashboardInfo {
        home_path: eng.paths().root.clone(),
        home_source,
        active_notebook: eng.paths().notebook_name.clone(),
        cache_dir: eng.paths().cache_dir().to_path_buf(),
        total_notebooks,
        indexed_docs,
    };
    (info, items)
}

fn node_item(node: NodeSummary, query: &str) -> SearchPopupItem {
    let kind = match node.kind {
        NodeKind::Zettel => "zettel",
        NodeKind::Daily => "daily",
        NodeKind::Virtual => "page",
    };
    let aka = if !query.is_empty() && !node.title.to_lowercase().contains(query) {
        node.aliases
            .iter()
            .find(|alias| alias.to_lowercase().contains(query))
            .map(|alias| format!(" · aka {alias}"))
            .unwrap_or_default()
    } else {
        String::new()
    };
    SearchPopupItem {
        kind: SearchItemKind::Node,
        docid: String::new(),
        title: node.title,
        label: format!("{kind}{aka} · {} backlinks", node.backlink_count),
        preview: String::new(),
    }
}

fn block_item(result: SearchResult) -> SearchPopupItem {
    SearchPopupItem {
        kind: SearchItemKind::Block,
        docid: result.docid,
        label: Path::new(&result.path)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .into(),
        preview: result
            .display
            .trim_start_matches("- ")
            .trim_start_matches("* ")
            .to_string(),
        title: result.display,
    }
}

fn initial_notes(eng: &Blink) -> Vec<SearchPopupItem> {
    let mut items: Vec<_> = eng
        .list_nodes("", 30)
        .unwrap_or_default()
        .into_iter()
        .map(|node| node_item(node, ""))
        .collect();
    items.extend(
        eng.recent(20, 30)
            .unwrap_or_default()
            .into_iter()
            .filter(|result| blink_core::markdown::file_date(Path::new(&result.path)).is_some())
            .map(block_item),
    );
    dedup_notes(&mut items);
    items
}

pub(super) fn search_notes(
    eng: &Blink,
    query: &str,
    node_limit: u32,
    block_limit: u32,
) -> Vec<SearchPopupItem> {
    let node_query = crate::engine::is_single_tag_query(query)
        .or_else(|| crate::engine::is_single_mention_query(query))
        .unwrap_or(query);
    let lower = node_query.to_lowercase();
    let mut items: Vec<_> = eng
        .list_nodes(node_query, node_limit)
        .unwrap_or_default()
        .into_iter()
        .map(|node| node_item(node, &lower))
        .collect();
    items.extend(
        eng.recall(
            query,
            RecallOptions {
                limit: block_limit,
                ..Default::default()
            },
        )
        .unwrap_or_default()
        .into_iter()
        .map(block_item),
    );
    dedup_notes(&mut items);
    items
}

fn dedup_notes(items: &mut Vec<SearchPopupItem>) {
    let mut nodes = std::collections::HashSet::new();
    let mut blocks = std::collections::HashSet::new();
    items.retain(|item| match item.kind {
        SearchItemKind::Node => nodes.insert(blink_core::markdown::normalize_node_key(&item.title)),
        SearchItemKind::Block => blocks.insert(item.docid.clone()),
    });
}

#[cfg(any(unix, windows))]
fn task_row(item: CheckboxItem, today: NaiveDate) -> ScopeTaskItem {
    let date = dates::extract_first_iso_date(&item.text).or_else(|| file_date(&item.path));
    let date_label = date
        .filter(|date| *date != today)
        .map(|date| date.to_string())
        .unwrap_or_default();
    let rollover_badge = date
        .filter(|date| *date < today)
        .map(|date| format_rollover_origin(date, today));
    ScopeTaskItem::new(item, date_label, rollover_badge)
}

#[cfg(any(unix, windows))]
fn load_rows(
    eng: &Blink,
    kind: ScopeKind,
    scope: Option<&ScopePanelState>,
) -> Result<ScopeRows, Box<dyn std::error::Error>> {
    Ok(match kind {
        ScopeKind::Tasks => {
            let today = Local::now().date_naive();
            let Some(scope) = scope else {
                return Err(io::Error::other("tasks scope is not open").into());
            };
            let include_done = scope.show_completed || !scope.session_tasks.is_empty();
            let rows = eng.list_scope_checkboxes(include_done, &scope.task_order)?;
            ScopeRows::Tasks(
                rows.into_iter()
                    .filter(|item| {
                        !item.done
                            || scope.show_completed
                            || scope.session_tasks.contains(&item.ref_id)
                    })
                    .map(|item| task_row(item, today))
                    .collect(),
            )
        }
        ScopeKind::Links => ScopeRows::Links(
            eng.list_links("", 500)?
                .into_iter()
                .map(Into::into)
                .collect(),
        ),
        ScopeKind::Notes => ScopeRows::Notes(initial_notes(eng)),
        ScopeKind::Notebooks => ScopeRows::Notebooks(load_notebook_dashboard(eng).1),
    })
}

#[cfg(any(unix, windows))]
pub(super) fn enter<F: FnOnce() -> Blink>(
    composer: &mut ComposerState,
    cb: &mut InteractiveCallbacks<'_, F>,
    kind: ScopeKind,
    query: String,
) {
    let eng = get_or_init(cb.engine, cb.init_opt);
    let rows = match kind {
        ScopeKind::Tasks => ScopeRows::Tasks(Vec::new()),
        ScopeKind::Links => ScopeRows::Links(Vec::new()),
        ScopeKind::Notes => ScopeRows::Notes(Vec::new()),
        ScopeKind::Notebooks => ScopeRows::Notebooks(Vec::new()),
    };
    let mut scope = ScopePanelState::new(rows);
    if kind == ScopeKind::Tasks {
        scope.task_order = eng.load_task_order();
    } else if kind == ScopeKind::Notebooks {
        let (info, items) = load_notebook_dashboard(eng);
        scope.dashboard_info = Some(info);
        scope.rows = ScopeRows::Notebooks(items);
        composer.enter_scope(scope, query, cb);
        return;
    }
    let notice = match load_rows(eng, kind, Some(&scope)) {
        Ok(rows) => {
            scope.rows = rows;
            None
        }
        Err(err) => Some(err.to_string()),
    };
    composer.enter_scope(scope, query, cb);
    composer.notice = notice;
}

#[cfg(any(unix, windows))]
pub(super) fn sync_focus<F: FnOnce() -> Blink>(
    state: &ReplState,
    composer: &mut ComposerState,
    cb: &mut InteractiveCallbacks<'_, F>,
) {
    if let ReplFocus::Scope(kind) = state.focus {
        if composer
            .scope
            .as_ref()
            .is_none_or(|scope| scope.kind() != kind)
        {
            enter(composer, cb, kind, String::new());
        }
    } else {
        if composer.scope.is_some() {
            composer.clear_scope_query(cb);
        }
        composer.set_mode(state.to_composer_mode());
    }
}

#[cfg(any(unix, windows))]
pub(super) fn refresh<F: FnOnce() -> Blink>(
    composer: &mut ComposerState,
    cb: &mut InteractiveCallbacks<'_, F>,
    selected: Option<ScopeItemId>,
) {
    let Some(scope) = composer.scope.as_mut() else {
        return;
    };
    let eng = get_or_init(cb.engine, cb.init_opt);
    if scope.kind() == ScopeKind::Notebooks {
        let (info, items) = load_notebook_dashboard(eng);
        scope.dashboard_info = Some(info);
        scope.rows = ScopeRows::Notebooks(items);
    } else {
        match load_rows(eng, scope.kind(), Some(scope)) {
            Ok(rows) => scope.rows = rows,
            Err(err) => {
                composer.notice = Some(err.to_string());
                return;
            }
        }
    }
    refilter(composer, cb, selected);
}

#[cfg(any(unix, windows))]
fn refilter<C: ComposerCallbacks>(
    composer: &mut ComposerState,
    cb: &mut C,
    selected: Option<ScopeItemId>,
) {
    let Some(scope) = composer.scope.as_ref() else {
        return;
    };
    let prior = scope.selected;
    let offset = scope.scroll_offset;
    composer.refresh_scope_filter(cb, false);
    let Some(scope) = composer.scope.as_mut() else {
        return;
    };
    scope.scroll_offset = offset;
    if !selected.as_ref().is_some_and(|id| scope.select_id(id)) {
        let last = scope.filtered_indices.len().saturating_sub(1);
        scope.select(prior.map(|index| index.min(last)));
    }
}

#[cfg(any(unix, windows))]
pub(super) fn record_checkbox_change(state: &mut ReplState, receipt: &CheckboxMutationReceipt) {
    if receipt.old_line == receipt.new_line {
        return;
    }
    let spawned = receipt.spawned_next.as_ref().map(|(note, _)| note);
    state.record_undo(UndoEntry::ReplaceLine {
        label: receipt.item.text.clone(),
        path: receipt.item.path.clone(),
        line: receipt.item.line,
        before_line: receipt.old_line.clone(),
        after_line: receipt.new_line.clone(),
        spawned_docid: spawned.map(|note| note.docid.clone()),
        spawned_body: spawned.map(|note| note.note_text.clone()),
    });
}

#[cfg(any(unix, windows))]
fn update_task(scope: &mut ScopePanelState, old_ref: &str, receipt: &CheckboxMutationReceipt) {
    let ScopeRows::Tasks(rows) = &mut scope.rows else {
        return;
    };
    let Some(row) = rows.iter_mut().find(|row| row.item.ref_id == old_ref) else {
        return;
    };
    let Some((done, text, _)) = parse_checkbox_line_with_ref(&receipt.new_line) else {
        return;
    };
    let item = CheckboxItem {
        priority: crate::adapters::checkbox::parse_checkbox_priority(&text),
        text,
        done,
        ..receipt.item.clone()
    };
    if scope.session_tasks.remove(old_ref) {
        scope.session_tasks.insert(item.ref_id.clone());
    }
    *row = task_row(item, Local::now().date_naive());
}

#[cfg(any(unix, windows))]
pub(super) fn toggle<F: FnOnce() -> Blink>(
    state: &mut ReplState,
    composer: &mut ComposerState,
    cb: &mut InteractiveCallbacks<'_, F>,
    ref_id: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let eng = get_or_init(cb.engine, cb.init_opt);
    let (done, receipt) = eng.toggle_checkbox_by_ref(ref_id)?;
    cb.suggestions.invalidate();
    record_checkbox_change(state, &receipt);
    let Some(scope) = composer.scope.as_mut() else {
        return Ok(());
    };
    update_task(scope, ref_id, &receipt);
    if done {
        scope.session_tasks.insert(receipt.item.ref_id.clone());
    }
    // A simple toggle leaves the row and the filter exactly where they are.
    if receipt.migrated_refs || receipt.spawned_next.is_some() {
        refresh(composer, cb, Some(ScopeItemId::Task(receipt.item.ref_id)));
    }
    if let Some((_, next_date)) = receipt.spawned_next {
        composer.notice = Some(format!("✓ completed · ↻ next {next_date}"));
    } else {
        composer.notice = Some(
            if done {
                "✓ completed"
            } else {
                "○ reopened"
            }
            .into(),
        );
    }
    Ok(())
}

#[cfg(any(unix, windows))]
fn resort<C: ComposerCallbacks>(composer: &mut ComposerState, cb: &mut C, ref_id: String) {
    let Some(scope) = composer.scope.as_mut() else {
        return;
    };
    if let ScopeRows::Tasks(rows) = &mut scope.rows {
        sort_tasks(rows, &scope.task_order, |row| &row.item);
    }
    refilter(composer, cb, Some(ScopeItemId::Task(ref_id)));
}

#[cfg(any(unix, windows))]
pub(super) fn prioritize<F: FnOnce() -> Blink>(
    state: &mut ReplState,
    composer: &mut ComposerState,
    cb: &mut InteractiveCallbacks<'_, F>,
    ref_id: &str,
    priority: Option<u8>,
) -> Result<(), Box<dyn std::error::Error>> {
    let eng = get_or_init(cb.engine, cb.init_opt);
    let receipt = eng.set_checkbox_priority_by_ref(ref_id, priority)?;
    cb.suggestions.invalidate();
    record_checkbox_change(state, &receipt);
    if let Some(scope) = composer.scope.as_mut() {
        update_task(scope, ref_id, &receipt);
    }
    if receipt.migrated_refs {
        refresh(composer, cb, Some(ScopeItemId::Task(receipt.item.ref_id)));
    } else {
        resort(composer, cb, receipt.item.ref_id);
    }
    composer.notice = Some(priority.map_or_else(
        || "priority cleared".into(),
        |p| format!("priority → #p{p}"),
    ));
    Ok(())
}

#[cfg(any(unix, windows))]
pub(super) fn defer_task<F: FnOnce() -> Blink>(
    state: &mut ReplState,
    composer: &mut ComposerState,
    cb: &mut InteractiveCallbacks<'_, F>,
    ref_id: &str,
    date: NaiveDate,
) -> Result<(), Box<dyn std::error::Error>> {
    let eng = get_or_init(cb.engine, cb.init_opt);
    let receipt = eng.defer_checkbox(&format!("#{ref_id}"), date)?;
    cb.suggestions.invalidate();
    record_checkbox_change(state, &receipt);
    if let Some(scope) = composer.scope.as_mut() {
        update_task(scope, ref_id, &receipt);
    }
    if receipt.migrated_refs {
        refresh(composer, cb, Some(ScopeItemId::Task(receipt.item.ref_id)));
    } else {
        resort(composer, cb, receipt.item.ref_id);
    }
    composer.notice = Some(format!("✓ rescheduled → {}", date.format("%Y-%m-%d")));
    Ok(())
}

#[cfg(any(unix, windows))]
pub(super) fn move_task<F: FnOnce() -> Blink>(
    state: &mut ReplState,
    composer: &mut ComposerState,
    cb: &mut InteractiveCallbacks<'_, F>,
    ref_id: &str,
    delta: isize,
) -> Result<(), Box<dyn std::error::Error>> {
    let Some(scope) = composer.scope.as_ref() else {
        return Ok(());
    };
    let Some(index) = scope.selected else {
        return Ok(());
    };
    let Some(current_row_idx) = scope.filtered_indices.get(index).copied() else {
        return Ok(());
    };
    let Some(neighbor_index) = index.checked_add_signed(delta) else {
        return Ok(());
    };
    let Some(neighbor_row_idx) = scope.filtered_indices.get(neighbor_index).copied() else {
        return Ok(());
    };
    let Some(neighbor) = scope.task_at(neighbor_index) else {
        return Ok(());
    };
    let old_neighbor_id = neighbor.item.ref_id.clone();
    let mut neighbor_id = old_neighbor_id.clone();
    let neighbor_priority = neighbor.item.priority;
    let Some(current) = scope.task_at(index) else {
        return Ok(());
    };
    if current_row_idx == neighbor_row_idx || old_neighbor_id == ref_id {
        composer.notice = Some("duplicate task ref; cannot reorder".into());
        return Ok(());
    }
    let eng = get_or_init(cb.engine, cb.init_opt);
    let receipt = if current.item.priority != neighbor_priority {
        Some(eng.set_checkbox_priority_by_ref(ref_id, neighbor_priority)?)
    } else {
        None
    };
    if receipt
        .as_ref()
        .is_some_and(|receipt| receipt.migrated_refs)
    {
        let updated = eng.substrate().read(&ReadRequest::line_range(
            &neighbor.item.path,
            neighbor.item.line,
            neighbor.item.line,
            0,
        ));
        if let Ok(updated) = updated {
            if let Some(id) = super::extract_checkbox_ref(&updated.body) {
                neighbor_id = id.to_ascii_lowercase();
            }
        }
    }
    let new_ref = receipt
        .as_ref()
        .map_or(ref_id, |receipt| receipt.item.ref_id.as_str());
    let ScopeRows::Tasks(rows) = &scope.rows else {
        return Ok(());
    };
    let mut seen = std::collections::HashSet::new();
    seen.insert(ref_id.to_string());
    seen.insert(new_ref.to_string());
    let mut order = Vec::with_capacity(rows.len());
    for (row_idx, row) in rows.iter().enumerate() {
        if row_idx == current_row_idx {
            continue;
        }
        let id = if row_idx == neighbor_row_idx {
            neighbor_id.clone()
        } else {
            row.item.ref_id.clone()
        };
        if seen.insert(id.clone()) {
            order.push(id);
        }
    }
    let Some(target) = order.iter().position(|id| id == &neighbor_id) else {
        if let Some(receipt) = receipt {
            let _ = eng.mutate(&Mutation::ReplaceLine {
                path: receipt.item.path.clone(),
                line: receipt.item.line,
                expected: receipt.new_line.clone(),
                replacement: receipt.old_line.clone(),
            });
            if receipt.migrated_refs {
                refresh(composer, cb, Some(ScopeItemId::Task(receipt.item.ref_id)));
            }
        }
        composer.notice = Some("duplicate task ref; cannot reorder".into());
        return Ok(());
    };
    order.insert(target + usize::from(delta > 0), new_ref.to_string());
    let in_panel: std::collections::HashSet<_> =
        rows.iter().map(|row| row.item.ref_id.as_str()).collect();
    order.extend(
        scope
            .task_order
            .iter()
            .filter(|id| !in_panel.contains(id.as_str()))
            .cloned(),
    );

    if let Err(err) = eng.save_task_order(&order) {
        if let Some(receipt) = receipt {
            if let Err(rollback) = eng.mutate(&Mutation::ReplaceLine {
                path: receipt.item.path.clone(),
                line: receipt.item.line,
                expected: receipt.new_line.clone(),
                replacement: receipt.old_line.clone(),
            }) {
                record_checkbox_change(state, &receipt);
                refresh(composer, cb, Some(ScopeItemId::Task(receipt.item.ref_id)));
                return Err(io::Error::other(format!(
                    "{err} · priority rollback failed: {rollback}"
                ))
                .into());
            }
            if receipt.migrated_refs {
                refresh(composer, cb, Some(ScopeItemId::Task(receipt.item.ref_id)));
            }
        }
        return Err(err.into());
    }
    let Some(scope) = composer.scope.as_mut() else {
        return Ok(());
    };
    scope.task_order = order;
    let new_ref = new_ref.to_string();
    if let Some(receipt) = &receipt {
        record_checkbox_change(state, receipt);
        update_task(scope, ref_id, receipt);
    }
    if receipt
        .as_ref()
        .is_some_and(|receipt| receipt.migrated_refs)
    {
        refresh(composer, cb, Some(ScopeItemId::Task(new_ref)));
    } else {
        resort(composer, cb, new_ref);
    }
    cb.suggestions.invalidate();
    composer.notice = Some(if delta < 0 { "moved up" } else { "moved down" }.into());
    Ok(())
}

#[cfg(any(unix, windows))]
pub(super) fn current_link_urls(composer: &ComposerState) -> Option<Vec<String>> {
    let scope = composer.scope.as_ref()?;
    if scope.kind() != ScopeKind::Links {
        return None;
    }
    let ScopeRows::Links(rows) = &scope.rows else {
        return None;
    };
    Some(
        scope
            .filtered_indices
            .iter()
            .filter_map(|idx| rows.get(*idx).map(|row| row.link.url.clone()))
            .collect(),
    )
}

#[cfg(any(unix, windows))]
pub(super) fn delete_task<F: FnOnce() -> Blink>(
    state: &mut ReplState,
    composer: &mut ComposerState,
    cb: &mut InteractiveCallbacks<'_, F>,
    ref_id: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let task = {
        let scope = composer
            .scope
            .as_ref()
            .ok_or_else(|| io::Error::other("tasks scope is not open"))?;
        let ScopeRows::Tasks(rows) = &scope.rows else {
            return Err(io::Error::other("tasks scope is not open").into());
        };
        rows.iter()
            .find(|row| row.item.ref_id == ref_id)
            .map(|row| row.item.clone())
            .ok_or_else(|| io::Error::other("task not in view"))?
    };
    let eng = get_or_init(cb.engine, cb.init_opt);
    let selected = composer
        .scope
        .as_ref()
        .and_then(|scope| scope.selected_id());
    super::delete_checkbox_item(eng, state, &task)?;
    cb.suggestions.invalidate();
    refresh(composer, cb, selected);
    composer.notice = Some("deleted task".into());
    Ok(())
}

#[cfg(any(unix, windows))]
pub(super) fn toggle_completed<F: FnOnce() -> Blink>(
    composer: &mut ComposerState,
    cb: &mut InteractiveCallbacks<'_, F>,
) {
    let Some(scope) = composer.scope.as_mut() else {
        return;
    };
    scope.show_completed = !scope.show_completed;
    let selected = scope.selected_id();
    let show = scope.show_completed;
    composer.notice = Some(
        if show {
            "showing completed tasks"
        } else {
            "historical completed tasks hidden"
        }
        .into(),
    );
    refresh(composer, cb, selected);
}

#[cfg(any(unix, windows))]
pub(super) fn capture<F: FnOnce() -> Blink>(
    state: &mut ReplState,
    composer: &mut ComposerState,
    cb: &mut InteractiveCallbacks<'_, F>,
    kind: ScopeKind,
    text: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    if text.trim().is_empty() {
        return Ok(());
    }
    let eng = get_or_init(cb.engine, cb.init_opt);
    let (note, id) = if kind == ScopeKind::Tasks {
        let task = normalize_checkbox_capture(text).unwrap_or_else(|| format!("- [ ] {text}"));
        let task = create_checkbox_ref(&task);
        let note = eng.capture_raw(&task)?;
        let id = super::extract_checkbox_ref(&task).map(ScopeItemId::Task);
        (note, id)
    } else {
        let note = eng.capture(text)?;
        let id = (kind == ScopeKind::Notes).then(|| ScopeItemId::Note {
            kind: SearchItemKind::Block,
            key: note.docid.clone(),
        });
        (note, id)
    };
    if kind == ScopeKind::Links {
        let link = crate::adapters::graph::extract_urls(text)
            .into_iter()
            .next();
        let id = link.map(|(url, _)| ScopeItemId::Link {
            path: note.filepath.clone(),
            line: note.line_start,
            url,
        });
        finish_capture(state, composer, cb, note, id, "✓ saved link");
    } else {
        let notice = if kind == ScopeKind::Tasks {
            "✓ added task"
        } else {
            "✓ captured"
        };
        finish_capture(state, composer, cb, note, id, notice);
    }
    Ok(())
}

#[cfg(any(unix, windows))]
fn finish_capture<F: FnOnce() -> Blink>(
    state: &mut ReplState,
    composer: &mut ComposerState,
    cb: &mut InteractiveCallbacks<'_, F>,
    note: NoteRef,
    id: Option<ScopeItemId>,
    notice: &str,
) {
    super::record_daily_capture(state, &note);
    cb.suggestions.invalidate();
    composer.clear_scope_query(cb);
    composer.notice = Some(notice.into());
    refresh(composer, cb, id);
    if let Some(scope) = composer.scope.as_mut() {
        if scope.selected.is_none() {
            scope.select(Some(0));
        }
    }
}

#[cfg(any(unix, windows))]
pub(super) fn edit<F: FnOnce() -> Blink>(
    state: &mut ReplState,
    composer: &mut ComposerState,
    cb: &mut InteractiveCallbacks<'_, F>,
    target: ScopeEditTarget,
) -> Result<(), Box<dyn std::error::Error>> {
    let eng = get_or_init(cb.engine, cb.init_opt);
    match target {
        ScopeEditTarget::Task {
            path,
            line,
            text,
            done,
            ref_id,
        } => {
            let read = eng
                .substrate()
                .read(&ReadRequest::line_range(&path, line, line, 0))?;
            let (current_done, current_text, current_ref) =
                parse_checkbox_line_with_ref(&read.body)
                    .ok_or_else(|| io::Error::other("task moved on disk"))?;
            if current_done != done
                || current_text != text
                || (current_ref.as_ref() != Some(&ref_id) && compute_ref_id(&path, line) != ref_id)
            {
                return Err(io::Error::other("task changed on disk").into());
            }
            open_inline_edit_range_body(
                state,
                &path,
                line..=line,
                read.body,
                format!("#{}", ref_id.chars().take(6).collect::<String>()),
                composer,
                cb,
            );
        }
        ScopeEditTarget::Block(docid) => {
            let res = eng.substrate().read(&ReadRequest::docid(&docid, 0))?;
            open_inline_edit_from_read(state, &res, &docid, composer, cb)?;
        }
    }
    Ok(())
}
