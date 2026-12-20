//! Removes the cached thumbnails of a file that was just saved over. The cache (freedesktop thumbnail spec) keeps
//! a small copy of the picture as it was, named by the MD5 of the file's URI; at the larger sizes a redacted
//! text can still be readable in it.

use std::path::{Path, PathBuf};

/// The cache folders, one per size.
const SIZES: [&str; 4] = ["normal", "large", "x-large", "xx-large"];

/// Deletes the thumbnails of `file` under `cache_home` (`~/.cache`). Missing ones are fine. Returns how many were
/// removed.
pub fn forget(file: &Path, cache_home: &Path) -> usize {
    let Ok(real) = std::fs::canonicalize(file) else {
        return 0;
    };
    let name = format!("{}.png", md5_hex(file_uri(&real).as_bytes()));
    SIZES
        .iter()
        .filter(|size| {
            std::fs::remove_file(cache_home.join("thumbnails").join(size).join(&name)).is_ok()
        })
        .count()
}

/// `$XDG_CACHE_HOME`, else `$HOME/.cache`.
pub fn cache_home() -> Option<PathBuf> {
    let var = |k: &str| {
        std::env::var_os(k)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    var("XDG_CACHE_HOME").or_else(|| var("HOME").map(|h| h.join(".cache")))
}

/// `file:///path` with the characters outside the URI's path set written as `%XX`.
pub fn file_uri(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut out = String::from("file://");
    for &b in path.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~/!$&'()*+,;=:@".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// MD5, as 32 lowercase hex digits. The thumbnail names are defined by it; nothing else here relies on it.
fn md5_hex(data: &[u8]) -> String {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
        15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    let k: Vec<u32> = (0..64)
        .map(|i| ((i as f64 + 1.0).sin().abs() * 4294967296.0) as u32)
        .collect();
    let mut state: [u32; 4] = [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476];
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&((data.len() as u64).wrapping_mul(8)).to_le_bytes());
    for block in msg.chunks_exact(64) {
        let m: Vec<u32> = block
            .chunks_exact(4)
            .map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]]))
            .collect();
        let [mut a, mut b, mut c, mut d] = state;
        for i in 0..64 {
            let (f, g) = match i / 16 {
                0 => ((b & c) | (!b & d), i),
                1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                2 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let next = b.wrapping_add(
                a.wrapping_add(f)
                    .wrapping_add(k[i])
                    .wrapping_add(m[g])
                    .rotate_left(S[i]),
            );
            a = d;
            d = c;
            c = b;
            b = next;
        }
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
    }
    state
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn md5_matches_the_known_values() {
        assert_eq!(md5_hex(b""), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(md5_hex(b"abc"), "900150983cd24fb0d6963f7d28e17f72");
        // A thumbnail URI, checked with md5sum.
        assert_eq!(
            md5_hex(b"file:///home/jens/photo/me.png"),
            "d40775e596682f2a16d1b834c221c0a2"
        );
    }

    #[test]
    fn a_uri_escapes_what_a_path_may_not_hold() {
        assert_eq!(
            file_uri(Path::new("/home/a b/ü.png")),
            "file:///home/a%20b/%C3%BC.png"
        );
    }

    #[test]
    fn every_size_of_the_thumbnail_is_removed_and_other_files_are_not() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("pic.png");
        fs::write(&file, b"x").unwrap();
        let cache = dir.path().join("cache");
        let name = format!(
            "{}.png",
            md5_hex(file_uri(&fs::canonicalize(&file).unwrap()).as_bytes())
        );
        for size in SIZES {
            fs::create_dir_all(cache.join("thumbnails").join(size)).unwrap();
            fs::write(cache.join("thumbnails").join(size).join(&name), b"t").unwrap();
        }
        let other = cache.join("thumbnails/large/0000.png");
        fs::write(&other, b"t").unwrap();
        assert_eq!(forget(&file, &cache), 4);
        assert!(other.exists());
        for size in SIZES {
            assert!(!cache.join("thumbnails").join(size).join(&name).exists());
        }
        assert_eq!(forget(&file, &cache), 0);
    }
}
