use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, RwLock};
use std::time::{Duration, UNIX_EPOCH};

use blink_core::fs_safe::MAX_NOTE_BYTES;
use blink_core::markdown::{file_date, strip_bullet_prefix};
use blink_core::{CoreError, Mutation, NotebookName, ReadPort, ReadRequest};
use chrono::{Local, NaiveDate};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::adapters::checkbox::{
    compute_ref_id, convert_trailing_todo, create_checkbox_ref, extract_checkbox_ref,
    hide_checkbox_ref, normalize_checkbox_capture,
};
use crate::adapters::dates;
use crate::adapters::graph::{NodeKind, UnlinkedHit};
use crate::engine::{Blink, CheckboxItem, CompleteError, RecallOptions};

use super::http::{HttpRequest, HttpResponse};
use super::security::{
    apply_security_headers, authenticate, generate_random_hex, has_disallowed_origin,
    validate_fetch_metadata, validate_host, validate_origin_for_mutation, SESSION_COOKIE_NAME,
};

const INDEX_HTML: &str = include_str!("assets/index.html");
const APP_CSS: &str = include_str!("assets/app.css");
const APP_JS: &str = include_str!("assets/app.js");

pub struct WebState {
    pub home: PathBuf,
    pub initial_notebook_name: String,
    pub initial_notebook_override: Option<String>,
    pub active_notebook: RwLock<String>,
    engines: Mutex<HashMap<String, Blink>>,
    pub token: String,
    pub port: u16,
}

impl WebState {
    pub fn new(
        home: PathBuf,
        initial_notebook_name: String,
        initial_notebook_override: Option<String>,
        token: String,
        port: u16,
    ) -> Self {
        Self {
            home,
            active_notebook: RwLock::new(initial_notebook_name.clone()),
            initial_notebook_name,
            initial_notebook_override,
            engines: Mutex::new(HashMap::new()),
            token,
            port,
        }
    }

    fn current_notebook(&self) -> String {
        self.active_notebook
            .read()
            .map(|g| g.clone())
            .unwrap_or_else(|_| self.initial_notebook_name.clone())
    }

    fn open_engine(&self, requested_notebook: Option<&str>) -> Result<Blink, ApiError> {
        let target = requested_notebook
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| self.current_notebook());

        let override_str = if target == self.initial_notebook_name {
            self.initial_notebook_override
                .as_deref()
                .unwrap_or(target.as_str())
        } else {
            NotebookName::parse(&target)
                .map_err(|err| ApiError::bad_request("E_INVALID_INPUT", err.to_string()))?;
            target.as_str()
        };

        if let Ok(guard) = self.engines.lock() {
            if let Some(cached) = guard.get(override_str) {
                return Ok(cached.clone());
            }
        }

        let engine = Blink::with_home_and_notebook(self.home.clone(), Some(override_str))
            .map_err(|err| ApiError::bad_request("E_INVALID_INPUT", err.to_string()))?;
        engine.set_sync_ttl(Duration::from_millis(250));

        if let Ok(mut guard) = self.engines.lock() {
            guard.insert(override_str.to_string(), engine.clone());
        }

        Ok(engine)
    }
}

struct ApiError {
    status: u16,
    code: &'static str,
    message: String,
    data: Option<Value>,
}

impl ApiError {
    fn bad_request(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status: 400,
            code,
            message: message.into(),
            data: None,
        }
    }

    fn not_found(message: impl Into<String>) -> Self {
        Self {
            status: 404,
            code: "E_NOT_FOUND",
            message: message.into(),
            data: None,
        }
    }

    fn conflict(message: impl Into<String>, data: Option<Value>) -> Self {
        Self {
            status: 409,
            code: "E_CONFLICT",
            message: message.into(),
            data,
        }
    }

    fn internal(message: impl Into<String>) -> Self {
        Self {
            status: 500,
            code: "E_INTERNAL",
            message: message.into(),
            data: None,
        }
    }

    fn into_response(self) -> HttpResponse {
        HttpResponse::error_json(self.status, self.code, &self.message, self.data)
    }
}

pub fn handle_request(state: &WebState, req: &HttpRequest) -> HttpResponse {
    if !validate_host(req.header("host"), state.port) {
        let mut resp = HttpResponse::error_json(403, "E_FORBIDDEN", "invalid Host header", None);
        apply_security_headers(&mut resp, None);
        return resp;
    }

    let is_api = req.path.starts_with("/api/");
    if !validate_fetch_metadata(req, is_api) {
        let mut resp =
            HttpResponse::error_json(403, "E_FORBIDDEN", "cross-site request rejected", None);
        apply_security_headers(&mut resp, None);
        return resp;
    }

    if is_api && has_disallowed_origin(req, state.port) {
        let mut resp = HttpResponse::error_json(403, "E_FORBIDDEN", "invalid request origin", None);
        apply_security_headers(&mut resp, None);
        return resp;
    }

    let mut resp = if !is_api {
        handle_static_route(state, req)
    } else {
        let (authed, via_bearer) = authenticate(req, &state.token);
        if !authed {
            let mut r = HttpResponse::error_json(
                401,
                "E_UNAUTHORIZED",
                "missing or invalid session token",
                None,
            );
            apply_security_headers(&mut r, None);
            return r;
        }
        if !validate_origin_for_mutation(req, state.port, via_bearer) {
            let mut r =
                HttpResponse::error_json(403, "E_FORBIDDEN", "invalid request origin", None);
            apply_security_headers(&mut r, None);
            return r;
        }
        match handle_api_route(state, req) {
            Ok(r) => r,
            Err(err) => err.into_response(),
        }
    };

    if !resp
        .headers
        .iter()
        .any(|(k, _)| k.eq_ignore_ascii_case("Content-Security-Policy"))
    {
        apply_security_headers(&mut resp, None);
    }
    resp
}

fn handle_static_route(state: &WebState, req: &HttpRequest) -> HttpResponse {
    if !matches!(req.method.as_str(), "GET" | "HEAD") {
        return HttpResponse::error_json(405, "E_METHOD", "method not allowed", None);
    }
    match req.path.as_str() {
        "/" => {
            if req.method == "GET" {
                if let Some(tok) = req.query_param("token") {
                    if super::security::constant_time_eq(tok.as_bytes(), state.token.as_bytes()) {
                        let mut resp = HttpResponse::redirect("/");
                        resp.set_header(
                            "Set-Cookie",
                            format!(
                                "{SESSION_COOKIE_NAME}={}; HttpOnly; SameSite=Strict; Path=/",
                                state.token
                            ),
                        );
                        apply_security_headers(&mut resp, None);
                        return resp;
                    }
                }
            }
            let nonce = generate_random_hex(16);
            let html = INDEX_HTML.replace("__BLINK_CSP_NONCE__", &nonce);
            let mut resp = HttpResponse::html(200, html);
            resp.set_header("Cache-Control", "no-store");
            apply_security_headers(&mut resp, Some(&nonce));
            resp
        }
        "/app.css" => {
            let mut resp = HttpResponse::asset("text/css; charset=utf-8", APP_CSS);
            apply_security_headers(&mut resp, None);
            resp
        }
        "/app.js" => {
            let mut resp = HttpResponse::asset("text/javascript; charset=utf-8", APP_JS);
            apply_security_headers(&mut resp, None);
            resp
        }
        "/favicon.ico" => {
            let mut resp = HttpResponse::empty(204);
            apply_security_headers(&mut resp, None);
            resp
        }
        _ => {
            let mut resp = HttpResponse::error_json(404, "E_NOT_FOUND", "route not found", None);
            apply_security_headers(&mut resp, None);
            resp
        }
    }
}

fn handle_api_route(state: &WebState, req: &HttpRequest) -> Result<HttpResponse, ApiError> {
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/api/meta") => api_meta(state),
        ("POST", "/api/notebook") => api_switch_notebook(state, req),
        ("GET", "/api/state") => api_state(state),
        ("GET", "/api/day") => api_day(state, req),
        ("POST", "/api/capture") => api_capture(state, req),
        ("POST", "/api/entry/edit") => api_entry_edit(state, req),
        ("POST", "/api/parse-date") => api_parse_date(req),
        ("POST", "/api/date-preview") => api_date_preview(req),
        ("GET", "/api/tasks") => api_tasks(state, req),
        ("POST", "/api/tasks/toggle") => api_tasks_toggle(state, req),
        ("POST", "/api/tasks/priority") => api_tasks_priority(state, req),
        ("GET", "/api/search") => api_search(state, req),
        ("GET", "/api/nodes") => api_nodes(state, req),
        ("GET", "/api/node") => api_node(state, req),
        ("POST", "/api/notes") => api_create_note(state, req),
        ("POST", "/api/node/link-unlinked") => api_link_unlinked(state, req),
        ("GET", "/api/doc") => api_get_doc(state, req),
        ("PUT", "/api/doc") => api_put_doc(state, req),
        _ => Err(ApiError::not_found("API route not found")),
    }
}

fn ok_json(data: Value) -> HttpResponse {
    HttpResponse::json(200, &json!({ "ok": true, "data": data }))
}

fn parse_json_body<T: for<'de> Deserialize<'de>>(req: &HttpRequest) -> Result<T, ApiError> {
    serde_json::from_slice(&req.body)
        .map_err(|err| ApiError::bad_request("E_INVALID_JSON", format!("invalid JSON body: {err}")))
}

fn rel_path_string(engine: &Blink, path: &Path) -> String {
    engine
        .substrate()
        .paths()
        .rel_path(path)
        .unwrap_or_else(|_| path.to_string_lossy().to_string())
}

fn api_meta(state: &WebState) -> Result<HttpResponse, ApiError> {
    let engine = state.open_engine(None)?;
    let notebooks = engine
        .list_notebooks()
        .map_err(|e| ApiError::internal(e.to_string()))?;
    let today = Local::now().date_naive().format("%Y-%m-%d").to_string();

    let rows: Vec<Value> = notebooks
        .into_iter()
        .map(|nb| {
            json!({
                "name": nb.name,
                "active": nb.name == engine.paths().notebook_name,
                "registered": nb.registered,
            })
        })
        .collect();

    Ok(ok_json(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "home": engine.paths().root.display().to_string(),
        "active_notebook": engine.paths().notebook_name,
        "today": today,
        "notebooks": rows,
    })))
}

#[derive(Deserialize)]
struct SwitchNotebookPayload {
    name: String,
    #[serde(default)]
    create: bool,
}

fn api_switch_notebook(state: &WebState, req: &HttpRequest) -> Result<HttpResponse, ApiError> {
    let payload: SwitchNotebookPayload = parse_json_body(req)?;
    let trimmed = payload.name.trim();
    if trimmed.is_empty() {
        return Err(ApiError::bad_request(
            "E_INVALID_INPUT",
            "notebook name cannot be empty",
        ));
    }

    if trimmed != state.initial_notebook_name {
        NotebookName::parse(trimmed)
            .map_err(|err| ApiError::bad_request("E_INVALID_INPUT", err.to_string()))?;
    }

    if !payload.create {
        let override_str = if trimmed == state.initial_notebook_name {
            state
                .initial_notebook_override
                .as_deref()
                .unwrap_or(trimmed)
        } else {
            trimmed
        };
        let probe = Blink::with_home_and_notebook(state.home.clone(), Some(override_str))
            .map_err(|err| ApiError::bad_request("E_INVALID_INPUT", err.to_string()))?;
        if !probe.paths().active_notebook.exists() && trimmed != state.initial_notebook_name {
            let registry = crate::adapters::config::load_registry(&probe.paths().registry_path())
                .map_err(|e| ApiError::internal(e.to_string()))?;
            if !registry.contains_key(trimmed) {
                return Err(ApiError::not_found(format!(
                    "notebook not found: {trimmed}"
                )));
            }
        }
    }

    let engine = state.open_engine(Some(trimmed))?;
    if payload.create {
        engine
            .paths()
            .ensure_dirs()
            .map_err(|e| ApiError::internal(e.to_string()))?;
    }

    if let Ok(mut guard) = state.active_notebook.write() {
        *guard = engine.paths().notebook_name.clone();
    }
    api_meta(state)
}

fn api_state(state: &WebState) -> Result<HttpResponse, ApiError> {
    let engine = state.open_engine(None)?;
    let files = engine.substrate().list_files(None).unwrap_or_default();

    let mut hasher = Sha256::new();
    hasher.update(engine.paths().notebook_name.as_bytes());
    let today = Local::now().date_naive().format("%Y-%m-%d").to_string();
    hasher.update(today.as_bytes());

    let mut items: Vec<(String, u64, u128)> = Vec::with_capacity(files.len());
    for file in files {
        let rel = rel_path_string(&engine, &file);
        let meta = fs::metadata(&file);
        let (len, nanos) = match meta {
            Ok(m) => {
                let ts = m
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_nanos())
                    .unwrap_or(0);
                (m.len(), ts)
            }
            Err(_) => (0, 0),
        };
        items.push((rel, len, nanos));
    }
    items.sort_by(|a, b| a.0.cmp(&b.0));

    for (rel, len, nanos) in items {
        hasher.update(rel.as_bytes());
        hasher.update(len.to_le_bytes());
        hasher.update(nanos.to_le_bytes());
    }

    let digest = hasher.finalize();
    let mut hex = String::with_capacity(32);
    for b in digest.iter().take(16) {
        use std::fmt::Write;
        let _ = write!(hex, "{b:02x}");
    }

    Ok(ok_json(json!({
        "notebook": engine.paths().notebook_name,
        "today": today,
        "fingerprint": hex,
    })))
}

fn serialize_checkbox(engine: &Blink, item: &CheckboxItem) -> Value {
    let scheduled_date = dates::extract_first_iso_date(&item.text)
        .or_else(|| file_date(&item.path))
        .map(|d| d.format("%Y-%m-%d").to_string());
    json!({
        "done": item.done,
        "priority": item.priority,
        "text": item.text,
        "rel_path": rel_path_string(engine, &item.path),
        "line": item.line,
        "ref_id": item.ref_id,
        "scheduled_date": scheduled_date,
    })
}

fn api_day(state: &WebState, req: &HttpRequest) -> Result<HttpResponse, ApiError> {
    let engine = state.open_engine(None)?;
    let date = match req.query_param("date") {
        Some(raw) if !raw.trim().is_empty() => NaiveDate::parse_from_str(raw.trim(), "%Y-%m-%d")
            .map_err(|_| {
                ApiError::bad_request("E_INVALID_INPUT", "invalid date (expected YYYY-MM-DD)")
            })?,
        _ => Local::now().date_naive(),
    };

    let today = Local::now().date_naive();
    let day = engine
        .open_day(date)
        .map_err(|e| ApiError::internal(e.to_string()))?;
    let rollover = if date <= today {
        engine
            .list_rollover_checkboxes(date)
            .map_err(|e| ApiError::internal(e.to_string()))?
    } else {
        Vec::new()
    };

    let order = engine.load_task_order();
    let all_tasks = engine
        .list_scope_checkboxes(true, &order)
        .map_err(|e| ApiError::internal(e.to_string()))?;

    let day_rel = rel_path_string(&engine, &day.path);
    let (file_exists, rev, raw_content) = if day.path.exists() {
        let read = engine
            .substrate()
            .read(&ReadRequest::file(&day.path))
            .map_err(|e| ApiError::internal(e.to_string()))?;
        (true, Some(read.rev), read.body)
    } else {
        (false, None, String::new())
    };

    let matching_tasks: Vec<&CheckboxItem> = all_tasks
        .iter()
        .filter(|item| {
            item.path == day.path || dates::extract_first_iso_date(&item.text) == Some(date)
        })
        .collect();
    let day_task_refs: HashSet<String> = matching_tasks
        .iter()
        .map(|item| item.ref_id.to_ascii_lowercase())
        .collect();

    let day_tasks: Vec<Value> = matching_tasks
        .iter()
        .map(|item| serialize_checkbox(&engine, item))
        .collect();

    let rollover_rows: Vec<Value> = rollover
        .iter()
        .map(|item| serialize_checkbox(&engine, item))
        .collect();

    let entries: Vec<Value> = day
        .entries
        .iter()
        .map(|e| {
            json!({
                "docid": e.docid,
                "display": hide_checkbox_ref(&e.display),
                "rel_path": rel_path_string(&engine, Path::new(&e.path)),
                "line_start": e.line_start,
                "line_end": e.line_end,
                "body": hide_checkbox_ref(&e.body),
            })
        })
        .collect();

    let date_token = format!("[[{}]]", day.date_str);
    let scheduled: Vec<Value> = day
        .scheduled
        .iter()
        .filter(|b| {
            let trimmed_line = b.line_text.trim_start();
            let line_ref = extract_checkbox_ref(&b.line_text)
                .or_else(|| extract_checkbox_ref(&format!("- {trimmed_line}")));
            if let Some(ref_id) = line_ref {
                if day_task_refs.contains(&ref_id.to_ascii_lowercase()) {
                    return false;
                }
            }
            if trimmed_line.starts_with("[ ]")
                || trimmed_line.starts_with("[x]")
                || trimmed_line.starts_with("[X]")
            {
                let computed = compute_ref_id(&b.source_path, b.source_line);
                if day_task_refs.contains(&computed.to_ascii_lowercase()) {
                    return false;
                }
            }
            !is_date_stub_only(&b.line_text, &date_token)
        })
        .map(|b| {
            json!({
                "source_docid": b.source_docid,
                "source_rel_path": rel_path_string(&engine, &b.source_path),
                "source_label": b.source_label,
                "source_line": b.source_line,
                "parent_text": hide_checkbox_ref(&b.parent_text),
                "line_text": hide_checkbox_ref(&b.line_text),
                "child_lines": b.child_lines.iter().map(|c| hide_checkbox_ref(c)).collect::<Vec<_>>(),
            })
        })
        .collect();

    Ok(ok_json(json!({
        "date": day.date_str,
        "file": {
            "rel_path": day_rel,
            "exists": file_exists,
            "rev": rev,
            "raw_content": raw_content,
        },
        "entries": entries,
        "tasks": day_tasks,
        "rollover": rollover_rows,
        "scheduled": scheduled,
    })))
}

#[derive(Deserialize)]
struct CapturePayload {
    text: String,
    #[serde(default)]
    date: Option<String>,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    literal_dates: bool,
    #[serde(default)]
    parent_rel_path: Option<String>,
    #[serde(default)]
    parent_line: Option<u32>,
}

fn api_capture(state: &WebState, req: &HttpRequest) -> Result<HttpResponse, ApiError> {
    let engine = state.open_engine(None)?;
    let payload: CapturePayload = parse_json_body(req)?;
    let trimmed = payload.text.trim();
    if trimmed.is_empty() {
        return Err(ApiError::bad_request(
            "E_INVALID_INPUT",
            "capture text cannot be empty",
        ));
    }

    let effective_raw = if let Some(rest) = trimmed
        .strip_prefix("++")
        .filter(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
    {
        rest.trim_start()
    } else if trimmed.starts_with("//") {
        &trimmed[1..]
    } else {
        trimmed
    };
    if effective_raw.is_empty() {
        return Err(ApiError::bad_request(
            "E_INVALID_INPUT",
            "capture text cannot be empty",
        ));
    }
    let converted_todo = convert_trailing_todo(effective_raw);
    let effective = converted_todo.as_deref().unwrap_or(effective_raw);

    let today = Local::now().date_naive();
    let target_date = match payload
        .date
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => NaiveDate::parse_from_str(raw, "%Y-%m-%d").map_err(|_| {
            ApiError::bad_request("E_INVALID_INPUT", "invalid date (expected YYYY-MM-DD)")
        })?,
        None => today,
    };

    let force_task = payload
        .kind
        .as_deref()
        .is_some_and(|k| k.eq_ignore_ascii_case("task"));
    let is_checkbox_text = normalize_checkbox_capture(effective).is_some();

    let parent_target = match (
        payload
            .parent_rel_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty()),
        payload.parent_line,
    ) {
        (Some(rel), Some(line)) if line > 0 => {
            let abs = engine
                .substrate()
                .paths()
                .validate_notebook_path(Path::new(rel))
                .map_err(map_core_err)?;
            Some((abs, line))
        }
        _ => None,
    };

    let target_file_path = parent_target
        .as_ref()
        .map(|(p, _)| p.clone())
        .unwrap_or_else(|| engine.substrate().paths().daily_file_for(target_date));
    let pre_snapshot = if target_file_path.exists() {
        engine
            .substrate()
            .read(&ReadRequest::file(&target_file_path))
            .ok()
            .map(|r| (r.rel_path, Some(r.rev), r.body))
    } else {
        Some((
            rel_path_string(&engine, &target_file_path),
            None,
            String::new(),
        ))
    };

    let note_ref = if let Some((parent_path, parent_line)) = parent_target {
        let prepared = if force_task || is_checkbox_text {
            let body = if payload.literal_dates {
                effective.to_string()
            } else {
                dates::apply_task_scheduling(effective, today)
            };
            let checkbox =
                normalize_checkbox_capture(&body).unwrap_or_else(|| format!("- [ ] {body}"));
            create_checkbox_ref(&checkbox)
        } else {
            effective.to_string()
        };
        if payload.literal_dates {
            engine.capture_under_literal(&parent_path, parent_line, &prepared)
        } else {
            engine.capture_under(&parent_path, parent_line, &prepared)
        }
        .map_err(|e| ApiError::internal(e.to_string()))?
    } else if force_task {
        let scheduled = if payload.literal_dates {
            effective.to_string()
        } else {
            dates::apply_task_scheduling(effective, today)
        };
        let checkbox =
            normalize_checkbox_capture(&scheduled).unwrap_or_else(|| format!("- [ ] {scheduled}"));
        let checkbox = create_checkbox_ref(&checkbox);
        if payload.literal_dates {
            engine.capture_raw_literal_for_date(target_date, &checkbox)
        } else {
            engine.capture_raw_for_date(target_date, &checkbox)
        }
        .map_err(|e| ApiError::internal(e.to_string()))?
    } else if let Some(normalized) = normalize_checkbox_capture(effective) {
        let scheduled = if payload.literal_dates {
            normalized
        } else {
            dates::apply_task_scheduling(&normalized, today)
        };
        let checkbox = create_checkbox_ref(&scheduled);
        if payload.literal_dates {
            engine.capture_raw_literal_for_date(target_date, &checkbox)
        } else {
            engine.capture_raw_for_date(target_date, &checkbox)
        }
        .map_err(|e| ApiError::internal(e.to_string()))?
    } else if payload.literal_dates {
        engine
            .capture_literal_for_date(target_date, effective)
            .map_err(|e| ApiError::internal(e.to_string()))?
    } else {
        engine
            .capture_for_date(target_date, effective)
            .map_err(|e| ApiError::internal(e.to_string()))?
    };

    let undo = pre_snapshot.map(|(rel_path, prev_rev, prev_content)| {
        json!({
            "rel_path": rel_path,
            "prev_rev": prev_rev,
            "expect_rev": note_ref.rev,
            "prev_content": prev_content,
        })
    });

    Ok(ok_json(json!({
        "note": {
            "id": note_ref.id,
            "docid": note_ref.docid,
            "timestamp": note_ref.timestamp,
            "rel_path": rel_path_string(&engine, &note_ref.filepath),
            "line_start": note_ref.line_start,
            "line_end": note_ref.line_end,
            "note_text": hide_checkbox_ref(&note_ref.note_text),
            "rev": note_ref.rev,
        },
        "undo": undo,
    })))
}

#[derive(Deserialize)]
struct EditEntryPayload {
    rel_path: String,
    line: u32,
    expected: String,
    replacement: String,
}

fn api_entry_edit(state: &WebState, req: &HttpRequest) -> Result<HttpResponse, ApiError> {
    let engine = state.open_engine(None)?;
    let payload: EditEntryPayload = parse_json_body(req)?;
    let abs_path = engine
        .substrate()
        .paths()
        .validate_notebook_path(Path::new(payload.rel_path.trim()))
        .map_err(map_core_err)?;
    let receipt = engine
        .mutate(&Mutation::ReplaceLine {
            path: abs_path,
            line: payload.line,
            expected: payload.expected,
            replacement: payload.replacement,
        })
        .map_err(map_core_err)?;
    Ok(ok_json(json!({
        "rel_path": rel_path_string(&engine, &receipt.path),
        "line": receipt.line_start,
        "rev": receipt.new_rev,
    })))
}

#[derive(Deserialize)]
struct ParseDatePayload {
    expr: String,
}

fn api_parse_date(req: &HttpRequest) -> Result<HttpResponse, ApiError> {
    let payload: ParseDatePayload = parse_json_body(req)?;
    let today = Local::now().date_naive();
    let parsed = dates::parse_date_expr(payload.expr.trim(), today)
        .map(|d| d.format("%Y-%m-%d").to_string());
    Ok(ok_json(json!({ "date": parsed })))
}

#[derive(Deserialize)]
struct DatePreviewPayload {
    text: String,
}

fn utf16_offset(s: &str, byte_idx: usize) -> usize {
    s.get(..byte_idx).map_or_else(
        || s.encode_utf16().count(),
        |prefix| prefix.encode_utf16().count(),
    )
}

fn api_date_preview(req: &HttpRequest) -> Result<HttpResponse, ApiError> {
    let payload: DatePreviewPayload = parse_json_body(req)?;
    let today = Local::now().date_naive();
    let raw = &payload.text;
    let converted = convert_trailing_todo(raw.trim());
    let detect_source = converted.as_deref().unwrap_or(raw.as_str());

    let detected_date = dates::detect_task_date(detect_source, today).map(|d| {
        let (start_utf16, end_utf16) = dates::detect_task_date(raw, today)
            .map(|r| {
                (
                    Some(utf16_offset(raw, r.start)),
                    Some(utf16_offset(raw, r.end)),
                )
            })
            .unwrap_or((None, None));
        json!({
            "iso": d.iso,
            "short_label": d.short_label,
            "full_label": d.full_label,
            "start_utf16": start_utf16,
            "end_utf16": end_utf16,
        })
    });
    let detected_recurrence = dates::detect_recurrence(detect_source, today).map(|r| {
        let (start_utf16, end_utf16) = dates::detect_recurrence(raw, today)
            .map(|raw_r| {
                (
                    Some(utf16_offset(raw, raw_r.start)),
                    Some(utf16_offset(raw, raw_r.end)),
                )
            })
            .unwrap_or((None, None));
        json!({
            "canonical_phrase": r.canonical_phrase,
            "short_label": r.short_label,
            "first_date": r.first_date.format("%Y-%m-%d").to_string(),
            "start_utf16": start_utf16,
            "end_utf16": end_utf16,
        })
    });
    let expanded = dates::expand_natural_date_links(detect_source, today);

    Ok(ok_json(json!({
        "date": detected_date,
        "recurrence": detected_recurrence,
        "expanded": expanded,
    })))
}

fn api_tasks(state: &WebState, req: &HttpRequest) -> Result<HttpResponse, ApiError> {
    let engine = state.open_engine(None)?;
    let include_done = req
        .query_param("include_done")
        .is_some_and(|v| matches!(v, "1" | "true" | "yes"));
    let order = engine.load_task_order();
    let items = engine
        .list_scope_checkboxes(include_done, &order)
        .map_err(|e| ApiError::internal(e.to_string()))?;
    let rows: Vec<Value> = items
        .iter()
        .map(|item| serialize_checkbox(&engine, item))
        .collect();
    Ok(ok_json(json!({ "tasks": rows })))
}

#[derive(Deserialize)]
struct ToggleTaskPayload {
    ref_id: String,
}

fn api_tasks_toggle(state: &WebState, req: &HttpRequest) -> Result<HttpResponse, ApiError> {
    let engine = state.open_engine(None)?;
    let payload: ToggleTaskPayload = parse_json_body(req)?;
    match engine.toggle_checkbox_by_ref(&payload.ref_id) {
        Ok((done, receipt)) => Ok(ok_json(json!({
            "done": done,
            "ref_id": receipt.item.ref_id,
            "new_line": receipt.new_line,
            "spawned_next": receipt.spawned_next.map(|(n, d)| json!({
                "rel_path": rel_path_string(&engine, &n.filepath),
                "date": d.format("%Y-%m-%d").to_string(),
            })),
        }))),
        Err(CompleteError::NotFound) => Err(ApiError::not_found("task ref not found")),
        Err(CompleteError::Ambiguous(_)) => {
            Err(ApiError::bad_request("E_AMBIGUOUS", "ambiguous task ref"))
        }
        Err(CompleteError::Io(e)) if e.kind() == std::io::ErrorKind::InvalidData => {
            Err(ApiError::conflict(e.to_string(), None))
        }
        Err(CompleteError::Io(e)) => Err(ApiError::internal(e.to_string())),
    }
}

#[derive(Deserialize)]
struct PriorityTaskPayload {
    ref_id: String,
    priority: Option<u8>,
}

fn api_tasks_priority(state: &WebState, req: &HttpRequest) -> Result<HttpResponse, ApiError> {
    let engine = state.open_engine(None)?;
    let payload: PriorityTaskPayload = parse_json_body(req)?;
    match engine.set_checkbox_priority_by_ref(&payload.ref_id, payload.priority) {
        Ok(receipt) => Ok(ok_json(json!({
            "ref_id": receipt.item.ref_id,
            "priority": payload.priority,
            "new_line": receipt.new_line,
        }))),
        Err(CompleteError::NotFound) => Err(ApiError::not_found("task ref not found")),
        Err(CompleteError::Ambiguous(_)) => {
            Err(ApiError::bad_request("E_AMBIGUOUS", "ambiguous task ref"))
        }
        Err(CompleteError::Io(e)) if e.kind() == std::io::ErrorKind::InvalidData => {
            Err(ApiError::conflict(e.to_string(), None))
        }
        Err(CompleteError::Io(e)) => Err(ApiError::bad_request("E_INVALID_INPUT", e.to_string())),
    }
}

fn api_search(state: &WebState, req: &HttpRequest) -> Result<HttpResponse, ApiError> {
    let engine = state.open_engine(None)?;
    let q = req.query_param("q").unwrap_or("").trim();
    let limit = req
        .query_param("limit")
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(20)
        .clamp(1, 100);

    let hits = if q.is_empty() {
        engine
            .recent(limit, 14)
            .map_err(|e| ApiError::internal(e.to_string()))?
    } else {
        engine
            .recall(
                q,
                RecallOptions {
                    limit,
                    explain: false,
                    no_index: false,
                },
            )
            .map_err(|e| ApiError::internal(e.to_string()))?
    };

    let rows: Vec<Value> = hits
        .into_iter()
        .map(|h| {
            json!({
                "display": hide_checkbox_ref(&h.display),
                "docid": h.docid,
                "rel_path": rel_path_string(&engine, Path::new(&h.path)),
                "line_start": h.line_start,
                "line_end": h.line_end,
                "score": h.score,
                "body": hide_checkbox_ref(&h.body),
            })
        })
        .collect();

    Ok(ok_json(json!({ "query": q, "results": rows })))
}

fn node_kind_str(kind: NodeKind) -> &'static str {
    match kind {
        NodeKind::Zettel => "zettel",
        NodeKind::Daily => "daily",
        NodeKind::Virtual => "virtual",
    }
}

fn api_nodes(state: &WebState, req: &HttpRequest) -> Result<HttpResponse, ApiError> {
    let engine = state.open_engine(None)?;
    let q = req.query_param("q").unwrap_or("").trim();
    let limit = req
        .query_param("limit")
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(100)
        .clamp(1, 200);

    let nodes = engine
        .list_nodes(q, limit)
        .map_err(|e| ApiError::internal(e.to_string()))?;

    let rows: Vec<Value> = nodes
        .into_iter()
        .map(|n| {
            json!({
                "title": n.title,
                "kind": node_kind_str(n.kind),
                "zettel_id": n.zettel_id,
                "aliases": n.aliases,
                "backlink_count": n.backlink_count,
                "rel_path": n.path.as_deref().map(|p| rel_path_string(&engine, p)),
            })
        })
        .collect();

    Ok(ok_json(json!({ "nodes": rows })))
}

fn api_node(state: &WebState, req: &HttpRequest) -> Result<HttpResponse, ApiError> {
    let engine = state.open_engine(None)?;
    let target = req
        .query_param("target")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ApiError::bad_request("E_INVALID_INPUT", "missing target parameter"))?;

    let view = engine
        .open_node(target)
        .map_err(|e| ApiError::bad_request("E_INVALID_INPUT", e.to_string()))?;

    let (rel_path, rev, raw_content) = if let Some(path) = &view.node.path {
        let read = engine
            .substrate()
            .read(&ReadRequest::file(path))
            .map_err(|e| ApiError::internal(e.to_string()))?;
        (Some(read.rel_path), Some(read.rev), Some(read.body))
    } else {
        (None, None, None)
    };

    let linked: Vec<Value> = view
        .linked
        .into_iter()
        .map(|b| {
            json!({
                "source_docid": b.source_docid,
                "source_rel_path": rel_path_string(&engine, &b.source_path),
                "source_label": b.source_label,
                "source_line": b.source_line,
                "parent_text": hide_checkbox_ref(&b.parent_text),
                "line_text": hide_checkbox_ref(&b.line_text),
                "child_lines": b.child_lines.iter().map(|c| hide_checkbox_ref(c)).collect::<Vec<_>>(),
            })
        })
        .collect();

    let unlinked: Vec<Value> = view
        .unlinked
        .into_iter()
        .map(|u| {
            json!({
                "docid": u.docid,
                "rel_path": rel_path_string(&engine, &u.path),
                "source_label": u.source_label,
                "line": u.line,
                "line_text": hide_checkbox_ref(&u.line_text),
                "matched_term": u.matched_term,
            })
        })
        .collect();

    Ok(ok_json(json!({
        "node": {
            "title": view.node.title,
            "kind": node_kind_str(view.node.kind),
            "zettel_id": view.node.zettel_id,
            "aliases": view.node.aliases,
            "backlink_count": view.node.backlink_count,
            "rel_path": rel_path,
        },
        "rev": rev,
        "raw_content": raw_content,
        "body": view.body,
        "linked": linked,
        "unlinked": unlinked,
    })))
}

#[derive(Deserialize)]
struct CreateNotePayload {
    title: String,
    #[serde(default)]
    body: String,
}

fn api_create_note(state: &WebState, req: &HttpRequest) -> Result<HttpResponse, ApiError> {
    let engine = state.open_engine(None)?;
    let payload: CreateNotePayload = parse_json_body(req)?;
    let title = payload.title.trim();
    if title.is_empty() {
        return Err(ApiError::bad_request(
            "E_INVALID_INPUT",
            "note title cannot be empty",
        ));
    }
    let note = engine
        .create_note(title, &payload.body, Vec::new(), Vec::new())
        .map_err(map_core_err)?;
    Ok(ok_json(json!({
        "title": note.note_text,
        "rel_path": rel_path_string(&engine, &note.filepath),
        "rev": note.rev,
        "docid": note.docid,
    })))
}

#[derive(Deserialize)]
struct LinkUnlinkedPayload {
    rel_path: String,
    line: u32,
    term: String,
    target: String,
}

fn api_link_unlinked(state: &WebState, req: &HttpRequest) -> Result<HttpResponse, ApiError> {
    let engine = state.open_engine(None)?;
    let payload: LinkUnlinkedPayload = parse_json_body(req)?;
    let abs_path = engine
        .substrate()
        .paths()
        .validate_notebook_path(Path::new(payload.rel_path.trim()))
        .map_err(map_core_err)?;

    let hit = UnlinkedHit {
        docid: String::new(),
        path: abs_path,
        source_label: String::new(),
        line: payload.line,
        line_text: String::new(),
        matched_term: payload.term,
    };

    let updated_path = engine
        .link_unlinked(&hit, payload.target.trim())
        .map_err(map_core_err)?;
    Ok(ok_json(json!({
        "rel_path": rel_path_string(&engine, &updated_path),
    })))
}

fn api_get_doc(state: &WebState, req: &HttpRequest) -> Result<HttpResponse, ApiError> {
    let engine = state.open_engine(None)?;
    let target = req
        .query_param("target")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ApiError::bad_request("E_INVALID_INPUT", "missing target parameter"))?;

    let doc = engine
        .get_doc(target, true)
        .map_err(|e| ApiError::not_found(e.to_string()))?;

    let backlinks: Vec<Value> = doc
        .backlinks
        .iter()
        .map(|b| {
            let child_lines: Vec<String> = b
                .child_lines
                .iter()
                .map(|line| hide_checkbox_ref(line))
                .collect();
            json!({
                "source_docid": b.source_docid,
                "source_rel_path": rel_path_string(&engine, &b.source_path),
                "source_label": b.source_label,
                "source_line": b.source_line,
                "parent_text": hide_checkbox_ref(&b.parent_text),
                "line_text": hide_checkbox_ref(&b.line_text),
                "child_lines": child_lines,
            })
        })
        .collect();

    let mut resp = ok_json(json!({
        "rel_path": doc.rel_path,
        "title": doc.title,
        "stable_id": doc.stable_id,
        "docid": doc.docid,
        "rev": doc.rev,
        "frontmatter": doc.frontmatter,
        "body": doc.body,
        "backlinks": backlinks,
        "superseded_by": doc.superseded_by,
    }));
    resp.set_header("ETag", format!("\"{}\"", doc.rev));
    Ok(resp)
}

#[derive(Deserialize)]
struct PutDocPayload {
    rel_path: String,
    content: String,
    #[serde(default)]
    expect_rev: Option<String>,
    #[serde(default)]
    create_only: bool,
}

fn api_put_doc(state: &WebState, req: &HttpRequest) -> Result<HttpResponse, ApiError> {
    let engine = state.open_engine(None)?;
    let payload: PutDocPayload = parse_json_body(req)?;
    if (payload.content.len() as u64) > MAX_NOTE_BYTES {
        return Err(ApiError::bad_request(
            "E_INVALID_INPUT",
            format!("document exceeds maximum size of {MAX_NOTE_BYTES} bytes"),
        ));
    }

    let if_match = req
        .header("if-match")
        .map(|s| s.trim().trim_matches('"').to_string())
        .filter(|s| !s.is_empty());

    let effective_rev = payload
        .expect_rev
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or(if_match);

    let rel = Path::new(payload.rel_path.trim());
    if !payload.create_only && effective_rev.is_none() {
        if let Ok(latest) = engine.substrate().read(&ReadRequest::file(rel)) {
            return Err(ApiError::conflict(
                format!(
                    "expect_rev required to overwrite existing {}",
                    latest.rel_path
                ),
                Some(json!({
                    "rel_path": latest.rel_path,
                    "latest_rev": latest.rev,
                    "latest_content": latest.body,
                })),
            ));
        }
    }
    match engine.put_file(
        rel,
        &payload.content,
        effective_rev.as_deref(),
        payload.create_only,
    ) {
        Ok(receipt) => Ok(ok_json(json!({
            "rel_path": rel_path_string(&engine, &receipt.path),
            "rev": receipt.new_rev,
            "docid": receipt.new_docid,
        }))),
        Err(CoreError::Conflict(msg)) => {
            let latest = engine
                .substrate()
                .read(&ReadRequest::file(rel))
                .ok()
                .map(|r| {
                    json!({
                        "rel_path": r.rel_path,
                        "latest_rev": r.rev,
                        "latest_content": r.body,
                    })
                });
            Err(ApiError::conflict(msg, latest))
        }
        Err(err) => Err(map_core_err(err)),
    }
}

fn is_date_stub_only(raw_line: &str, date_token: &str) -> bool {
    let trimmed = raw_line.trim();
    let without_bullet = strip_bullet_prefix(trimmed).unwrap_or(trimmed).trim();
    let without_time = without_bullet
        .split_once(char::is_whitespace)
        .filter(|(head, _)| {
            let clean = head.trim_matches('*');
            clean.len() == 5
                && clean.as_bytes().get(2) == Some(&b':')
                && clean[..2].bytes().all(|b| b.is_ascii_digit())
                && clean[3..].bytes().all(|b| b.is_ascii_digit())
        })
        .map_or(without_bullet, |(_, rest)| rest.trim());
    without_time == date_token
}

fn map_core_err(err: CoreError) -> ApiError {
    match err {
        CoreError::NotFound(msg) => ApiError::not_found(msg),
        CoreError::Conflict(msg) => ApiError::conflict(msg, None),
        CoreError::InvalidInput(msg) => ApiError::bad_request("E_INVALID_INPUT", msg),
        CoreError::Io(err) => ApiError::internal(err.to_string()),
    }
}
