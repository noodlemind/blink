#[cfg(feature = "sqlite-index")]
use std::collections::HashMap;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::{fs, io};

#[cfg(not(feature = "sqlite-index"))]
use blink_core::frontmatter::split_frontmatter_span;
use blink_core::frontmatter::{
    parse_yaml_frontmatter, parse_yaml_frontmatter_strict, patch_frontmatter, ParsedFrontmatter,
    YamlValue,
};
use blink_core::fs_safe::{compute_rev, read_file_contained};
#[cfg(not(feature = "sqlite-index"))]
use blink_core::markdown::{extract_links, normalize_node_key, parse_blocks, unwrap_node_target};
use blink_core::markdown::{file_date, note_stem_title};
#[cfg(not(feature = "sqlite-index"))]
use blink_core::LinkKind;
use blink_core::{CoreError, FileLock, MutationReceipt, PropOp, ReadPort, ReadRequest, ReadResult};

use crate::adapters::doc_graph::{self, GraphSnapshot, RawGraphNode};
use crate::adapters::trail::{self, TrailEvent, TrailEventInput};
use crate::adapters::wal::{self, WalEntry, WalMeta, WalPhase};

use super::types::*;
use super::Blink;

impl Blink {
    pub fn put_file(
        &self,
        rel_path: &Path,
        content: &str,
        expect_rev: Option<&str>,
        create_only: bool,
    ) -> Result<MutationReceipt, CoreError> {
        let validated = self.substrate.paths().validate_notebook_path(rel_path)?;
        let display_rel = self.substrate.paths().rel_path(&validated)?;
        reject_trail_mutation_path(&display_rel)?;
        let lock = FileLock::acquire(&self.substrate.paths().lock_file())?;
        if let Ok(meta) = fs::symlink_metadata(&validated) {
            if !meta.file_type().is_symlink() && meta.file_type().is_file() && !create_only {
                let existing_bytes =
                    read_file_contained(&self.substrate.paths().notebook_dir, &validated)?;
                if let Some(exp) = expect_rev {
                    let actual = compute_rev(&existing_bytes);
                    if actual != exp {
                        return Err(CoreError::Conflict(format!(
                            "rev mismatch on {display_rel}: expected {exp}, actual {actual}"
                        )));
                    }
                }
                let existing_text = std::str::from_utf8(&existing_bytes).map_err(|err| {
                    CoreError::InvalidInput(format!(
                        "existing document {display_rel} is not valid UTF-8: {err}"
                    ))
                })?;
                let fm = parse_yaml_frontmatter(existing_text);
                if is_sealed_frontmatter(&fm) {
                    return Err(CoreError::Conflict(format!(
                        "document {display_rel} is sealed and cannot be modified in place"
                    )));
                }
            }
        }
        let receipt = self.substrate.put_file_with_lock(
            &lock,
            &validated,
            content,
            expect_rev,
            create_only,
        )?;
        drop(lock);
        self.clear_ref_hints_for_path(&receipt.path);
        self.refresh_paths(std::slice::from_ref(&receipt.path));
        Ok(receipt)
    }

    pub fn amend_file(
        &self,
        target: &str,
        expect_rev: &str,
        prop_ops: Vec<PropOp>,
        replace_body: Option<String>,
    ) -> Result<MutationReceipt, CoreError> {
        let lock = FileLock::acquire(&self.substrate.paths().lock_file())?;
        let path = self.resolve_doc_path(target)?;
        let display_rel = self.substrate.paths().rel_path(&path)?;
        reject_trail_mutation_path(&display_rel)?;
        let existing_bytes = read_file_contained(&self.substrate.paths().notebook_dir, &path)?;
        let actual = compute_rev(&existing_bytes);
        if actual != expect_rev {
            return Err(CoreError::Conflict(format!(
                "rev mismatch on {display_rel}: expected {expect_rev}, actual {actual}"
            )));
        }
        let existing_text = std::str::from_utf8(&existing_bytes).map_err(|err| {
            CoreError::InvalidInput(format!(
                "existing document {display_rel} is not valid UTF-8: {err}"
            ))
        })?;
        let fm = parse_yaml_frontmatter(existing_text);
        if is_sealed_frontmatter(&fm) {
            return Err(CoreError::Conflict(format!(
                "document {display_rel} is sealed and cannot be modified in place"
            )));
        }
        let receipt = self.substrate.amend_file_with_lock(
            &lock,
            &path,
            expect_rev,
            &prop_ops,
            replace_body.as_deref(),
        )?;
        drop(lock);
        self.clear_ref_hints_for_path(&receipt.path);
        self.refresh_paths(std::slice::from_ref(&receipt.path));
        Ok(receipt)
    }

    fn resolve_doc_path(&self, target: &str) -> Result<PathBuf, CoreError> {
        let trimmed = target.trim();
        if trimmed.is_empty() {
            return Err(CoreError::InvalidInput("target cannot be empty".into()));
        }
        if let Ok(validated) = self
            .substrate
            .paths()
            .validate_notebook_path(Path::new(trimmed))
        {
            if validated.exists() {
                return Ok(validated);
            }
        }
        #[cfg(feature = "sqlite-index")]
        if let Ok(Some(p)) = self.index.resolve_stable_id(&self.substrate, trimmed) {
            if p.exists() {
                return Ok(p);
            }
        }
        if let Ok(res) = self.substrate.read(&ReadRequest::stable_id(trimmed)) {
            return Ok(res.path);
        }
        Err(CoreError::NotFound(format!(
            "document not found: {trimmed}"
        )))
    }

    fn read_doc_result(&self, target: &str) -> Result<ReadResult, CoreError> {
        let trimmed = target.trim();
        if trimmed.is_empty() {
            return Err(CoreError::InvalidInput("target cannot be empty".into()));
        }
        if let Ok(validated) = self
            .substrate
            .paths()
            .validate_notebook_path(Path::new(trimmed))
        {
            if validated.exists() {
                return self.substrate.read(&ReadRequest::file(validated));
            }
        }
        #[cfg(feature = "sqlite-index")]
        if let Ok(Some(p)) = self.index.resolve_stable_id(&self.substrate, trimmed) {
            if let Ok(res) = self.substrate.read(&ReadRequest::file(p)) {
                return Ok(res);
            }
        }
        if let Ok(res) = self.substrate.read(&ReadRequest::stable_id(trimmed)) {
            return Ok(res);
        }
        if trimmed.starts_with('#')
            || (trimmed.len() == 6 && trimmed.chars().all(|c| c.is_ascii_hexdigit()))
        {
            return self.substrate.read(&ReadRequest::docid(trimmed, 0));
        }
        Err(CoreError::NotFound(format!(
            "document not found: {trimmed}"
        )))
    }

    pub fn get_doc(
        &self,
        target: &str,
        include_backlinks: bool,
    ) -> Result<DocView, Box<dyn std::error::Error>> {
        let res = self.read_doc_result(target)?;
        let fm = parse_yaml_frontmatter(&res.body);
        let title = fm.title().unwrap_or_else(|| {
            if let Some(d) = file_date(&res.path) {
                d.format("%Y-%m-%d").to_string()
            } else {
                res.body
                    .lines()
                    .skip(fm.body_start_line)
                    .find_map(|l| l.trim().strip_prefix("# ").map(|t| t.trim().to_string()))
                    .unwrap_or_else(|| note_stem_title(&res.path))
            }
        });
        let frontmatter: serde_json::Value =
            serde_json::from_str(&fm.to_json_string()).unwrap_or_else(|_| serde_json::json!({}));

        let superseded_by = self.superseded_by_for(&res.rel_path, fm.id().as_deref(), &title)?;
        let backlinks = if include_backlinks {
            let mut node_keys = vec![title.clone()];
            if let Some(id) = res.stable_id.as_ref() {
                if !node_keys.contains(id) {
                    node_keys.push(id.clone());
                }
            }
            let mut hits = Vec::new();
            let mut seen = HashSet::new();
            for key in node_keys {
                if let Ok(view) = self.open_node(&key) {
                    for b in view.linked {
                        if seen.insert((b.source_path.clone(), b.source_line, b.line_text.clone()))
                        {
                            hits.push(DocBacklink {
                                source_docid: b.source_docid,
                                source_path: b.source_path,
                                source_label: b.source_label,
                                source_line: b.source_line,
                                parent_text: b.parent_text,
                                line_text: b.line_text,
                                child_lines: b.child_lines,
                            });
                        }
                    }
                }
            }
            hits
        } else {
            Vec::new()
        };

        Ok(DocView {
            path: res.path,
            rel_path: res.rel_path,
            stable_id: res.stable_id,
            docid: res.docid,
            rev: res.rev,
            title,
            frontmatter,
            body: res.body,
            backlinks,
            superseded_by,
        })
    }

    fn superseded_by_for(
        &self,
        rel_path: &str,
        _stable_id: Option<&str>,
        _title: &str,
    ) -> Result<Vec<String>, Box<dyn std::error::Error>> {
        #[cfg(feature = "sqlite-index")]
        {
            Ok(self.index.superseded_by(&self.substrate, rel_path)?)
        }
        #[cfg(not(feature = "sqlite-index"))]
        {
            let mut candidates = vec![rel_path.to_string()];
            if let Some(sid) = _stable_id {
                candidates.push(sid.to_string());
            }
            let norm_title = normalize_node_key(_title);
            if !norm_title.is_empty() {
                candidates.push(norm_title);
            }
            let mut out = Vec::new();
            for file in self.substrate.list_files(None)? {
                let r = self.substrate.read(&ReadRequest::file(&file))?;
                let fm = parse_yaml_frontmatter(&r.body);
                if let Some((_, val)) = fm
                    .entries
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case("supersedes"))
                {
                    for (s, _) in val.scalar_strings() {
                        let clean = unwrap_node_target(&s);
                        if candidates.iter().any(|c| {
                            c == s.trim() || normalize_node_key(c) == normalize_node_key(clean)
                        }) {
                            out.push(r.rel_path.clone());
                            break;
                        }
                    }
                }
            }
            Ok(out)
        }
    }

    pub fn query_docs(
        &self,
        query: Option<&str>,
        filters: &[(String, String)],
        prefix: Option<&str>,
        limit: u32,
    ) -> Result<Vec<DocSummary>, Box<dyn std::error::Error>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        #[cfg(feature = "sqlite-index")]
        {
            let hits = self
                .index
                .query_files(&self.substrate, query, filters, prefix, limit)?;
            Ok(hits
                .into_iter()
                .map(|h| DocSummary {
                    path: h.path,
                    rel_path: h.rel_path,
                    stable_id: h.stable_id,
                    rev: h.rev,
                    title: h.title,
                    frontmatter: serde_json::from_str(&h.fm_json)
                        .unwrap_or_else(|_| serde_json::json!({})),
                    score: h.score,
                })
                .collect())
        }
        #[cfg(not(feature = "sqlite-index"))]
        {
            if limit == 0 {
                return Ok(Vec::new());
            }
            let clean_prefix = prefix
                .map(str::trim)
                .filter(|p| !p.is_empty())
                .map(|p| p.replace('\\', "/"));
            let clean_query = query.map(str::trim).filter(|q| !q.is_empty());
            let mut matched: Vec<(f64, std::time::SystemTime, DocSummary)> = Vec::new();
            for file in self.substrate.list_files(None)? {
                let res = self.substrate.read(&ReadRequest::file(&file))?;
                if let Some(ref raw_pfx) = clean_prefix {
                    let had_trailing = raw_pfx.ends_with('/');
                    let pfx = raw_pfx.trim_matches('/');
                    if !pfx.is_empty() {
                        let ok = if had_trailing {
                            res.rel_path.starts_with(&format!("{pfx}/"))
                        } else {
                            res.rel_path == pfx || res.rel_path.starts_with(&format!("{pfx}/"))
                        };
                        if !ok {
                            continue;
                        }
                    }
                }
                let fm = parse_yaml_frontmatter(&res.body);
                let matched_filters = filters.iter().all(|(k, v)| {
                    let key = k.trim();
                    if key.is_empty() {
                        return true;
                    }
                    let val = v.trim();
                    fm.entries.iter().any(|(ek, ev)| {
                        ek.eq_ignore_ascii_case(key)
                            && ev.scalar_strings().iter().any(|(sv, vt)| {
                                sv == val
                                    || ((*vt == "text" || *vt == "bool")
                                        && sv.eq_ignore_ascii_case(val))
                            })
                    })
                });
                if !matched_filters {
                    continue;
                }
                let title = resolve_doc_title(&fm, &res.path, &res.body);
                let score = if let Some(q) = clean_query {
                    let fm_text = fm.to_fts_text();
                    let body_only = split_frontmatter_span(&res.body)
                        .map(|(_, offset, _)| &res.body[offset..])
                        .unwrap_or(&res.body);
                    let Some(s) = score_fts_parity(&title, body_only, &fm_text, q) else {
                        continue;
                    };
                    s
                } else {
                    0.0
                };
                let mtime = fs::metadata(&res.path)
                    .and_then(|m| m.modified())
                    .unwrap_or(std::time::UNIX_EPOCH);
                matched.push((
                    score,
                    mtime,
                    DocSummary {
                        path: res.path,
                        rel_path: res.rel_path,
                        stable_id: res.stable_id,
                        rev: res.rev,
                        title,
                        frontmatter: serde_json::from_str(&fm.to_json_string())
                            .unwrap_or_else(|_| serde_json::json!({})),
                        score,
                    },
                ));
            }
            matched.sort_by(|a, b| {
                b.0.partial_cmp(&a.0)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| b.1.cmp(&a.1))
                    .then_with(|| a.2.rel_path.cmp(&b.2.rel_path))
            });
            matched.truncate(limit as usize);
            Ok(matched.into_iter().map(|(_, _, d)| d).collect())
        }
    }

    pub fn doc_links(
        &self,
        target: &str,
        depth: u32,
    ) -> Result<Vec<DocEdge>, Box<dyn std::error::Error>> {
        self.doc_links_filtered(target, depth, GraphDirection::Both, &[])
    }

    pub fn doc_links_filtered(
        &self,
        target: &str,
        depth: u32,
        direction: GraphDirection,
        kinds: &[String],
    ) -> Result<Vec<DocEdge>, Box<dyn std::error::Error>> {
        #[cfg(feature = "sqlite-index")]
        {
            let dir = match direction {
                GraphDirection::Out => blink_index_sqlite::EdgeDirection::Out,
                GraphDirection::In => blink_index_sqlite::EdgeDirection::In,
                GraphDirection::Both => blink_index_sqlite::EdgeDirection::Both,
            };
            let edges =
                self.index
                    .file_edges_filtered(&self.substrate, target, depth, dir, kinds)?;
            Ok(edges
                .into_iter()
                .map(|e| DocEdge {
                    src_path: e.src_path,
                    src_line: e.src_line,
                    kind: e.kind,
                    dst: e.dst,
                    dst_path: e.dst_path,
                })
                .collect())
        }
        #[cfg(not(feature = "sqlite-index"))]
        {
            let snapshot = self.load_graph_snapshot()?;
            Ok(doc_graph::filter_edges_bfs(
                &snapshot, target, depth, direction, kinds,
            ))
        }
    }

    pub fn doc_graph(
        &self,
        opts: &GraphQueryOptions,
    ) -> Result<DocGraphResult, Box<dyn std::error::Error>> {
        let snapshot = self.load_graph_snapshot()?;
        Ok(doc_graph::build_graph(&snapshot, opts))
    }

    pub fn doc_path(
        &self,
        from: &str,
        to: &str,
        direction: GraphDirection,
        kinds: &[String],
        max_depth: u32,
    ) -> Result<DocPathResult, Box<dyn std::error::Error>> {
        let snapshot = self.load_graph_snapshot()?;
        Ok(doc_graph::find_shortest_path(
            &snapshot, from, to, direction, kinds, max_depth,
        ))
    }

    fn load_graph_snapshot(&self) -> Result<GraphSnapshot, Box<dyn std::error::Error>> {
        #[cfg(feature = "sqlite-index")]
        {
            let raw = self.index.load_graph_snapshot(&self.substrate)?;
            let mut snapshot = GraphSnapshot::default();
            let mut alias_map: HashMap<String, Vec<String>> = HashMap::new();
            for (norm_alias, rel_path) in raw.aliases {
                alias_map.entry(rel_path).or_default().push(norm_alias);
            }
            for n in raw.nodes {
                let frontmatter =
                    serde_json::from_str(&n.fm_json).unwrap_or_else(|_| serde_json::json!({}));
                let aliases = alias_map.remove(&n.rel_path).unwrap_or_default();
                snapshot.nodes.insert(
                    n.rel_path.clone(),
                    RawGraphNode {
                        rel_path: n.rel_path,
                        stable_id: n.stable_id,
                        title: n.title,
                        frontmatter,
                        aliases,
                    },
                );
            }
            snapshot.edges = raw
                .edges
                .into_iter()
                .map(|e| DocEdge {
                    src_path: e.src_path,
                    src_line: e.src_line,
                    kind: e.kind,
                    dst: e.dst,
                    dst_path: e.dst_path,
                })
                .collect();
            snapshot.build_resolver();
            Ok(snapshot)
        }
        #[cfg(not(feature = "sqlite-index"))]
        {
            let files = self.substrate.list_files(None)?;
            let mut docs = Vec::with_capacity(files.len());
            let mut snapshot = GraphSnapshot::default();

            for file in files {
                let res = self.substrate.read(&ReadRequest::file(&file))?;
                let fm = parse_yaml_frontmatter(&res.body);
                let title = resolve_doc_title(&fm, &res.path, &res.body);
                let aliases: Vec<String> = fm
                    .get("aliases")
                    .map(|v| v.scalar_strings().into_iter().map(|(a, _)| a).collect())
                    .unwrap_or_default();
                let frontmatter = serde_json::from_str(&fm.to_json_string())
                    .unwrap_or_else(|_| serde_json::json!({}));
                snapshot.nodes.insert(
                    res.rel_path.clone(),
                    RawGraphNode {
                        rel_path: res.rel_path.clone(),
                        stable_id: res.stable_id.clone(),
                        title,
                        frontmatter,
                        aliases,
                    },
                );
                docs.push((res, fm));
            }
            snapshot.build_resolver();

            let mut all_edges: Vec<DocEdge> = Vec::new();
            let mut seen_all: HashSet<(String, u32, String, String)> = HashSet::new();
            for (res, fm) in &docs {
                for (k, v) in &fm.entries {
                    let k_lower = k.to_ascii_lowercase();
                    for (scalar_val, _) in v.scalar_strings() {
                        let trimmed_val = scalar_val.trim();
                        let mut emitted_wikilink = false;
                        for link in extract_links(trimmed_val) {
                            let target_norm = normalize_node_key(&link.target);
                            if target_norm.is_empty() {
                                continue;
                            }
                            emitted_wikilink = true;
                            let kind = format!("fm:{k_lower}");
                            let key = (res.rel_path.clone(), 0, kind.clone(), target_norm.clone());
                            if seen_all.insert(key) {
                                let dst_path = snapshot.resolve_dst_path(&target_norm);
                                all_edges.push(DocEdge {
                                    src_path: res.rel_path.clone(),
                                    src_line: 0,
                                    kind,
                                    dst: target_norm,
                                    dst_path,
                                });
                            }
                        }
                        if k_lower == "tags" {
                            let tag_norm = normalize_node_key(trimmed_val.trim_start_matches('#'));
                            if !tag_norm.is_empty() {
                                let key =
                                    (res.rel_path.clone(), 0, "tag".to_string(), tag_norm.clone());
                                if seen_all.insert(key) {
                                    let dst_path = snapshot.resolve_dst_path(&tag_norm);
                                    all_edges.push(DocEdge {
                                        src_path: res.rel_path.clone(),
                                        src_line: 0,
                                        kind: "tag".to_string(),
                                        dst: tag_norm,
                                        dst_path,
                                    });
                                }
                            }
                        } else if !emitted_wikilink
                            && !trimmed_val.is_empty()
                            && ((trimmed_val.ends_with(".md")
                                && !trimmed_val.contains(char::is_whitespace))
                                || matches!(
                                    k_lower.as_str(),
                                    "supersedes" | "superseded_by" | "parent" | "related"
                                ))
                        {
                            let kind = format!("fm:{k_lower}");
                            let dst = if trimmed_val.ends_with(".md")
                                && !trimmed_val.contains(char::is_whitespace)
                            {
                                trimmed_val.to_string()
                            } else {
                                normalize_node_key(unwrap_node_target(trimmed_val))
                            };
                            if dst.is_empty() {
                                continue;
                            }
                            let key = (res.rel_path.clone(), 0, kind.clone(), dst.clone());
                            if seen_all.insert(key) {
                                let dst_path = snapshot.resolve_dst_path(&dst);
                                all_edges.push(DocEdge {
                                    src_path: res.rel_path.clone(),
                                    src_line: 0,
                                    kind,
                                    dst,
                                    dst_path,
                                });
                            }
                        }
                    }
                }

                for block in parse_blocks(&res.body, &res.path) {
                    for link in extract_links(&block.text) {
                        let dst = normalize_node_key(&link.target);
                        if dst.is_empty() {
                            continue;
                        }
                        let kind = match link.kind {
                            LinkKind::Wikilink => "wikilink",
                            LinkKind::Tag => "tag",
                            LinkKind::Mention => "mention",
                        }
                        .to_string();
                        let key = (res.rel_path.clone(), block.line, kind.clone(), dst.clone());
                        if seen_all.insert(key) {
                            let dst_path = snapshot.resolve_dst_path(&dst);
                            all_edges.push(DocEdge {
                                src_path: res.rel_path.clone(),
                                src_line: block.line,
                                kind,
                                dst,
                                dst_path,
                            });
                        }
                    }
                }
            }
            all_edges.sort_by(|a, b| {
                a.src_path
                    .cmp(&b.src_path)
                    .then_with(|| a.src_line.cmp(&b.src_line))
                    .then_with(|| a.kind.cmp(&b.kind))
                    .then_with(|| a.dst.cmp(&b.dst))
            });
            snapshot.edges = all_edges;
            Ok(snapshot)
        }
    }

    pub fn list_notebooks(&self) -> io::Result<Vec<NotebookEntry>> {
        let mut by_name: std::collections::BTreeMap<String, NotebookEntry> =
            std::collections::BTreeMap::new();

        let nb_root = self.paths.notebooks_root();
        if nb_root.exists() {
            collect_notebooks_under(
                &nb_root,
                &nb_root,
                &self.paths.notebook_name,
                false,
                &mut by_name,
            )?;
        }

        let registry = crate::adapters::config::load_registry(&self.paths.registry_path())?;
        for (name, raw_path) in registry {
            let path =
                crate::adapters::paths::resolve_registry_target(&self.paths.root, &raw_path)?;
            by_name.insert(
                name.clone(),
                NotebookEntry {
                    active: name == self.paths.notebook_name,
                    name,
                    path,
                    registered: true,
                },
            );
        }

        by_name
            .entry(self.paths.notebook_name.clone())
            .or_insert_with(|| NotebookEntry {
                name: self.paths.notebook_name.clone(),
                path: self.paths.active_notebook.clone(),
                active: true,
                registered: false,
            });

        Ok(by_name.into_values().collect())
    }

    pub fn append_trail(&self, mut input: TrailEventInput) -> Result<TrailEvent, CoreError> {
        let trimmed = input.target.trim().to_string();
        if let Ok(doc) = self.read_doc_result(&trimmed) {
            input.target = doc.stable_id.unwrap_or(doc.rel_path);
        } else {
            input.target = trimmed;
        }
        trail::append_event(self.substrate.paths(), input)
    }

    pub fn show_trail(&self, target: Option<&str>) -> Result<Vec<TrailEvent>, CoreError> {
        let Some(t) = target.map(str::trim).filter(|s| !s.is_empty()) else {
            return trail::list_events_for_targets(self.substrate.paths(), &[]);
        };
        let mut keys = Vec::new();
        if let Ok(doc) = self.read_doc_result(t) {
            if let Some(sid) = doc.stable_id {
                if !keys.contains(&sid) {
                    keys.push(sid);
                }
            }
            if !keys.contains(&doc.rel_path) {
                keys.push(doc.rel_path);
            }
        }
        let raw = t.to_string();
        if !keys.contains(&raw) {
            keys.push(raw);
        }
        trail::list_events_for_targets(self.substrate.paths(), &keys)
    }

    pub fn retire_doc(
        &self,
        target: &str,
        expect_rev: &str,
        reason: Option<&str>,
        actor: Option<&str>,
    ) -> Result<LifecycleReceipt, CoreError> {
        let lock = FileLock::acquire(&self.substrate.paths().lock_file())?;
        let doc = self.read_doc_result(target)?;
        reject_trail_mutation_path(&doc.rel_path)?;
        if doc.rev != expect_rev {
            return Err(CoreError::Conflict(format!(
                "rev mismatch on {}: expected {expect_rev}, actual {}",
                doc.rel_path, doc.rev
            )));
        }
        let fm = parse_yaml_frontmatter(&doc.body);
        if is_sealed_frontmatter(&fm) {
            return Err(CoreError::Conflict(format!(
                "document {} is sealed and cannot be modified in place",
                doc.rel_path
            )));
        }

        let receipt = self.substrate.amend_file_with_lock(
            &lock,
            &doc.path,
            expect_rev,
            &[PropOp::Set {
                key: "status".into(),
                value: YamlValue::String("retired".into()),
            }],
            None,
        )?;
        let new_rev = receipt.new_rev.clone().unwrap_or_default();
        let trail_target = doc
            .stable_id
            .clone()
            .unwrap_or_else(|| doc.rel_path.clone());
        let trail_ev = trail::append_event_with_lock(
            self.substrate.paths(),
            &lock,
            TrailEventInput {
                target: trail_target,
                op: "retire".into(),
                actor: actor.map(str::to_string),
                prev_rev: Some(doc.rev.clone()),
                new_rev: Some(new_rev.clone()),
                op_id: None,
                note: reason.map(str::to_string),
            },
        )?;
        drop(lock);
        self.refresh_paths(std::slice::from_ref(&receipt.path));

        Ok(LifecycleReceipt {
            path: receipt.path,
            rel_path: doc.rel_path,
            stable_id: receipt.stable_id,
            prev_rev: doc.rev,
            new_rev,
            trail_path: trail_ev.rel_path,
        })
    }

    pub fn supersede_doc(&self, req: SupersedeRequest) -> Result<SupersedeReceipt, CoreError> {
        let cache_dir = self.paths.cache_dir();
        let mut paths_to_refresh: Vec<PathBuf> = Vec::new();
        let mut early_receipt: Option<SupersedeReceipt> = None;
        let receipt = {
            let lock = FileLock::acquire(&self.substrate.paths().lock_file())?;
            let old_doc = match self.read_doc_result(&req.old_target) {
                Ok(doc) => doc,
                Err(err) => {
                    if let Some(op_id) = &req.op_id {
                        if let Ok(wal_entries) = wal::load_wal(cache_dir) {
                            if let Some(existing) = wal::find_wal_entry(&wal_entries, op_id) {
                                if !self.wal_entry_matches_missing_old_request(existing, &req) {
                                    return Err(CoreError::Conflict(format!(
                                        "op_id `{op_id}` does not match original supersede parameters"
                                    )));
                                }
                                if matches!(
                                    existing.phase,
                                    WalPhase::Prepared { .. } | WalPhase::NewWritten { .. }
                                ) {
                                    blink_core::trace::emit("wal.aborted", None, &err.to_string());
                                    if let Ok(aborted) =
                                        existing.clone().into_aborted(Some(err.to_string()))
                                    {
                                        let _ = wal::upsert_wal_entry(cache_dir, aborted);
                                    }
                                }
                            }
                        }
                    }
                    return Err(err);
                }
            };
            let validated_new = self
                .substrate
                .paths()
                .validate_notebook_path(&req.new_path)?;
            let new_rel = self.substrate.paths().rel_path(&validated_new)?;
            reject_trail_mutation_path(&new_rel)?;
            if req.update_old {
                reject_trail_mutation_path(&old_doc.rel_path)?;
            }
            let old_ref = old_doc
                .stable_id
                .clone()
                .unwrap_or_else(|| old_doc.rel_path.clone());

            let parsed_new = parse_yaml_frontmatter_strict(&req.new_content)?;
            let final_new_content = if parsed_new.get("supersedes").is_some() {
                req.new_content.clone()
            } else {
                patch_frontmatter(
                    &req.new_content,
                    &[PropOp::Set {
                        key: "supersedes".into(),
                        value: YamlValue::String(old_ref.clone()),
                    }],
                )?
            };
            let expected_new_rev = compute_rev(final_new_content.as_bytes());
            let op_id = req.op_id.clone().unwrap_or_else(|| {
                default_supersede_op_id(
                    &old_doc.rel_path,
                    &req.expect_rev,
                    &new_rel,
                    &final_new_content,
                )
            });

            let wal_entries = wal::load_wal(cache_dir).map_err(CoreError::Io)?;
            let mut prepared_entry: Option<WalEntry> = None;
            if let Some(existing) = wal::find_wal_entry(&wal_entries, &op_id) {
                if existing.meta.old_rel != old_doc.rel_path
                    || existing.meta.new_rel != new_rel
                    || existing.meta.old_expect_rev != req.expect_rev
                    || existing.meta.update_old != req.update_old
                    || existing
                        .meta
                        .new_content_rev
                        .as_deref()
                        .is_some_and(|r| r != expected_new_rev)
                {
                    return Err(CoreError::Conflict(format!(
                        "op_id `{op_id}` does not match original supersede parameters"
                    )));
                }
                match &existing.phase {
                    WalPhase::Committed {
                        new_rev,
                        old_new_rev,
                        trail_path,
                        new_stable_id,
                    } => {
                        early_receipt = Some(SupersedeReceipt {
                            old_rel_path: existing.meta.old_rel.clone(),
                            old_prev_rev: existing.meta.old_expect_rev.clone(),
                            old_new_rev: old_new_rev.clone(),
                            new_rel_path: existing.meta.new_rel.clone(),
                            new_rev: new_rev.clone(),
                            new_stable_id: new_stable_id.clone(),
                            trail_path: trail_path.clone(),
                        });
                    }
                    WalPhase::Aborted { .. } => {
                        return Err(CoreError::Conflict(format!(
                            "supersede op_id `{op_id}` previously aborted"
                        )));
                    }
                    WalPhase::NewWritten { .. } => {
                        early_receipt = Some(self.recover_supersede_from_wal_locked(
                            &lock,
                            existing,
                            &mut paths_to_refresh,
                        )?);
                    }
                    WalPhase::Prepared { new_stable_id } => {
                        match read_file_contained(
                            &self.substrate.paths().notebook_dir,
                            &validated_new,
                        ) {
                            Ok(existing_new_bytes) => {
                                let actual_new_rev = compute_rev(&existing_new_bytes);
                                if actual_new_rev == expected_new_rev {
                                    let upgraded = existing
                                        .clone()
                                        .into_new_written(actual_new_rev, new_stable_id.clone())
                                        .map_err(|msg| CoreError::Conflict(msg.into()))?;
                                    wal::upsert_wal_entry(cache_dir, upgraded.clone())
                                        .map_err(CoreError::Io)?;
                                    early_receipt = Some(self.recover_supersede_from_wal_locked(
                                        &lock,
                                        &upgraded,
                                        &mut paths_to_refresh,
                                    )?);
                                } else {
                                    let msg = format!(
                                        "target {new_rel} exists with unexpected content during WAL recovery"
                                    );
                                    blink_core::trace::emit("wal.aborted", None, &msg);
                                    if let Ok(aborted) =
                                        existing.clone().into_aborted(Some(msg.clone()))
                                    {
                                        let _ = wal::upsert_wal_entry(cache_dir, aborted);
                                    }
                                    return Err(CoreError::Conflict(msg));
                                }
                            }
                            Err(CoreError::NotFound(_)) => {
                                prepared_entry = Some(existing.clone());
                            }
                            Err(err) => {
                                blink_core::trace::emit("wal.aborted", None, &err.to_string());
                                if let Ok(aborted) =
                                    existing.clone().into_aborted(Some(err.to_string()))
                                {
                                    let _ = wal::upsert_wal_entry(cache_dir, aborted);
                                }
                                return Err(err);
                            }
                        }
                    }
                }
            }

            if let Some(rec) = early_receipt {
                rec
            } else {
                let abort_prepared = |msg: &str| {
                    if let Some(prep) = &prepared_entry {
                        blink_core::trace::emit("wal.aborted", None, msg);
                        if let Ok(aborted) = prep.clone().into_aborted(Some(msg.to_string())) {
                            let _ = wal::upsert_wal_entry(cache_dir, aborted);
                        }
                    }
                };
                if old_doc.rev != req.expect_rev {
                    let msg = format!(
                        "rev mismatch on {}: expected {}, actual {}",
                        old_doc.rel_path, req.expect_rev, old_doc.rev
                    );
                    abort_prepared(&msg);
                    return Err(CoreError::Conflict(msg));
                }
                let old_fm = parse_yaml_frontmatter(&old_doc.body);
                if req.update_old && is_sealed_frontmatter(&old_fm) {
                    let msg = format!(
                        "document {} is sealed; pass --no-update-old for unidirectional supersede",
                        old_doc.rel_path
                    );
                    abort_prepared(&msg);
                    return Err(CoreError::Conflict(msg));
                }

                let wal_entry = WalEntry::prepare(
                    WalMeta {
                        op_id: op_id.clone(),
                        old_rel: old_doc.rel_path.clone(),
                        new_rel: new_rel.clone(),
                        old_expect_rev: req.expect_rev.clone(),
                        new_content_rev: Some(expected_new_rev),
                        old_prev_rev: Some(old_doc.rev.clone()),
                        update_old: req.update_old,
                        reason: req.reason.clone(),
                        actor: req.actor.clone(),
                    },
                    parsed_new.id(),
                );
                wal::upsert_wal_entry(cache_dir, wal_entry.clone()).map_err(CoreError::Io)?;
                blink_core::trace::emit("wal.prepared", None, &op_id);
                #[cfg(test)]
                maybe_inject_crash(CrashPoint::AfterWalPrepared)?;

                let put_receipt = match self.substrate.put_file_with_lock(
                    &lock,
                    &validated_new,
                    &final_new_content,
                    None,
                    true,
                ) {
                    Ok(rec) => rec,
                    Err(err) => {
                        blink_core::trace::emit("wal.aborted", None, &err.to_string());
                        if let Ok(aborted) = wal_entry.into_aborted(Some(err.to_string())) {
                            let _ = wal::upsert_wal_entry(cache_dir, aborted);
                        }
                        return Err(err);
                    }
                };
                paths_to_refresh.push(put_receipt.path.clone());
                #[cfg(test)]
                maybe_inject_crash(CrashPoint::AfterNewWrittenBeforeWal)?;

                let new_rev = put_receipt.new_rev.clone().unwrap_or_default();
                let wal_entry = wal_entry
                    .into_new_written(new_rev.clone(), put_receipt.stable_id.clone())
                    .map_err(|msg| CoreError::Conflict(msg.into()))?;
                wal::upsert_wal_entry(cache_dir, wal_entry.clone()).map_err(CoreError::Io)?;
                blink_core::trace::emit("wal.new_written", None, &op_id);
                #[cfg(test)]
                maybe_inject_crash(CrashPoint::AfterWalNewWritten)?;

                let old_new_rev = if req.update_old {
                    let new_ref = put_receipt
                        .stable_id
                        .clone()
                        .unwrap_or_else(|| new_rel.clone());
                    let amend = match self.substrate.amend_file_with_lock(
                        &lock,
                        &old_doc.path,
                        &req.expect_rev,
                        &[
                            PropOp::Set {
                                key: "status".into(),
                                value: YamlValue::String("superseded".into()),
                            },
                            PropOp::Set {
                                key: "superseded_by".into(),
                                value: YamlValue::String(new_ref),
                            },
                        ],
                        None,
                    ) {
                        Ok(rec) => rec,
                        Err(err) => {
                            blink_core::trace::emit("wal.aborted", None, &err.to_string());
                            if let Ok(aborted) = wal_entry.into_aborted(Some(err.to_string())) {
                                let _ = wal::upsert_wal_entry(cache_dir, aborted);
                            }
                            return Err(err);
                        }
                    };
                    paths_to_refresh.push(amend.path.clone());
                    amend.new_rev
                } else {
                    None
                };
                #[cfg(test)]
                maybe_inject_crash(CrashPoint::AfterOldAmended)?;

                // Both new and old documents may already be updated on disk under NewWritten;
                // preserve the WAL entry so doctor --verify flags it and retry completes recovery.
                let trail_ev = trail::append_event_with_lock(
                    self.substrate.paths(),
                    &lock,
                    TrailEventInput {
                        target: old_ref,
                        op: "supersede".into(),
                        actor: req.actor,
                        prev_rev: Some(old_doc.rev.clone()),
                        new_rev: Some(new_rev.clone()),
                        op_id: Some(op_id.clone()),
                        note: req
                            .reason
                            .or_else(|| Some(format!("superseded by {new_rel}"))),
                    },
                )?;
                #[cfg(test)]
                maybe_inject_crash(CrashPoint::AfterTrailBeforeCommit)?;

                let wal_entry = wal_entry
                    .into_committed(old_new_rev.clone(), trail_ev.rel_path.clone())
                    .map_err(|msg| CoreError::Conflict(msg.into()))?;
                wal::upsert_wal_entry(cache_dir, wal_entry).map_err(CoreError::Io)?;
                blink_core::trace::emit("wal.committed", None, &op_id);

                SupersedeReceipt {
                    old_rel_path: old_doc.rel_path,
                    old_prev_rev: old_doc.rev,
                    old_new_rev,
                    new_rel_path: new_rel,
                    new_rev,
                    new_stable_id: put_receipt.stable_id,
                    trail_path: trail_ev.rel_path,
                }
            }
        };

        self.refresh_paths(&paths_to_refresh);
        Ok(receipt)
    }

    fn recover_supersede_from_wal_locked(
        &self,
        lock: &FileLock,
        entry: &WalEntry,
        paths_to_refresh: &mut Vec<PathBuf>,
    ) -> Result<SupersedeReceipt, CoreError> {
        let WalPhase::NewWritten {
            new_rev: recorded_new_rev,
            new_stable_id,
        } = &entry.phase
        else {
            return Err(CoreError::Conflict(format!(
                "WAL recovery requires new_written state for op_id `{}` (found `{}`)",
                entry.op_id(),
                entry.state_name()
            )));
        };

        let abort = |reason: &str| {
            blink_core::trace::emit("wal.aborted", None, reason);
            if let Ok(aborted) = entry.clone().into_aborted(Some(reason.to_string())) {
                let _ = wal::upsert_wal_entry(self.paths.cache_dir(), aborted);
            }
        };

        let new_path = match self
            .substrate
            .paths()
            .validate_notebook_path(Path::new(&entry.meta.new_rel))
        {
            Ok(p) => p,
            Err(err) => {
                abort(&err.to_string());
                return Err(err);
            }
        };
        let new_bytes = match read_file_contained(&self.substrate.paths().notebook_dir, &new_path) {
            Ok(bytes) => bytes,
            Err(err) => {
                let msg = format!(
                    "WAL recovery aborted: superseded target {} unavailable on disk ({err})",
                    entry.meta.new_rel
                );
                abort(&msg);
                return Err(CoreError::Conflict(msg));
            }
        };
        let disk_new_rev = compute_rev(&new_bytes);
        let rev_matches = recorded_new_rev == &disk_new_rev
            && entry
                .meta
                .new_content_rev
                .as_deref()
                .is_none_or(|exp| exp == disk_new_rev);
        if !rev_matches {
            let msg = format!(
                "WAL recovery conflict on {}: disk content digest does not match recorded new_rev",
                entry.meta.new_rel
            );
            abort(&msg);
            return Err(CoreError::Conflict(msg));
        }

        let old_doc = match self.read_doc_result(&entry.meta.old_rel) {
            Ok(doc) => doc,
            Err(err) => {
                abort(&err.to_string());
                return Err(err);
            }
        };
        let old_ref = old_doc
            .stable_id
            .clone()
            .unwrap_or_else(|| old_doc.rel_path.clone());
        let new_ref = new_stable_id
            .clone()
            .unwrap_or_else(|| entry.meta.new_rel.clone());
        paths_to_refresh.push(new_path);

        let old_new_rev = if entry.meta.update_old {
            let old_fm = parse_yaml_frontmatter(&old_doc.body);
            if is_sealed_frontmatter(&old_fm) {
                let msg = format!(
                    "document {} is sealed and cannot be updated during WAL recovery",
                    entry.meta.old_rel
                );
                abort(&msg);
                return Err(CoreError::Conflict(msg));
            }
            if old_doc.rev == entry.meta.old_expect_rev {
                let amend = match self.substrate.amend_file_with_lock(
                    lock,
                    &old_doc.path,
                    &entry.meta.old_expect_rev,
                    &[
                        PropOp::Set {
                            key: "status".into(),
                            value: YamlValue::String("superseded".into()),
                        },
                        PropOp::Set {
                            key: "superseded_by".into(),
                            value: YamlValue::String(new_ref),
                        },
                    ],
                    None,
                ) {
                    Ok(rec) => rec,
                    Err(err) => {
                        abort(&err.to_string());
                        return Err(err);
                    }
                };
                paths_to_refresh.push(amend.path.clone());
                amend.new_rev
            } else {
                let already_done = old_fm
                    .get("status")
                    .and_then(|v| v.as_scalar_string())
                    .as_deref()
                    == Some("superseded")
                    && old_fm
                        .get("superseded_by")
                        .and_then(|v| v.as_scalar_string())
                        .as_deref()
                        == Some(new_ref.as_str());
                if already_done {
                    Some(old_doc.rev.clone())
                } else {
                    let msg = format!(
                        "WAL recovery conflict on {}: expected {}, actual {}",
                        entry.meta.old_rel, entry.meta.old_expect_rev, old_doc.rev
                    );
                    abort(&msg);
                    return Err(CoreError::Conflict(msg));
                }
            }
        } else {
            None
        };

        let ev = trail::append_event_with_lock(
            self.substrate.paths(),
            lock,
            TrailEventInput {
                target: old_ref,
                op: "supersede".into(),
                actor: entry.meta.actor.clone(),
                prev_rev: Some(entry.meta.old_expect_rev.clone()),
                new_rev: Some(recorded_new_rev.clone()),
                op_id: Some(entry.meta.op_id.clone()),
                note: entry
                    .meta
                    .reason
                    .clone()
                    .or_else(|| Some(format!("superseded by {}", entry.meta.new_rel))),
            },
        )?;
        let trail_path = ev.rel_path;

        let committed = entry
            .clone()
            .into_committed(old_new_rev.clone(), trail_path.clone())
            .map_err(|msg| CoreError::Conflict(msg.into()))?;
        wal::upsert_wal_entry(self.paths.cache_dir(), committed).map_err(CoreError::Io)?;

        Ok(SupersedeReceipt {
            old_rel_path: entry.meta.old_rel.clone(),
            old_prev_rev: entry.meta.old_expect_rev.clone(),
            old_new_rev,
            new_rel_path: entry.meta.new_rel.clone(),
            new_rev: recorded_new_rev.clone(),
            new_stable_id: new_stable_id.clone(),
            trail_path,
        })
    }
    fn wal_entry_matches_missing_old_request(
        &self,
        existing: &WalEntry,
        req: &SupersedeRequest,
    ) -> bool {
        if existing.meta.old_expect_rev != req.expect_rev
            || existing.meta.update_old != req.update_old
        {
            return false;
        }
        let Ok(validated_new) = self.substrate.paths().validate_notebook_path(&req.new_path) else {
            return false;
        };
        let Ok(new_rel) = self.substrate.paths().rel_path(&validated_new) else {
            return false;
        };
        if existing.meta.new_rel != new_rel {
            return false;
        }

        let target_trimmed = req.old_target.trim();
        let target_rel = self
            .substrate
            .paths()
            .validate_notebook_path(Path::new(target_trimmed))
            .and_then(|p| self.substrate.paths().rel_path(&p))
            .ok();
        let old_rel_exact = target_trimmed == existing.meta.old_rel
            || target_rel.as_deref() == Some(existing.meta.old_rel.as_str());
        if !old_rel_exact && target_trimmed.ends_with(".md") {
            return false;
        }

        let Ok(parsed_new) = parse_yaml_frontmatter_strict(&req.new_content) else {
            return false;
        };
        if parsed_new.get("supersedes").is_some() {
            let expected_rev = compute_rev(req.new_content.as_bytes());
            if existing
                .meta
                .new_content_rev
                .as_deref()
                .is_some_and(|r| r != expected_rev)
            {
                return false;
            }
            if !old_rel_exact {
                return parsed_new
                    .get("supersedes")
                    .and_then(|v| v.as_scalar_string())
                    .is_some_and(|s| s.trim() == target_trimmed);
            }
            return true;
        }

        let matches_candidate_ref = |candidate_ref: &str| -> bool {
            let Ok(patched) = patch_frontmatter(
                &req.new_content,
                &[PropOp::Set {
                    key: "supersedes".into(),
                    value: YamlValue::String(candidate_ref.to_string()),
                }],
            ) else {
                return false;
            };
            let rev = compute_rev(patched.as_bytes());
            existing
                .meta
                .new_content_rev
                .as_deref()
                .is_none_or(|r| r == rev)
        };

        if old_rel_exact {
            matches_candidate_ref(&existing.meta.old_rel)
        } else {
            matches_candidate_ref(target_trimmed)
        }
    }
}

pub(crate) fn is_sealed_frontmatter(fm: &ParsedFrontmatter) -> bool {
    let sealed_truthy = match fm.get("sealed") {
        Some(YamlValue::Bool(b)) => *b,
        Some(YamlValue::Int(n)) => *n == 1,
        Some(YamlValue::String(s)) => {
            matches!(s.trim().to_ascii_lowercase().as_str(), "true" | "yes" | "1")
        }
        _ => false,
    };
    if sealed_truthy {
        return true;
    }
    if fm
        .get("plan_lock")
        .is_some_and(|v| !matches!(v, YamlValue::Null | YamlValue::Bool(false)))
    {
        return true;
    }
    if fm
        .get("plan_digest")
        .is_some_and(|v| !matches!(v, YamlValue::Null))
    {
        return true;
    }
    false
}

fn reject_trail_mutation_path(rel_path: &str) -> Result<(), CoreError> {
    let first = rel_path.replace('\\', "/");
    let first_seg = first.split('/').next().unwrap_or("");
    if first_seg.eq_ignore_ascii_case("trails") {
        return Err(CoreError::InvalidInput(format!(
            "trail files under trails/ are append-only and cannot be modified via doc put/amend/retire/supersede: {rel_path}"
        )));
    }
    Ok(())
}

#[cfg(not(feature = "sqlite-index"))]
fn score_fts_parity(title: &str, body: &str, fm_text: &str, raw_query: &str) -> Option<f64> {
    let trimmed = raw_query.trim();
    if trimmed.is_empty() {
        return Some(0.0);
    }
    let title_toks = unicode61_tokens(title);
    let fm_toks = unicode61_tokens(fm_text);
    let body_toks = unicode61_tokens(body);

    let term_score = |term: &str, allow_prefix: bool| -> f64 {
        let q_toks = unicode61_tokens(term);
        if q_toks.is_empty() {
            return 0.0;
        }
        let mut s = 0.0;
        if phrase_matches_tokens(&title_toks, &q_toks, allow_prefix) {
            s += 10.0;
        }
        if phrase_matches_tokens(&fm_toks, &q_toks, allow_prefix) {
            s += 4.0;
        }
        if phrase_matches_tokens(&body_toks, &q_toks, allow_prefix) {
            s += 1.0;
        }
        s
    };

    if let Some(phrase) = blink_core::substrate::quoted_phrase(trimmed) {
        return Some(term_score(phrase, false)).filter(|s| *s > 0.0);
    }

    let tokens: Vec<&str> = trimmed.split_whitespace().collect();
    let has_or = tokens.contains(&"OR")
        || (tokens.len() > 1 && tokens.iter().any(|t| t.eq_ignore_ascii_case("OR")));

    let mut pos_tokens: Vec<&str> = Vec::new();
    let mut neg_terms: Vec<&str> = Vec::new();
    for &tok in &tokens {
        if has_or && tok.eq_ignore_ascii_case("OR") {
            continue;
        }
        if let Some(neg) = tok.strip_prefix('-').filter(|s| !s.is_empty()) {
            neg_terms.push(neg);
        } else {
            pos_tokens.push(tok);
        }
    }

    if pos_tokens.is_empty() {
        return None;
    }

    for neg in neg_terms {
        if term_score(neg, false) > 0.0 {
            return None;
        }
    }

    if has_or {
        let mut best = 0.0f64;
        for part in pos_tokens {
            let allow_prefix = part.chars().last().is_some_and(|c| c.is_alphanumeric());
            best = best.max(term_score(part, allow_prefix));
        }
        return if best > 0.0 { Some(best) } else { None };
    }

    if pos_tokens.len() < tokens.len() {
        let mut total = 0.0f64;
        for tok in pos_tokens {
            let allow_prefix = tok.chars().last().is_some_and(|c| c.is_alphanumeric());
            let s = term_score(tok, allow_prefix);
            if s <= 0.0 {
                return None;
            }
            total += s;
        }
        return if total > 0.0 { Some(total) } else { None };
    }

    let allow_prefix = trimmed.chars().last().is_some_and(|c| c.is_alphanumeric());
    let phrase = term_score(trimmed, allow_prefix);
    let words: Vec<f64> = pos_tokens
        .iter()
        .filter(|t| t.chars().any(char::is_alphanumeric))
        .map(|t| {
            let allow_prefix = t.chars().last().is_some_and(|c| c.is_alphanumeric());
            term_score(t, allow_prefix)
        })
        .collect();
    let all_words = if words.len() > 1 && words.iter().all(|s| *s > 0.0) {
        words.iter().sum()
    } else {
        0.0
    };
    // A word scores at most 15, so this puts any phrase match above any other.
    let side_by_side = if phrase > 0.0 && words.len() > 1 {
        15.0 * words.len() as f64
    } else {
        0.0
    };
    Some(phrase + all_words + side_by_side).filter(|s| *s > 0.0)
}

#[cfg(not(feature = "sqlite-index"))]
fn resolve_doc_title(fm: &ParsedFrontmatter, path: &Path, body: &str) -> String {
    fm.title().unwrap_or_else(|| {
        if let Some(d) = file_date(path) {
            d.format("%Y-%m-%d").to_string()
        } else {
            body.lines()
                .skip(fm.body_start_line)
                .find_map(|l| l.trim().strip_prefix("# ").map(|t| t.trim().to_string()))
                .unwrap_or_else(|| note_stem_title(path))
        }
    })
}

#[cfg(not(feature = "sqlite-index"))]
fn fold_latin_char(ch: char) -> char {
    match ch {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'À' | 'Á' | 'Â' | 'Ã' | 'Ä' | 'Å' => 'a',
        'ç' | 'Ç' => 'c',
        'è' | 'é' | 'ê' | 'ë' | 'È' | 'É' | 'Ê' | 'Ë' => 'e',
        'ì' | 'í' | 'î' | 'ï' | 'Ì' | 'Í' | 'Î' | 'Ï' => 'i',
        'ñ' | 'Ñ' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ö' | 'Ø' => 'o',
        'ù' | 'ú' | 'û' | 'ü' | 'Ù' | 'Ú' | 'Û' | 'Ü' => 'u',
        'ý' | 'ÿ' | 'Ý' | 'Ÿ' => 'y',
        other => other,
    }
}

#[cfg(not(feature = "sqlite-index"))]
fn unicode61_tokens(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for ch in text.chars() {
        if ('\u{0300}'..='\u{036F}').contains(&ch) {
            continue;
        }
        if ch.is_alphanumeric() {
            for lc in fold_latin_char(ch).to_lowercase() {
                cur.push(lc);
            }
        } else if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

#[cfg(not(feature = "sqlite-index"))]
fn phrase_matches_tokens(col: &[String], query: &[String], allow_prefix_on_last: bool) -> bool {
    let k = query.len();
    if k == 0 || col.len() < k {
        return false;
    }
    col.windows(k).any(|w| {
        if k > 1 && w[..k - 1] != query[..k - 1] {
            return false;
        }
        if allow_prefix_on_last {
            w[k - 1].starts_with(&query[k - 1])
        } else {
            w[k - 1] == query[k - 1]
        }
    })
}

fn default_supersede_op_id(
    old_rel: &str,
    expect_rev: &str,
    new_rel: &str,
    new_content: &str,
) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(old_rel.as_bytes());
    hasher.update(b"|");
    hasher.update(expect_rev.as_bytes());
    hasher.update(b"|");
    hasher.update(new_rel.as_bytes());
    hasher.update(b"|");
    hasher.update(new_content.as_bytes());
    format!("sup-{:x}", hasher.finalize())
}

fn collect_notebooks_under(
    root: &Path,
    dir: &Path,
    active_name: &str,
    inside_notebook: bool,
    out: &mut std::collections::BTreeMap<String, NotebookEntry>,
) -> io::Result<()> {
    let entries = fs::read_dir(dir)?;
    let mut has_notebook_marker = false;
    let mut has_plain_md = false;
    let mut subdirs = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name_s = name.to_string_lossy();
        if name_s.starts_with('.') {
            continue;
        }
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let path = entry.path();
        if ft.is_file()
            && path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("md"))
        {
            if blink_core::markdown::file_date(&path).is_some() {
                has_notebook_marker = true;
            } else {
                has_plain_md = true;
            }
        } else if ft.is_dir() {
            if matches!(name_s.as_ref(), "notes" | "archive" | "trails") {
                has_notebook_marker = true;
            } else {
                subdirs.push(path);
            }
        }
    }

    let mut is_notebook = false;
    if dir != root {
        if let Ok(rel) = dir.strip_prefix(root) {
            let label = rel
                .components()
                .filter_map(|c| match c {
                    std::path::Component::Normal(p) => Some(p.to_string_lossy().into_owned()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("/");
            let qualifies = if inside_notebook {
                has_notebook_marker || label == active_name
            } else {
                has_notebook_marker || has_plain_md || label == active_name
            };
            if !label.is_empty() && qualifies {
                is_notebook = true;
                out.insert(
                    label.clone(),
                    NotebookEntry {
                        active: label == active_name,
                        name: label,
                        path: dir.to_path_buf(),
                        registered: false,
                    },
                );
            }
        }
    }

    for sub in subdirs {
        collect_notebooks_under(root, &sub, active_name, inside_notebook || is_notebook, out)?;
    }
    Ok(())
}

#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(clippy::enum_variant_names)]
enum CrashPoint {
    AfterWalPrepared,
    AfterNewWrittenBeforeWal,
    AfterWalNewWritten,
    AfterOldAmended,
    AfterTrailBeforeCommit,
}

#[cfg(test)]
thread_local! {
    static NEXT_CRASH: std::cell::Cell<Option<CrashPoint>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
fn arm_crash(point: CrashPoint) {
    NEXT_CRASH.with(|cell| cell.set(Some(point)));
}

#[cfg(test)]
fn disarm_crash() {
    NEXT_CRASH.with(|cell| cell.set(None));
}

#[cfg(test)]
fn maybe_inject_crash(point: CrashPoint) -> Result<(), CoreError> {
    let hit = NEXT_CRASH.with(|cell| {
        if cell.get() == Some(point) {
            cell.set(None);
            true
        } else {
            false
        }
    });
    if hit {
        Err(CoreError::Io(io::Error::other(format!(
            "simulated crash at {point:?}"
        ))))
    } else {
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::disallowed_methods)]
mod tests {
    use super::*;

    #[test]
    fn supersede_recovers_cleanly_from_every_crash_point_and_passes_doctor_verify() {
        let crash_points = [
            CrashPoint::AfterWalPrepared,
            CrashPoint::AfterNewWrittenBeforeWal,
            CrashPoint::AfterWalNewWritten,
            CrashPoint::AfterOldAmended,
            CrashPoint::AfterTrailBeforeCommit,
        ];

        for (idx, cp) in crash_points.into_iter().enumerate() {
            let dir = tempfile::tempdir().unwrap();
            let engine = Blink::with_home(dir.path().to_path_buf());
            let old_put = engine
                .put_file(
                    Path::new("plans/old.md"),
                    "---\nid: p/1\ntitle: Old Plan\nstatus: active\n---\n\nOld text.\n",
                    None,
                    true,
                )
                .unwrap();
            let old_rev = old_put.new_rev.unwrap();
            let new_body = "---\nid: p/2\ntitle: New Plan\nstatus: active\n---\n\nNew text.\n";
            let op_id = format!("crash-op-{idx}");

            arm_crash(cp);
            let crashed = engine.supersede_doc(SupersedeRequest {
                old_target: "p/1".into(),
                expect_rev: old_rev.clone(),
                new_path: "plans/new.md".into(),
                new_content: new_body.into(),
                update_old: true,
                op_id: Some(op_id.clone()),
                reason: Some("crash drill".into()),
                actor: Some("fault-injector".into()),
            });
            disarm_crash();
            assert!(
                matches!(crashed, Err(CoreError::Io(_))),
                "expected simulated crash at {cp:?}, got {crashed:?}"
            );

            // doctor --verify must detect the non-terminal WAL entry right after crash!
            let pre_verify = engine.doctor_verify().unwrap().verification.unwrap();
            assert!(
                !pre_verify.ok && pre_verify.pending_wal_entries >= 1,
                "expected doctor_verify to flag pending WAL after crash at {cp:?}: {pre_verify:?}"
            );

            // Retrying with identical op_id + parameters recovers cleanly.
            let recovered = engine
                .supersede_doc(SupersedeRequest {
                    old_target: "p/1".into(),
                    expect_rev: old_rev.clone(),
                    new_path: "plans/new.md".into(),
                    new_content: new_body.into(),
                    update_old: true,
                    op_id: Some(op_id.clone()),
                    reason: Some("crash drill".into()),
                    actor: Some("fault-injector".into()),
                })
                .unwrap_or_else(|e| panic!("recovery from {cp:?} failed: {e}"));

            assert_eq!(recovered.old_rel_path, "plans/old.md");
            assert_eq!(recovered.new_rel_path, "plans/new.md");
            assert_eq!(recovered.new_stable_id.as_deref(), Some("p/2"));

            let old_view = engine.get_doc("p/1", false).unwrap();
            assert_eq!(old_view.frontmatter["status"], "superseded");
            assert_eq!(old_view.frontmatter["superseded_by"], "p/2");

            let new_view = engine.get_doc("p/2", false).unwrap();
            assert_eq!(new_view.frontmatter["supersedes"], "p/1");

            let trail = engine.show_trail(Some("p/1")).unwrap();
            assert!(!trail.is_empty());

            // Retrying once more must be a pure idempotent no-op.
            let idempotent = engine
                .supersede_doc(SupersedeRequest {
                    old_target: "p/1".into(),
                    expect_rev: old_rev,
                    new_path: "plans/new.md".into(),
                    new_content: new_body.into(),
                    update_old: true,
                    op_id: Some(op_id),
                    reason: Some("crash drill".into()),
                    actor: Some("fault-injector".into()),
                })
                .unwrap();
            assert_eq!(idempotent.new_rev, recovered.new_rev);
            assert_eq!(idempotent.trail_path, recovered.trail_path);

            let post_verify = engine.doctor_verify().unwrap().verification.unwrap();
            assert!(
                post_verify.ok,
                "doctor_verify failed after recovering from {cp:?}: {:?}",
                post_verify.issues
            );
        }
    }

    #[test]
    fn supersede_aborts_fail_closed_if_new_file_tampered_after_crash() {
        let dir = tempfile::tempdir().unwrap();
        let engine = Blink::with_home(dir.path().to_path_buf());
        let old_put = engine
            .put_file(
                Path::new("plans/old.md"),
                "---\nid: p/1\ntitle: Old\nstatus: active\n---\n\nOld.\n",
                None,
                true,
            )
            .unwrap();
        let old_rev = old_put.new_rev.unwrap();
        let new_body = "---\nid: p/2\ntitle: New\nstatus: active\n---\n\nOriginal.\n";

        arm_crash(CrashPoint::AfterWalNewWritten);
        let crashed = engine.supersede_doc(SupersedeRequest {
            old_target: "p/1".into(),
            expect_rev: old_rev.clone(),
            new_path: "plans/new.md".into(),
            new_content: new_body.into(),
            update_old: true,
            op_id: Some("crash-tamper".into()),
            reason: None,
            actor: None,
        });
        disarm_crash();
        assert!(matches!(crashed, Err(CoreError::Io(_))));

        // External actor tampers with new_rel while WAL is in NewWritten!
        fs::write(
            dir.path().join("notebooks/active/plans/new.md"),
            "---\nid: p/2\ntitle: New\nstatus: active\n---\n\nTAMPERED!\n",
        )
        .unwrap();

        let err = engine
            .supersede_doc(SupersedeRequest {
                old_target: "p/1".into(),
                expect_rev: old_rev.clone(),
                new_path: "plans/new.md".into(),
                new_content: new_body.into(),
                update_old: true,
                op_id: Some("crash-tamper".into()),
                reason: None,
                actor: None,
            })
            .unwrap_err();
        assert!(matches!(err, CoreError::Conflict(_)));

        // Old file must remain untouched and subsequent retry must stay aborted.
        let old_view = engine.get_doc("p/1", false).unwrap();
        assert_eq!(old_view.frontmatter["status"], "active");
        let retry_err = engine
            .supersede_doc(SupersedeRequest {
                old_target: "p/1".into(),
                expect_rev: old_rev,
                new_path: "plans/new.md".into(),
                new_content: new_body.into(),
                update_old: true,
                op_id: Some("crash-tamper".into()),
                reason: None,
                actor: None,
            })
            .unwrap_err();
        assert!(matches!(retry_err, CoreError::Conflict(_)));
    }

    #[test]
    fn supersede_op_id_rejects_update_old_mismatch_and_aborts_stranded_wal_states() {
        let dir = tempfile::tempdir().unwrap();
        let engine = Blink::with_home(dir.path().to_path_buf());
        let old_put = engine
            .put_file(
                Path::new("plans/old.md"),
                "---\nid: p/old\ntitle: Old\nstatus: active\n---\n\nBody.\n",
                None,
                true,
            )
            .unwrap();
        let old_rev = old_put.new_rev.unwrap();

        // 1. Committed op_id with update_old=true rejects retry with update_old=false.
        let new_body = "---\nid: p/new\ntitle: New\nstatus: active\n---\n\nBody.\n";
        engine
            .supersede_doc(SupersedeRequest {
                old_target: "p/old".into(),
                expect_rev: old_rev.clone(),
                new_path: "plans/new.md".into(),
                new_content: new_body.into(),
                update_old: true,
                op_id: Some("op-mismatch".into()),
                reason: None,
                actor: None,
            })
            .unwrap();
        let err_mismatch = engine
            .supersede_doc(SupersedeRequest {
                old_target: "p/old".into(),
                expect_rev: old_rev.clone(),
                new_path: "plans/new.md".into(),
                new_content: new_body.into(),
                update_old: false,
                op_id: Some("op-mismatch".into()),
                reason: None,
                actor: None,
            })
            .unwrap_err();
        assert!(matches!(err_mismatch, CoreError::Conflict(_)));

        // 2. AfterWalPrepared + external modification to old file -> retry aborts WAL cleanly so doctor_verify passes.
        let p2_put = engine
            .put_file(
                Path::new("plans/p2.md"),
                "---\nid: p/two\ntitle: Two\nstatus: active\n---\n\nBody.\n",
                None,
                true,
            )
            .unwrap();
        let p2_rev = p2_put.new_rev.unwrap();
        arm_crash(CrashPoint::AfterWalPrepared);
        let crashed_prep = engine.supersede_doc(SupersedeRequest {
            old_target: "p/two".into(),
            expect_rev: p2_rev.clone(),
            new_path: "plans/p2-next.md".into(),
            new_content: "---\nid: p/two-next\ntitle: Two Next\n---\n\nBody.\n".into(),
            update_old: true,
            op_id: Some("op-prep-abort".into()),
            reason: None,
            actor: None,
        });
        disarm_crash();
        assert!(matches!(crashed_prep, Err(CoreError::Io(_))));

        engine
            .put_file(
                Path::new("plans/p2.md"),
                "---\nid: p/two\ntitle: Two Modified\nstatus: active\n---\n\nEdited.\n",
                Some(&p2_rev),
                false,
            )
            .unwrap();
        let prep_retry = engine
            .supersede_doc(SupersedeRequest {
                old_target: "p/two".into(),
                expect_rev: p2_rev,
                new_path: "plans/p2-next.md".into(),
                new_content: "---\nid: p/two-next\ntitle: Two Next\n---\n\nBody.\n".into(),
                update_old: true,
                op_id: Some("op-prep-abort".into()),
                reason: None,
                actor: None,
            })
            .unwrap_err();
        assert!(matches!(prep_retry, CoreError::Conflict(_)));
        let verify1 = engine.doctor_verify().unwrap().verification.unwrap();
        assert!(
            verify1.ok,
            "WAL stranded after Prepared conflict: {:?}",
            verify1.issues
        );

        // 3. AfterWalNewWritten + deleted old file -> retry aborts WAL cleanly so doctor_verify passes.
        let p3_put = engine
            .put_file(
                Path::new("plans/p3.md"),
                "---\nid: p/three\ntitle: Three\nstatus: active\n---\n\nBody.\n",
                None,
                true,
            )
            .unwrap();
        let p3_rev = p3_put.new_rev.unwrap();
        arm_crash(CrashPoint::AfterWalNewWritten);
        let crashed_nw = engine.supersede_doc(SupersedeRequest {
            old_target: "p/three".into(),
            expect_rev: p3_rev.clone(),
            new_path: "plans/p3-next.md".into(),
            new_content: "---\nid: p/three-next\ntitle: Three Next\n---\n\nBody.\n".into(),
            update_old: true,
            op_id: Some("op-nw-abort".into()),
            reason: None,
            actor: None,
        });
        disarm_crash();
        assert!(matches!(crashed_nw, Err(CoreError::Io(_))));
        fs::remove_file(dir.path().join("notebooks/active/plans/p3.md")).unwrap();
        let nw_retry = engine
            .supersede_doc(SupersedeRequest {
                old_target: "p/three".into(),
                expect_rev: p3_rev,
                new_path: "plans/p3-next.md".into(),
                new_content: "---\nid: p/three-next\ntitle: Three Next\n---\n\nBody.\n".into(),
                update_old: true,
                op_id: Some("op-nw-abort".into()),
                reason: None,
                actor: None,
            })
            .unwrap_err();
        assert!(matches!(nw_retry, CoreError::NotFound(_)));
        let verify2 = engine.doctor_verify().unwrap().verification.unwrap();
        assert!(
            verify2.ok,
            "WAL stranded after NewWritten NotFound: {:?}",
            verify2.issues
        );

        // 4. Prepared + deleted old file + mismatched op_id parameters -> returns Conflict without aborting live WAL.
        let p4_put = engine
            .put_file(
                Path::new("plans/p4.md"),
                "---\nid: p/four\ntitle: Four\nstatus: active\n---\n\nBody.\n",
                None,
                true,
            )
            .unwrap();
        let p4_rev = p4_put.new_rev.unwrap();
        arm_crash(CrashPoint::AfterWalPrepared);
        let crashed_p4 = engine.supersede_doc(SupersedeRequest {
            old_target: "p/four".into(),
            expect_rev: p4_rev.clone(),
            new_path: "plans/p4-next.md".into(),
            new_content: "---\nid: p/four-next\ntitle: Four Next\n---\n\nBody.\n".into(),
            update_old: true,
            op_id: Some("op-p4-mismatch".into()),
            reason: None,
            actor: None,
        });
        disarm_crash();
        assert!(matches!(crashed_p4, Err(CoreError::Io(_))));
        fs::remove_file(dir.path().join("notebooks/active/plans/p4.md")).unwrap();
        let mismatch_err = engine
            .supersede_doc(SupersedeRequest {
                old_target: "plans/p4.md".into(),
                expect_rev: p4_rev,
                new_path: "plans/different-target.md".into(),
                new_content: "---\nid: p/four-other\ntitle: Other\n---\n\nBody.\n".into(),
                update_old: true,
                op_id: Some("op-p4-mismatch".into()),
                reason: None,
                actor: None,
            })
            .unwrap_err();
        assert!(matches!(mismatch_err, CoreError::Conflict(_)));
        let wal_entries = wal::load_wal(engine.paths().cache_dir()).unwrap();
        let entry = wal::find_wal_entry(&wal_entries, "op-p4-mismatch").unwrap();
        assert!(
            matches!(entry.phase, wal::WalPhase::Prepared { .. }),
            "mismatched retry must not abort live Prepared WAL entry: {:?}",
            entry.phase
        );

        // 5. Trail failure after NewWritten keeps WAL in NewWritten so retry completes cleanly,
        // and hierarchical child notebooks (`project` + `project/sub`) are both discovered.
        let p5_put = engine
            .put_file(
                Path::new("plans/p5.md"),
                "---\nid: p/five\ntitle: Five\nstatus: active\n---\n\nBody.\n",
                None,
                true,
            )
            .unwrap();
        let p5_rev = p5_put.new_rev.unwrap();
        let trails_blocker = dir.path().join("notebooks/active/trails");
        if trails_blocker.exists() {
            fs::remove_dir_all(&trails_blocker).unwrap();
        }
        std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&trails_blocker)
            .unwrap();
        let trail_err = engine.supersede_doc(SupersedeRequest {
            old_target: "p/five".into(),
            expect_rev: p5_rev.clone(),
            new_path: "plans/p5-next.md".into(),
            new_content: "---\nid: p/five-next\ntitle: Five Next\n---\n\nBody.\n".into(),
            update_old: true,
            op_id: Some("op-p5-trail-fail".into()),
            reason: None,
            actor: None,
        });
        assert!(trail_err.is_err());
        let wal_entries = wal::load_wal(engine.paths().cache_dir()).unwrap();
        let entry5 = wal::find_wal_entry(&wal_entries, "op-p5-trail-fail").unwrap();
        assert!(matches!(entry5.phase, wal::WalPhase::NewWritten { .. }));
        fs::remove_file(&trails_blocker).unwrap();
        let recovered5 = engine
            .supersede_doc(SupersedeRequest {
                old_target: "p/five".into(),
                expect_rev: p5_rev,
                new_path: "plans/p5-next.md".into(),
                new_content: "---\nid: p/five-next\ntitle: Five Next\n---\n\nBody.\n".into(),
                update_old: true,
                op_id: Some("op-p5-trail-fail".into()),
                reason: None,
                actor: None,
            })
            .unwrap();
        assert_eq!(recovered5.new_rel_path, "plans/p5-next.md");

        let proj =
            Blink::with_home_and_notebook(dir.path().to_path_buf(), Some("project")).unwrap();
        proj.capture("parent notebook note").unwrap();
        let proj_sub =
            Blink::with_home_and_notebook(dir.path().to_path_buf(), Some("project/sub")).unwrap();
        proj_sub.capture("child notebook note").unwrap();
        let nb_names: Vec<String> = engine
            .list_notebooks()
            .unwrap()
            .into_iter()
            .map(|n| n.name)
            .collect();
        assert!(nb_names.contains(&"project".to_string()), "{nb_names:?}");
        assert!(
            nb_names.contains(&"project/sub".to_string()),
            "{nb_names:?}"
        );
        assert!(
            !nb_names.contains(&"active/plans".to_string()),
            "{nb_names:?}"
        );
    }
}
