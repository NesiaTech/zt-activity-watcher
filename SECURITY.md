# Security policy

## Supported versions

Only the latest release receives security fixes. Before 1.0, that means the latest `0.x` version.

## Reporting a vulnerability

Please do not open a public issue for security problems. Report them privately in one of these ways:

- GitHub private vulnerability reporting: the "Report a vulnerability" button in the Security tab of this repository.
- Email: hola@nesia.tech, with "zt-activity-watcher security" in the subject.

Include the version or commit, your platform, the steps to reproduce and the impact you expect. Never include real ZeroTier tokens, network IDs or node data in a report; use made-up values.

We will acknowledge the report, keep you informed while we work on a fix and credit you in the release notes if you wish.

## Security model

zt-activity-watcher is meant to run on your own machine and be used from your own browser. Keep these points in mind when assessing a report:

- The app has no authentication. By default it listens only on `127.0.0.1` and only accepts requests whose `Host` header is a loopback name or one of `ZTAW_ALLOWED_HOSTS`. Exposing it beyond loopback is the operator's decision and should be done behind something that authenticates.
- It is read-only towards ZeroTier by design: the clients only send `GET` to a closed list of paths of the ZeroTier Central API and of the local zerotier-one service. Any way to make the app change something in ZeroTier is a vulnerability.
- Tokens are read from the environment (or the local `authtoken.secret` file) and must never appear in logs, error messages, pages or the database. Any leak is a vulnerability.
- The only data the app writes is its own SQLite database (history and groups).
