# ACL v2 and TLS

> **What you will learn:** how to give each application only the access it needs, how to audit denials, and how to encrypt and authenticate connections.

```mermaid
flowchart LR
    C[Client] -->|TLS, optional client cert| L[Listener]
    L --> A{AUTH / HELLO}
    A -->|user + password| U[ACL user]
    U --> P{Command, key, channel allowed?}
    P -->|yes| X[Execute]
    P -->|no| D[NOPERM + ACL LOG entry]
```

## ACL v2

### A least-privilege setup

```conf
# users.acl
user default off
user api      on >api-secret      ~app:* &app:*   -@all +@read +@write -@dangerous
user reporter on >reporter-secret %R~app:*        -@all +@read
user ops      on >ops-secret      ~* &*           +@all
```

| User | Can do | Cannot do |
|---|---|---|
| `default` | Nothing; disabled. | Connect without a user name. |
| `api` | Read and write keys under `app:`; publish and subscribe on `app:` channels. | Touch other keys or run admin and dangerous commands. |
| `reporter` | Read keys under `app:`. | Write anything. |
| `ops` | Everything. | |

```sh
rr-node --port 6380 --aclfile /etc/redix/users.acl
redis-cli -p 6380 --user api --pass api-secret GET app:config
```

### Rule syntax

| Rule | Meaning |
|---|---|
| `on` / `off` | Enable or disable the user. |
| `>password` | Add a password; stored as a SHA-256 hash. |
| `#<sha256>` | Add an already-hashed password. |
| `nopass` | Accept any password. |
| `+@all` / `-@all` | Allow or deny every command. |
| `+@category` / `-@category` | Categories such as `@read`, `@write`, `@admin`, `@fast`, `@dangerous`, `@string`, `@list`. `ACL CAT` lists them. |
| `+cmd` / `-cmd` / `+cmd\|sub` | One command, or one subcommand. |
| `~pattern` | Read and write keys matching the pattern. |
| `%R~pattern` / `%W~pattern` / `%RW~pattern` | Read-only, write-only, or read-write key patterns. |
| `&pattern` | Pub/Sub channels. |
| `resetkeys` / `resetchannels` / `reset` | Clear key patterns, channel patterns, or everything. |
| `( … )` | A selector: a second, independent set of command, key, and channel rules. |

Selectors let one user hold two different permission sets:

```sh
ACL SETUSER worker on >w-secret \
  -@all +get ~jobs:* \
  '(+set ~results:*)'
```

`worker` can `GET` jobs and `SET` results, but cannot `SET` a job or `GET` a result.

### Test before you deploy

```sh
ACL DRYRUN worker GET jobs:1        # +OK
ACL DRYRUN worker SET jobs:1 x      # explains which rule denies it
```

### Audit

```sh
ACL LOG 10
ACL LOG RESET
ACL WHOAMI
ACL GETUSER api
```

Each `ACL LOG` entry carries `count`, `reason`, `context`, `object`, `username`, `age-seconds`, `client-info`, `entry-id`, `timestamp-created`, and `timestamp-last-updated`. Redix logs failed authentication, denied commands, denied keys and channels, and denials found when `EXEC` re-checks a queued transaction (`context=multi`).

### Managing the ACL file

```sh
ACL SETUSER analyst on >a-secret %R~app:* -@all +@read
ACL SAVE        # atomic rewrite of the configured file
ACL LOAD        # reload from disk, replacing all users
CONFIG SET aclfile /etc/redix/users.acl
```

`ACL SAVE` writes a canonical file, compatible with Redis 7.4.7, through a temporary file and an atomic rename. The service user needs write access to the file's directory.

`requirepass` is a shortcut that sets the `default` user's password. Prefer named users in production.

## TLS

### Enable it

```sh
rr-node --port 6380 \
  --tls-port 6381 \
  --tls-cert-file /etc/redix/tls/server.crt \
  --tls-key-file  /etc/redix/tls/server.key \
  --tls-ca-cert-file /etc/redix/tls/ca.crt \
  --tls-auth-clients yes
```

| Option | Required | Meaning |
|---|---|---|
| `--tls-port` | yes | Port for the TLS listener. |
| `--tls-cert-file` | yes | PEM certificate chain. |
| `--tls-key-file` | yes | PEM private key. |
| `--tls-ca-cert-file` | for client certs | CA bundle that signs client certificates. |
| `--tls-auth-clients yes` | no | Reject clients without a valid certificate. |

The TLS listener shares everything with the plain listener: users, ACLs, commands, cluster routing, and Pub/Sub. Certificate generation and rotation are covered in the [Deployment guide](05-deployment.md#7-tls-in-production).

### Connect

```sh
redis-cli --tls -p 6381 --cacert ca.crt --cert client.crt --key client.key \
  --user api --pass api-secret PING
```

```python
import redis

r = redis.Redis(
    host="redix.internal", port=6381, ssl=True,
    ssl_ca_certs="ca.crt", ssl_certfile="client.crt", ssl_keyfile="client.key",
    username="api", password="api-secret",
)
```

## Hardening checklist

1. Bind to loopback or a private interface. Never a public address.
2. Disable `default` and give each application its own user with only the commands and keys it needs.
3. Use TLS with client certificates for any traffic that leaves the host.
4. Keep ACL, journal, RDB, AOF, `nodes.conf`, and Sentinel files in directories only the service account can read.
5. Run as an unprivileged user. The Docker image already runs as UID 10001.
6. Review `ACL LOG` regularly and alert on authentication failures.
7. In bounded clock mode, alert when `REDIX.CLOCK STATUS` leaves `synchronized`.
8. Load only modules you trust. A module is native code inside the server process.

---

Previous: [Cluster and Sentinel](08-cluster-sentinel.md) · Next: [Scripting and Functions](../extend/10-scripting.md) · [All guides](../README.md)
