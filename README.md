# zt-activity-watcher

A small web app that lists the nodes of a ZeroTier network with their "last seen" time, keeps a history and draws them in groups you define by hand. It is a single Rust binary (Axum, Askama and HTMX) with its own SQLite database, meant to run on your own machine and be used from your browser.

It is developed and used on macOS, and it has also been tried against a real network, with Central and the local zerotier-one, on Linux (openSUSE Tumbleweed on x86_64) and on Windows (Windows 11 on x64); on Linux the automated tests pass on x86_64 and arm64. It needs no system libraries (TLS uses rustls and SQLite is bundled). HTMX 2.0.4 is vendored and served by the binary itself (no CDN), together with one small script of its own (`assets/app.js`, with no `eval`): it keeps the focus and the table's scroll position, pauses the refresh while you use the table, scrolls the graph to a node focused from the keyboard and shows the results of changes and request errors.

> ZeroTier is a trademark of ZeroTier, Inc. This project is not affiliated with, endorsed by or sponsored by ZeroTier, Inc.

## What it shows

- `/`: a table with name, node ID, assigned IPs, authorization status, agent version, "last seen" and "seen by this node". It refreshes itself every 30 seconds, except while a control of the table has focus or a group change is waiting to be saved, and a link pauses it (`?refresh=off`). Every row has a group selector that saves the choice on its own after a short pause.
- `/graph`: a server-generated SVG with one bubble per group and its nodes inside, plus the forms to create, rename, recolor, reorder and delete groups (up to 50). Each node's color and shape depend on its "last seen" time relative to the threshold (circle, diamond, triangle, dashed circle), and the elapsed time is written out. Hovering or focusing a node shows a card with its status, when the controller and the local node saw it, its IPs, version and group. On touch screens, tapping a node opens its detail page.
- Edges in `/graph`: if the local zerotier-one answers and its node is a member of the network, an edge goes from the local node to every peer it has talked to, according to `GET /peer`: a solid line for an active direct path and a dashed line otherwise (relay or no contact). The server routes each edge around the other nodes, labels and titles. The routing has a fixed work budget per page, so in networks of more than about 50 nodes the last edges are drawn as plain arcs. These are only the local node's connections, not a mesh between all nodes: neither Central nor the local API provides the relations between other pairs. `?edges=0` hides them, and there is a link to toggle them.
- `/nodes/{id}`: the latest observations of a node and the share of queries in which it was within the threshold, over 24 hours and 7 days.
- `/license`: the license texts (MIT, Apache-2.0 and HTMX's), embedded in the binary. Every page footer links to it.
- The results of group changes and request errors are announced in a status region, so they also reach screen readers.
- The state of each poller is shown above the table, in the graph view and on each node's page, and turns red when a poller failed or stopped, so out-of-date data is never shown without a warning. A poller whose last attempt is more than three intervals old is shown as stalled, even if its last result was good. With `ZTAW_LOCAL_ENABLED=false`, the local column and the edges are shown as disabled.
- Every view accepts `?max=2h` (also `30m`, `1d`, `90s`) for the "last seen" threshold. If it is missing or invalid, `ZTAW_SEEN_THRESHOLD` is used.

"Last seen" comes from `lastSeenTime`, the last time a ZeroTier controller saw the node. It does not mean the node is connected right now. The percentage in the detail page is over the queries this app has made, not over connected time. A time more than 5 minutes in the future (a wrong clock) is treated as unknown.

## Language

The interface is available in English and Spanish. Each request uses `?lang=en` or `?lang=es` (which also stores a `lang` cookie), then the cookie, then the browser's `Accept-Language` header and, if there is none, `ZTAW_LANG`. If `ZTAW_LANG` is not set, the system language (`LC_ALL`, `LC_MESSAGES` or `LANG`) is used and, if it is not recognised, English. Windows does not set those variables, so there the system language is not detected: the browser's language is used and, for requests without one, `ZTAW_LANG` or English. Node and group names are data and are not translated. Logs, startup errors, URL paths and parameters are in English.

## Running

You need Rust 1.89 or newer and a C compiler (SQLite and the TLS library are built from source).

You also need an API token of a ZeroTier Central service account: the app uses the Central API v2. According to [ZeroTier's documentation](https://docs.zerotier.com/tokens/), service accounts and that API are available on the Essential plan or above; check ZeroTier's current plans before you start.

```sh
export ZTAW_CENTRAL_TOKEN=...   # do not write it to files or to your shell history
export ZTAW_NETWORK_ID=...
cargo run --release
# http://127.0.0.1:8080
```

Ctrl-C stops the app in an orderly way, closing the database, within a few seconds, and so do SIGTERM on Linux and macOS and, on Windows, Ctrl-Break, closing the console window and, when Windows sends them to the app, logging off and shutting down. Windows only waits a few seconds for the app after those last three; if it cuts the shutdown short, the database recovers on the next start. If a poller or the web server stops on its own, the process exits with an error, so a service manager can restart it (for example `Restart=on-failure` with systemd).

To use the app from another machine without opening it to the network, keep it on loopback and use an SSH tunnel with the same port on both ends: `ssh -N -L 8080:127.0.0.1:8080 host`, then open <http://127.0.0.1:8080>. The app checks the `Host` header (see Security), so with a different local port, such as `-L 9000:127.0.0.1:8080`, it answers 400 unless that value is listed in `ZTAW_ALLOWED_HOSTS` (`127.0.0.1:9000,localhost:9000`).

To check the real shape of the API responses without sharing any data, `cargo run --example shape -- [central|local|all]` (with the same variables as the app, plus `ZTAW_ORG_ID` for the list of networks) only sends GET to the allowed paths and prints keys, types and formats, never IDs, IPs, names, dates or secrets (only booleans and the values of `status`, `role`, `kind`, `os` and `arch` are shown). To see the pages with synthetic data, without network or credentials: `cargo run --example demo_html -- /path/to/output [en|es]`.

## Configuration

Everything is configured through environment variables, checked at startup.

| Variable | Required | Default | Description |
| --- | --- | --- | --- |
| `ZTAW_CENTRAL_TOKEN` | yes | | Central API token (service account). |
| `ZTAW_ORG_ID` | no | | Organization ID. The app does not need it; the `shape` example uses it to describe the list of networks and skips that request without it. |
| `ZTAW_NETWORK_ID` | yes | | Network ID (16 hex characters). |
| `ZTAW_CENTRAL_URL` | no | `https://central.zerotier.com` | Base of the Central API: `https`, with no path, query or credentials. Plain `http` is only accepted for a loopback host (test servers). |
| `ZTAW_POLL_CENTRAL_INTERVAL` | no | `60s` | Query interval for Central. |
| `ZTAW_POLL_LOCAL_INTERVAL` | no | `30s` | Query interval for the local zerotier-one. |
| `ZTAW_SEEN_THRESHOLD` | no | `2h` | Default "last seen" threshold. |
| `ZTAW_RETENTION_DAYS` | no | `90` | Days of history kept, from 1 to 3650. |
| `ZTAW_BIND` | no | `127.0.0.1:8080` | Listen address (see Security). |
| `ZTAW_ALLOWED_HOSTS` | no | | Extra accepted values of the `Host` header, comma separated (`host` or `host:port`). Needed behind a reverse proxy or when listening outside loopback. |
| `ZTAW_LANG` | no | system locale (not on Windows), or `en` | Default interface language (`en` or `es`). |
| `ZTAW_CREDIT` | no | `Made in the Atlantic by Nesia Tech` | Footer credit. Unset: the default, linking to <https://nesia.tech>. Empty: hidden. Any other text (up to 120 characters): plain text, no link. |
| `ZTAW_DATA_DIR` | no | the user's data directory (see Data) | Folder of the `zt-activity-watcher.sqlite` database. |
| `ZTAW_LOCAL_ENABLED` | no | `true` | `false` disables the queries to the local zerotier-one. |
| `ZTAW_LOCAL_URL` | no | `http://127.0.0.1:9993` | Local zerotier-one API. Only loopback hosts are accepted. |
| `ZTAW_LOCAL_AUTHTOKEN` | no | | zerotier-one token through an environment variable. |
| `ZTAW_LOCAL_AUTHTOKEN_FILE` | no | see below | Path to `authtoken.secret`; read on every query. It must be a regular file or a link to one (not a FIFO or a device). |

Durations: `90`, `90s`, `15m`, `2h`, `7d`.

### Local zerotier-one API (optional)

If neither `ZTAW_LOCAL_AUTHTOKEN` nor `ZTAW_LOCAL_AUTHTOKEN_FILE` is set, the app reads `authtoken.secret` from the system's default path, according to the [ZeroTier documentation](https://docs.zerotier.com/config/):

- Linux: `/var/lib/zerotier-one/authtoken.secret`
- macOS: `/Library/Application Support/ZeroTier/One/authtoken.secret`
- Windows: `C:\ProgramData\ZeroTier\One\authtoken.secret`

That file is usually readable only by its owner, which is root or the administrator, or on Linux the service user of some packages (for example `zerotier-one`), so the user who runs the app normally cannot read it (on Windows, only administrators and SYSTEM can; do not run the app as administrator to get around it): pass the token with `ZTAW_LOCAL_AUTHTOKEN` instead (see below) or set `ZTAW_LOCAL_ENABLED=false`. At startup the log says where the token is read from (the variable or the path of the file, never the token itself). If the app cannot read it, if the service does not answer or if it rejects the token, the status line says why, the "seen by this node" column shows `n/a` and everything else keeps working. The local data only covers the nodes the local zerotier-one has talked to since it started.

The local node does not need to be a member of the watched network. If it is not (for example, this machine is joined to a different network), the local query still works, but there are no edges (the graph says "the local node is not a member of this network") and the "seen by this node" column shows "no data", because the local zerotier-one has not talked to those nodes.

### Keeping the local token out of files (macOS)

The local token controls the whole local zerotier-one node, so it is better not to leave copies of it on disk. One option is to store it once in the macOS Keychain and let a small launcher script export it only for the app:

```sh
# Once: show the token, then type or paste it when `security` asks for the password.
sudo cat '/Library/Application Support/ZeroTier/One/authtoken.secret'
security add-generic-password -a "$USER" -s zerotier-local-authtoken -U -w

# In your launcher script, before running the app:
export ZTAW_LOCAL_AUTHTOKEN="$(security find-generic-password -s zerotier-local-authtoken -w)"
```

With `-w` at the end, `security` prompts for the value instead of taking it as an argument, where other processes could see it. If you paste it, clear the clipboard afterwards. Compared with the alternatives: reading the file with `sudo` on every start leaves no copy but asks for your password each time, and a copy under `~/.config` is convenient but the least safe (it stays on disk, readable by every process of your user and picked up by backups). In every case the token is in the environment of the running app, so other processes of the same user can read it while the app runs.

### Keeping the local token out of files (Linux)

Read the token with `sudo` in the same shell that starts the app, so it only lives in the environment of that shell and of the app:

```sh
export ZTAW_LOCAL_AUTHTOKEN="$(sudo cat /var/lib/zerotier-one/authtoken.secret)"
cargo run --release
```

`sudo` asks for your password on every start, and no copy of the token is left on disk. Close that shell (or `unset ZTAW_LOCAL_AUTHTOKEN`) when you are done. Avoid making `authtoken.secret` readable by your user (through its permissions or its group): every process of your user could then read the token and control the node.

### Passing the local token (Windows)

Run as a normal user, the app cannot read the token file and the status line of the local zerotier-one says so. One way to pass the token is through the clipboard. Before copying it, turn off the clipboard history and its sync across devices (Settings, System, Clipboard): they keep copies that emptying the clipboard does not remove, and other programs that record the clipboard could keep one too. Then copy the token from a PowerShell run as administrator, and close it:

```powershell
Get-Content -Raw 'C:\ProgramData\ZeroTier\One\authtoken.secret' | Set-Clipboard
exit
```

Then, in the normal PowerShell (not run as administrator) that starts the app, paste it when asked and empty the clipboard:

```powershell
$token = Read-Host -AsSecureString 'Local token'
$env:ZTAW_LOCAL_AUTHTOKEN = [System.Net.NetworkCredential]::new('', $token).Password
Remove-Variable token
cmd /c 'echo off| clip'
cargo run --release
```

`Read-Host -AsSecureString` does not show what you paste, and `$env:` sets the variable only in that PowerShell and the programs it starts. The app writes the token nowhere, but this method cannot rule out copies kept by Windows or by other programs from the clipboard. Close that PowerShell when you are done. As on Linux, avoid changing the permissions of `authtoken.secret`.

An alternative that does not use the clipboard: if you use the ZeroTier tray app, it keeps a copy of the token for your user in `%LOCALAPPDATA%\ZeroTier\authtoken.secret`, and the app can read that copy without running as administrator:

```powershell
$env:ZTAW_LOCAL_AUTHTOKEN_FILE = "$env:LOCALAPPDATA\ZeroTier\authtoken.secret"
cargo run --release
```

That copy is made by ZeroTier, not by this app, and it has the same trade-off as a copy under `~/.config` (see the macOS section): it stays on disk, readable by every process of your user. It has not been checked whether ZeroTier updates it when the service's token changes; if the status line then says that the service rejected the local token, use the method above.

## Security

The ZeroTier Central token belongs to a service account and, for this kind of account, ZeroTier offers no role more limited than administrator. The token can therefore change the network, and the read-only protection is enforced by the app:

- Use a service account dedicated to this app, with a short expiry and periodic rotation.
- The Central client only accepts `GET /api/v2/network` (with `org-id`) and `GET /api/v2/network/{id}/member`, and the local client only `GET /status` and `GET /peer`. Any other method or path is rejected by the client itself before anything is sent (`tests/readonly.rs`). Redirects are disabled and responses are size-limited (32 MiB from Central, 4 MiB from the local service).
- Tokens are read once and live in an opaque type whose `Debug` and `Display` hide the value. The authentication headers are marked as sensitive and never logged, and errors never include URLs or response bodies.
- `ZTAW_LOCAL_URL` must point to this machine, so the local token never travels over the network. The local API is plain HTTP and cannot prove it is zerotier-one: while zerotier-one is stopped, any local process listening on its port would receive the token on the next query.

The web interface has no users and no authentication:

- By default it listens only on `127.0.0.1`. It answers only requests whose `Host` header is a loopback name with the listening port, the listening address or a value of `ZTAW_ALLOWED_HOSTS`, which stops DNS rebinding attacks from other websites.
- Changes (groups and assignments) are POST requests that must carry an `Origin` (or, failing that, a `Referer`) matching the request authority (the `Host` header or, for HTTP/2 requests without it, the URI authority); otherwise they get a 403.
- Requests that the browser marks as cross-site (`Sec-Fetch-Site: cross-site`) are rejected unless they are a top-level navigation, such as following a link to the app, so other websites cannot make your browser load the graph or post forms. Requests without these headers (older browsers, curl) are not affected.
- Graph layouts run off the async runtime, each with a fixed work budget, and at most two at a time.
- Every response (pages, fragments, static files and errors) is served with a strict Content-Security-Policy (no inline scripts or styles, no `eval`), `X-Frame-Options: DENY`, `X-Content-Type-Options: nosniff` and `Referrer-Policy: same-origin`. Templates escape everything, and group names are validated (1 to 40 characters, no control characters).
- If you set `ZTAW_BIND` to another interface, anyone who can reach that port can see the network and edit the groups. Do it only on a trusted network or behind something that authenticates, and list the names you use in `ZTAW_ALLOWED_HOSTS`.

To report a vulnerability, see [SECURITY.md](SECURITY.md).

## Data

A single SQLite database (WAL mode) in the user's data directory: `~/Library/Application Support/tech.nesia.zt-activity-watcher` on macOS, `~/.local/share/zt-activity-watcher` on Linux and `%APPDATA%\nesia\zt-activity-watcher\data` on Windows. Set `ZTAW_DATA_DIR` to use another folder. On Linux and macOS a new data directory is created with mode 0700, and the database and its `-wal` and `-shm` files are set to 0600 before they are opened; an existing directory keeps its permissions. On Windows the app sets no permissions: the folder inherits those of `%APPDATA%`, which in a usual profile give access only to the user, SYSTEM and Administrators.

The database keeps the nodes, one observation per node and query to Central (local observations only when they change), the local node's links, the state of each poller, and the groups. Old observations are removed after `ZTAW_RETENTION_DAYS`. Groups live only here, never in ZeroTier. A node belongs to at most one group; if it disappears from Central it keeps its assignment, and when a group is deleted its nodes become "no group". Long text fields from the APIs are cut when stored (names to 256 characters, other fields to 64).

Migrations in `src/db.rs` are only appended. A database written by a newer version of the app is refused at startup instead of being modified.

## Known limitations

- Linux and Windows have each been tried on a single system (see the introduction). Reports of problems on other systems are welcome.
- Group editing needs JavaScript in the browser (HTMX); there is no fallback without it.
- In large networks, edges past the routing budget are drawn as arcs that may cross other nodes.
- Out of scope: alerts, users, several networks, edges between peers that do not go through the local node, drag and drop, maps and installation as a system service.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). Changes are listed in [CHANGELOG.md](CHANGELOG.md).

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE) or <https://www.apache.org/licenses/LICENSE-2.0>)
- MIT license ([LICENSE-MIT](LICENSE-MIT) or <https://opensource.org/licenses/MIT>)

at your option. Every source file carries an `SPDX-License-Identifier: MIT OR Apache-2.0` header.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in this project by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.

The footer credit is a courtesy, not a license requirement: the licenses only require keeping the copyright and license notices when you redistribute the code or a binary. `ZTAW_CREDIT` changes or hides it.

Third-party code and the licenses of the dependencies compiled into the binary are listed in [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).
