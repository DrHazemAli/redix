# Cluster and Sentinel

> **What you will learn:** how to build a cluster from Redix nodes, how failover works on the cluster bus, and how to run Sentinel for primary/replica setups.

Both are wire-compatible with existing clients and tooling. Redis and Redix nodes can join the same cluster, and a Redix Sentinel can watch Redis primaries.

## Cluster

### Topology

```mermaid
flowchart TB
    subgraph Clients
        app[Cluster-aware client]
    end
    subgraph Cluster bus [Cluster bus: port + 10000]
        A[(7000<br/>slots 0-5460)]
        B[(7001<br/>slots 5461-10922)]
        C[(7002<br/>slots 10923-16383)]
        A <--> B <--> C <--> A
    end
    A --> A2[(7003 replica)]
    B --> B2[(7004 replica)]
    C --> C2[(7005 replica)]
    app -->|key → CRC16 mod 16384| A & B & C
```

Each key maps to one of 16384 slots: `CRC16(key) mod 16384`. If the key contains `{…}`, only the text inside the braces is hashed, so `{user:42}:cart` and `{user:42}:profile` share a slot and can be used in one command.

### Build a three-master cluster

```sh
for port in 7000 7001 7002 7003 7004 7005; do
  mkdir -p node-$port
  rr-node --port $port --dir ./node-$port --cluster-enabled yes \
          --cluster-node-timeout 5000 &
done
```

```sh
# 1. Introduce the nodes
for port in 7001 7002 7003 7004 7005; do
  redis-cli -p 7000 CLUSTER MEET 127.0.0.1 $port
done

# 2. Split the slots across three masters
redis-cli -p 7000 CLUSTER ADDSLOTSRANGE 0 5460
redis-cli -p 7001 CLUSTER ADDSLOTSRANGE 5461 10922
redis-cli -p 7002 CLUSTER ADDSLOTSRANGE 10923 16383

# 3. Attach one replica to each master
redis-cli -p 7003 CLUSTER REPLICATE $(redis-cli -p 7000 CLUSTER MYID)
redis-cli -p 7004 CLUSTER REPLICATE $(redis-cli -p 7001 CLUSTER MYID)
redis-cli -p 7005 CLUSTER REPLICATE $(redis-cli -p 7002 CLUSTER MYID)

# 4. Check
redis-cli -p 7000 CLUSTER INFO | grep cluster_state
redis-cli -c -p 7000 SET '{user:42}:name' Ada
```

Each node keeps its view in `nodes.conf` inside `--dir`, rewritten atomically. A restarted node rejoins with the same identity.

### Routing

| Reply | When | Client action |
|---|---|---|
| `MOVED <slot> <host:port>` | The slot lives on another node. | Update the slot map and retry there. |
| `ASK <slot> <host:port>` | The slot is migrating and this key already moved. | Send `ASKING`, then the command, to that node once. |
| `CROSSSLOT` | Keys in one command hash to different slots. | Use hash tags. |
| `CLUSTERDOWN` | Slots are uncovered and `cluster-require-full-coverage` is `yes`. | Wait for failover or fix coverage. |

- `READONLY` lets a client read from replicas. `READWRITE` turns it off.
- Only database 0 exists in cluster mode. `SELECT 0` succeeds; other databases return an error.

### Moving slots

```sh
SRC=$(redis-cli -p 7000 CLUSTER MYID)
DST=$(redis-cli -p 7001 CLUSTER MYID)

redis-cli -p 7001 CLUSTER SETSLOT 100 IMPORTING $SRC
redis-cli -p 7000 CLUSTER SETSLOT 100 MIGRATING $DST
for key in $(redis-cli -p 7000 CLUSTER GETKEYSINSLOT 100 1000); do
  redis-cli -p 7000 MIGRATE 127.0.0.1 7001 "$key" 0 5000
done
redis-cli -p 7000 CLUSTER SETSLOT 100 NODE $DST
redis-cli -p 7001 CLUSTER SETSLOT 100 NODE $DST
```

`MIGRATE` sends keys as `RESTORE-ASKING` payloads.

### Failure detection and failover

```mermaid
sequenceDiagram
    participant M as Master 7000
    participant O as Other masters
    participant R as Replica 7003
    M--xO: no PONG for cluster-node-timeout
    O->>O: mark PFAIL, gossip reports
    O->>O: majority agrees: FAIL
    O-->>R: FAIL broadcast
    R->>O: failover auth request (epoch + 1)
    O-->>R: vote
    R->>R: majority of votes: promote
    R-->>O: UPDATE: slots 0-5460 now mine
    Note over M: when 7000 returns, it sees a higher epoch<br/>and rejoins as a replica of 7003
```

- Bus messages include `PING`, `PONG`, `MEET`, `FAIL`, `PUBLISH`, `PUBLISHSHARD`, `UPDATE`, and failover auth messages.
- Manual failover: `CLUSTER FAILOVER` on a replica, with `FORCE` or `TAKEOVER` when the master is unreachable.
- `cluster-replica-no-failover yes` keeps a replica out of elections.

### Cluster commands

```text
CLUSTER INFO | NODES | SHARDS | SLOTS | MYID | MYSHARDID | LINKS
CLUSTER MEET <ip> <port> | FORGET <id> | REPLICATE <id> | RESET [SOFT|HARD]
CLUSTER ADDSLOTS | ADDSLOTSRANGE | DELSLOTS | DELSLOTSRANGE | FLUSHSLOTS
CLUSTER SETSLOT <slot> IMPORTING|MIGRATING|STABLE|NODE
CLUSTER KEYSLOT | COUNTKEYSINSLOT | GETKEYSINSLOT
CLUSTER SET-CONFIG-EPOCH | BUMPEPOCH | SAVECONFIG
CLUSTER FAILOVER [FORCE|TAKEOVER] | REPLICAS | COUNT-FAILURE-REPORTS | HELP
```

## Sentinel

Sentinel watches a primary and its replicas and promotes a replica when the primary fails. In Sentinel mode the process runs no data engine.

```sh
rr-node --sentinel /etc/redix/sentinel.conf
```

### Configuration

```conf
port 26379
bind 0.0.0.0
sentinel monitor orders 10.0.1.10 6380 2
sentinel down-after-milliseconds orders 5000
sentinel failover-timeout orders 60000
sentinel parallel-syncs orders 1
sentinel auth-user orders sentinel
sentinel auth-pass orders change-me
sentinel notification-script orders /usr/local/bin/notify.sh
sentinel client-reconfig-script orders /usr/local/bin/reconfig.sh
```

- Use IP addresses in `sentinel monitor`.
- The quorum (`2` above) is how many Sentinels must agree the primary is down. Run at least three Sentinels on separate hosts.
- Sentinel rewrites this file atomically with its ID, epochs, known replicas, and known Sentinels. Keep it writable.

### How a failover runs

```mermaid
stateDiagram-v2
    [*] --> Healthy
    Healthy --> SDOWN: no valid reply for down-after-milliseconds
    SDOWN --> Healthy: replies again
    SDOWN --> ODOWN: quorum of Sentinels agree
    ODOWN --> Election: request votes (IS-MASTER-DOWN-BY-ADDR)
    Election --> Promote: won majority for this epoch
    Election --> ODOWN: lost, wait and retry
    Promote --> Reconfigure: REPLICAOF NO ONE on best replica
    Reconfigure --> Healthy: other replicas follow, +switch-master
```

The best replica is chosen by priority, then replication offset, then run ID. After promotion, Sentinel points the remaining replicas at the new primary, demotes the old one when it comes back, publishes events on Pub/Sub, and runs your scripts.

### Clients

Clients ask any Sentinel where the primary is:

```sh
redis-cli -p 26379 SENTINEL GET-MASTER-ADDR-BY-NAME orders
```

```python
from redis.sentinel import Sentinel

sentinel = Sentinel([("10.0.2.1", 26379), ("10.0.2.2", 26379), ("10.0.2.3", 26379)])
primary = sentinel.master_for("orders", password="app-secret")
primary.set("order:1", "created")
```

### Sentinel commands

```text
SENTINEL MASTERS | MASTER <name> | REPLICAS <name> | SLAVES <name> | SENTINELS <name>
SENTINEL GET-MASTER-ADDR-BY-NAME <name> | CKQUORUM <name> | FAILOVER <name>
SENTINEL MONITOR <name> <ip> <port> <quorum> | REMOVE <name> | SET <name> <option> <value> ...
SENTINEL RESET <pattern> | FLUSHCONFIG | CONFIG GET|SET ...
SENTINEL IS-MASTER-DOWN-BY-ADDR <ip> <port> <epoch> <runid> | MYID | SIMULATE-FAILURE <mode> | HELP
```

Sentinel connections also accept `PING`, `AUTH`, `HELLO`, `CLIENT`, `SUBSCRIBE`, `PSUBSCRIBE`, `UNSUBSCRIBE`, `PUNSUBSCRIBE`, `PUBLISH`, `INFO`, `CONFIG`, and `QUIT`.

## Tested with Redis 7.4.7

- Three-master Redix clusters with replicas: formation, routing, failure detection, promotion, writes on the promoted node, and the old primary rejoining as a replica.
- Mixed Redis and Redix clusters routing keys in both directions and converging on slot updates.
- One and several Sentinels failing over Redix and Redis primary/replica pairs.

---

Previous: [Replication](07-replication.md) · Next: [ACL v2 and TLS](09-security.md) · [All guides](../README.md)
