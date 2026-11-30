//! Pure Rust rewrite of Arch Linux `pacman`, `pacman-conf`, `vercmp`, and `repo-add`/`repo-remove`.

pub mod app;
pub mod callback;
pub mod check;
pub mod color;
pub mod conf;
pub mod database;
pub mod deptest;
pub mod files;
pub mod mkpkg;
pub mod package;
pub mod pacman_conf;
pub mod query;
pub mod remove;
pub mod repo_add;
pub mod sync;
pub mod upgrade;
pub mod vercmp_cli;
