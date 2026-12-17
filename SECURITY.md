# Security Policy

## Supported versions

| Version | Supported |
|---|---|
| 1.0.x | Yes |

## Reporting a vulnerability

Report security issues privately through GitHub's Security tab by opening a private security advisory for this repository. Include:

- A description of the issue and the affected component.
- Steps to reproduce, including commands, configuration, and payloads.
- The impact you observed and any suggested mitigation.
- The Redix version or commit and the environment used.

Avoid posting sensitive details in public issues until the report has been reviewed and a remediation plan is available.

## Deployment hardening

- Configure `requirepass` or an `aclfile` before exposing a server to a network. Define least-privilege users with key, command, and channel restrictions.
- Enable TLS with `--tls-port`, `--tls-cert-file`, `--tls-key-file`, and a trusted CA bundle. Set `--tls-auth-clients yes` when client certificate verification is required.
- Bind to loopback or a private interface unless external access is intended.
- Use ACL selectors and key patterns to scope application credentials, and review `ACL LOG` entries during incident response.
- Keep `dir`, journal, RDB, AOF, ACL, cluster, and Sentinel configuration files in permission-restricted directories owned by the server user.
- Use the bounded clock mode with an explicit trusted interval when timestamps drive commit ordering, leases, or external consistency.
- Monitor `INFO` and `REDIX.CLOCK STATUS` for clock state, sync age, interval bounds, and commit-wait behavior.
