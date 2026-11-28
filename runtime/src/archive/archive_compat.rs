//! Host-only cross-version archive tests. Generate fixtures with the v0.2.7 archive code;
//! read those same bytes with the current code. The v1/v2 labels refer to the manifest format.
//!
//! Copy this module next to archive/tests.rs in both checkouts and declare it there with
//! `#[path = "archive_compat.rs"] mod archive_compat;`. Generate only in the old checkout:
//! `UCLONE_ARCHIVE_COMPAT_WRITE_DIR=/absolute/new-dir cargo test --manifest-path runtime/Cargo.toml --lib archive::tests::archive_compat::generate_historical_archive_fixtures -- --exact --ignored`
//! Read in the new checkout:
//! `UCLONE_ARCHIVE_COMPAT_FIXTURE_DIR=/absolute/new-dir cargo test --manifest-path runtime/Cargo.toml --lib archive::tests::archive_compat::restores_historical_archive_fixtures -- --exact`
//! With no read override, fixtures must be checked in under runtime/src/archive/compat-fixtures.
//! Runtime paths let the shared module compile in the historical checkout before fixtures exist.

#![cfg(target_os = "linux")]
#![allow(clippy::expect_used, clippy::unwrap_used)]

use super::*;

const WRITE_DIR: &str = "UCLONE_ARCHIVE_COMPAT_WRITE_DIR";
const FIXTURE_DIR: &str = "UCLONE_ARCHIVE_COMPAT_FIXTURE_DIR";
// Public dummy fixture passphrase, not read from the environment, age files, or Android.
const DUMMY_PASSPHRASE: &str = "uclone-v0.2.7-compat-test-not-a-secret";
const ACCOUNT_ID: &str = "account-0";

#[derive(Clone, Copy)]
struct Fixture {
    name: &'static str,
    profiled: bool,
    encrypted: bool,
}

const FIXTURES: [Fixture; 4] = [
    Fixture {
        name: "v1-plain.ucsbackup",
        profiled: false,
        encrypted: false,
    },
    Fixture {
        name: "v1-age.ucsbackup",
        profiled: false,
        encrypted: true,
    },
    Fixture {
        name: "v2-plain.ucsbackup",
        profiled: true,
        encrypted: false,
    },
    Fixture {
        name: "v2-age.ucsbackup",
        profiled: true,
        encrypted: true,
    },
];

impl Fixture {
    fn password(self) -> Option<String> {
        self.encrypted.then(|| DUMMY_PASSPHRASE.to_owned())
    }
}

#[derive(Clone, Copy)]
enum EntryData {
    Directory,
    File(&'static [u8]),
    Link(&'static str),
}

#[derive(Clone, Copy)]
struct Entry {
    path: &'static str,
    data: EntryData,
    mode: u32,
    mtime: u64,
}

impl Entry {
    const fn dir(path: &'static str, mode: u32, mtime: u64) -> Self {
        Self {
            path,
            data: EntryData::Directory,
            mode,
            mtime,
        }
    }

    const fn file(path: &'static str, bytes: &'static [u8], mode: u32, mtime: u64) -> Self {
        Self {
            path,
            data: EntryData::File(bytes),
            mode,
            mtime,
        }
    }

    fn stamp(self, root: &Path) {
        let path = root.join(self.path);
        let time = FileTime::from_unix_time(self.mtime as i64, 0);
        if matches!(self.data, EntryData::Link(_)) {
            filetime::set_symlink_file_times(path, time, time).unwrap();
        } else {
            fs::set_permissions(&path, fs::Permissions::from_mode(self.mode)).unwrap();
            filetime::set_file_mtime(path, time).unwrap();
        }
    }

    fn manifest_entry(self) -> ManifestEntry {
        let (kind, size, sha256, link_target) = match self.data {
            EntryData::Directory => (ManifestEntryKind::Directory, 0, None, None),
            EntryData::File(bytes) => (
                ManifestEntryKind::File,
                bytes.len() as u64,
                Some(format!("{:x}", Sha256::digest(bytes))),
                None,
            ),
            EntryData::Link(target) => {
                (ManifestEntryKind::Symlink, 0, None, Some(target.to_owned()))
            }
        };
        ManifestEntry {
            path: self.path.to_owned(),
            kind,
            size,
            sha256,
            link_target,
            mode: self.mode,
            mtime_seconds: self.mtime,
        }
    }
}

fn ce_entries(profiled: bool) -> Vec<Entry> {
    let mut entries = vec![
        Entry::dir("files", if profiled { 0o700 } else { 0o500 }, 42),
        Entry {
            path: "files/account-link",
            data: EntryData::Link("account.json"),
            mode: 0o777,
            mtime: 43,
        },
        Entry::file("files/account.json", b"account", 0o640, 44),
    ];
    if profiled {
        entries.extend([
            Entry::file("files/MSDK.mmap3", b"login-state", 0o600, 45),
            Entry::dir("files/UE4Game", 0o750, 46),
            Entry::dir("files/UE4Game/DeltaForce", 0o750, 47),
            Entry::dir("files/UE4Game/DeltaForce/DeltaForce", 0o750, 48),
            Entry::dir("files/UE4Game/DeltaForce/DeltaForce/Saved", 0o750, 49),
            Entry::dir(
                "files/UE4Game/DeltaForce/DeltaForce/Saved/Dolphin",
                0o750,
                50,
            ),
            Entry::dir(
                "files/UE4Game/DeltaForce/DeltaForce/Saved/Dolphin/1.2.3",
                0o750,
                51,
            ),
            Entry::file(
                "files/UE4Game/DeltaForce/DeltaForce/Saved/Dolphin/config.dat",
                b"account-related",
                0o640,
                52,
            ),
        ]);
    }
    entries.sort_unstable_by_key(|entry| entry.path);
    entries
}

const DE_ENTRIES: &[Entry] = &[
    Entry::dir("shared_prefs", 0o750, 53),
    Entry::file("shared_prefs/session.xml", b"session", 0o600, 54),
];

fn expected_manifest(fixture: Fixture, ce: &[Entry]) -> ArchiveManifest {
    fn domain(expected: &[Entry]) -> DomainManifest {
        let entries: Vec<_> = expected
            .iter()
            .map(|entry| entry.manifest_entry())
            .collect();
        DomainManifest {
            state: DomainState::Data,
            logical_size: entries.iter().map(|entry| entry.size).sum(),
            entries,
        }
    }
    let ce = domain(ce);
    let de = domain(DE_ENTRIES);
    ArchiveManifest {
        format_version: if fixture.profiled { 2 } else { 1 },
        package: "com.example.app".to_owned(),
        signing_kind: ArchiveSigningKind::Lineage,
        signing_sha256: vec!["a".repeat(64)],
        app_version: "1.0".to_owned(),
        app_version_code: fixture.profiled.then_some(2019),
        android_version: "17".to_owned(),
        device: "test".to_owned(),
        created_at_millis: 1,
        scope: ArchiveScope::Account,
        active_account_id: Some(ACCOUNT_ID.to_owned()),
        launch_after_reboot: false,
        logical_size: ce.logical_size + de.logical_size,
        accounts: vec![ArchiveAccountManifest {
            archive_account_id: ACCOUNT_ID.to_owned(),
            name: "系统原始空间".to_owned(),
            kind: ArchiveAccountKind::Base,
            source_slot: "base".to_owned(),
            ce,
            de,
        }],
        backup_type: fixture
            .profiled
            .then_some(ArchiveBackupType::ProfiledAccount),
        profile: fixture.profiled.then(|| ArchiveProfileManifest {
            id: "delta-force-cn-account-v1".to_owned(),
            revision: 1,
            rules_digest: "b".repeat(64),
            // cache (+file), Puffer (+2 dirs and file), Paks (+file).
            excluded_entries: 8,
            excluded_logical_size: 5 + 8192 + 4096,
        }),
    }
}

struct Scratch(tempfile::TempDir);

impl Scratch {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    fn path(&self) -> &Path {
        self.0.path()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // TempDir must be able to unlink children of the mode-0500 read-only fixture directory.
        for relative in ["source/ce/files", "restore/ce/files"] {
            let path = self.path().join(relative);
            if fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_dir()) {
                let _cleanup = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
            }
        }
    }
}

fn assert_wire_prefix(path: &Path, fixture: Fixture) {
    let mut prefix = [0; 9];
    File::open(path).unwrap().read_exact(&mut prefix).unwrap();
    assert_eq!(&prefix[..8], b"UCSBKP01", "{}", fixture.name);
    assert_eq!(prefix[8], u8::from(fixture.encrypted), "{}", fixture.name);
}

#[test]
#[ignore = "fixture generation only; requires an explicit fresh output directory and v0.2.7"]
fn generate_historical_archive_fixtures() {
    assert_eq!(
        env!("CARGO_PKG_VERSION"),
        "0.2.7",
        "use the historical checkout"
    );
    let dir =
        PathBuf::from(std::env::var_os(WRITE_DIR).expect("set UCLONE_ARCHIVE_COMPAT_WRITE_DIR"));
    assert!(
        dir.is_absolute(),
        "{WRITE_DIR} must be an absolute new directory path"
    );
    // Never write into an existing directory, including an existing symlink.
    fs::create_dir(&dir).expect("create fresh fixture output directory (parent must exist)");

    for fixture in FIXTURES {
        let root = Scratch::new();
        let mut backup = if fixture.profiled {
            profiled_request(root.path())
        } else {
            request(root.path(), false)
        };
        backup.password = fixture.password();
        let ce = ce_entries(fixture.profiled);
        for entry in &ce {
            entry.stamp(&backup.sources[0].ce_path);
        }
        for entry in DE_ENTRIES {
            entry.stamp(&backup.sources[0].de_path);
        }
        let output = backup.output_path.clone();
        let expected = expected_manifest(fixture, &ce);
        assert_eq!(create_backup(backup).unwrap(), expected, "{}", fixture.name);
        assert_wire_prefix(&output, fixture);
        File::create_new(dir.join(fixture.name))
            .unwrap()
            .write_all(&fs::read(output).unwrap())
            .unwrap();
    }
}

fn assert_restored_domain(root: &Path, entries: &[Entry]) {
    // Compare the complete tree, including absence of cache and excluded profile resources.
    fn walk(root: &Path, dir: &Path, paths: &mut Vec<PathBuf>) {
        for child in fs::read_dir(dir).unwrap() {
            let child = child.unwrap();
            let path = child.path();
            paths.push(path.strip_prefix(root).unwrap().to_path_buf());
            if child.file_type().unwrap().is_dir() {
                walk(root, &path, paths);
            }
        }
    }
    let mut actual = Vec::new();
    walk(root, root, &mut actual);
    actual.sort_unstable();
    let mut expected: Vec<_> = entries
        .iter()
        .map(|entry| PathBuf::from(entry.path))
        .collect();
    expected.sort_unstable();
    assert_eq!(actual, expected, "{}", root.display());
    for entry in entries {
        let path = root.join(entry.path);
        let metadata = fs::symlink_metadata(&path).unwrap();
        assert_eq!(metadata.mode() & 0o7777, entry.mode, "{}", entry.path);
        assert_eq!(metadata.mtime(), entry.mtime as i64, "{}", entry.path);
        match entry.data {
            EntryData::Directory => assert!(metadata.is_dir(), "{}", entry.path),
            EntryData::File(bytes) => {
                assert!(metadata.is_file(), "{}", entry.path);
                assert_eq!(fs::read(path).unwrap().as_slice(), bytes, "{}", entry.path);
            }
            EntryData::Link(target) => {
                assert!(metadata.file_type().is_symlink(), "{}", entry.path);
                assert_eq!(
                    fs::read_link(path).unwrap(),
                    Path::new(target),
                    "{}",
                    entry.path
                );
            }
        }
    }
}

fn restore_request(root: &Path, input_path: PathBuf, password: Option<String>) -> RestoreRequest {
    let ce_path = root.join("restore/ce");
    let de_path = root.join("restore/de");
    fs::create_dir_all(&ce_path).unwrap();
    fs::create_dir_all(&de_path).unwrap();
    RestoreRequest {
        input_path,
        password,
        destinations: vec![RestoreDestination {
            archive_account_id: ACCOUNT_ID.to_owned(),
            ce_path,
            de_path,
        }],
    }
}

#[test]
fn restores_historical_archive_fixtures() {
    let dir = std::env::var_os(FIXTURE_DIR).map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("src/archive/compat-fixtures"),
        PathBuf::from,
    );
    assert!(dir.is_absolute(), "{FIXTURE_DIR} must be absolute");
    for fixture in FIXTURES {
        let path = dir.join(fixture.name);
        assert!(
            fs::symlink_metadata(&path).is_ok_and(|metadata| metadata.is_file()),
            "missing regular historical fixture {} (set {FIXTURE_DIR} or install all four fixtures)",
            path.display(),
        );
        assert_wire_prefix(&path, fixture);
        if fixture.encrypted {
            assert!(matches!(
                inspect_backup(&path, None),
                Err(ArchiveError::PasswordRequired)
            ));
        }
        let ce = ce_entries(fixture.profiled);
        let expected = expected_manifest(fixture, &ce);
        let preview = inspect_backup(&path, fixture.password()).unwrap();
        assert_eq!(preview, expected, "preview: {}", fixture.name);

        let root = Scratch::new();
        let restore = restore_request(root.path(), path.clone(), fixture.password());
        let destination = restore.destinations[0].clone();
        assert_eq!(
            restore_backup(restore).unwrap(),
            preview,
            "restore: {}",
            fixture.name
        );
        assert_restored_domain(&destination.ce_path, &ce);
        assert_restored_domain(&destination.de_path, DE_ENTRIES);

        if !fixture.profiled && !fixture.encrypted {
            // Damage only a temporary copy; never rewrite the historical fixture itself.
            let bad_root = Scratch::new();
            let truncated = bad_root.path().join("truncated.ucsbackup");
            let bytes = fs::read(path).unwrap();
            fs::write(&truncated, &bytes[..bytes.len() / 2]).unwrap();
            let restore = restore_request(bad_root.path(), truncated, None);
            let destination = restore.destinations[0].clone();
            assert!(restore_backup(restore).is_err());
            assert!(fs::read_dir(destination.ce_path).unwrap().next().is_none());
            assert!(fs::read_dir(destination.de_path).unwrap().next().is_none());
        }
    }
}
