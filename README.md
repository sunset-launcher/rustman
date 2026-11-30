# rustman

Full Rust rewrite of Arch Linux `pacman` and `libalpm`, configured by default for Sunrise Linux (`sinit` instead of `systemd`) with `[sunrise]` + official Arch `[core]` / `[extra]` repositories.

## Architecture

- [`crates/alpm-rs`](crates/alpm-rs) — Pure Rust rewrite of `libalpm` (version comparison, dependency/conflict/replacement resolution, local DB v9 & sync `.db`/`.files`, `.MTREE` v2 parser, parallel downloader with `.part` resume & `XferCommand`, `SigLevel` PGP verification, `CheckSpace` diskspace check, ALPM `.hook` engine, 3-way `.pacnew`/`.pacsave`, `.INSTALL` scriptlets).
- [`crates/pacman-cli`](crates/pacman-cli) — Pure Rust rewrite of `pacman`, `pacman-conf`, `vercmp`, `repo-add`/`repo-remove`, and `rustman-mkpkg`.
- [`packaging/`](packaging) — Sunrise `sinit` `PKGBUILD` and `publish-sunrise.sh` script.
- [`.github/workflows/sunrise-pages.yml`](.github/workflows/sunrise-pages.yml) — Deploys `repo/` to GitHub Pages (`https://sunset-launcher.github.io/rustman/$repo/os/$arch`).

## Binaries

| Binary | Role |
|---|---|
| `rustman` / `pacman` | Main package manager (`-S`, `-Q`, `-R`, `-U`, `-D`, `-F`, `-T`) |
| `pacman-conf` | Configuration inspector |
| `vercmp` | Arch package version comparator (`-1`, `0`, `1`) |
| `repo-add` / `rustman-repo-add` | Repository `.db` / `.files` builder |
| `repo-remove` | Repository package remover |
| `rustman-mkpkg` | Build `.pkg.tar.zst` archives from a staged directory |

## Build & Test

```sh
nix-shell --run 'cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings'
make release
make DESTDIR=/tmp/pkg install
```
