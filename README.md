# rustman & Oxide Linux

Full Rust rewrite of Arch Linux `pacman` and `libalpm`, plus the `oxide-install` guided installer, powering **Oxide Linux** (`sinit` Rust PID 1 instead of `systemd`) with `[oxide]` + Artix `[system]`/`[world]`/`[galaxy]` + Arch `[extra]` repositories.

## Architecture

- [`crates/alpm-rs`](crates/alpm-rs) — Pure Rust rewrite of `libalpm` (version comparison, dependency/conflict/replacement resolution, local DB v9 & sync `.db`/`.files`, `.MTREE` v2 parser, parallel downloader with `.part` resume & `XferCommand`, `SigLevel` PGP verification, `CheckSpace` diskspace check, ALPM `.hook` engine, 3-way `.pacnew`/`.pacsave`, `.INSTALL` scriptlets).
- [`crates/pacman-cli`](crates/pacman-cli) — Pure Rust rewrite of `pacman`, `pacman-conf`, `vercmp`, `repo-add`/`repo-remove`, and `rustman-mkpkg`.
- [`crates/oxide-install`](crates/oxide-install) — Official `archinstall` ported to Rust TUI for Oxide Linux (`sinit` + `rustman`).
- [`packaging/`](packaging) — Oxide `sinit` / `rustman` / `oxide-base` `PKGBUILD`s and `publish-oxide.sh` script.
- [`distro/`](distro) — Oxide Linux live ISO builder (`build-oxide.sh`) and logos/branding (`oxide-base`).
- [`.github/workflows/oxide-pages.yml`](.github/workflows/oxide-pages.yml) — Deploys `repo/` to GitHub Pages (`https://sunset-launcher.github.io/rustman/$repo/os/$arch`).

## Binaries

| Binary | Role |
|---|---|
| `rustman` / `pacman` | Main package manager (`-S`, `-Q`, `-R`, `-U`, `-D`, `-F`, `-T`) |
| `pacman-conf` | Configuration inspector |
| `vercmp` | Arch package version comparator (`-1`, `0`, `1`) |
| `repo-add` / `rustman-repo-add` | Repository `.db` / `.files` builder |
| `repo-remove` | Repository package remover |
| `rustman-mkpkg` | Build `.pkg.tar.zst` archives from a staged directory |
| `oxide-install` | Guided Rust `archinstall` port for Oxide Linux |
| `oxide-info` | Oxide Linux system info + `sinit` status + ASCII hex-gear logo |

## Build & Test

```sh
nix-shell --run 'cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings'
make release
make DESTDIR=/tmp/pkg install
```
