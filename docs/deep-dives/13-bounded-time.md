# Bounded-uncertainty clock

> **What you will learn:** why a single clock reading is not enough for expiry, ordering, and locks; how Redix represents time as an interval; and the exact guarantees each command gives in bounded mode.

## Why a point in time is not enough

A server's wall clock can be wrong, and the server cannot tell. NTP steps it, a VM pauses, a scheduler stalls. A conventional server decides expiry and Stream IDs from one reading of that clock, so a jump forward can expire a session early and a jump backward can resurrect it.

Google's Spanner answered this with TrueTime: instead of a timestamp, the clock returns an interval guaranteed to contain true time, and the system waits out the uncertainty before it makes a decision that depends on order. Redix brings the same model to an in-memory data server.

```text
                     uncertainty
             |<------------------------>|
 ------------[==========================]------------> time
          earliest        true time        latest
                      (somewhere in here)
```

| Decision | Legacy mode | Bounded mode |
|---|---|---|
| Is the key expired? | `now > deadline` | Only when `earliest > deadline`. Never early. |
| When does `EX 60` expire? | `now + 60 s` | `latest + 60 s`. Never shorter than asked. |
| Stream auto ID | `now` in ms | `latest` in ms, clamped to stay monotonic |
| When is a write visible? | Immediately | With commit-wait, after `earliest > commit_ts` |
| Clock unknown or stale | Carries on | Fails closed with `CLOCK_UNTRUSTED` |

## Turn it on

```sh
rr-node --port 6380 \
  --redix-clock-mode bounded \
  --redix-commit-wait yes \
  --redix-clock-base-error-us 10000 \
  --redix-clock-max-clock-error-us 20000 \
  --redix-clock-interval-width-us 40000 \
  --redix-clock-drift-ppm 0 \
  --redix-commit-wait-max-ms 100
```

`--truetime yes` is a shortcut for `--redix-clock-mode bounded`. All keys and defaults are in the [Configuration reference](../start/02-configuration.md#bounded-uncertainty-clock).

### The contract

At startup Redix checks that the budgets you declared can hold together, and refuses to start otherwise:

```text
trusted_states    ⊆ {synchronized, free_running}
base_error_us + drift_ppm × max_sync_age_ms / 1000  ≤  max_clock_error_us
interval_width_us                                   ≥  2 × max_clock_error_us
commit_wait_max_ms × 1000                           ≥  interval_width_us
leap_handling     ∈ {slew, smear, tai, reject}
source            = manual (bounds come from REDIX.CLOCK SYNC)
```

Read the second line as: *the error you start with, plus what the oscillator can drift before the next sync, must fit inside the error you promised*. The fourth line ensures a commit-wait can always outlast the widest interval you allow.

Clock settings cannot be changed with `CONFIG SET`. `CONFIG GET` and `INFO` show the active values.

## Feeding the clock

Redix does not read time hardware. A feed process gives it an interval in Unix nanoseconds:

```sh
REDIX.CLOCK SYNC <earliest_ns> <latest_ns>
```

```sh
REDIX.CLOCK SYNC 1797476471133807634 1797476471135807640
REDIX.CLOCK NOW
REDIX.CLOCK STATUS
```

On each later sync, Redix intersects the interval it has been carrying forward (widened by drift) with the new one:

```text
carried forward:   [==============]
new sync:                [===============]
intersection:            [========]         -> tighter bounds, state synchronized

carried forward:   [======]
new sync:                       [=======]
intersection:      (empty)                  -> sources disagree, state disrupted
```

- A non-empty intersection tightens the bounds. `earliest` never moves backward.
- An empty intersection, or a width over budget, moves the clock to `disrupted`. Recover with `REDIX.CLOCK RESET` and a fresh `SYNC`.
- `RESET` bumps the clock epoch, invalidates every lease, and clears the anchor, while keeping all time-dependent decisions already made.

A production feed built on chrony is in the [Deployment guide](../operate/05-deployment.md#8-feeding-the-bounded-clock).

## States

```mermaid
stateDiagram-v2
    [*] --> unknown
    unknown --> synchronized: SYNC
    synchronized --> free_running: holdover between syncs
    free_running --> synchronized: SYNC
    synchronized --> unsynchronized: age or width over budget
    free_running --> unsynchronized: age or width over budget
    unsynchronized --> synchronized: SYNC
    synchronized --> disrupted: empty intersection
    free_running --> disrupted: empty intersection
    disrupted --> synchronized: RESET, then SYNC
```

| State | Trusted | Meaning |
|---|:---:|---|
| `synchronized` | ✅ | A fresh interval within budget. |
| `free_running` | ✅ | Holding over between syncs; age and width still within budget. |
| `unsynchronized` | ❌ | Too old, no anchor, or over the error budget. |
| `unknown` | ❌ | No interval yet. Every bounded node starts here. |
| `disrupted` | ❌ | Sources disagreed or a fault was injected. Needs `RESET` and `SYNC`. |

In any untrusted state, operations that need time return a retryable error and change nothing:

```text
CLOCK_UNTRUSTED clock state is <state>; synchronize before time-ordered claims
```

## Expiry and TTLs

```text
deadline set by EX 10 at time t:   deadline = latest(t) + 10 s

 earliest            latest
    [==================]                      key visible
                 [==================]         key visible  (latest > deadline, but earliest is not)
                              [==================]   key definitely expired
                              ^ earliest > deadline
--------------------------|----------------------------> time
                       deadline
```

- Relative expiry (`SET EX|PX`, `SETEX`, `PSETEX`, `EXPIRE`, `PEXPIRE`, `GETEX EX|PX`, relative `RESTORE`) needs a trusted clock and stores `deadline = latest + ttl`. A non-positive TTL deletes the key.
- Absolute expiry (`EXPIREAT`, `PEXPIREAT`, `SET EXAT|PXAT`, `RESTORE ABSTTL`) needs a trusted clock to set a deadline, and stores the given time unchanged.
- A key is hidden only when trusted `earliest > deadline`. While `earliest <= deadline` it stays visible, even if `latest` has passed the deadline.
- `PTTL` reports `max(0, deadline - latest)`, a lower bound. `TTL` reports the same in seconds. `EXPIRETIME` and `PEXPIRETIME` return the stored deadline.
- While the clock is untrusted, keys with deadlines or hash-field TTLs are held: commands touching them return `CLOCK_UNTRUSTED`. Keys without deadlines keep serving. `DEL`, `UNLINK`, `FLUSHDB`, and `FLUSHALL` still work.
- Definite expiry is final. A key removed once `earliest > deadline` never comes back, whatever the clock does next.
- `WATCH` treats definite expiry as a change. Under an untrusted clock, a transaction watching a key with a deadline fails at `EXEC` and applies nothing.

## Streams

- `XADD key *` needs a trusted clock and takes the millisecond from `latest`.
- The millisecond is clamped to `max(last_id.ms, latest_ms)`. Within the same millisecond the sequence number increments; overflow returns an error.
- Explicit IDs and `<ms>-*` keep working while the clock is untrusted, with normal ordering rules.
- Auto IDs are stored and replicated as concrete IDs. Replicas and recovery never generate them again.

## Commit-wait

With `redix-commit-wait yes`, every transaction that changes data waits out the clock uncertainty before anyone can see it.

```mermaid
sequenceDiagram
    participant C as Client
    participant E as Engine
    participant K as Clock
    participant J as Journal + replicas
    participant R as Other readers
    C->>E: SET balance 100
    E->>E: compute effects (shard locks held)
    E->>K: commit_ts = latest (monotonic)
    loop until earliest > commit_ts
        E->>K: read interval
    end
    E->>J: persist and replicate
    E->>E: install into shards, release locks
    E-->>C: OK
    R->>E: GET balance (now sees 100)
```

1. Compute the effects in the overlay.
2. Take `commit_ts` from `latest`, raised if needed so commit timestamps only increase.
3. Wait until trusted `earliest > commit_ts`, for at most `redix-commit-wait-max-ms`.
4. Then persist, replicate, install, and reply.

Readers that need the same shards wait behind the gate, so no client and no replica sees the write before its timestamp is definitely in the past. If trust is lost during the wait, the transaction returns `CLOCK_UNTRUSTED` and nothing is installed. If the budget runs out, it returns `CLOCK_TIMEOUT`.

This is the rule Spanner uses for external consistency: if write A is acknowledged before write B begins, A's commit timestamp is lower than B's, as long as every node's bounds are honest.

## Commands

### `REDIX.CLOCK`

`TRUETIME` is an alias.

| Form | Result |
|---|---|
| `REDIX.CLOCK` or `REDIX.CLOCK NOW` | Map: `mode`, `earliest_ns`, `latest_ns`, `earliest_ms`, `latest_ms`, `state`, `sync_age_ms`, `epoch`, `usable`. |
| `REDIX.CLOCK STATUS` | Everything in `NOW` plus source, width, epsilon, budgets, drift, trusted states, leap policy, commit-wait policy, pending commits, and last commit timestamp. |
| `REDIX.CLOCK SYNC <earliest_ns> <latest_ns>` | Apply an interval, intersect with the carried-forward bounds, enter `synchronized`. |
| `REDIX.CLOCK STATE <state> [<earliest_ns> <latest_ns>]` | Force a state, for operations or fault injection. Optional bounds are synced first. |
| `REDIX.CLOCK RESET` | New epoch, leases cleared, anchor cleared. A fresh `SYNC` is required. |
| `REDIX.CLOCK COMMIT` | Take a monotonic commit timestamp from `latest`, wait until `earliest > commit_ts`, return the timestamp in ms. |
| `REDIX.CLOCK COMMITWAIT <commit_ts_ms> [TIMEOUT <ms>]` | Wait until `earliest > commit_ts`. Returns `OK`, or `CLOCK_TIMEOUT`. |
| `REDIX.CLOCK HELP` | Command list. |

`COMMIT` and `COMMITWAIT` let an application apply commit-wait to its own work, for example to order writes across several Redix nodes.

### `REDIX.LOCK`

Leases with fencing tokens. The deadline follows the bounded clock, so a lease cannot be granted twice because a clock jumped.

| Form | Result |
|---|---|
| `REDIX.LOCK ACQUIRE <resource> <ttl_ms>` | Grants the lease if no lease is active. Returns `token`, `deadline_ms`, `ttl_ms`, `state`. The deadline is `latest + ttl`. |
| `REDIX.LOCK RENEW <resource> <token> <ttl_ms>` | Extends an unexpired lease held by `token` to `latest + ttl`. |
| `REDIX.LOCK RELEASE <resource> <token>` | Releases the lease if `token` matches. |
| `REDIX.LOCK INSPECT <resource>` | `held`, `token`, `deadline_ms`, `ttl_ms`, `state`, and `valid` when the clock is trusted. |
| `REDIX.LOCK HELP` | Command list. |

```mermaid
sequenceDiagram
    participant A as Worker A
    participant L as REDIX.LOCK
    participant B as Worker B
    participant S as Storage
    A->>L: ACQUIRE job:7 5000
    L-->>A: token 41
    Note over A: A pauses (GC, VM freeze)
    B->>L: ACQUIRE job:7 5000
    L-->>B: denied while earliest <= deadline
    Note over L: earliest passes A's deadline
    B->>L: ACQUIRE job:7 5000
    L-->>B: token 42
    B->>S: write with token 42
    A->>S: write with token 41
    S-->>A: rejected: 41 < 42
```

A new grant is refused while `earliest <= old_deadline`, and allowed only once trusted `earliest > old_deadline`. Every grant increments the token, so storage that remembers the highest token it has seen can reject a paused former holder. `RESET` invalidates all leases.

## Persistence and replication

- RDB stores absolute deadlines and concrete Stream IDs. AOF writes deadlines as `PEXPIREAT` and auto IDs as concrete `XADD` IDs.
- After a restart in bounded mode, keys with deadlines are loaded and held until the first trusted sync.
- An RDB snapshot taken while the clock is untrusted keeps keys with deadlines instead of filtering them with a clock it does not trust.
- Replicas apply replicated deadlines and IDs without needing their own clock to be trusted, and hold reads of those keys until it is.
- A primary with commit-wait publishes to replicas only after the gate.
- `MIGRATE` uses the source's trusted `earliest` and is refused while the source clock is untrusted.

## Trace output

Set `redix-clock-trace-file <path>` to append one JSON object per line for syncs, state changes, commit-waits, and rejections:

```json
{"event_id":"commit:2","state":"synchronized","interval":[1797476957237015092,1797476957238015092],"sync_age_ms":2,"commit_ts":1797476957236000000,"visible_after":true,"earliest_at_visibility":1797476957237015092}
```

| Field | Meaning |
|---|---|
| `event_id` | Event kind and sequence number. |
| `state` | Clock state at the event. |
| `interval` | `[earliest, latest]` in ns. |
| `sync_age_ms` | Time since the last sync. |
| `commit_ts` | Commit timestamp, for commit events. |
| `visible_after` | Whether the write became visible. |
| `earliest_at_visibility` | `earliest` when it did. Always `> commit_ts`. |

The trace is an audit log of every time-ordered claim the server made, and it can be checked offline.

## Test coverage

Integration tests in `crates/kernel/tests`, `crates/engine/tests`, and `crates/node/tests` cover:

- Contract validation, budget checks, trusted states, drift growth, stale sync age, and width overflow.
- Unknown start state, fail-closed behavior, resync tightening, disruption, reset, epoch bumps, and monotonic fencing tokens.
- Strict commit-wait visibility, timeouts, loss of trust during a wait with nothing installed, and monotonic commit timestamps.
- Conservative relative TTLs, absolute deadline boundaries, lower-bound `PTTL`, and irreversible expiry.
- Held values, allowed destruction, atomic `EXEC` rejection, `WATCH` expiry conflicts, and recovery after sync.
- Upper-bound Stream auto IDs, clamping after larger explicit IDs, sequence overflow, and explicit IDs while untrusted.
- Lease acquire, conflict, renew, release, strict expiry handoff, token monotonicity, and untrusted lease rejection.
- RDB and AOF reload holding, live replication of deadlines to an untrusted replica, and trace event structure.

---

Previous: [Architecture overview](12-architecture.md) · Next: [Benchmarks](14-benchmarks.md) · [All guides](../README.md)
