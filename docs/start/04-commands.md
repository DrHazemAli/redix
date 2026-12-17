# Command reference notes

> **What you will learn:** which commands Redix serves, the commands only Redix has, and how requests move through a connection.

Redix serves the command families below with compatible behavior. Clients can discover it at runtime with `COMMAND COUNT`, `COMMAND INFO`, and `COMMAND LIST`.

## Command families

| Family | Commands |
|---|---|
| Connection and server | `PING` `ECHO` `QUIT` `RESET` `HELLO` `AUTH` `SELECT` `CLIENT` `INFO` `CONFIG` `COMMAND` `TIME` `DBSIZE` `FLUSHDB` `FLUSHALL` `SWAPDB` `SAVE` `BGSAVE` `LASTSAVE` `BGREWRITEAOF` `SHUTDOWN` |
| Keys and expiration | `DEL` `UNLINK` `EXISTS` `TOUCH` `TYPE` `RENAME` `RENAMENX` `COPY` `MOVE` `DUMP` `RESTORE` `EXPIRE` `PEXPIRE` `EXPIREAT` `PEXPIREAT` `TTL` `PTTL` `EXPIRETIME` `PEXPIRETIME` `PERSIST` `KEYS` `SCAN` `RANDOMKEY` `OBJECT` `MEMORY` `SORT` `SORT_RO` |
| Strings | `GET` `SET` `GETSET` `SETNX` `SETEX` `PSETEX` `GETDEL` `GETEX` `MGET` `MSET` `MSETNX` `INCR` `DECR` `INCRBY` `DECRBY` `INCRBYFLOAT` `APPEND` `STRLEN` `GETRANGE` `SUBSTR` `SETRANGE` |
| Bitmaps | `GETBIT` `SETBIT` `BITCOUNT` `BITPOS` `BITOP` `BITFIELD` `BITFIELD_RO` |
| Lists | `LPUSH` `RPUSH` `LPUSHX` `RPUSHX` `LPOP` `RPOP` `LLEN` `LRANGE` `LINDEX` `LSET` `LTRIM` `LREM` `LINSERT` `LPOS` `LMOVE` `RPOPLPUSH` `LMPOP` `BLPOP` `BRPOP` `BLMOVE` `BRPOPLPUSH` `BLMPOP` |
| Sets | `SADD` `SREM` `SMEMBERS` `SCARD` `SISMEMBER` `SMISMEMBER` `SRANDMEMBER` `SPOP` `SMOVE` `SUNION` `SINTER` `SDIFF` `SINTERCARD` `SUNIONSTORE` `SINTERSTORE` `SDIFFSTORE` `SSCAN` |
| Hashes | `HSET` `HMSET` `HSETNX` `HGET` `HMGET` `HDEL` `HEXISTS` `HLEN` `HKEYS` `HVALS` `HGETALL` `HSTRLEN` `HINCRBY` `HINCRBYFLOAT` `HRANDFIELD` `HSCAN` |
| Sorted sets | `ZADD` `ZREM` `ZSCORE` `ZMSCORE` `ZCARD` `ZCOUNT` `ZLEXCOUNT` `ZRANGE` `ZREVRANGE` `ZRANGEBYSCORE` `ZREVRANGEBYSCORE` `ZRANGEBYLEX` `ZREVRANGEBYLEX` `ZRANGESTORE` `ZRANK` `ZREVRANK` `ZINCRBY` `ZPOPMIN` `ZPOPMAX` `ZRANDMEMBER` `ZSCAN` `ZUNION` `ZINTER` `ZDIFF` `ZINTERCARD` `ZUNIONSTORE` `ZINTERSTORE` `ZDIFFSTORE` `ZREMRANGEBYRANK` `ZREMRANGEBYSCORE` `ZREMRANGEBYLEX` `BZPOPMIN` `BZPOPMAX` `BZMPOP` |
| HyperLogLog | `PFADD` `PFCOUNT` `PFMERGE` |
| Geospatial | `GEOADD` `GEOPOS` `GEOHASH` `GEODIST` `GEOSEARCH` `GEORADIUS` `GEORADIUSBYMEMBER` `GEORADIUS_RO` `GEORADIUSBYMEMBER_RO` |
| Streams | `XADD` `XLEN` `XRANGE` `XREVRANGE` `XREAD` `XDEL` `XTRIM` `XGROUP` `XREADGROUP` `XACK` `XPENDING` `XCLAIM` `XAUTOCLAIM` `XINFO` `XSETID` |
| Transactions | `MULTI` `EXEC` `DISCARD` `WATCH` `UNWATCH` |
| Pub/Sub | `PUBLISH` `SUBSCRIBE` `UNSUBSCRIBE` `PSUBSCRIBE` `PUNSUBSCRIBE` `PUBSUB CHANNELS\|NUMSUB\|NUMPAT\|SHARDCHANNELS\|SHARDNUMSUB` |
| Scripting | `EVAL` `EVALSHA` `SCRIPT LOAD\|EXISTS\|FLUSH\|KILL` `FUNCTION LOAD\|DELETE\|FLUSH\|LIST\|STATS\|DUMP\|RESTORE` `FCALL` `FCALL_RO` |
| ACL | `ACL SETUSER\|DELUSER\|GETUSER\|LIST\|USERS\|WHOAMI\|CAT\|GENPASS\|LOAD\|SAVE\|DRYRUN\|LOG\|HELP` |
| Replication | `REPLICAOF` `SLAVEOF` `ROLE` `WAIT` `WAITAOF` `REPLCONF` |
| Cluster | `CLUSTER …` `READONLY` `READWRITE` `ASKING` `MIGRATE` |
| Modules | `MODULE LOAD\|LOADEX\|UNLOAD\|LIST\|HELP` |
| Sentinel mode | `SENTINEL …` |
| Redix extensions | `REDIX.CLOCK` `REDIX.LOCK` `TRUETIME` |

## Redix extensions

### `REDIX.CLOCK`

Reads and controls the bounded-uncertainty clock. `TRUETIME` is an alias.

```text
REDIX.CLOCK NOW
REDIX.CLOCK STATUS
REDIX.CLOCK SYNC <earliest_ns> <latest_ns>
REDIX.CLOCK STATE <state> [<earliest_ns> <latest_ns>]
REDIX.CLOCK RESET
REDIX.CLOCK COMMIT
REDIX.CLOCK COMMITWAIT <commit_ts_ms> [TIMEOUT <ms>]
REDIX.CLOCK HELP
```

`REDIX.CLOCK NOW` returns a map with `mode`, `earliest_ns`, `latest_ns`, `earliest_ms`, `latest_ms`, `state`, `sync_age_ms`, `epoch`, and `usable`. Use `redis-cli -3` to see it as a RESP3 map.

### `REDIX.LOCK`

Fencing leases whose expiry follows the bounded clock.

```text
REDIX.LOCK ACQUIRE <resource> <ttl_ms>
REDIX.LOCK RENEW   <resource> <token> <ttl_ms>
REDIX.LOCK RELEASE <resource> <token>
REDIX.LOCK INSPECT <resource>
REDIX.LOCK HELP
```

Full semantics, replies, and error codes are in [Bounded-uncertainty clock](../deep-dives/13-bounded-time.md).

## How a request is served

```mermaid
sequenceDiagram
    participant C as Client
    participant T as Connection thread
    participant A as ACL
    participant S as Shard (RwLock)
    participant P as Journal / AOF
    participant R as Replicas
    C->>T: RESP array (pipelined)
    T->>A: check user, command, keys
    alt read-only command
        T->>S: shared read lock
        S-->>T: reply
    else write
        T->>S: exclusive lock
        S-->>T: effects
        T->>P: append and sync
        T->>R: publish effects
    end
    T-->>C: reply, in request order
```

## Protocol behavior

- RESP2 by default. `HELLO 3` switches the connection to RESP3.
- Keys and values are binary-safe. Inline commands split on spaces; use RESP arrays for binary data.
- Pipelined requests run in order, and replies come back in the same order.
- `MULTI` validates each queued command when it is queued, and ACLs are checked again at `EXEC`.
- In cluster mode, multi-key commands must hash to one slot or the client receives `CROSSSLOT`.

## Error replies you will see

| Error | Meaning |
|---|---|
| `NOAUTH Authentication required.` | Send `AUTH` or `HELLO 3 AUTH user pass` first. |
| `NOPERM …` | The user's ACL rules do not allow this command, key, or channel. |
| `READONLY You can't write against a read only replica.` | Writes go to the primary. |
| `MOVED <slot> <host:port>` / `ASK …` | Cluster routing. Cluster-aware clients follow it automatically. |
| `CROSSSLOT …` | Keys in one command map to different cluster slots. Use a hash tag such as `{user:42}`. |
| `CLOCK_UNTRUSTED …` | Bounded clock mode and the clock is not trusted right now. Safe to retry after the next sync. |
| `CLOCK_TIMEOUT …` | Commit-wait did not finish within its budget. |

## Compatibility testing

A differential harness sends the same mixed command sequence to Redix and Redis 7.4.7 and compares 114 responses one by one. Separate suites cover RDB and AOF cross-loading, replication in both directions, Cluster and Sentinel interoperability, ACL file and rule compatibility, module loading, and bounded-clock behavior. See [Benchmarks](../deep-dives/14-benchmarks.md).

---

Previous: [Capabilities](03-capabilities.md) · Next: [Deployment guide](../operate/05-deployment.md) · [All guides](../README.md)
