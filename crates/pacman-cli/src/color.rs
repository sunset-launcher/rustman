//! ANSI color strings matching `src/pacman/conf.c`.

#[derive(Clone, Debug, Default)]
pub struct ColorStrings {
    pub colon: &'static str,
    pub title: &'static str,
    pub repo: &'static str,
    pub version: &'static str,
    pub groups: &'static str,
    pub meta: &'static str,
    pub warn: &'static str,
    pub err: &'static str,
    pub faint: &'static str,
    pub nocolor: &'static str,
}

impl ColorStrings {
    pub fn new(enabled: bool) -> Self {
        if enabled {
            Self {
                colon: "\x1b[1;34m",
                title: "\x1b[1m",
                repo: "\x1b[1;35m",
                version: "\x1b[1;32m",
                groups: "\x1b[1;34m",
                meta: "\x1b[1;36m",
                warn: "\x1b[1;33m",
                err: "\x1b[1;31m",
                faint: "\x1b[2m",
                nocolor: "\x1b[0m",
            }
        } else {
            Self::default()
        }
    }
}
