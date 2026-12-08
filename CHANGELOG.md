# Changelog

All notable changes to this project are documented in this file. The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project follows [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- Table of the nodes of a ZeroTier network with their "last seen" time, assigned IPs, status, agent version and, optionally, when the local zerotier-one last heard from them. It refreshes itself every 30 seconds and can be paused.
- History of observations with a per-node detail page and the share of queries within the "last seen" threshold over 24 hours and 7 days.
- Graph view with manual groups (create, rename, recolor, reorder and delete), node cards on hover and focus, and edges from the local node to its peers routed around the other nodes.
- Spanish and English interface, chosen from `?lang=`, a cookie, the browser language, `ZTAW_LANG` or the system locale.
- Read-only clients for ZeroTier Central and the local zerotier-one service, restricted by code to `GET` on a closed list of paths.
- Configuration through `ZTAW_*` environment variables, with validation at startup.
- Defences for a local web app without authentication: accepted `Host` values (`ZTAW_ALLOWED_HOSTS`), same-origin checks for changes, a strict Content-Security-Policy and other security headers.
- License page and license notice in every page, and a configurable footer credit (`ZTAW_CREDIT`).
- `demo_html` example to render the pages with synthetic data, and `shape` example to compare the real API responses with the expected contract without printing IDs, addresses, names, dates or secrets.
