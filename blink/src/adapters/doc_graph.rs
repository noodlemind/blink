use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

use blink_core::markdown::{normalize_node_key, unwrap_node_target};
use serde_json::Value;

use crate::engine::{
    DocEdge, DocGraphResult, DocPathResult, GraphDirection, GraphNode, GraphQueryOptions,
};

#[derive(Debug, Clone)]
pub struct RawGraphNode {
    pub rel_path: String,
    pub stable_id: Option<String>,
    pub title: String,
    pub frontmatter: Value,
    pub aliases: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct GraphSnapshot {
    pub nodes: BTreeMap<String, RawGraphNode>,
    pub edges: Vec<DocEdge>,
    pub resolver: HashMap<String, String>,
}

impl GraphSnapshot {
    pub fn build_resolver(&mut self) {
        self.resolver.clear();
        for (rel_path, node) in &self.nodes {
            self.resolver.insert(rel_path.clone(), rel_path.clone());
            self.resolver
                .insert(rel_path.to_ascii_lowercase(), rel_path.clone());
            if let Some(ref sid) = node.stable_id {
                self.resolver.insert(sid.clone(), rel_path.clone());
                let norm_sid = normalize_node_key(sid);
                if !norm_sid.is_empty() {
                    self.resolver
                        .entry(norm_sid)
                        .or_insert_with(|| rel_path.clone());
                }
            }
            let norm_title = normalize_node_key(&node.title);
            if !norm_title.is_empty() {
                self.resolver
                    .entry(norm_title)
                    .or_insert_with(|| rel_path.clone());
            }
            for alias in &node.aliases {
                let norm_alias = normalize_node_key(alias);
                if !norm_alias.is_empty() {
                    self.resolver
                        .entry(norm_alias)
                        .or_insert_with(|| rel_path.clone());
                }
            }
        }
    }

    pub fn resolve_dst_path(&self, dst: &str) -> Option<String> {
        if let Some(rel) = self.resolver.get(dst) {
            return Some(rel.clone());
        }
        let norm = normalize_node_key(unwrap_node_target(dst));
        if !norm.is_empty() {
            if let Some(rel) = self.resolver.get(&norm) {
                return Some(rel.clone());
            }
        }
        None
    }
}

pub fn edge_kind_matches(edge_kind: &str, filter_kinds: &[String]) -> bool {
    if filter_kinds.is_empty() {
        return true;
    }
    let ek = edge_kind.trim().to_ascii_lowercase();
    filter_kinds.iter().any(|raw| {
        let f = raw.trim().to_ascii_lowercase();
        if f.is_empty() {
            false
        } else if let Some(prefix) = f.strip_suffix('*') {
            ek.starts_with(prefix)
        } else {
            ek == f
        }
    })
}

pub fn resolve_node_key(snapshot: &GraphSnapshot, raw_target: &str) -> String {
    let trimmed = raw_target.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Some(rel) = snapshot.resolve_dst_path(trimmed) {
        return rel;
    }
    let norm = normalize_node_key(unwrap_node_target(trimmed));
    if !norm.is_empty() {
        for edge in &snapshot.edges {
            if edge.dst_path.is_none()
                && (edge.dst.eq_ignore_ascii_case(trimmed)
                    || normalize_node_key(&edge.dst) == norm)
            {
                return edge.dst.clone();
            }
        }
    }
    unwrap_node_target(trimmed).to_string()
}

pub fn filter_edges_bfs(
    snapshot: &GraphSnapshot,
    target: &str,
    depth: u32,
    direction: GraphDirection,
    kinds: &[String],
) -> Vec<DocEdge> {
    let trimmed = target.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let max_depth = depth.clamp(1, 5);
    let mut frontier: Vec<String> = Vec::new();
    let mut seen_nodes: HashSet<String> = HashSet::new();

    if let Some(rel) = snapshot.resolve_dst_path(trimmed) {
        if seen_nodes.insert(rel.clone()) {
            frontier.push(rel.clone());
        }
        if let Some(node) = snapshot.nodes.get(&rel) {
            if let Some(ref sid) = node.stable_id {
                if seen_nodes.insert(sid.clone()) {
                    frontier.push(sid.clone());
                }
                let nid = normalize_node_key(sid);
                if !nid.is_empty() && seen_nodes.insert(nid.clone()) {
                    frontier.push(nid);
                }
            }
            let nt = normalize_node_key(&node.title);
            if !nt.is_empty() && seen_nodes.insert(nt.clone()) {
                frontier.push(nt);
            }
        }
    }
    if seen_nodes.insert(trimmed.to_string()) {
        frontier.push(trimmed.to_string());
    }
    let norm = normalize_node_key(unwrap_node_target(trimmed));
    if !norm.is_empty() && seen_nodes.insert(norm.clone()) {
        frontier.push(norm);
    }

    let mut seen_edges: HashSet<(String, u32, String, String)> = HashSet::new();
    let mut out = Vec::new();

    for _ in 0..max_depth {
        if frontier.is_empty() {
            break;
        }
        let frontier_set: HashSet<&str> = frontier.iter().map(String::as_str).collect();
        let mut next_frontier = Vec::new();
        for edge in &snapshot.edges {
            if !edge_kind_matches(&edge.kind, kinds) {
                continue;
            }
            let matches_src = frontier_set.contains(edge.src_path.as_str());
            let matches_dst = edge
                .dst_path
                .as_deref()
                .is_some_and(|dp| frontier_set.contains(dp))
                || (edge.dst_path.is_none() && frontier_set.contains(edge.dst.as_str()))
                || frontier_set.contains(edge.dst.as_str());

            let hits = match direction {
                GraphDirection::Out => matches_src,
                GraphDirection::In => matches_dst,
                GraphDirection::Both => matches_src || matches_dst,
            };
            if !hits {
                continue;
            }

            let key = (
                edge.src_path.clone(),
                edge.src_line,
                edge.kind.clone(),
                edge.dst.clone(),
            );
            if seen_edges.insert(key) {
                match direction {
                    GraphDirection::Out => {
                        let next_key = edge.dst_path.as_deref().unwrap_or(&edge.dst).to_string();
                        if seen_nodes.insert(next_key.clone()) {
                            next_frontier.push(next_key);
                        }
                    }
                    GraphDirection::In => {
                        if seen_nodes.insert(edge.src_path.clone()) {
                            next_frontier.push(edge.src_path.clone());
                        }
                    }
                    GraphDirection::Both => {
                        if seen_nodes.insert(edge.src_path.clone()) {
                            next_frontier.push(edge.src_path.clone());
                        }
                        let next_key = edge.dst_path.as_deref().unwrap_or(&edge.dst).to_string();
                        if seen_nodes.insert(next_key.clone()) {
                            next_frontier.push(next_key);
                        }
                    }
                }
                out.push(edge.clone());
            }
        }
        frontier = next_frontier;
    }

    sort_edges(&mut out);
    out
}

pub fn build_graph(snapshot: &GraphSnapshot, opts: &GraphQueryOptions) -> DocGraphResult {
    let limit = (if opts.limit == 0 {
        200
    } else {
        opts.limit.clamp(1, 5000)
    }) as usize;
    let filtered_docs: BTreeSet<String> = snapshot
        .nodes
        .iter()
        .filter(|(rel, node)| {
            prefix_matches(rel, opts.prefix.as_deref())
                && frontmatter_matches(&node.frontmatter, &opts.where_filters)
        })
        .map(|(rel, _)| rel.clone())
        .collect();

    let (selected_node_ids, edges) = if let Some(ref raw_target) = opts.target {
        let depth = if opts.depth == 0 { 1 } else { opts.depth };
        let seed_key = resolve_node_key(snapshot, raw_target);
        let raw_edges = filter_edges_bfs(snapshot, raw_target, depth, opts.direction, &opts.kinds);

        let has_doc_scope = opts.prefix.is_some() || !opts.where_filters.is_empty();
        let node_allowed = |id: &str| -> bool {
            if id == seed_key || !snapshot.nodes.contains_key(id) {
                true
            } else if has_doc_scope {
                filtered_docs.contains(id)
            } else {
                true
            }
        };

        let mut kept_edges: Vec<DocEdge> = raw_edges
            .into_iter()
            .filter(|e| {
                let dst_key = e.dst_path.as_deref().unwrap_or(&e.dst);
                node_allowed(&e.src_path) && node_allowed(dst_key)
            })
            .collect();
        sort_edges(&mut kept_edges);

        let mut node_set = BTreeSet::new();
        if !seed_key.is_empty() && (snapshot.nodes.contains_key(&seed_key) || !kept_edges.is_empty())
        {
            node_set.insert(seed_key);
        }
        for e in &kept_edges {
            if node_set.len() >= limit {
                break;
            }
            node_set.insert(e.src_path.clone());
            if node_set.len() >= limit {
                break;
            }
            node_set.insert(e.dst_path.as_deref().unwrap_or(&e.dst).to_string());
        }
        kept_edges.retain(|e| {
            let dst_key = e.dst_path.as_deref().unwrap_or(&e.dst);
            node_set.contains(&e.src_path) && node_set.contains(dst_key)
        });
        (node_set, kept_edges)
    } else {
        let mut base_docs: BTreeSet<String> = filtered_docs.iter().take(limit).cloned().collect();
        let mut kept_edges: Vec<DocEdge> = snapshot
            .edges
            .iter()
            .filter(|e| edge_kind_matches(&e.kind, &opts.kinds))
            .filter(|e| match opts.direction {
                GraphDirection::Out => base_docs.contains(&e.src_path),
                GraphDirection::In => e
                    .dst_path
                    .as_deref()
                    .is_some_and(|dp| base_docs.contains(dp)),
                GraphDirection::Both => {
                    base_docs.contains(&e.src_path)
                        || e.dst_path
                            .as_deref()
                            .is_some_and(|dp| base_docs.contains(dp))
                }
            })
            .cloned()
            .collect();
        sort_edges(&mut kept_edges);

        // Include external/unresolved endpoints referenced by edges up to cap, or trim edges outside node_set.
        let mut incident = Vec::new();
        for e in &kept_edges {
            incident.push(e.src_path.clone());
            incident.push(e.dst_path.as_deref().unwrap_or(&e.dst).to_string());
        }
        for id in incident {
            if base_docs.len() >= limit && !base_docs.contains(&id) {
                continue;
            }
            base_docs.insert(id);
        }
        kept_edges.retain(|e| {
            let dst_key = e.dst_path.as_deref().unwrap_or(&e.dst);
            base_docs.contains(&e.src_path) && base_docs.contains(dst_key)
        });
        (base_docs, kept_edges)
    };

    let (sub_in, sub_out) = compute_degrees(&edges);
    let nodes: Vec<GraphNode> = selected_node_ids
        .iter()
        .map(|id| hydrate_node(snapshot, id, &sub_in, &sub_out))
        .collect();

    let orphans = if opts.orphans {
        let matching_all_edges: Vec<DocEdge> = snapshot
            .edges
            .iter()
            .filter(|e| edge_kind_matches(&e.kind, &opts.kinds))
            .cloned()
            .collect();
        let (full_in, full_out) = compute_degrees(&matching_all_edges);
        let list = filtered_docs
            .iter()
            .filter(|rel| {
                full_in.get(*rel).copied().unwrap_or(0) == 0
                    && full_out.get(*rel).copied().unwrap_or(0) == 0
            })
            .take(limit)
            .map(|rel| hydrate_node(snapshot, rel, &full_in, &full_out))
            .collect();
        Some(list)
    } else {
        None
    };

    let dangling = if opts.dangling {
        let mut list: Vec<DocEdge> = snapshot
            .edges
            .iter()
            .filter(|e| filtered_docs.contains(&e.src_path) && e.dst_path.is_none())
            .filter(|e| {
                if opts.kinds.is_empty() {
                    e.kind.eq_ignore_ascii_case("wikilink")
                        || e.kind.to_ascii_lowercase().starts_with("fm:")
                } else {
                    edge_kind_matches(&e.kind, &opts.kinds)
                }
            })
            .cloned()
            .collect();
        sort_edges(&mut list);
        list.truncate(limit);
        Some(list)
    } else {
        None
    };

    let cycles = if opts.cycles {
        Some(find_cycles(
            snapshot,
            &filtered_docs,
            &opts.kinds,
            limit.min(200),
        ))
    } else {
        None
    };

    DocGraphResult {
        nodes,
        edges,
        orphans,
        dangling,
        cycles,
    }
}

pub fn find_shortest_path(
    snapshot: &GraphSnapshot,
    from: &str,
    to: &str,
    direction: GraphDirection,
    kinds: &[String],
    max_depth: u32,
) -> DocPathResult {
    let from_key = resolve_node_key(snapshot, from);
    let to_key = resolve_node_key(snapshot, to);
    let depth_limit = max_depth.clamp(1, 10) as usize;

    let (all_in, all_out) = compute_degrees(&snapshot.edges);
    let endpoint_exists = |k: &str| -> bool {
        !k.is_empty()
            && (snapshot.nodes.contains_key(k)
                || snapshot
                    .edges
                    .iter()
                    .any(|e| e.src_path == k || e.dst_path.as_deref() == Some(k) || e.dst == k))
    };

    if from_key.is_empty() || to_key.is_empty() || !endpoint_exists(&from_key) || !endpoint_exists(&to_key) {
        return DocPathResult {
            found: false,
            from: from_key,
            to: to_key,
            hops: 0,
            nodes: Vec::new(),
            edges: Vec::new(),
        };
    }

    if from_key == to_key {
        return DocPathResult {
            found: true,
            from: from_key.clone(),
            to: to_key,
            hops: 0,
            nodes: vec![hydrate_node(snapshot, &from_key, &all_in, &all_out)],
            edges: Vec::new(),
        };
    }

    let mut adj: BTreeMap<String, Vec<(String, DocEdge)>> = BTreeMap::new();
    let mut filtered_edges: Vec<DocEdge> = snapshot
        .edges
        .iter()
        .filter(|e| edge_kind_matches(&e.kind, kinds))
        .cloned()
        .collect();
    sort_edges(&mut filtered_edges);

    for edge in filtered_edges {
        let dst_key = edge.dst_path.as_deref().unwrap_or(&edge.dst).to_string();
        match direction {
            GraphDirection::Out => {
                adj.entry(edge.src_path.clone())
                    .or_default()
                    .push((dst_key, edge));
            }
            GraphDirection::In => {
                adj.entry(dst_key)
                    .or_default()
                    .push((edge.src_path.clone(), edge));
            }
            GraphDirection::Both => {
                adj.entry(edge.src_path.clone())
                    .or_default()
                    .push((dst_key.clone(), edge.clone()));
                adj.entry(dst_key)
                    .or_default()
                    .push((edge.src_path.clone(), edge));
            }
        }
    }

    let mut queue: VecDeque<(String, usize)> = VecDeque::new();
    let mut parent: HashMap<String, (String, DocEdge)> = HashMap::new();
    let mut visited: HashSet<String> = HashSet::new();
    visited.insert(from_key.clone());
    queue.push_back((from_key.clone(), 0));

    let mut found = false;
    while let Some((curr, dist)) = queue.pop_front() {
        if dist >= depth_limit {
            continue;
        }
        if let Some(neighbors) = adj.get(&curr) {
            for (next, edge) in neighbors {
                if !visited.insert(next.clone()) {
                    continue;
                }
                parent.insert(next.clone(), (curr.clone(), edge.clone()));
                if next == &to_key {
                    found = true;
                    break;
                }
                queue.push_back((next.clone(), dist + 1));
            }
        }
        if found {
            break;
        }
    }

    if !found {
        return DocPathResult {
            found: false,
            from: from_key,
            to: to_key,
            hops: 0,
            nodes: Vec::new(),
            edges: Vec::new(),
        };
    }

    let mut rev_nodes = vec![to_key.clone()];
    let mut rev_edges = Vec::new();
    let mut cursor = to_key.clone();
    while cursor != from_key {
        let Some((prev, edge)) = parent.get(&cursor) else {
            break;
        };
        rev_edges.push(edge.clone());
        rev_nodes.push(prev.clone());
        cursor = prev.clone();
    }
    rev_nodes.reverse();
    rev_edges.reverse();

    let nodes = rev_nodes
        .iter()
        .map(|id| hydrate_node(snapshot, id, &all_in, &all_out))
        .collect();

    DocPathResult {
        found: true,
        from: from_key,
        to: to_key,
        hops: rev_edges.len() as u32,
        nodes,
        edges: rev_edges,
    }
}

pub fn render_mermaid(graph: &DocGraphResult) -> String {
    let mut out = String::from("flowchart LR\n");
    let mut id_map: HashMap<&str, String> = HashMap::with_capacity(graph.nodes.len());
    let mut unresolved_ids: Vec<String> = Vec::new();

    for (idx, node) in graph.nodes.iter().enumerate() {
        let syn = format!("n{idx}");
        id_map.insert(node.id.as_str(), syn.clone());
        let label = if let Some(ref rel) = node.rel_path {
            if node.title.eq_ignore_ascii_case(rel) {
                sanitize_mermaid_label(rel)
            } else {
                sanitize_mermaid_label(&format!("{} ({rel})", node.title))
            }
        } else {
            sanitize_mermaid_label(&node.title)
        };
        if node.resolved {
            out.push_str(&format!("  {syn}[\"{label}\"]\n"));
        } else {
            out.push_str(&format!("  {syn}([\"{label}\"])\n"));
            unresolved_ids.push(syn);
        }
    }

    for edge in &graph.edges {
        let dst_key = edge.dst_path.as_deref().unwrap_or(&edge.dst);
        if let (Some(src), Some(dst)) = (id_map.get(edge.src_path.as_str()), id_map.get(dst_key)) {
            let kind = sanitize_edge_label(&edge.kind);
            out.push_str(&format!("  {src} -->|{kind}| {dst}\n"));
        }
    }

    if !unresolved_ids.is_empty() {
        out.push_str("  classDef unresolved stroke-dasharray: 5 5\n");
        out.push_str(&format!("  class {} unresolved\n", unresolved_ids.join(",")));
    }

    out
}

pub fn render_dot(graph: &DocGraphResult) -> String {
    let mut out = String::from("digraph blink {\n  rankdir=LR;\n");
    let mut id_map: HashMap<&str, String> = HashMap::with_capacity(graph.nodes.len());

    for (idx, node) in graph.nodes.iter().enumerate() {
        let syn = format!("n{idx}");
        id_map.insert(node.id.as_str(), syn.clone());
        let raw_label = if let Some(ref rel) = node.rel_path {
            if node.title.eq_ignore_ascii_case(rel) {
                rel.clone()
            } else {
                format!("{}\\n{}", sanitize_dot_label(&node.title), sanitize_dot_label(rel))
            }
        } else {
            sanitize_dot_label(&node.title)
        };
        let label = if node.rel_path.is_some() && !node.title.eq_ignore_ascii_case(node.rel_path.as_deref().unwrap_or("")) {
            raw_label
        } else {
            sanitize_dot_label(&raw_label)
        };
        if node.resolved {
            out.push_str(&format!("  {syn} [label=\"{label}\"];\n"));
        } else {
            out.push_str(&format!("  {syn} [label=\"{label}\", style=dashed];\n"));
        }
    }

    for edge in &graph.edges {
        let dst_key = edge.dst_path.as_deref().unwrap_or(&edge.dst);
        if let (Some(src), Some(dst)) = (id_map.get(edge.src_path.as_str()), id_map.get(dst_key)) {
            let kind = sanitize_dot_label(&edge.kind);
            out.push_str(&format!("  {src} -> {dst} [label=\"{kind}\"];\n"));
        }
    }

    out.push_str("}\n");
    out
}

fn sanitize_mermaid_label(raw: &str) -> String {
    raw.chars()
        .map(|c| match c {
            '"' => '\'',
            '\r' | '\n' | '\t' => ' ',
            '<' | '>' => ' ',
            _ => c,
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn sanitize_edge_label(raw: &str) -> String {
    raw.chars()
        .map(|c| match c {
            '|' | '\r' | '\n' | '\t' | '<' | '>' => ' ',
            _ => c,
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn sanitize_dot_label(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for c in raw.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\r' | '\n' | '\t' => out.push(' '),
            _ => out.push(c),
        }
    }
    out
}

fn sort_edges(edges: &mut [DocEdge]) {
    edges.sort_by(|a, b| {
        a.src_path
            .cmp(&b.src_path)
            .then_with(|| a.src_line.cmp(&b.src_line))
            .then_with(|| a.kind.cmp(&b.kind))
            .then_with(|| a.dst.cmp(&b.dst))
    });
}

fn compute_degrees(edges: &[DocEdge]) -> (HashMap<String, u32>, HashMap<String, u32>) {
    let mut in_deg: HashMap<String, u32> = HashMap::new();
    let mut out_deg: HashMap<String, u32> = HashMap::new();
    for e in edges {
        *out_deg.entry(e.src_path.clone()).or_insert(0) += 1;
        let dst_key = e.dst_path.as_deref().unwrap_or(&e.dst).to_string();
        *in_deg.entry(dst_key).or_insert(0) += 1;
    }
    (in_deg, out_deg)
}

fn hydrate_node(
    snapshot: &GraphSnapshot,
    id: &str,
    in_deg: &HashMap<String, u32>,
    out_deg: &HashMap<String, u32>,
) -> GraphNode {
    if let Some(raw) = snapshot.nodes.get(id) {
        GraphNode {
            id: raw.rel_path.clone(),
            rel_path: Some(raw.rel_path.clone()),
            stable_id: raw.stable_id.clone(),
            title: raw.title.clone(),
            kind: extract_fm_scalar_string(&raw.frontmatter, "kind"),
            status: extract_fm_scalar_string(&raw.frontmatter, "status"),
            resolved: true,
            in_degree: in_deg.get(id).copied().unwrap_or(0),
            out_degree: out_deg.get(id).copied().unwrap_or(0),
        }
    } else {
        GraphNode {
            id: id.to_string(),
            rel_path: None,
            stable_id: None,
            title: id.to_string(),
            kind: None,
            status: None,
            resolved: false,
            in_degree: in_deg.get(id).copied().unwrap_or(0),
            out_degree: out_deg.get(id).copied().unwrap_or(0),
        }
    }
}

fn extract_fm_scalar_string(fm: &Value, key: &str) -> Option<String> {
    let obj = fm.as_object()?;
    for (k, v) in obj {
        if k.eq_ignore_ascii_case(key) {
            return match v {
                Value::String(s) => Some(s.clone()),
                Value::Bool(b) => Some(b.to_string()),
                Value::Number(n) => Some(n.to_string()),
                _ => None,
            };
        }
    }
    None
}

fn prefix_matches(rel_path: &str, prefix: Option<&str>) -> bool {
    let Some(raw) = prefix.map(str::trim).filter(|p| !p.is_empty()) else {
        return true;
    };
    let norm = raw.replace('\\', "/");
    let had_trailing = norm.ends_with('/');
    let clean = norm.trim_matches('/');
    if clean.is_empty() {
        return true;
    }
    if had_trailing {
        rel_path.starts_with(&format!("{clean}/"))
    } else {
        rel_path == clean || rel_path.starts_with(&format!("{clean}/"))
    }
}

fn frontmatter_matches(fm: &Value, filters: &[(String, String)]) -> bool {
    if filters.is_empty() {
        return true;
    }
    let Some(obj) = fm.as_object() else {
        return false;
    };
    filters.iter().all(|(raw_k, raw_v)| {
        let key = raw_k.trim();
        let val = raw_v.trim();
        if key.is_empty() {
            return true;
        }
        obj.iter().any(|(ek, ev)| {
            ek.eq_ignore_ascii_case(key) && json_value_matches_scalar(ev, val)
        })
    })
}

fn json_value_matches_scalar(ev: &Value, expected: &str) -> bool {
    match ev {
        Value::String(s) => s == expected || s.eq_ignore_ascii_case(expected),
        Value::Bool(b) => b.to_string().eq_ignore_ascii_case(expected),
        Value::Number(n) => n.to_string() == expected,
        Value::Array(arr) => arr.iter().any(|item| json_value_matches_scalar(item, expected)),
        _ => false,
    }
}

fn find_cycles(
    snapshot: &GraphSnapshot,
    scope: &BTreeSet<String>,
    kinds: &[String],
    max_cycles: usize,
) -> Vec<Vec<String>> {
    if scope.is_empty() || max_cycles == 0 {
        return Vec::new();
    }
    let nodes: Vec<String> = scope.iter().cloned().collect();
    let idx_of: HashMap<&str, usize> = nodes
        .iter()
        .enumerate()
        .map(|(i, s)| (s.as_str(), i))
        .collect();
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); nodes.len()];
    let mut self_loops: BTreeSet<String> = BTreeSet::new();

    for e in &snapshot.edges {
        if !edge_kind_matches(&e.kind, kinds) {
            continue;
        }
        let Some(ref dp) = e.dst_path else {
            continue;
        };
        if let (Some(&u), Some(&v)) = (idx_of.get(e.src_path.as_str()), idx_of.get(dp.as_str())) {
            if u == v {
                self_loops.insert(nodes[u].clone());
            } else if !adj[u].contains(&v) {
                adj[u].push(v);
            }
        }
    }
    for list in &mut adj {
        list.sort_unstable();
    }

    let mut out_set: BTreeSet<Vec<String>> = BTreeSet::new();
    for s in self_loops {
        out_set.insert(vec![s]);
        if out_set.len() >= max_cycles {
            return out_set.into_iter().collect();
        }
    }

    let sccs = tarjan_sccs(&adj);
    for scc in sccs {
        if scc.len() < 2 {
            continue;
        }
        let scc_set: HashSet<usize> = scc.iter().copied().collect();
        let mut sorted_scc = scc;
        sorted_scc.sort_unstable();

        for &start in &sorted_scc {
            if out_set.len() >= max_cycles {
                break;
            }
            let mut path = vec![start];
            let mut on_path = HashSet::new();
            on_path.insert(start);
            dfs_elementary_cycles(
                start,
                start,
                &adj,
                &scc_set,
                &mut on_path,
                &mut path,
                &nodes,
                max_cycles,
                &mut out_set,
            );
        }
    }

    out_set.into_iter().collect()
}

#[allow(clippy::too_many_arguments)]
fn dfs_elementary_cycles(
    start: usize,
    curr: usize,
    adj: &[Vec<usize>],
    scc_set: &HashSet<usize>,
    on_path: &mut HashSet<usize>,
    path: &mut Vec<usize>,
    nodes: &[String],
    max_cycles: usize,
    out_set: &mut BTreeSet<Vec<String>>,
) {
    if out_set.len() >= max_cycles || path.len() > 20 {
        return;
    }
    for &next in &adj[curr] {
        if !scc_set.contains(&next) {
            continue;
        }
        if next == start && path.len() >= 2 {
            let cycle: Vec<String> = path.iter().map(|&i| nodes[i].clone()).collect();
            out_set.insert(canonicalize_cycle(cycle));
            if out_set.len() >= max_cycles {
                return;
            }
        } else if next > start && !on_path.contains(&next) && path.len() < 20 {
            on_path.insert(next);
            path.push(next);
            dfs_elementary_cycles(
                start,
                next,
                adj,
                scc_set,
                on_path,
                path,
                nodes,
                max_cycles,
                out_set,
            );
            path.pop();
            on_path.remove(&next);
        }
    }
}

fn canonicalize_cycle(cycle: Vec<String>) -> Vec<String> {
    if cycle.len() <= 1 {
        return cycle;
    }
    let min_pos = cycle
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| a.cmp(b))
        .map(|(idx, _)| idx)
        .unwrap_or(0);
    let mut rotated = Vec::with_capacity(cycle.len());
    rotated.extend_from_slice(&cycle[min_pos..]);
    rotated.extend_from_slice(&cycle[..min_pos]);
    rotated
}

fn tarjan_sccs(adj: &[Vec<usize>]) -> Vec<Vec<usize>> {
    struct State<'a> {
        adj: &'a [Vec<usize>],
        index: usize,
        indices: Vec<Option<usize>>,
        lowlink: Vec<usize>,
        on_stack: Vec<bool>,
        stack: Vec<usize>,
        sccs: Vec<Vec<usize>>,
    }

    fn strongconnect(v: usize, st: &mut State<'_>) {
        st.indices[v] = Some(st.index);
        st.lowlink[v] = st.index;
        st.index += 1;
        st.stack.push(v);
        st.on_stack[v] = true;

        for &w in &st.adj[v] {
            if st.indices[w].is_none() {
                strongconnect(w, st);
                st.lowlink[v] = st.lowlink[v].min(st.lowlink[w]);
            } else if st.on_stack[w] {
                st.lowlink[v] = st.lowlink[v].min(st.indices[w].unwrap());
            }
        }

        if st.indices[v] == Some(st.lowlink[v]) {
            let mut scc = Vec::new();
            while let Some(w) = st.stack.pop() {
                st.on_stack[w] = false;
                scc.push(w);
                if w == v {
                    break;
                }
            }
            st.sccs.push(scc);
        }
    }

    let n = adj.len();
    let mut st = State {
        adj,
        index: 0,
        indices: vec![None; n],
        lowlink: vec![0; n],
        on_stack: vec![false; n],
        stack: Vec::new(),
        sccs: Vec::new(),
    };
    for v in 0..n {
        if st.indices[v].is_none() {
            strongconnect(v, &mut st);
        }
    }
    st.sccs
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample_snapshot() -> GraphSnapshot {
        let mut s = GraphSnapshot::default();
        s.nodes.insert(
            "notes/a.md".into(),
            RawGraphNode {
                rel_path: "notes/a.md".into(),
                stable_id: Some("id/a".into()),
                title: "Doc \"A\" [v1]".into(),
                frontmatter: json!({ "kind": "plan", "status": "active" }),
                aliases: vec!["Alpha".into()],
            },
        );
        s.nodes.insert(
            "notes/b.md".into(),
            RawGraphNode {
                rel_path: "notes/b.md".into(),
                stable_id: Some("id/b".into()),
                title: "Doc B".into(),
                frontmatter: json!({ "kind": "learning", "status": "active" }),
                aliases: vec![],
            },
        );
        s.nodes.insert(
            "notes/c.md".into(),
            RawGraphNode {
                rel_path: "notes/c.md".into(),
                stable_id: Some("id/c".into()),
                title: "Doc C".into(),
                frontmatter: json!({ "kind": "learning", "status": "retired" }),
                aliases: vec![],
            },
        );
        s.nodes.insert(
            "notes/orphan.md".into(),
            RawGraphNode {
                rel_path: "notes/orphan.md".into(),
                stable_id: Some("id/orphan".into()),
                title: "Orphan".into(),
                frontmatter: json!({ "kind": "note", "status": "active" }),
                aliases: vec![],
            },
        );
        s.build_resolver();
        s.edges = vec![
            DocEdge {
                src_path: "notes/a.md".into(),
                src_line: 3,
                kind: "wikilink".into(),
                dst: "doc b".into(),
                dst_path: Some("notes/b.md".into()),
            },
            DocEdge {
                src_path: "notes/b.md".into(),
                src_line: 0,
                kind: "fm:supersedes".into(),
                dst: "id/c".into(),
                dst_path: Some("notes/c.md".into()),
            },
            DocEdge {
                src_path: "notes/c.md".into(),
                src_line: 0,
                kind: "fm:related".into(),
                dst: "id/a".into(),
                dst_path: Some("notes/a.md".into()),
            },
            DocEdge {
                src_path: "notes/a.md".into(),
                src_line: 5,
                kind: "wikilink".into(),
                dst: "missing <tag>|pipe".into(),
                dst_path: None,
            },
            DocEdge {
                src_path: "notes/a.md".into(),
                src_line: 6,
                kind: "tag".into(),
                dst: "rust".into(),
                dst_path: None,
            },
        ];
        s
    }

    #[test]
    fn graph_renders_escaped_mermaid_and_dot_and_detects_hygiene() {
        let snap = sample_snapshot();
        let res = build_graph(
            &snap,
            &GraphQueryOptions {
                orphans: true,
                dangling: true,
                cycles: true,
                ..Default::default()
            },
        );
        assert_eq!(res.orphans.as_ref().unwrap().len(), 1);
        assert_eq!(res.orphans.as_ref().unwrap()[0].rel_path.as_deref(), Some("notes/orphan.md"));

        // Default dangling ignores pure #tag edge (`rust`) and reports unresolved wikilink
        let dangling = res.dangling.as_ref().unwrap();
        assert_eq!(dangling.len(), 1);
        assert_eq!(dangling[0].dst, "missing <tag>|pipe");

        let cycles = res.cycles.as_ref().unwrap();
        assert_eq!(cycles, &vec![vec!["notes/a.md", "notes/b.md", "notes/c.md"]]);

        let mmd = render_mermaid(&res);
        assert!(mmd.contains("flowchart LR"));
        assert!(mmd.contains("Doc 'A' [v1] (notes/a.md)"));
        assert!(!mmd.contains("<tag>"));
        assert!(mmd.contains("classDef unresolved stroke-dasharray: 5 5"));

        let dot = render_dot(&res);
        assert!(dot.contains("digraph blink {"));
        assert!(dot.contains("style=dashed"));
    }

    #[test]
    fn shortest_path_respects_direction_and_edge_kinds() {
        let snap = sample_snapshot();

        // Directed path a -> c goes through b (2 hops)
        let dir_path = find_shortest_path(&snap, "id/a", "id/c", GraphDirection::Out, &[], 6);
        assert!(dir_path.found);
        assert_eq!(dir_path.hops, 2);
        assert_eq!(dir_path.nodes.len(), 3);

        // Reverse link c -> a (1 hop Out) works when allowing fm:* edges, blocked when restricting to wikilink
        let rev_direct = find_shortest_path(&snap, "id/c", "id/a", GraphDirection::Out, &[], 6);
        assert!(rev_direct.found);
        assert_eq!(rev_direct.hops, 1);

        let wikilink_only = find_shortest_path(
            &snap,
            "id/c",
            "id/a",
            GraphDirection::Out,
            &["wikilink".into()],
            6,
        );
        assert!(!wikilink_only.found);

        // Undirected path c <-> b is 1 hop via fm:supersedes
        let undir = find_shortest_path(
            &snap,
            "id/c",
            "id/b",
            GraphDirection::Both,
            &["fm:*".into()],
            6,
        );
        assert!(undir.found);
        assert_eq!(undir.hops, 1);
    }
}
