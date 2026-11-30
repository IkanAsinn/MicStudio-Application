//! Baca/tulis berkas yang aman: penulisan atomik dan pembacaan berbatas.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::Path;

/// Tulis `bytes` ke `path` secara atomik: tulis ke berkas sementara di folder
/// yang sama, `fsync`, lalu rename. Pembaca tidak pernah melihat berkas
/// setengah jadi; bila proses mati di tengah, berkas lama tetap utuh.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let file_name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path tanpa nama berkas"))?;
    let mut tmp_name = std::ffi::OsString::from(".");
    tmp_name.push(file_name);
    tmp_name.push(format!(".tmp-{}", std::process::id()));
    let tmp = dir.join(tmp_name);

    let result = (|| {
        let mut f = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, path)?;
        sync_dir(dir);
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

#[cfg(unix)]
fn sync_dir(dir: &Path) {
    if let Ok(d) = File::open(dir) {
        let _ = d.sync_all();
    }
}

#[cfg(not(unix))]
fn sync_dir(_dir: &Path) {
    // Windows: MoveFileEx (dipakai fs::rename) sudah cukup; fsync folder
    // tidak tersedia. TODO(windows): pertimbangkan MOVEFILE_WRITE_THROUGH,
    // lihat https://learn.microsoft.com/windows/win32/api/winbase/nf-winbase-movefileexw
}

/// Baca berkas paling banyak `max` byte. Berkas lebih besar ditolak tanpa
/// dibaca seluruhnya (melindungi dari berkas raksasa).
pub fn read_limited(path: &Path, max: usize) -> io::Result<Vec<u8>> {
    let f = File::open(path)?;
    let mut buf = Vec::new();
    f.take(max as u64 + 1).read_to_end(&mut buf)?;
    if buf.len() > max {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("berkas melebihi {max} byte"),
        ));
    }
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmpdir(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("micstudio-fsio-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn atomic_write_replaces_and_leaves_no_temp() {
        let d = tmpdir("aw");
        let p = d.join("a.json");
        atomic_write(&p, b"satu").unwrap();
        atomic_write(&p, b"dua").unwrap();
        assert_eq!(fs::read(&p).unwrap(), b"dua");
        let names: Vec<_> = fs::read_dir(&d)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names.len(), 1, "{names:?}");
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn atomic_write_to_missing_dir_fails_cleanly() {
        let d = tmpdir("missing");
        let p = d.join("tidak-ada").join("a.json");
        assert!(atomic_write(&p, b"x").is_err());
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn read_limited_rejects_large() {
        let d = tmpdir("rl");
        let p = d.join("big");
        fs::write(&p, vec![b'a'; 1000]).unwrap();
        assert!(read_limited(&p, 999).is_err());
        assert_eq!(read_limited(&p, 1000).unwrap().len(), 1000);
        fs::remove_dir_all(&d).unwrap();
    }
}
