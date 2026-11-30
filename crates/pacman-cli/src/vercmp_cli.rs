//! `vercmp` CLI utility.

use std::cmp::Ordering;

use alpm_rs::version::vercmp;

pub fn run_vercmp(args: &[String]) -> i32 {
    if args.len() != 2 {
        eprintln!("usage: vercmp <ver1> <ver2>");
        return 2;
    }
    let out = match vercmp(&args[0], &args[1]) {
        Ordering::Less => -1,
        Ordering::Equal => 0,
        Ordering::Greater => 1,
    };
    println!("{out}");
    0
}
