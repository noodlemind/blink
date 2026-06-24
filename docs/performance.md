# Blink Performance

Interaction budgets (P95 targets):

| Interaction | Target |
|-------------|--------|
| Capture hot path | < 8ms |
| Capture cold start | < 20ms |
| Recall (BM25) | < 12ms |
| FTS query (warm) | < 1ms |

Run benchmarks:

```bash
cargo run --release -- bench
```

CI should fail if capture P95 exceeds 20ms on the integration fixture.
