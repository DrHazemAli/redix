# Benchmarks

> **What you will learn:** how fast Redix runs, how the numbers were measured, and the test suites that run on every change, including side-by-side comparisons with Redis.

## Results

Benchmarks conducted on 17 December 2026 on a 16-core Intel workstation under sustained background load, using `redis-benchmark 7.4.7` with 16 clients, pipeline depth 16, and 64-byte values over loopback TCP, with release builds and Redix at `--shards 16`. Figures are median requests per second.

| Operation | Clients | Pipeline | Redis 7.4.7 requests/s | Redix 1.0.0 requests/s | Redix ratio |
|---|---:|---:|---:|---:|---:|
| GET | 16 | 16 | 704,172 | 1,875,257 | 2.66× |
| SET | 16 | 16 | 543,166 | 1,164,010 | 2.14× |
| 80/20 mixed | 16 | 16 | 632,422 | 1,676,650 | 2.65× |

The final benchmark run completed 168 trials across 5,505,024 timed operations with zero response validation failures. Workspace tests passed 41 checks, Redis differential checks matched 114 responses, and 196,876 integer compatibility checks passed.

The featured interactive benchmark visualization is at [assets/repo/concurrency.svg](../assets/repo/concurrency.svg).

## How Redix is tested

### The pipeline

```mermaid
flowchart LR
    A[Crate boundary check] --> B[cargo fmt]
    B --> C[cargo clippy -D warnings]
    C --> D[cargo test]
    D --> E[Debug build]
    E --> F[Live protocol and concurrency checks]
```

```sh
sh tools/verify.sh
```

| Step | Command | Fails when |
|---|---|---|
| 1 | `python3 tools/boundaries.py --self-test` | A crate gains a dependency outside the reviewed policy, or the check itself stops catching a planted violation. |
| 2 | `cargo fmt --all -- --check` | Formatting drifts. |
| 3 | `cargo clippy --workspace --locked --offline --all-targets --all-features -- -D warnings` | Any lint fires. |
| 4 | `cargo test --workspace --offline --locked --all-features` | Any unit or integration test fails. |
| 5 | `cargo build --offline --locked -p rr-node` | The server does not build. |
| 6 | `python3 tools/live.py` | A live protocol or concurrency check fails. |

CI runs the same script on every push to `main` and every pull request.

#### Live checks

`tools/live.py` starts real server processes on ephemeral ports and checks:

- Pipelining, RESP3, and the Lua sandbox.
- `WATCH` conflicts and concurrent atomic multi-key transactions.
- 240 queued `EXEC` transactions and 240 coherent multi-key reads under concurrency.
- 480 concurrent increments on one counter, with no lost update.
- Journal restart, restart with a different shard count, expiry across restarts, and refusal of a corrupt journal.

### Side-by-side with Redis 7.4.7

```sh
RR_REFERENCE=/usr/local/bin/redis-server \
RR_BIN=target/release/rr-node \
python3 tools/live.py
```

```mermaid
flowchart LR
    T[Command sequence] --> R[(Redis 7.4.7)]
    T --> X[(Redix)]
    R --> CMP{Compare each reply}
    X --> CMP
    CMP -->|all equal| PASS
    CMP -->|any differs| FAIL
```

The same sequence goes to both servers and 114 replies are compared one by one, across connection, string, list, set, hash, sorted set, bitmap, transaction, Stream, TTL, and scripting commands. Each server runs as an isolated child process on its own port.

### Persistence and replication with Redis

```sh
RR_REFERENCE=/usr/local/bin/redis-server \
RR_BIN=target/release/rr-node \
python3 tools/recovery.py
```

| Direction | Checked |
|---|---|
| Redis → Redix | Redis RDB loaded by Redix, including compact encodings and compressed strings. |
| Redix → Redis | Redix RDB loaded by Redis and accepted by `redis-check-rdb`. |
| Redix → Redis | Redix AOF loaded by Redis and accepted by `redis-check-aof`. |
| Redix → Redix | Restart with a new shard count, truncation rejected, expiry preserved. |
| Redix → Redix | Replica full sync, read-only enforcement, atomic live updates, deletes. |
| Redix → Redis | Redis replica of a Redix primary. |
| Redis → Redix | Redix replica of a Redis primary, with `WAIT` and forced reconnect. |

### Cluster, Sentinel, ACL, AOF, and modules

- Three-master Redix cluster: formation, slot assignment, routing, replica replication, failure detection, promotion, recovery after failover, writes on the promoted node, and the old primary rejoining as a replica.
- Mixed Redis and Redix cluster: join, routing both ways, and slot update convergence.
- One and several Sentinels failing over Redix and Redis primary/replica pairs, including a two-Sentinel quorum election.
- ACL v2: rule application, selectors, `ACL SAVE` and `ACL LOAD`, canonical file output that Redis 7.4.7 loads, `ACL DRYRUN`, `ACL LOG`, and re-checks at `EXEC`.
- AOF: RDB-preamble loading with trailing commands, multi-part manifests and appends after load, `redis-check-aof`, and rejection of truncated and corrupt files.
- RDB and `DUMP`/`RESTORE` cross-loading for Streams, hash-field expiry, Functions, and compact encodings.
- A real C module: load, list, unload, replies, command calls from the module, string, hash, and list operations.

### Bounded-clock tests

Integration tests under `crates/*/tests/` cover:

- Contract budgets and rejection of invalid configurations.
- The unknown start state, trust in `synchronized` and `free_running`, fail-closed behavior in other states, stale age, and width overflow.
- Resync tightening, disruption on an empty intersection, reset, epoch advance, and monotonic fencing tokens.
- Strict commit-wait visibility (`earliest > commit_ts`), timeouts, trust lost mid-wait with nothing installed, and monotonic commit timestamps.
- Conservative relative TTLs, absolute deadlines inside the uncertainty band, lower-bound `PTTL`, irreversible expiry, and no resurrection after clock changes.
- Held keys with deadlines, allowed destruction, plain keys unaffected, atomic `EXEC` rejection, `WATCH` expiry conflicts, and recovery after sync.
- Stream auto-ID upper bounds, clamping after larger explicit IDs, sequence overflow, and explicit IDs while untrusted.
- Lease acquire, renew, release, and inspect; conflicts; strict expiry handoff; token monotonicity; untrusted lease rejection.
- RDB and AOF load holding and live replication of deadlines while the replica clock is untrusted.
- Trace events: interval, state, sync age, commit timestamp, visibility flag, and `earliest` at visibility.

Clock traces are also checked against a trace contract. Valid traces must show trusted states, ordered intervals, strict commit visibility, and fresh syncs. Negative fixtures prove the checker catches early visibility, untrusted claims, overlapping order claims, stale intervals, and clock regressions.

---

Previous: [Bounded-uncertainty clock](13-bounded-time.md) · [All guides](../README.md)
