//! Keadaan setelan yang dipakai bersama tray dan jendela (D46). Portabel,
//! diuji di Linux dengan folder sementara.
//!
//! Tray hidup selama aplikasi berjalan; jendela dibuat hanya saat dibuka.
//! Keduanya mengubah setelan lewat [`Controller`], yang membaca dan menulis
//! `user\active.json` lewat [`crate::store`].

use std::path::PathBuf;

use preset::builtin::{builtin_presets, BuiltinPreset};
use preset::library::{AbCompare, Group, PresetLibrary};
use preset::schema::Preset;
use preset::settings::{ActiveConfig, Profile};

use crate::store::{self, Link, Loaded};

pub struct Controller {
    pub builtins: Vec<BuiltinPreset>,
    /// Preset pengguna (id dan isi), urut nama; ditampilkan setelah bawaan (D54).
    pub user: Vec<(String, Preset)>,
    /// Folder preset pengguna di profil pengguna, atau `None` bila tidak diketahui.
    presets_dir: Option<PathBuf>,
    /// Bandingkan A/B yang sedang berjalan (D54). Slot yang sedang didengar
    /// ada di `current`; slot lainnya di sini.
    ab: Option<AbCompare>,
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
            user: Vec::new(),
            presets_dir: None,
            ab: None,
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

    /// Muat preset pengguna dari `dir` bila folder itu ada. Folder tidak
    /// dibuat di sini (baru dibuat saat preset pertama disimpan); berkas
    /// rusak dilewati.
    pub fn load_user_presets(&mut self, dir: Option<PathBuf>) {
        self.presets_dir = dir;
        self.user.clear();
        let Some(d) = self.presets_dir.as_deref() else {
            return;
        };
        if !d.is_dir() {
            return;
        }
        if let Ok((lib, _problems)) = PresetLibrary::open(d) {
            self.user = user_entries(&lib);
        }
    }

    /// Nama semua preset untuk daftar jendela: bawaan, lalu milik pengguna.
    pub fn preset_names(&self) -> Vec<String> {
        self.builtins
            .iter()
            .map(|b| b.preset.name.clone())
            .chain(self.user.iter().map(|(_, p)| p.name.clone()))
            .collect()
    }

    /// Indeks di [`Self::preset_names`] yang isinya sama persis dengan preset
    /// saat ini.
    pub fn selected_preset(&self) -> Option<usize> {
        self.selected_builtin().or_else(|| {
            self.user
                .iter()
                .position(|(_, p)| *p == self.current)
                .map(|i| i + self.builtins.len())
        })
    }

    /// Pilih preset dari daftar jendela (bawaan atau milik pengguna).
    pub fn select_preset(&mut self, index: usize) -> bool {
        if index < self.builtins.len() {
            return self.select_builtin(index);
        }
        let Some((_, p)) = self.user.get(index - self.builtins.len()) else {
            return false;
        };
        self.current = p.clone();
        self.pending = true;
        true
    }

    /// Simpan setelan saat ini sebagai preset pengguna baru bernama `name`
    /// (nama kembar diberi akhiran). Preset saat ini mengambil nama itu,
    /// sehingga daftar menyorot preset baru. Galat dalam bahasa Inggris untuk UI.
    pub fn save_new_preset(&mut self, name: &str) -> Result<(), String> {
        let name = name.trim();
        preset::schema::validate_name(name).map_err(|_| {
            format!(
                "Enter a name of 1 to {} characters.",
                preset::schema::MAX_NAME_CHARS
            )
        })?;
        let dir = self
            .presets_dir
            .clone()
            .ok_or("The folder for your presets is unknown.")?;
        let (mut lib, _) =
            PresetLibrary::open(&dir).map_err(|e| format!("Could not open your presets: {e}"))?;
        let mut p = self.current.clone();
        p.name = name.to_string();
        let id = lib
            .create(p)
            .map_err(|e| format!("Could not save the preset: {e}"))?;
        if let Some(saved) = lib.get(&id) {
            self.current.name = saved.name.clone();
        }
        self.user = user_entries(&lib);
        self.pending = true;
        Ok(())
    }

    /// Bandingkan A/B sedang berjalan, dan apakah yang didengar B.
    pub fn ab_state(&self) -> Option<bool> {
        self.ab.as_ref().map(|ab| ab.listening_b)
    }

    /// Mulai Bandingkan A/B: setelan saat ini menjadi A, dan perubahan
    /// berikutnya (pilih preset lain, geser EQ) menjadi B.
    pub fn ab_start(&mut self) {
        let mut ab = AbCompare::new(self.current.clone(), self.current.clone());
        ab.listening_b = true;
        self.ab = Some(ab);
    }

    /// Dengarkan A (`b` = false) atau B. `false` bila tidak ada yang berubah.
    pub fn ab_listen(&mut self, b: bool) -> bool {
        let Some(ab) = self.ab.as_mut() else {
            return false;
        };
        if ab.listening_b == b {
            return false;
        }
        // Simpan slot yang ditinggalkan (termasuk perubahan selama didengar).
        if ab.listening_b {
            ab.b = self.current.clone();
        } else {
            ab.a = self.current.clone();
        }
        self.current = ab.toggle().clone();
        self.pending = true;
        true
    }

    /// Akhiri Bandingkan A/B; slot yang sedang didengar tetap dipakai.
    pub fn ab_end(&mut self) {
        self.ab = None;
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
                // Slot A/B tidak lagi cocok dengan yang terdengar; akhiri
                // perbandingan agar slot yang ditinggalkan tidak tertimpa.
                self.ab = None;
                Commit::Reverted
            }
        }
    }

    /// Ringkasan untuk tray: nama preset aktif dan apakah efek berjalan.
    /// Efek benar-benar berjalan (terpasang, setelan terbaca, saklar aktif):
    /// ikon tray berwarna; selain itu abu-abu.
    pub fn effects_active(&self) -> bool {
        matches!(self.link, Link::Saved | Link::Loaded) && self.effects_on
    }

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

/// Preset pengguna dari pustaka, urut seperti daftar UI.
fn user_entries(lib: &PresetLibrary) -> Vec<(String, Preset)> {
    lib.list()
        .into_iter()
        .filter(|e| e.group == Group::User)
        .map(|e| (e.id.to_string(), e.preset.clone()))
        .collect()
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
    fn failed_write_ends_ab_compare() {
        let (d, p) = installed("ab-revert");
        let mut c = Controller::load(Some(p.clone()));
        c.select_builtin(0);
        assert_eq!(c.commit(), Commit::Done);
        c.ab_start();
        c.select_builtin(1);
        assert_eq!(c.commit(), Commit::Done);
        let b_saved = c.config();
        // Pindah ke A gagal ditulis: mic tetap memakai B, jadi A/B diakhiri.
        std::fs::remove_file(&p).unwrap();
        std::fs::create_dir(&p).unwrap();
        assert!(c.ab_listen(false));
        assert_eq!(c.commit(), Commit::Reverted);
        assert_eq!(c.ab_state(), None);
        assert_eq!(c.config(), b_saved);
        assert!(!c.ab_listen(true), "tidak ada slot yang bisa tertimpa");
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
    fn new_preset_is_saved_listed_selected_and_reloaded() {
        let (d, p) = installed("new-preset");
        let presets = d.join("presets");
        let mut c = Controller::load(Some(p.clone()));
        c.load_user_presets(Some(presets.clone()));
        assert!(c.user.is_empty());
        assert!(!presets.exists(), "folder belum dibuat sebelum menyimpan");
        let n = c.builtins.len();

        c.edit(|p| p.gate.threshold_db = -33.0);
        assert!(c.save_new_preset("").is_err());
        assert!(c.save_new_preset(&"x".repeat(200)).is_err());
        c.save_new_preset("  My voice ").unwrap();
        assert_eq!(c.current.name, "My voice");
        assert_eq!(c.preset_names().len(), n + 1);
        assert_eq!(c.selected_preset(), Some(n));
        assert_eq!(c.commit(), Commit::Done);

        // Nama kembar diberi akhiran; preset asli tidak berubah.
        c.save_new_preset("My voice").unwrap();
        assert_eq!(c.current.name, "My voice (2)");
        assert_eq!(c.user.len(), 2);

        // Dibuka ulang: preset pengguna dimuat dan bisa dipilih.
        let mut again = Controller::load(Some(p));
        again.load_user_presets(Some(presets));
        assert_eq!(again.user.len(), 2);
        assert!(again.select_preset(n));
        assert_eq!(again.current.name, "My voice");
        assert_eq!(again.current.gate.threshold_db, -33.0);
        assert!(!again.select_preset(n + 5));
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn new_preset_without_folder_reports_error() {
        let mut c = Controller::load(None);
        c.load_user_presets(None);
        assert!(c.save_new_preset("Mine").is_err());
        assert_eq!(c.preset_names().len(), c.builtins.len());
    }

    #[test]
    fn ab_compare_switches_and_keeps_edits_per_slot() {
        let (d, p) = installed("ab");
        let mut c = Controller::load(Some(p.clone()));
        let vb = c
            .builtins
            .iter()
            .position(|b| b.id == "voice-boost")
            .unwrap();
        let warm = c.builtins.iter().position(|b| b.id == "warm").unwrap();
        c.select_builtin(vb);
        c.commit();
        assert_eq!(c.ab_state(), None);
        assert!(!c.ab_listen(false), "tanpa A/B tidak ada yang berubah");

        c.ab_start();
        assert_eq!(c.ab_state(), Some(true));
        // B: preset lain lalu diubah.
        c.select_builtin(warm);
        c.edit(|p| p.gate.threshold_db = -44.0);
        assert_eq!(c.commit(), Commit::Done);
        let b = c.current.clone();

        assert!(c.ab_listen(false));
        assert_eq!(c.ab_state(), Some(false));
        assert_eq!(c.current, c.builtins[vb].preset);
        assert!(c.pending, "A ditulis agar terdengar");
        assert_eq!(c.commit(), Commit::Done);
        assert!(!c.ab_listen(false));

        // Ubahan di A disimpan di slot A.
        c.edit(|p| p.noise.strength = 0.3);
        let a = c.current.clone();
        assert!(c.ab_listen(true));
        assert_eq!(c.current, b);
        assert!(c.ab_listen(false));
        assert_eq!(c.current, a);

        // Selesai: yang sedang didengar tetap dipakai dan tertulis.
        c.ab_end();
        assert_eq!(c.ab_state(), None);
        assert_eq!(c.commit(), Commit::Done);
        let again = Controller::load(Some(p));
        assert_eq!(again.current, a);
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
