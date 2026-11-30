//! Sorted file list operations (`lib/libalpm/filelist.c`).

use std::cmp::Ordering;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileEntry {
    pub name: String,
    pub size: u64,
    pub mode: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileList {
    pub files: Vec<FileEntry>,
}

fn cmp_filenames(a: &str, b: &str) -> Ordering {
    let a_trim = a.trim_end_matches('/');
    let b_trim = b.trim_end_matches('/');
    a_trim.cmp(b_trim)
}

impl FileList {
    pub fn from_names(names: Vec<String>) -> Self {
        let mut fl = FileList {
            files: names
                .into_iter()
                .map(|name| FileEntry {
                    name,
                    size: 0,
                    mode: 0,
                })
                .collect(),
        };
        fl.sort();
        fl
    }

    pub fn sort(&mut self) {
        self.files.sort_by(|a, b| a.name.cmp(&b.name));
    }

    pub fn contains_exact(&self, path: &str) -> Option<&FileEntry> {
        self.files
            .binary_search_by(|f| cmp_filenames(&f.name, path))
            .ok()
            .map(|idx| &self.files[idx])
    }

    pub fn contains(&self, path: &str) -> bool {
        let clean = path.trim_start_matches('/').trim_end_matches('/');
        if self.contains_exact(clean).is_some() {
            return true;
        }
        self.files
            .iter()
            .any(|f| f.name.trim_start_matches('/').trim_end_matches('/') == clean)
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.files.iter().map(|f| f.name.as_str())
    }
}

/// Files present in `a` and `b` (ignoring trailing slashes on dirs).
pub fn filelist_intersection<'a>(a: &'a FileList, b: &'a FileList) -> Vec<&'a FileEntry> {
    let mut out = Vec::new();
    let (mut i, mut j) = (0usize, 0usize);
    while i < a.files.len() && j < b.files.len() {
        match cmp_filenames(&a.files[i].name, &b.files[j].name) {
            Ordering::Less => i += 1,
            Ordering::Greater => j += 1,
            Ordering::Equal => {
                out.push(&a.files[i]);
                i += 1;
                j += 1;
            }
        }
    }
    out
}

/// Files present in `a` but not in `b`.
pub fn filelist_difference<'a>(a: &'a FileList, b: &'a FileList) -> Vec<&'a FileEntry> {
    let mut out = Vec::new();
    let (mut i, mut j) = (0usize, 0usize);
    while i < a.files.len() {
        if j >= b.files.len() {
            out.push(&a.files[i]);
            i += 1;
            continue;
        }
        match cmp_filenames(&a.files[i].name, &b.files[j].name) {
            Ordering::Less => {
                out.push(&a.files[i]);
                i += 1;
            }
            Ordering::Greater => j += 1,
            Ordering::Equal => {
                i += 1;
                j += 1;
            }
        }
    }
    out
}
