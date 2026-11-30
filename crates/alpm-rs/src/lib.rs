//! Pure Rust rewrite of Arch Linux `libalpm`.

pub mod add;
pub mod be_local;
pub mod be_package;
pub mod be_sync;
pub mod conflict;
pub mod db;
pub mod deps;
pub mod diskspace;
pub mod dload;
pub mod error;
pub mod filelist;
pub mod graph;
pub mod hook;
pub mod log;
pub mod mtree;
pub mod package;
pub mod remove;
pub mod signing;
pub mod sync;
pub mod trans;
pub mod util;
pub mod version;

pub fn alpm_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}
