//! Arch Linux `libalpm` version comparison (`rpmvercmp` / `alpm_pkg_vercmp`).

use std::cmp::Ordering;

/// Split `[epoch:]pkgver[-pkgrel]`.
fn split_ver(v: &str) -> (&str, &str, Option<&str>) {
    let (epoch, rest) = match v.split_once(':') {
        Some((e, r)) if !e.is_empty() && e.bytes().all(|b| b.is_ascii_digit()) => (e, r),
        _ => ("0", v),
    };
    match rest.rsplit_once('-') {
        Some((ver, rel)) if !ver.is_empty() && !rel.is_empty() => (epoch, ver, Some(rel)),
        _ => (epoch, rest, None),
    }
}

fn cmp_numeric(a: &[u8], b: &[u8]) -> Ordering {
    let a = a
        .iter()
        .position(|&c| c != b'0')
        .map_or(&b""[..], |i| &a[i..]);
    let b = b
        .iter()
        .position(|&c| c != b'0')
        .map_or(&b""[..], |i| &b[i..]);
    a.len().cmp(&b.len()).then_with(|| a.cmp(b))
}

/// Core `rpmvercmp` segment comparator used by `libalpm`.
pub fn rpmvercmp(a: &str, b: &str) -> Ordering {
    if a == b {
        return Ordering::Equal;
    }
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let (mut i, mut j) = (0usize, 0usize);

    while i < ab.len() && j < bb.len() {
        let i0 = i;
        while i < ab.len() && !ab[i].is_ascii_alphanumeric() {
            i += 1;
        }
        let j0 = j;
        while j < bb.len() && !bb[j].is_ascii_alphanumeric() {
            j += 1;
        }
        if i >= ab.len() || j >= bb.len() {
            break;
        }
        if (i - i0) != (j - j0) {
            return (i - i0).cmp(&(j - j0));
        }

        let is_num = ab[i].is_ascii_digit();
        let (si, sj) = (i, j);
        if is_num {
            while i < ab.len() && ab[i].is_ascii_digit() {
                i += 1;
            }
            while j < bb.len() && bb[j].is_ascii_digit() {
                j += 1;
            }
        } else {
            while i < ab.len() && ab[i].is_ascii_alphabetic() {
                i += 1;
            }
            while j < bb.len() && bb[j].is_ascii_alphabetic() {
                j += 1;
            }
        }

        if j == sj {
            return if is_num {
                Ordering::Greater
            } else {
                Ordering::Less
            };
        }
        let rc = if is_num {
            cmp_numeric(&ab[si..i], &bb[sj..j])
        } else {
            ab[si..i].cmp(&bb[sj..j])
        };
        if rc != Ordering::Equal {
            return rc;
        }
    }

    if i >= ab.len() && j >= bb.len() {
        return Ordering::Equal;
    }
    let a_alpha = i < ab.len() && ab[i].is_ascii_alphabetic();
    let b_not_alpha = j < bb.len() && !bb[j].is_ascii_alphabetic();
    if (i >= ab.len() && b_not_alpha) || a_alpha {
        Ordering::Less
    } else {
        Ordering::Greater
    }
}

/// Compare two Arch Linux package versions (`alpm_pkg_vercmp`).
pub fn vercmp(a: &str, b: &str) -> Ordering {
    if a == b {
        return Ordering::Equal;
    }
    let (ea, va, ra) = split_ver(a);
    let (eb, vb, rb) = split_ver(b);

    let ec = cmp_numeric(ea.as_bytes(), eb.as_bytes());
    if ec != Ordering::Equal {
        return ec;
    }
    let vc = rpmvercmp(va, vb);
    if vc != Ordering::Equal {
        return vc;
    }
    match (ra, rb) {
        (Some(ra), Some(rb)) => rpmvercmp(ra, rb),
        _ => Ordering::Equal,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arch_vectors() {
        assert_eq!(vercmp("1.0a", "1.0b"), Ordering::Less);
        assert_eq!(vercmp("1.0-1", "1.0"), Ordering::Equal);
        assert_eq!(vercmp("1.0-2", "1.0-1"), Ordering::Greater);
        assert_eq!(vercmp("1:1.0", "2.0"), Ordering::Greater);
        assert_eq!(vercmp("1.0.1", "1.0"), Ordering::Greater);
        assert_eq!(vercmp("1.01", "1.1"), Ordering::Equal);
        assert_eq!(vercmp("1.0_rc1", "1.0"), Ordering::Greater);
        assert_eq!(vercmp("1.0rc1", "1.0"), Ordering::Less);
        assert_eq!(vercmp("1.0-1", "1.0-1.1"), Ordering::Less);
        assert_eq!(vercmp("1.0a", "1.0.a"), Ordering::Less);
        assert_eq!(vercmp("2:1.0-1", "1:9.9-9"), Ordering::Greater);
        assert_eq!(vercmp("1.0-1", "1.0a-1"), Ordering::Greater);
    }
}
