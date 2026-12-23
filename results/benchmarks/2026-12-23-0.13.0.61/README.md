# 0.13.0.61 benchmarks, 2026-12-23

Build: master at 50a1342, `cargo build --release` with default features. The commits after it change only the
retry when a vector sidecar is loaded during a compaction, and tests. Protocol as in `../2026-11-13-0.12.3.60/`:
ingest once with the new build, copy the data directory, then score the same chains with the new build and with the
released 0.12.2.59 macOS binary, each from a freshly started daemon.

| Benchmark | Metric | 0.13.0.61 | 0.12.2.59, same chains | Difference |
|---|---|---|---|---|
| LoCoMo-10P | default R@10 | 76.7 (1516/1977) | 76.7 (1516) | result files identical |
| LoCoMo-10P | rerank R@10 | 76.9 (1521) | 76.9 (1521) | identical |
| LoCoMo-10P | default R@5 | 67.9 (1342) | 67.9 (1342) | identical |
| LoCoMo-10P | rerank R@5 | 68.6 (1357) | 68.6 (1357) | identical |
| LongMemEval | default R@5 | 69.6 (348/500) | 69.6 (348) | top-5 and scores identical, 500/500 |
| LongMemEval | rerank R@5 | 70.4 (352/500) | 70.4 (352) | top-5 and scores identical, 500/500 |

LongMemEval differs by one question from the 0.12.3.60 report (349 and 351): a fresh ingest moves a few questions
either way. Multi-hop recall with `mentisdb_probe` is not measured here.

Append latency (`latency.txt`): 3,000 sequential single-client `POST /v1/thoughts` per round, four rounds per
binary, interleaved, embeddings off. Median of the rounds, p50 / p95 / p99 in ms: new 0.148 / 1.016 / 1.203, old
0.149 / 0.938 / 1.089. The machine was still busy (load average about 40), so the tails are noise.

`ing_*` are the ingest runs, `new_*` and `v59_*` the two binaries scoring.
