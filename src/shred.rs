//! Secure delete: the file's bytes are overwritten with random data and
//! then zeros, flushed to disk, the name is replaced with a random one, and
//! only then the file is removed. On SSDs and some file systems the drive
//! may keep old copies of the data elsewhere (wear levelling), so this is
//! strong on hard disks and USB sticks, best effort on SSDs.

use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// Simple fast random bytes (xorshift), seeded from the clock: enough to
/// overwrite data, not for keys.
struct Noise(u64);

impl Noise {
    fn new() -> Self {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1);
        Noise(t ^ 0x9E37_79B9_7F4A_7C15 | 1)
    }
    fn fill(&mut self, buf: &mut [u8]) {
        for chunk in buf.chunks_mut(8) {
            let mut x = self.0;
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            self.0 = x;
            chunk.copy_from_slice(&x.to_le_bytes()[..chunk.len()]);
        }
    }
}

fn overwrite(path: &Path) -> std::io::Result<()> {
    let mut f = std::fs::OpenOptions::new().write(true).open(path)?;
    let len = f.metadata()?.len();
    let mut buf = vec![0u8; 1 << 20];
    let mut noise = Noise::new();
    for pass in 0..2 {
        f.seek(SeekFrom::Start(0))?;
        let mut left = len;
        while left > 0 {
            let n = left.min(buf.len() as u64) as usize;
            if pass == 0 {
                noise.fill(&mut buf[..n]);
            } else {
                buf[..n].fill(0);
            }
            f.write_all(&buf[..n])?;
            left -= n as u64;
        }
        f.sync_all()?;
    }
    f.set_len(0)?;
    f.sync_all()
}

/// Gives the file a random name in the same folder, so the old name is
/// gone from the folder record too.
fn anonymize(path: &Path) -> PathBuf {
    let mut b = [0u8; 8];
    Noise::new().fill(&mut b);
    let name: String = b.iter().map(|x| format!("{x:02x}")).collect();
    let to = path.with_file_name(name);
    if std::fs::rename(path, &to).is_ok() {
        to
    } else {
        path.to_path_buf()
    }
}

/// Securely deletes a file, or a folder with everything in it. Returns how
/// many files were destroyed, or the first error.
pub fn shred(path: &Path) -> std::io::Result<usize> {
    let md = std::fs::symlink_metadata(path)?;
    if md.is_dir() {
        let mut n = 0;
        for e in std::fs::read_dir(path)? {
            n += shred(&e?.path())?;
        }
        let p = anonymize(path);
        std::fs::remove_dir(&p)?;
        return Ok(n);
    }
    if md.file_type().is_symlink() {
        std::fs::remove_file(path)?; // a link: nothing behind it to destroy here
        return Ok(0);
    }
    if md.permissions().readonly() {
        let mut perm = md.permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        perm.set_readonly(false);
        std::fs::set_permissions(path, perm)?;
    }
    overwrite(path)?;
    let p = anonymize(path);
    std::fs::remove_file(p)?;
    Ok(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destroys_files_and_folders() {
        let d = std::env::temp_dir().join(format!("scovo-shred-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("sub")).unwrap();
        std::fs::write(d.join("segreto.txt"), "password: 1234".repeat(1000)).unwrap();
        std::fs::write(d.join("sub").join("b.bin"), vec![7u8; 3_000_000]).unwrap();
        assert_eq!(shred(&d).unwrap(), 2);
        assert!(!d.exists());
    }

    #[test]
    fn overwrites_before_removing() {
        let d = std::env::temp_dir().join(format!("scovo-ow-{}", std::process::id()));
        std::fs::write(&d, "segreto").unwrap();
        overwrite(&d).unwrap();
        assert_eq!(std::fs::metadata(&d).unwrap().len(), 0);
        std::fs::remove_file(&d).unwrap();
    }
}
