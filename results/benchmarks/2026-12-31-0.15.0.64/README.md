# 0.15.0.64 benchmarks, 2026-12-31

Builds: `new` is master at dc7e9f6 (the commits after it change only the version and documents), `old` the tag
0.14.0.63, both `cargo build --release` with default features on the same Mac. Ingest once with the new build, copy the
data directory, then score the same chains with both builds, each from a freshly started daemon.

| Benchmark | Metric | 0.15.0.64 | 0.14.0.63, same chains | Difference |
|---|---|---|---|---|
| LoCoMo-10P | default R@10 | 76.3 (1508/1977) | 76.3 (1508) | result files identical |
| LoCoMo-10P | rerank R@10 | 76.6 (1514) | 76.6 (1514) | identical |
| LoCoMo-10P | default R@5 | 68.3 (1351) | 68.3 (1351) | identical |
| LoCoMo-10P | rerank R@5 | 69.3 (1370) | 69.3 (1370) | identical |
| LongMemEval | default R@5 | 69.8 (349/500) | 69.8 (349) | result files identical |
| LongMemEval | rerank R@5 | 70.2 (351/500) | 70.2 (351) | identical |

Search did not change. What is stored did: a fresh LoCoMo ingest differs from earlier releases.

| LoCoMo ingested by | default R@10 | default R@5 |
|---|---|---|
| 0.15.0.64 | 76.3 (1508) | 68.3 (1351) |
| 0.14.0.63 | 76.7 (1516) | 67.9 (1342), as measured for 0.13.0.61 |
| 0.15.0.64, sending the chain key as `agent_name` | 76.7 (1516) | 67.9 (1342) |

The benchmark appends without an `agent_name`. Before 0.15.0 that named every agent after the chain; now a new agent is
called by its id, here the speaker, and the name is part of what search reads. The last row restores the old names and
the old scores, so the names explain the whole difference.

Latency was not measured: the machine was busy (load average above 50).

`ing_*` are the ingest runs with their first score, `new_*` and `old_*` the two builds scoring.
