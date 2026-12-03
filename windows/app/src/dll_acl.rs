//! Pemeriksaan izin DLL APO dan foldernya (logika portabel).
//!
//! DLL APO dimuat ke `audiodg.exe`. Bila pengguna biasa bisa menulis DLL,
//! foldernya, atau mengganti nama folder itu, ia bisa menjalankan kode di
//! proses audio sistem. Pemasang menolak mendaftarkan DLL seperti itu, dan
//! `--status` melaporkannya. Ditemukan di uji VM: folder yang dibuat manual
//! mendapat `Users:(OI)(CI)(F)`.
//!
//! Aturan (konservatif; boleh menolak berlebihan, tidak boleh meloloskan):
//! - bukan reparse point;
//! - pemilik SYSTEM, Administrators, atau TrustedInstaller (pemilik selalu
//!   bisa mengubah DACL);
//! - DACL ada (null DACL = semua orang penuh);
//! - tidak ada ACE izinkan, yang berlaku pada objek itu sendiri (bukan
//!   inherit-only), dengan hak tulis apa pun untuk SID selain ketiganya.
//!   ACE tolak diabaikan (mengabaikannya hanya bisa membuat penolakan
//!   berlebihan). ACE `CREATOR OWNER`/`CREATOR GROUP` yang tidak
//!   inherit-only tidak memberi hak apa pun dan diabaikan.

/// `NT AUTHORITY\SYSTEM`.
pub const SID_SYSTEM: &str = "S-1-5-18";
/// `BUILTIN\Administrators`.
pub const SID_ADMINISTRATORS: &str = "S-1-5-32-544";
/// `NT SERVICE\TrustedInstaller`.
pub const SID_TRUSTED_INSTALLER: &str =
    "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464";
const SID_CREATOR_OWNER: &str = "S-1-3-0";
const SID_CREATOR_GROUP: &str = "S-1-3-1";

/// Hak yang memungkinkan mengubah isi, menghapus/mengganti, atau mengubah
/// izin objek (berkas atau folder).
pub const WRITE_RIGHTS: u32 = 0x0000_0002 // FILE_WRITE_DATA / FILE_ADD_FILE
    | 0x0000_0004 // FILE_APPEND_DATA / FILE_ADD_SUBDIRECTORY
    | 0x0000_0010 // FILE_WRITE_EA
    | 0x0000_0040 // FILE_DELETE_CHILD
    | 0x0000_0100 // FILE_WRITE_ATTRIBUTES
    | 0x0001_0000 // DELETE
    | 0x0004_0000 // WRITE_DAC
    | 0x0008_0000 // WRITE_OWNER
    | 0x0200_0000 // MAXIMUM_ALLOWED
    | 0x1000_0000 // GENERIC_ALL
    | 0x4000_0000; // GENERIC_WRITE

/// Satu ACE izinkan/tolak dalam bentuk portabel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ace {
    /// SID dalam bentuk string (`S-1-...`).
    pub sid: String,
    pub mask: u32,
    /// `true` untuk ACE izinkan, `false` untuk ACE tolak.
    pub allow: bool,
    /// ACE hanya diwariskan, tidak berlaku pada objek ini.
    pub inherit_only: bool,
}

/// Keamanan satu objek berkas/folder.
#[derive(Debug, Clone)]
pub struct ObjectSecurity {
    pub owner: String,
    /// `None` = null DACL.
    pub dacl: Option<Vec<Ace>>,
    pub reparse_point: bool,
}

fn trusted(sid: &str) -> bool {
    sid.eq_ignore_ascii_case(SID_SYSTEM)
        || sid.eq_ignore_ascii_case(SID_ADMINISTRATORS)
        || sid.eq_ignore_ascii_case(SID_TRUSTED_INSTALLER)
}

/// `Ok(())` bila hanya SYSTEM/Administrators/TrustedInstaller yang bisa
/// mengubah objek; selain itu alasan penolakan.
pub fn check(sec: &ObjectSecurity) -> Result<(), String> {
    if sec.reparse_point {
        return Err("is a link/junction".into());
    }
    if !trusted(&sec.owner) {
        return Err(format!("owner is {} (not admin/SYSTEM)", sec.owner));
    }
    let Some(aces) = &sec.dacl else {
        return Err("no DACL (everyone has full access)".into());
    };
    for a in aces {
        if !a.allow || a.inherit_only || trusted(&a.sid) {
            continue;
        }
        if a.sid == SID_CREATOR_OWNER || a.sid == SID_CREATOR_GROUP {
            continue;
        }
        if a.mask & WRITE_RIGHTS != 0 {
            return Err(format!(
                "{} has write access (mask 0x{:08x})",
                a.sid, a.mask
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: u32 = 0x001f_01ff;
    const RX: u32 = 0x0012_00a9;
    const USERS: &str = "S-1-5-32-545";

    fn ace(sid: &str, mask: u32, inherit_only: bool) -> Ace {
        Ace {
            sid: sid.into(),
            mask,
            allow: true,
            inherit_only,
        }
    }

    fn sec(owner: &str, aces: Vec<Ace>) -> ObjectSecurity {
        ObjectSecurity {
            owner: owner.into(),
            dacl: Some(aces),
            reparse_point: false,
        }
    }

    /// Folder baru di bawah Program Files dengan izin bawaan Windows.
    fn default_program_files_dir() -> Vec<Ace> {
        vec![
            ace(SID_TRUSTED_INSTALLER, FULL, false),
            ace(SID_TRUSTED_INSTALLER, 0x1000_0000, true),
            ace(SID_SYSTEM, FULL, false),
            ace(SID_SYSTEM, 0x1000_0000, true),
            ace(SID_ADMINISTRATORS, FULL, false),
            ace(SID_ADMINISTRATORS, 0x1000_0000, true),
            ace(USERS, RX, false),
            ace(USERS, 0xa000_0000, true),
            ace(SID_CREATOR_OWNER, 0x1000_0000, true),
            ace("S-1-15-2-1", RX, false),
            ace("S-1-15-2-2", RX, false),
        ]
    }

    #[test]
    fn default_program_files_acl_is_accepted() {
        assert_eq!(
            check(&sec(SID_ADMINISTRATORS, default_program_files_dir())),
            Ok(())
        );
        assert_eq!(
            check(&sec(SID_TRUSTED_INSTALLER, default_program_files_dir())),
            Ok(())
        );
    }

    /// Persis temuan VM: `BUILTIN\Users:(OI)(CI)(F)` eksplisit pada folder.
    #[test]
    fn users_full_control_is_rejected() {
        let mut d = default_program_files_dir();
        d.insert(0, ace(USERS, FULL, false));
        let e = check(&sec(SID_ADMINISTRATORS, d)).unwrap_err();
        assert!(e.contains(USERS), "{e}");
    }

    /// Temuan VM pada DLL: ACE penuh untuk akun pengguna (dari CREATOR OWNER).
    #[test]
    fn specific_user_write_is_rejected() {
        let user = "S-1-5-21-1-2-3-1001";
        let d = vec![
            ace(SID_SYSTEM, FULL, false),
            ace(SID_ADMINISTRATORS, FULL, false),
            ace(user, FULL, false),
            ace(USERS, RX, false),
        ];
        assert!(check(&sec(SID_ADMINISTRATORS, d)).is_err());
    }

    #[test]
    fn each_write_right_alone_is_rejected() {
        for bit in 0..32 {
            let m = 1u32 << bit;
            let r = check(&sec(SID_ADMINISTRATORS, vec![ace(USERS, RX | m, false)]));
            assert_eq!(r.is_err(), m & WRITE_RIGHTS != 0, "bit {bit}");
        }
    }

    #[test]
    fn untrusted_owner_null_dacl_and_reparse_are_rejected() {
        assert!(check(&sec("S-1-5-21-1-2-3-1001", vec![])).is_err());
        let mut s = sec(SID_ADMINISTRATORS, vec![]);
        s.dacl = None;
        assert!(check(&s).is_err());
        let mut s = sec(SID_ADMINISTRATORS, vec![]);
        s.reparse_point = true;
        assert!(check(&s).is_err());
    }

    #[test]
    fn deny_and_inherit_only_aces_do_not_grant() {
        let d = vec![
            Ace {
                sid: USERS.into(),
                mask: FULL,
                allow: false,
                inherit_only: false,
            },
            ace("S-1-1-0", FULL, true),
        ];
        assert_eq!(check(&sec(SID_SYSTEM, d)), Ok(()));
    }
}
