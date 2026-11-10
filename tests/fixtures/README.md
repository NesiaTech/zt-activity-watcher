# Fixtures

These fixtures are synthetic: the IDs, IPs, names and dates are made up. IPv4 addresses are in the RFC 5737 documentation ranges (192.0.2.0/24 for addresses assigned by the network, 198.51.100.0/24 and 203.0.113.0/24 for physical ones), IPv6 addresses are in 2001:db8::/32 (RFC 3849) and the network ID `0123456789abcdef` is invented. Their shape (keys, types and formats) was checked on 2026-11-10 against the real responses of ZeroTier Central API v2 and of the local zerotier-one service, using `cargo run --example shape`, which prints keys, types and formats but never IDs, addresses, names, dates or secrets (only booleans and a few enumerations such as `status` or `os`).

Verified against real data:

- `central_members.json`: `lastSeenIp` is `ip/port` (not a bare IP), `lastSeen` maps `ip/port` to an RFC 3339 date and may contain an empty key, `agentVersion` looks like `v1.16.2`, `os` is lower case (`macos`, `windows`, `linux`, `android`), `status` is `authorized` and the IPv6 assignment and credential fields are empty strings.
- `central_networks.json`: `kind` is `v1`, `oidcConfigId` is `null` and `networkGroupId` is not a UUID.
- `local_status.json` and `local_peers.json`: peers have `paths` with `active`, `expired`, `preferred`, `lastReceive` and `lastSend` (epoch milliseconds, `0` when never), `latency` can be negative, roles are `LEAF` and `PLANET`, and peers with unknown version report `-1.-1.-1`.

Some values deliberately deviate from the real data to keep testing the tolerance of the parsers: one member has no `lastSeenTime`, empty `agentVersion`, `os` and `lastSeenIp`, one member is `not_authorized` and another `rejected`, and one member has an unknown extra field.
