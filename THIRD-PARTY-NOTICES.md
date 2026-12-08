# Third-party notices

zt-activity-watcher is licensed under either the MIT license or the Apache License, Version 2.0, at your option (see the License section of the [README](README.md)). This file lists the third-party code that is part of this repository or that is compiled into the binaries built from it.

## Included in this repository

| Component | Version | Files | License |
| --- | --- | --- | --- |
| [HTMX](https://htmx.org/) | 2.0.4 | `assets/htmx.min.js`, vendored unmodified and served by the binary | Zero-Clause BSD (0BSD). Full text in [`assets/htmx.LICENSE`](assets/htmx.LICENSE) and on the app's `/license` page. |

## Compiled into the binary

The Rust crates listed in `Cargo.lock` are downloaded from crates.io at build time and compiled into the binary; they are not part of this repository. They keep their own licenses, all of them permissive except one file-level copyleft:

- MIT, Apache-2.0 (also with the LLVM exception), BSD-3-Clause, ISC, Zlib, Unicode-3.0, CDLA-Permissive-2.0 and Unlicense.
- MPL-2.0 for the [`option-ext`](https://crates.io/crates/option-ext) crate (a dependency of `directories`), used unmodified; its source code is available on crates.io.

Two of those crates also build C code bundled in their sources:

- SQLite, through `libsqlite3-sys` with its `bundled` feature. SQLite is in the public domain.
- AWS-LC, the cryptography library behind rustls, through `aws-lc-sys` (ISC, Apache-2.0, MIT and BSD-3-Clause, as declared by the crate).

`cargo deny check licenses` enforces the list of accepted licenses (see [`deny.toml`](deny.toml)) in CI.

## Redistributing binaries

If you distribute a binary, include the license notices of these dependencies with it. A tool such as [`cargo-about`](https://github.com/EmbarkStudios/cargo-about) can generate the complete list, with the full texts, from `Cargo.lock`.
