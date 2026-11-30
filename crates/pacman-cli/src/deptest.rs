//! `-T` / `--deptest` operation (`src/pacman/deptest.c`).

use alpm_rs::be_local::LocalDb;
use alpm_rs::deps::Depend;

use crate::app::CliOpts;
use crate::conf::PacmanConfig;

pub fn run(cfg: &PacmanConfig, opts: &CliOpts) -> i32 {
    let local = match LocalDb::load(&cfg.local_dir()) {
        Ok(db) => db,
        Err(e) => {
            eprintln!("error: {e}");
            return 1;
        }
    };
    let mut missing = 0i32;
    for t in &opts.targets {
        let dep = Depend::parse(t);
        if local.find_satisfier(&dep).is_none() {
            println!("{t}");
            missing = (missing + 1).min(127);
        }
    }
    missing
}
