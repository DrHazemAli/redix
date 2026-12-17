# C modules

> **What you will learn:** how to load native C modules into Redix, how their commands run, and what they can do.

Redix can load native extensions as shared objects and expose their commands next to the built-in ones. Module code runs in one isolated crate; the rest of the server is compiled with `unsafe` code forbidden.

```mermaid
flowchart LR
    subgraph Redix process
        E[Engine and ACL] --> H[Module host]
        H -->|module API table| M[[your_module.so]]
        M -->|calls and key access| H
        H --> O[Transaction overlay]
    end
    C[Client] -->|module command| E
```

## Load and manage modules

```sh
redis-cli -p 6380 MODULE LOAD /opt/redix/modules/example.so arg1 arg2
redis-cli -p 6380 MODULE LOADEX /opt/redix/modules/example.so CONFIG max-items 100 ARGS arg1
redis-cli -p 6380 MODULE LIST
redis-cli -p 6380 MODULE UNLOAD example
```

- The module's load entry point runs with its arguments and registers the module's name and commands.
- The unload entry point runs before unload when the module provides one.
- A second module with the same name is rejected.
- `MODULE LIST` reports `name`, `ver`, `path`, and `args`.

## How module commands run

- Module commands pass the same ACL checks as built-in commands.
- Their writes go through the transaction overlay, so they are journaled, replicated, and recovered like any other write.
- A module can call other commands, read and write keys directly, build replies of every RESP type, and register its own data types that round-trip through RDB snapshots.

## What the module API covers

| Area | Available |
|---|---|
| Memory | Allocation, reallocation, pooled and automatic memory |
| Commands | Command and subcommand registration, ACL categories, arity errors |
| Strings | Creation from numbers, buffers, and formats; conversion; append; retain and free |
| Replies | Integers, strings, errors, null, booleans, doubles, big numbers, arrays, maps, sets, attributes, verbatim strings, buffered replies |
| Calls | Calling commands and reading every reply type |
| Context | Selected database, flags, client ID, server version, current user, cluster ID and size, random bytes, logging |
| Keys | Open, close, exists, type, length, delete, unlink, expiry, string access |
| Collections | List push, pop, get, set, insert, delete; sorted-set add, increment, score, remove; hash get and set |
| Custom types | Type registration, typed values on keys, RDB save and load primitives |

## Compatibility testing

A C module is compiled, loaded into Redix, and exercised end to end: load, `MODULE LIST`, command dispatch with arguments, command calls from inside the module, string set and get, hash set and get, list push and length, reply construction, and unload.

> [!WARNING]
> A module is native code running inside the server process. Load only modules you build or trust, and restrict `MODULE` to administrators with ACLs (`-@admin`).

---

Previous: [Scripting and Functions](10-scripting.md) · Next: [Architecture overview](../deep-dives/12-architecture.md) · [All guides](../README.md)
