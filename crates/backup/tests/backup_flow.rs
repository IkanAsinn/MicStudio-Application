//! Uji alur cadangan: buat, retensi, terkunci, rusak, terpotong, checksum,
//! folder penuh, pemulihan berulang, ekspor, dan fuzz pembaca snapshot.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::io;
use std::path::PathBuf;

use backup::items::{ApoRegistration, MicGain, RegistryValue, REGISTRATION_FORMAT};
use backup::*;
use proptest::prelude::*;

/// Storage di memori dengan kuota (simulasi folder penuh) dan penghitung.
#[derive(Default)]
struct MemStorage {
    files: RefCell<BTreeMap<String, Vec<u8>>>,
    quota: Cell<Option<usize>>,
}

impl MemStorage {
    fn used(&self) -> usize {
        self.files.borrow().values().map(|v| v.len()).sum()
    }
    fn corrupt(&self, name: &str, f: impl FnOnce(&mut Vec<u8>)) {
        f(self.files.borrow_mut().get_mut(name).unwrap());
    }
}

impl Storage for MemStorage {
    fn list(&self) -> io::Result<Vec<String>> {
        Ok(self.files.borrow().keys().cloned().collect())
    }
    fn read(&self, name: &str, max: usize) -> io::Result<Vec<u8>> {
        let f = self.files.borrow();
        let b = f
            .get(name)
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        if b.len() > max {
            return Err(io::Error::from(io::ErrorKind::InvalidData));
        }
        Ok(b.clone())
    }
    fn write_atomic(&self, name: &str, bytes: &[u8]) -> io::Result<()> {
        if let Some(q) = self.quota.get() {
            // Penulisan atomik butuh ruang untuk berkas sementara penuh
            // sebelum berkas lama dilepas.
            if self.used() + bytes.len() > q {
                return Err(io::Error::new(io::ErrorKind::StorageFull, "disk penuh"));
            }
        }
        self.files.borrow_mut().insert(name.into(), bytes.to_vec());
        Ok(())
    }
    fn remove(&self, name: &str) -> io::Result<()> {
        self.files
            .borrow_mut()
            .remove(name)
            .map(|_| ())
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
    }
}

#[derive(Default, Clone)]
struct MemState {
    items: BTreeMap<u8, Vec<u8>>,
    fail_writes: bool,
}

impl SystemState for MemState {
    fn read_item(&self, kind: ItemKind) -> io::Result<Option<Vec<u8>>> {
        Ok(self.items.get(&(kind as u8)).cloned())
    }
    fn write_item(&mut self, kind: ItemKind, data: &[u8]) -> io::Result<()> {
        if self.fail_writes {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "ditolak"));
        }
        self.items.insert(kind as u8, data.to_vec());
        Ok(())
    }
}

#[derive(Default)]
struct MemRegistry {
    data: Option<Vec<u8>>,
    deny: bool,
}

impl RegistryStore for MemRegistry {
    fn export_apo_registration(&self) -> io::Result<Option<Vec<u8>>> {
        Ok(self.data.clone())
    }
    fn import_apo_registration(&mut self, data: &[u8]) -> io::Result<()> {
        if self.deny {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "butuh admin",
            ));
        }
        self.data = Some(data.to_vec());
        Ok(())
    }
}

fn registration(clsid_suffix: u8) -> Vec<u8> {
    serde_json::to_vec(&ApoRegistration {
        format: REGISTRATION_FORMAT.into(),
        version: 1,
        endpoint_id: "{0.0.1.00000000}.{cloud3}".into(),
        values: vec![RegistryValue {
            name: "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},7".into(),
            kind: "string".into(),
            data: format!("{{00000000-0000-0000-0000-0000000000{clsid_suffix:02x}}}"),
        }],
    })
    .unwrap()
}

fn state_with(preset_name: &str, gain: f32) -> MemState {
    let mut s = MemState::default();
    let mut p = preset::builtin("voice-boost").unwrap().preset;
    p.name = preset_name.into();
    let active = preset::ActiveConfig::new(p, true, preset::Profile::Hemat);
    s.items
        .insert(ItemKind::ActiveConfig as u8, active.to_json().unwrap());
    s.items.insert(
        ItemKind::AppSettings as u8,
        preset::AppSettings::default().to_json().unwrap(),
    );
    s.items.insert(
        ItemKind::MicGain as u8,
        serde_json::to_vec(&MicGain::new(gain).unwrap()).unwrap(),
    );
    let mut dll = b"MZ".to_vec();
    dll.resize(4096, 0x90);
    s.items.insert(ItemKind::ApoDll as u8, dll);
    s
}

fn store() -> BackupStore<MemStorage> {
    BackupStore::new(MemStorage::default(), "0.1.0")
}

#[test]
fn create_list_and_contents() {
    let st = store();
    let s = state_with("A", 0.9);
    let r = MemRegistry {
        data: Some(registration(1)),
        deny: false,
    };
    let name = st
        .create(&s, &r, SnapshotKind::Manual, "Cadangan manual", 100)
        .unwrap();
    assert_eq!(name, "snap-0000000001.mss");
    let snap = st.load(&name).unwrap();
    let kinds: Vec<_> = snap.items.iter().map(|(k, _)| *k).collect();
    assert_eq!(
        kinds,
        [
            ItemKind::Meta,
            ItemKind::ActiveConfig,
            ItemKind::AppSettings,
            ItemKind::ApoDll,
            ItemKind::MicGain,
            ItemKind::ApoRegistration
        ]
    );
    assert_eq!(snap.meta.reason, "Cadangan manual");
    assert_eq!(st.list().unwrap().len(), 1);
}

#[test]
fn retention_keeps_ten_plus_locked() {
    let st = store();
    let s = state_with("A", 0.5);
    let r = MemRegistry::default();
    st.create(
        &s,
        &r,
        SnapshotKind::PreInstall,
        "Sebelum pemasangan APO",
        1,
    )
    .unwrap();
    for i in 0..25 {
        st.create(&s, &r, SnapshotKind::Auto, "Preset diubah", 10 + i)
            .unwrap();
        if i == 3 {
            st.mark_last_good("snap-0000000004.mss", 20).unwrap();
        }
    }
    let names = st.storage().list().unwrap();
    let regular: Vec<_> = names.iter().filter(|n| n.starts_with("snap-")).collect();
    assert_eq!(regular.len(), RETAIN_REGULAR);
    assert_eq!(regular[0], "snap-0000000016.mss");
    assert!(names.contains(&LAST_GOOD_FILE.to_string()));
    assert!(names.contains(&PRE_INSTALL_FILE.to_string()));
    // Sebelum-pemasangan tidak ditimpa otomatis.
    assert!(matches!(
        st.create(&s, &r, SnapshotKind::PreInstall, "lagi", 99),
        Err(BackupError::AlreadyExists(_))
    ));
    assert_eq!(st.list().unwrap().len(), RETAIN_REGULAR + 2);
}

#[test]
fn corrupted_truncated_and_mismatched_are_refused() {
    let st = store();
    let s = state_with("A", 0.5);
    let r = MemRegistry::default();
    for _ in 0..3 {
        st.create(&s, &r, SnapshotKind::Auto, "x", 5).unwrap();
    }
    st.storage()
        .corrupt("snap-0000000001.mss", |b| b.truncate(b.len() / 2));
    st.storage().corrupt("snap-0000000002.mss", |b| {
        let i = b.len() / 2;
        b[i] ^= 0xff;
    });
    st.storage().corrupt("snap-0000000003.mss", |b| {
        b[..8].copy_from_slice(b"XXXXXXXX")
    });
    let mut target = MemState::default();
    let mut reg = MemRegistry::default();
    for n in [
        "snap-0000000001.mss",
        "snap-0000000002.mss",
        "snap-0000000003.mss",
    ] {
        assert!(matches!(st.load(n), Err(BackupError::Corrupt(_))), "{n}");
        assert!(st
            .restore(n, &mut target, &mut reg, RestoreOptions::default(), 9)
            .is_err());
    }
    // Tidak ada yang tertulis ke tujuan.
    assert!(target.items.is_empty() && reg.data.is_none());
    // Daftar tetap bisa ditampilkan; yang rusak bertanda meta None.
    let list = st.list().unwrap();
    assert_eq!(list.iter().filter(|i| i.meta.is_none()).count(), 3);
}

#[test]
fn invalid_inner_item_blocks_whole_restore() {
    // Snapshot dengan checksum benar tetapi isi preset tidak sah (misalnya
    // dibuat oleh versi rusak): pemulihan ditolak seluruhnya.
    let st = store();
    let meta = br#"{"format":"micstudio-snapshot-meta","version":1,"created_unix":1,"kind":"auto","reason":"x","app_version":"0"}"#;
    let bad_active = br#"{"format":"micstudio-active","version":1,"effects_enabled":true,"preset":{"format":"micstudio-preset","version":1,"name":"x","gain_db":99}}"#;
    let bytes = backup::container::encode(&[
        (ItemKind::Meta, meta.to_vec()),
        (ItemKind::ActiveConfig, bad_active.to_vec()),
        (
            ItemKind::MicGain,
            serde_json::to_vec(&MicGain::new(0.2).unwrap()).unwrap(),
        ),
    ])
    .unwrap();
    st.storage()
        .write_atomic("snap-0000000001.mss", &bytes)
        .unwrap();
    let mut target = MemState::default();
    let mut reg = MemRegistry::default();
    let e = st
        .restore(
            "snap-0000000001.mss",
            &mut target,
            &mut reg,
            RestoreOptions::default(),
            2,
        )
        .unwrap_err();
    assert!(matches!(e, BackupError::InvalidItem(_)), "{e}");
    assert!(target.items.is_empty());
}

#[test]
fn folder_full_leaves_existing_backups_intact() {
    let st = store();
    let s = state_with("A", 0.5);
    let r = MemRegistry::default();
    st.create(&s, &r, SnapshotKind::Auto, "pertama", 1).unwrap();
    let before = st.storage().list().unwrap();
    let used = st.storage().used();
    st.storage().quota.set(Some(used + 100));
    let e = st
        .create(&s, &r, SnapshotKind::Auto, "kedua", 2)
        .unwrap_err();
    assert!(matches!(e, BackupError::Io(ref io) if io.kind() == io::ErrorKind::StorageFull));
    assert_eq!(st.storage().list().unwrap(), before);
    st.load(&before[0]).unwrap();
    // Pemulihan dengan snapshot_before juga gagal bersih saat disk penuh,
    // tanpa menulis apa pun ke tujuan.
    let mut target = MemState::default();
    let mut reg = MemRegistry::default();
    assert!(st
        .restore(
            &before[0],
            &mut target,
            &mut reg,
            RestoreOptions::default(),
            3
        )
        .is_err());
    assert!(target.items.is_empty());
}

#[test]
fn repeated_restore_is_idempotent() {
    let st = store();
    let good = state_with("Baik", 0.8);
    let r = MemRegistry {
        data: Some(registration(1)),
        deny: false,
    };
    let name = st
        .create(&good, &r, SnapshotKind::Manual, "baik", 10)
        .unwrap();
    st.mark_last_good(&name, 11).unwrap();

    let mut current = state_with("Rusak", 0.1);
    let mut reg = MemRegistry {
        data: Some(registration(9)),
        deny: false,
    };
    for i in 0..15 {
        let rep = st
            .restore_last_good(&mut current, &mut reg, 100 + i)
            .unwrap();
        assert!(rep.is_complete(), "{:?}", rep.failed);
        assert_eq!(current.items, good.items);
        assert_eq!(reg.data, r.data);
    }
    // Snapshot "sebelum pemulihan" tidak pernah menggeser terakhir-baik.
    assert!(st.load(LAST_GOOD_FILE).is_ok());
    assert!(st.storage().list().unwrap().len() <= RETAIN_REGULAR + 1);
}

#[test]
fn registry_permission_denied_is_reported_not_hidden() {
    let st = store();
    let s = state_with("A", 0.5);
    let r = MemRegistry {
        data: Some(registration(1)),
        deny: false,
    };
    let name = st.create(&s, &r, SnapshotKind::Manual, "m", 1).unwrap();
    let mut target = MemState::default();
    let mut reg = MemRegistry {
        data: None,
        deny: true,
    };
    let rep = st
        .restore(&name, &mut target, &mut reg, RestoreOptions::default(), 2)
        .unwrap();
    assert!(!rep.is_complete());
    assert_eq!(rep.failed.len(), 1);
    assert_eq!(rep.failed[0].0, ItemKind::ApoRegistration);
    assert!(rep.restored.contains(&ItemKind::ActiveConfig));
    // Tanpa registri dan DLL bila diminta.
    let rep = st
        .restore(
            &name,
            &mut target,
            &mut reg,
            RestoreOptions {
                registry: false,
                dll: false,
                snapshot_before: false,
            },
            3,
        )
        .unwrap();
    assert!(rep.is_complete());
    assert_eq!(rep.skipped, [ItemKind::ApoDll, ItemKind::ApoRegistration]);
}

#[test]
fn invalid_source_items_are_not_backed_up() {
    let st = store();
    let mut s = state_with("A", 0.5);
    s.items
        .insert(ItemKind::AppSettings as u8, b"{rusak".to_vec());
    let r = MemRegistry {
        data: Some(b"bukan json".to_vec()),
        deny: false,
    };
    let name = st.create(&s, &r, SnapshotKind::Auto, "x", 1).unwrap();
    let kinds: Vec<_> = st
        .load(&name)
        .unwrap()
        .items
        .iter()
        .map(|(k, _)| *k)
        .collect();
    assert!(!kinds.contains(&ItemKind::AppSettings));
    assert!(!kinds.contains(&ItemKind::ApoRegistration));
}

#[test]
fn bad_reason_is_rejected() {
    let st = store();
    let s = MemState::default();
    let r = MemRegistry::default();
    assert!(st
        .create(&s, &r, SnapshotKind::Auto, "a\u{0007}", 1)
        .is_err());
    assert!(st
        .create(&s, &r, SnapshotKind::Auto, &"x".repeat(201), 1)
        .is_err());
}

#[test]
fn real_folder_storage_and_export() {
    let dir: PathBuf =
        std::env::temp_dir().join(format!("micstudio-backup-it-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let st = BackupStore::new(DirStorage::open(&dir.join("backups")).unwrap(), "0.1.0");
    let mut fs_state = FolderState::new(&dir.join("programdata")).unwrap();
    let mut reg = FolderRegistry::new(&dir.join("registry.json"));
    // Isi kondisi awal lewat FolderState.
    for (k, v) in state_with("Folder", 0.7).items {
        fs_state
            .write_item(ItemKind::from_u8(k).unwrap(), &v)
            .unwrap();
    }
    reg.import_apo_registration(&registration(3)).unwrap();
    let name = st
        .create(&fs_state, &reg, SnapshotKind::Manual, "m", 1)
        .unwrap();
    let out = dir.join("ekspor.mss");
    st.export(&name, &out).unwrap();
    assert_eq!(
        std::fs::read(&out).unwrap(),
        std::fs::read(dir.join("backups").join(&name)).unwrap()
    );
    // Ubah kondisi, lalu pulihkan.
    fs_state
        .write_item(
            ItemKind::MicGain,
            &serde_json::to_vec(&MicGain::new(0.1).unwrap()).unwrap(),
        )
        .unwrap();
    reg.deny_writes = true;
    let rep = st
        .restore(&name, &mut fs_state, &mut reg, RestoreOptions::default(), 2)
        .unwrap();
    assert_eq!(rep.failed.len(), 1, "registri ditolak (simulasi non-admin)");
    let g: MicGain =
        serde_json::from_slice(&fs_state.read_item(ItemKind::MicGain).unwrap().unwrap()).unwrap();
    assert_eq!(g.scalar, 0.7);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn last_good_policy() {
    let p = LastGoodPolicy::default();
    assert!(!p.should_mark(100, 0, 0));
    assert!(p.should_mark(7 * 24 * 3600, 0, 0));
    assert!(!p.should_mark(30 * 24 * 3600, 0, 1));
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 1000, ..ProptestConfig::default() })]

    #[test]
    fn decoder_never_panics_on_random(bytes in prop::collection::vec(any::<u8>(), 0..4096)) {
        let _ = backup::container::decode(&bytes);
    }

    #[test]
    fn decoder_never_panics_on_mutated(flips in prop::collection::vec((any::<usize>(), any::<u8>()), 1..8),
                                       cut in any::<usize>()) {
        let st = store();
        let s = state_with("F", 0.3);
        let r = MemRegistry { data: Some(registration(2)), deny: false };
        let name = st.create(&s, &r, SnapshotKind::Auto, "f", 1).unwrap();
        let mut b = st.storage().read(&name, usize::MAX).unwrap();
        let len = b.len();
        for (i, x) in flips {
            b[i % len] ^= x | 1;
        }
        b.truncate(len - cut % 64);
        prop_assert!(backup::container::decode(&b).is_err());
    }
}
