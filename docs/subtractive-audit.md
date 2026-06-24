# Subtractive Design Audit (Node Blink → Rust)

| Surface | Intent | Verdict |
|---------|--------|---------|
| `blink <words>` | Capture or recall | **Keep** — primary |
| `blink ++ <text>` | Explicit capture | **Keep** |
| `blink` (TTY) | Interactive loop | **Keep** |
| `blink block` | Multiline capture | **Keep** |
| `blink meet` | Session capture | **Keep** |
| `blink recent` | Temporal recall | **Keep** |
| `blink get` | Precise retrieval | **Keep** — advanced help |
| `blink open` / `--open` | Open in editor | **Keep** |
| `blink flush` | Recovery | **Keep** — hidden |
| `blink doctor` | Diagnostics | **Keep** — hidden |
| `blink search` | Explicit search | **Remove** — merged into bare words |
| `blink query` | Hybrid search | **Hide** — advanced |
| `blink embed` | Embeddings | **Remove** — no AI/LLM integration |
| `blink reindex` | Rebuild index | **Hide** — `help advanced` |
| `blink bench` | Performance | **Hide** — `help advanced` |
| JsonIndex | Tags/backlinks | **Remove** — dead code |
| Copilot / semantic search | AI | **Remove** — BM25 only |
