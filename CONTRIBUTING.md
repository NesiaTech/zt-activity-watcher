# Contributing

Thank you for your interest in zt-activity-watcher. Issues and pull requests are welcome. For anything bigger than a small fix, please open an issue first so we can agree on the approach.

For security problems, follow [SECURITY.md](SECURITY.md) instead of opening a public issue.

## Development

You need a recent stable Rust (the minimum supported version is in `Cargo.toml`) and a C compiler, because SQLite and the TLS library are built from source.

```sh
cargo test --locked
cargo clippy --all-targets --locked -- -D warnings
cargo fmt --check
```

To look at the pages without a ZeroTier account or network access, generate them with synthetic data:

```sh
cargo run --example demo_html -- /tmp/zt-pages en
```

## Rules

- Everything in the repository is written in English: code, comments, documentation, log messages, test names and test data. The user interface is translated through `src/i18n.rs`.
- Commits follow [Conventional Commits](https://www.conventionalcommits.org/) (`feat`, `fix`, `docs`, `test`, `refactor`, `build`, `ci`, `chore`) and should be small and focused. Every commit must build and pass the checks above.
- Read-only towards ZeroTier is a hard rule: the clients only send `GET` to the closed path lists in `src/zt/guard.rs`. Do not add paths or methods without discussing it first.
- Never commit real tokens, network IDs, node IDs, names or addresses. Test fixtures use invented IDs and the documentation address ranges (`192.0.2.0/24`, `198.51.100.0/24`, `203.0.113.0/24` and `2001:db8::/32`).
- Database migrations in `src/db.rs` are only appended at the end. A published migration is never edited, reordered or removed; schema or data changes go in a new migration. A test freezes the existing ones.
- User-facing text goes through `Tr` in `src/i18n.rs` with both languages; the compiler forces every text to be translated. To add a language, add a variant to `Lang`.
- No inline scripts or styles: the pages are served with a strict Content-Security-Policy. CSS lives in `assets/app.css` and the small script in `assets/app.js`.

## Architecture in brief

- A library plus a thin binary (`src/lib.rs`, `src/main.rs`), so that handlers and pollers can be tested without a network.
- The SQLite database is the shared state. One connection lives in its own thread (`src/sqlite.rs`); `src/db.rs` holds the migrations and `src/repo.rs` and `src/groups.rs` the queries.
- Two pollers (`src/poller.rs`) query ZeroTier Central and, optionally, the local zerotier-one service, and store what they see. Times are stored as UTC epoch seconds.
- The web layer (`src/web.rs`, `src/graph.rs`) renders Askama templates on the server; HTMX swaps fragments. The graph is an SVG computed by a pure function (`src/layout.rs`), including the routing of edges around other nodes.
