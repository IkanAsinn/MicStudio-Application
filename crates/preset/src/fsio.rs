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

/// Baca berkas biasa paling banyak `max` byte **tanpa mengikuti tautan**.
/// Ditolak (galat `InvalidData`) bila path berupa symlink, junction, atau
/// reparse point lain, bukan berkas biasa, atau punya lebih dari satu nama
/// (hardlink). Dipakai untuk berkas di folder yang bisa ditulis pengguna
/// biasa (`user\active.json`, D42): APO dan perintah admin tidak boleh
/// dibelokkan ke berkas lain lewat tautan.
pub fn read_limited_nofollow(path: &Path, max: usize) -> io::Result<Vec<u8>> {
    let f = open_nofollow(path)?;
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

fn not_plain(path: &Path, why: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("{}: {why}", path.display()),
    )
}

/// Windows: `FILE_FLAG_OPEN_REPARSE_POINT` membuka tautan itu sendiri (bukan
/// targetnya), lalu atribut dan jumlah nama diperiksa lewat handle.
/// BELUM DIUJI DI WINDOWS kecuali dicatat di PROGRESS.md.
#[cfg(windows)]
fn open_nofollow(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use std::os::windows::io::AsRawHandle;

    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

    #[repr(C)]
    #[derive(Default)]
    struct ByHandleFileInformation {
        attributes: u32,
        creation: [u32; 2],
        access: [u32; 2],
        write: [u32; 2],
        volume_serial: u32,
        size_high: u32,
        size_low: u32,
        links: u32,
        index_high: u32,
        index_low: u32,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetFileInformationByHandle(
            file: *mut std::ffi::c_void,
            info: *mut ByHandleFileInformation,
        ) -> i32;
    }

    let f = OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let attrs = f.metadata()?.file_attributes();
    if attrs & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(not_plain(path, "tautan atau reparse point"));
    }
    if attrs & FILE_ATTRIBUTE_DIRECTORY != 0 {
        return Err(not_plain(path, "bukan berkas"));
    }
    let mut info = ByHandleFileInformation::default();
    // SAFETY: handle valid milik `f`; `info` cukup besar untuk struktur Win32.
    if unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if info.links != 1 {
        return Err(not_plain(path, "punya hardlink lain"));
    }
    Ok(f)
}

/// Unix (tes dan Linux): tolak symlink, lalu pastikan berkas yang terbuka
/// sama dengan entri yang diperiksa (dev+inode), sehingga penukaran di
/// antara keduanya ketahuan.
#[cfg(not(windows))]
fn open_nofollow(path: &Path) -> io::Result<File> {
    use std::os::unix::fs::MetadataExt;
    let before = fs::symlink_metadata(path)?;
    if before.file_type().is_symlink() {
        return Err(not_plain(path, "tautan"));
    }
    if !before.is_file() {
        return Err(not_plain(path, "bukan berkas"));
    }
    let f = File::open(path)?;
    let m = f.metadata()?;
    if m.dev() != before.dev() || m.ino() != before.ino() {
        return Err(not_plain(path, "berubah saat dibuka"));
    }
    if m.nlink() != 1 {
        return Err(not_plain(path, "punya hardlink lain"));
    }
    Ok(f)
}

/// Tulis atomik ke folder yang **tidak tepercaya** (bisa ditulis pengguna
/// biasa), untuk proses dengan hak lebih tinggi (D42). Berbeda dengan
/// [`atomic_write`], berkas sementara dibuat dengan `create_new`: bila nama
/// itu sudah ada (termasuk tautan yang ditanam lebih dulu), penulisan gagal,
/// bukan menimpa target tautan. Rename lalu mengganti entri `path` itu
/// sendiri (tautan di sana ikut diganti, targetnya tidak disentuh).
pub fn write_new_then_rename(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let file_name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path tanpa nama berkas"))?;
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    let mut tmp_name = std::ffi::OsString::from(".");
    tmp_name.push(file_name);
    tmp_name.push(format!(".new-{}-{nonce:08x}", std::process::id()));
    let tmp = dir.join(tmp_name);
    let mut f = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
    let result = (|| {
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        // Menghapus entri sementara milik kita (bila sudah ditukar dengan
        // tautan, yang terhapus hanya tautannya).
        let _ = fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nofollow_reads_plain_file_and_limits_size() {
        let d = tmpdir("nf-plain");
        let p = d.join("a.json");
        fs::write(&p, b"isi").unwrap();
        assert_eq!(read_limited_nofollow(&p, 3).unwrap(), b"isi");
        assert!(read_limited_nofollow(&p, 2).is_err());
        assert!(read_limited_nofollow(&d, 10).is_err(), "folder ditolak");
        assert_eq!(
            read_limited_nofollow(&d.join("tidak-ada"), 10)
                .unwrap_err()
                .kind(),
            io::ErrorKind::NotFound
        );
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn nofollow_rejects_hardlink() {
        let d = tmpdir("nf-hard");
        let target = d.join("rahasia");
        fs::write(&target, b"x").unwrap();
        let link = d.join("a.json");
        fs::hard_link(&target, &link).unwrap();
        assert_eq!(
            read_limited_nofollow(&link, 10).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        fs::remove_dir_all(&d).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn nofollow_rejects_symlink() {
        let d = tmpdir("nf-sym");
        let target = d.join("rahasia");
        fs::write(&target, b"x").unwrap();
        let link = d.join("a.json");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert_eq!(
            read_limited_nofollow(&link, 10).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        fs::remove_dir_all(&d).unwrap();
    }

    /// Windows: symlink berkas butuh Developer Mode atau hak khusus; tanpa
    /// itu tes ini tidak bisa menyiapkan tautan dan dilewati.
    #[cfg(windows)]
    #[test]
    fn nofollow_rejects_symlink_windows() {
        let d = tmpdir("nf-sym-win");
        let target = d.join("rahasia");
        fs::write(&target, b"x").unwrap();
        let link = d.join("a.json");
        if let Err(e) = std::os::windows::fs::symlink_file(&target, &link) {
            eprintln!("dilewati: tidak bisa membuat symlink ({e})");
            fs::remove_dir_all(&d).unwrap();
            return;
        }
        assert_eq!(
            read_limited_nofollow(&link, 10).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        write_new_then_rename(&link, b"baru").unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"x", "target tidak tersentuh");
        assert_eq!(read_limited_nofollow(&link, 10).unwrap(), b"baru");
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn write_new_then_rename_replaces_and_leaves_no_temp() {
        let d = tmpdir("wnr");
        let p = d.join("a.json");
        write_new_then_rename(&p, b"satu").unwrap();
        write_new_then_rename(&p, b"dua").unwrap();
        assert_eq!(fs::read(&p).unwrap(), b"dua");
        assert_eq!(fs::read_dir(&d).unwrap().count(), 1);
        fs::remove_dir_all(&d).unwrap();
    }

    /// Tautan yang ditanam di `path` diganti, targetnya tidak tersentuh.
    #[cfg(unix)]
    #[test]
    fn write_new_then_rename_replaces_planted_link_not_target() {
        let d = tmpdir("wnr-link");
        let target = d.join("milik-sistem");
        fs::write(&target, b"asli").unwrap();
        let p = d.join("a.json");
        std::os::unix::fs::symlink(&target, &p).unwrap();
        write_new_then_rename(&p, b"baru").unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"asli");
        assert!(!fs::symlink_metadata(&p).unwrap().file_type().is_symlink());
        assert_eq!(fs::read(&p).unwrap(), b"baru");
        fs::remove_dir_all(&d).unwrap();
    }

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
