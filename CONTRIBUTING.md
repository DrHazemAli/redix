# Contributing to Redix

Thank you for contributing to Redix. The project is a locked Rust workspace that implements a Redis-compatible server, persistence formats, replication, Cluster, Sentinel, ACL v2, scripting, C modules, and bounded-uncertainty time.

## Development setup

Requirements:

- Rust toolchain with edition 2024 support.
- C compiler and archiver for the Lua and module shim build steps.
- Python 3 for the test tools.
- Redis 7.4.7 on `PATH` or at a known location when running cross-implementation checks.

Build and test locally:

```sh
cargo build --locked
sh tools/verify.sh
```

## Design rules

- Keep source files at or below 800 lines; split cohesive modules instead of growing large files.
- Keep tests in `crates/*/tests/` rather than inline in source files.
- Keep the kernel free of external dependencies and avoid adding Cargo dependencies unless the boundary policy and lockfile are updated deliberately.
- Unsafe code is confined to the C module crate.
- Preserve Redis-compatible wire behavior, reply shapes, error prefixes, persistence formats, and command semantics.
- Keep clock-sensitive behavior explicit: one sampled clock view per transaction, conservative expiry, fail-closed error states, and strict commit-wait visibility.
- Use English in source comments, documentation, commit messages, and public prose.

## Test checklist

Before proposing a change, run:

```sh
sh tools/verify.sh
```

When changing compatibility behavior, also run the Redis 7.4.7 checks:

```sh
RR_REFERENCE=/usr/local/bin/redis-server RR_BIN=target/release/rr-node python3 tools/live.py
RR_REFERENCE=/usr/local/bin/redis-server RR_BIN=target/release/rr-node python3 tools/recovery.py
```

When changing timing, persistence, replication, Cluster, Sentinel, ACL, scripting, or module behavior, add focused integration coverage in the owning crate's `tests/` directory.

## Pull requests

- Describe the user-visible behavior and the tests you ran.
- Keep changes focused and include tests for new behavior.
- Update public documentation when commands, configuration keys, or operational behavior change.
- Confirm formatting, Clippy with warnings denied, workspace tests, boundary checks, and live checks pass.

## Reporting security issues

Follow [SECURITY.md](SECURITY.md) for private vulnerability reporting.
