//! Keadaan setelan yang dipakai bersama tray dan jendela (D46). Portabel,
//! diuji di Linux dengan folder sementara.
//!
//! Tray hidup selama aplikasi berjalan; jendela dibuat hanya saat dibuka.
//! Keduanya mengubah setelan lewat [`Controller`], yang membaca dan menulis
//! `user\active.json` lewat [`crate::store`].

use std::path::PathBuf;

use preset::builtin::{builtin_presets, BuiltinPreset};
use preset::schema::Preset;
use preset::settings::{ActiveConfig, Profile};

use crate::store::{self, Link, Loaded};

pub struct Controller {
    pub builtins: Vec<BuiltinPreset>,
    /// Preset yang ditampilkan dan ditulis ke APO.
    pub current: Preset,
    pub effects_on: bool,
    pub profile: Profile,
    /// `user\active.json`, atau `None` bila folder sistem tidak diketahui.
    path: Option<PathBuf>,
    pub link: Link,
    /// Ada perubahan yang belum ditulis (slider dalam jeda).
    pub pending: bool,
    /// Setelan terakhir yang diketahui ada di berkas (dibaca atau terakhir
    /// berhasil ditulis). Bila penulisan ditolak atau gagal, tampilan
    /// kembali ke sini, agar tidak menampilkan pilihan yang tidak pernah
    /// sampai ke mic (D44). Pratinjau (belum terpasang) tidak dikembalikan.
    saved: ActiveConfig,
}

/// Hasil [`Controller::commit`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Commit {
    /// Tidak ada yang perlu ditulis.
    Nothing,
    /// Tertulis, atau disimpan sebagai pratinjau (belum terpasang).
    Done,
    /// Ditolak/gagal: keadaan dikembalikan ke setelan di berkas; tampilan
    /// perlu digambar ulang seluruhnya.
    Reverted,
}

impl Controller {
    /// Baca setelan dari `path`. Bila tidak terbaca atau belum terpasang,
    /// efek ditampilkan mati (sama dengan yang dilakukan APO) dengan Voice
    /// Boost sebagai titik mulai; tidak ada yang ditulis sampai pengguna
    /// mengubah sesuatu.
    pub fn load(path: Option<PathBuf>) -> Controller {
        let builtins = builtin_presets();
        let fallback = builtins
            .iter()
            .find(|b| b.id == "voice-boost")
            .or(builtins.first())
            .map(|b| b.preset.clone())
            .unwrap_or_else(|| Preset::neutral("Flat"));
        let mut c = Controller {
            saved: ActiveConfig::new(fallback.clone(), false, Profile::Hemat),
            builtins,
            current: fallback,
            effects_on: false,
            profile: Profile::Hemat,
            path,
            link: Link::NotInstalled,
            pending: false,
        };
        c.reload();
        c
    }

    /// Baca ulang dari berkas (mis. saat jendela atau menu tray dibuka).
    /// Perubahan yang belum ditulis tidak ditimpa.
    pub fn reload(&mut self) {
        if self.pending {
            return;
        }
        let loaded = self
            .path
            .as_deref()
            .map_or(Loaded::NotInstalled, store::load);
        let (link, cfg) = match loaded {
            Loaded::Valid(a) => (Link::Loaded, Some(a)),
            Loaded::NotInstalled => (Link::NotInstalled, None),
            Loaded::Unreadable(_) => (Link::Unreadable, None),
            Loaded::Denied => (Link::Denied, None),
        };
        // Belum terpasang: pratinjau pengguna dibiarkan apa adanya.
        if link == Link::NotInstalled && self.link == Link::NotInstalled {
            return;
        }
        let cfg = cfg
            .unwrap_or_else(|| ActiveConfig::new(self.saved.preset.clone(), false, Profile::Hemat));
        self.apply(&cfg);
        self.saved = cfg;
        self.link = link;
    }

    pub fn config(&self) -> ActiveConfig {
        ActiveConfig::new(self.current.clone(), self.effects_on, self.profile)
    }

    fn apply(&mut self, c: &ActiveConfig) {
        self.current = c.preset.clone();
        self.effects_on = c.effects_enabled;
        self.profile = c.profile;
    }

    /// Indeks preset bawaan yang sama persis dengan preset saat ini.
    pub fn selected_builtin(&self) -> Option<usize> {
        store::builtin_index(&self.current, &self.builtins)
    }

    /// Pilih preset bawaan. `false` bila indeks tidak ada.
    pub fn select_builtin(&mut self, index: usize) -> bool {
        let Some(b) = self.builtins.get(index) else {
            return false;
        };
        self.current = b.preset.clone();
        self.pending = true;
        true
    }

    pub fn set_effects(&mut self, on: bool) {
        self.effects_on = on;
        self.pending = true;
    }

    pub fn set_profile(&mut self, p: Profile) -> bool {
        if self.profile == p {
            return false;
        }
        self.profile = p;
        self.pending = true;
        true
    }

    /// Preset bawaan asal preset saat ini, dikenali dari namanya (nama tidak
    /// berubah saat EQ digeser, jadi tetap dikenali setelah jendela dibuka
    /// ulang).
    pub fn base_builtin(&self) -> Option<&BuiltinPreset> {
        self.builtins
            .iter()
            .find(|b| b.preset.name == self.current.name)
    }

    /// EQ (band dan high-pass) berbeda dari preset bawaan asalnya.
    pub fn eq_edited(&self) -> bool {
        self.base_builtin()
            .is_some_and(|b| crate::model::eq_differs(&self.current, &b.preset))
    }

    /// Kembalikan band EQ dan high-pass ke preset bawaan asalnya; setelan
    /// lain (gate, noise, kompresor) tidak disentuh. `false` bila tidak ada
    /// yang dikembalikan.
    pub fn reset_eq(&mut self) -> bool {
        let Some(base) = self.base_builtin().map(|b| b.preset.clone()) else {
            return false;
        };
        if !crate::model::eq_differs(&self.current, &base) {
            return false;
        }
        self.current.eq = base.eq;
        self.current.high_pass = base.high_pass;
        self.pending = true;
        true
    }

    /// Ubah preset saat ini (slider). Tandai belum ditulis.
    pub fn edit(&mut self, f: impl FnOnce(&mut Preset)) {
        f(&mut self.current);
        self.pending = true;
    }

    /// Tulis perubahan yang tertunda.
    pub fn commit(&mut self) -> Commit {
        if !self.pending {
            return Commit::Nothing;
        }
        self.pending = false;
        let cfg = self.config();
        self.link = match &self.path {
            None => Link::NotInstalled,
            Some(p) => match store::save(p, &cfg) {
                Ok(()) => Link::Saved,
                Err(e) => e.into(),
            },
        };
        match self.link {
            Link::Saved => {
                self.saved = cfg;
                Commit::Done
            }
            Link::NotInstalled => Commit::Done,
            _ => {
                let saved = self.saved.clone();
                self.apply(&saved);
                Commit::Reverted
            }
        }
    }

    /// Ringkasan untuk tray: nama preset aktif dan apakah efek berjalan.
    pub fn tray_status(&self) -> String {
        match self.link {
            Link::NotInstalled => "Not installed".into(),
            Link::Denied => "This account is not allowed".into(),
            Link::Unreadable => "Effects off (settings unreadable)".into(),
            Link::Error(_) => "Failed to save settings".into(),
            Link::Saved | Link::Loaded if self.effects_on => {
                format!("Effects on: {}", self.current.name)
            }
            Link::Saved | Link::Loaded => "Effects off".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("micstudio-ui-ctrl-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn installed(tag: &str) -> (PathBuf, PathBuf) {
        let d = temp_dir(tag);
        std::fs::create_dir(d.join("user")).unwrap();
        let p = d.join("user").join("active.json");
        (d, p)
    }

    #[test]
    fn not_installed_is_preview_and_writes_nothing() {
        let d = temp_dir("preview");
        let p = d.join("user").join("active.json");
        let mut c = Controller::load(Some(p.clone()));
        assert_eq!(c.link, Link::NotInstalled);
        assert!(!c.effects_on);
        assert!(c.select_builtin(0));
        c.set_effects(true);
        assert_eq!(c.commit(), Commit::Done);
        // Pratinjau tetap tampil, tidak ada berkas atau folder dibuat.
        assert!(c.effects_on);
        assert_eq!(c.selected_builtin(), Some(0));
        assert!(!d.join("user").exists());
        // Membuka ulang menu tidak menghapus pratinjau.
        c.reload();
        assert!(c.effects_on);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn changes_are_written_and_reloaded() {
        let (d, p) = installed("write");
        let mut c = Controller::load(Some(p.clone()));
        assert_eq!(c.link, Link::Unreadable);
        let warm = c.builtins.iter().position(|b| b.id == "warm").unwrap();
        c.select_builtin(warm);
        c.set_effects(true);
        assert_eq!(c.commit(), Commit::Done);
        assert_eq!(c.link, Link::Saved);
        assert_eq!(c.commit(), Commit::Nothing);
        let again = Controller::load(Some(p));
        assert_eq!(again.selected_builtin(), Some(warm));
        assert!(again.effects_on);
        assert_eq!(
            again.tray_status(),
            format!("Effects on: {}", again.current.name)
        );
        std::fs::remove_dir_all(d).unwrap();
    }

    /// Penulisan gagal: tampilan kembali ke setelan yang ada di berkas (D44).
    #[test]
    fn failed_write_reverts_to_saved() {
        let (d, p) = installed("revert");
        let mut c = Controller::load(Some(p.clone()));
        c.set_effects(true);
        assert_eq!(c.commit(), Commit::Done);
        let before = c.config();
        // Folder diganti berkas: penulisan gagal (bukan "belum terpasang").
        std::fs::remove_file(&p).unwrap();
        std::fs::create_dir(&p).unwrap();
        c.select_builtin(0);
        c.set_effects(false);
        assert_eq!(c.commit(), Commit::Reverted);
        // Windows melaporkannya sebagai akses ditolak, Linux sebagai galat lain.
        assert!(
            matches!(c.link, Link::Error(_) | Link::Denied),
            "{:?}",
            c.link
        );
        assert_eq!(c.config(), before);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn reload_does_not_drop_pending_edits() {
        let (d, p) = installed("pending");
        let mut c = Controller::load(Some(p));
        c.edit(|p| p.gate.threshold_db = -40.0);
        c.reload();
        assert_eq!(c.current.gate.threshold_db, -40.0);
        assert!(c.pending);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn dragged_eq_is_written_and_reset_restores_only_eq() {
        let (d, p) = installed("reset-eq");
        let mut c = Controller::load(Some(p.clone()));
        let vb = c
            .builtins
            .iter()
            .position(|b| b.id == "voice-boost")
            .unwrap();
        c.select_builtin(vb);
        assert_eq!(c.commit(), Commit::Done);
        assert!(!c.eq_edited());
        assert!(!c.reset_eq(), "tidak ada yang dikembalikan");

        let start = c.current.eq[1];
        c.edit(|p| {
            p.eq[1] = crate::model::drag_band(start, 0.1, -0.1);
            p.gate.threshold_db = -40.0;
        });
        assert_eq!(c.commit(), Commit::Done);
        assert!(c.eq_edited());
        assert_eq!(c.selected_builtin(), None, "daftar tidak disorot");

        // Setelah dibuka ulang, asal preset tetap dikenali dari namanya.
        let mut again = Controller::load(Some(p));
        assert!(again.eq_edited());
        assert!(again.reset_eq());
        assert_eq!(again.commit(), Commit::Done);
        assert!(!again.eq_edited());
        assert_eq!(again.current.eq, again.builtins[vb].preset.eq);
        assert_eq!(
            again.current.gate.threshold_db, -40.0,
            "gate tidak disentuh"
        );
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn profile_change_only_when_different() {
        let mut c = Controller::load(None);
        assert!(!c.set_profile(Profile::Hemat));
        assert!(c.set_profile(Profile::Kualitas));
        assert!(c.pending);
    }
}
