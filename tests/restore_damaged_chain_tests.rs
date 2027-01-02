//! Restoring with chains that cannot be read, in the archive or on disk.

use mentisdb::backup::{create_backup, restore_backup, BackupOptions, RestoreOptions};
use mentisdb::{chain_storage_filename, MentisDb, StorageAdapterKind, ThoughtType};
use std::path::{Path, PathBuf};

const KIND: StorageAdapterKind = StorageAdapterKind::Binary;

fn open(dir: &Path, key: &str) -> MentisDb {
    MentisDb::open_with_key_and_storage_kind(dir, key, KIND).unwrap()
}

/// A chain of three thoughts that name `dir`'s owner.
fn save(dir: &Path, key: &str, owner: &str) {
    let mut chain = open(dir, key);
    for n in 1..=3 {
        let text = format!("{owner}-thought-{n}");
        chain.append("a", ThoughtType::Insight, &text).unwrap();
    }
}

/// Change one character of the first thought, so that its hash no longer matches.
fn damage(dir: &Path, key: &str) {
    let path = dir.join(chain_storage_filename(key, KIND));
    let mut bytes = std::fs::read(&path).unwrap();
    let at = bytes
        .windows(9)
        .position(|window| window == b"thought-1")
        .unwrap();
    bytes[at] = b'T';
    std::fs::write(&path, bytes).unwrap();
    assert!(MentisDb::open_with_key(dir, key).is_err());
}

fn archive(source: &Path, into: &Path) -> PathBuf {
    let path = into.join("snapshot.mentis");
    create_backup(&BackupOptions {
        source_dir: source.into(),
        output_path: Some(path.clone()),
        flush_before_backup: false,
        include_tls: false,
    })
    .unwrap();
    path
}

fn contents(dir: &Path, key: &str) -> Vec<String> {
    MentisDb::open_with_key(dir, key)
        .unwrap()
        .thoughts()
        .iter()
        .map(|thought| thought.content.clone())
        .collect()
}

const OVERWRITE: RestoreOptions = RestoreOptions { overwrite: true };

#[test]
fn a_chain_that_cannot_be_read_never_replaces_one_that_can() {
    let tmp = tempfile::tempdir().unwrap();
    let (source, target) = (tmp.path().join("source"), tmp.path().join("target"));
    save(&source, "notes", "backup");
    damage(&source, "notes");
    save(&target, "notes", "local");
    let local = contents(&target, "notes");

    let _ = restore_backup(archive(&source, tmp.path()), target.clone(), OVERWRITE);

    assert_eq!(contents(&target, "notes"), local);
}

#[test]
fn overwrite_keeps_a_copy_of_the_chain_it_replaces() {
    let tmp = tempfile::tempdir().unwrap();
    let (source, target) = (tmp.path().join("source"), tmp.path().join("target"));
    save(&source, "notes", "backup");
    save(&target, "notes", "local");
    damage(&target, "notes");
    let file = chain_storage_filename("notes", KIND);
    let replaced = std::fs::read(target.join(&file)).unwrap();

    restore_backup(archive(&source, tmp.path()), target.clone(), OVERWRITE).unwrap();

    assert_eq!(contents(&target, "notes")[0], "backup-thought-1");
    let copies: Vec<Vec<u8>> = std::fs::read_dir(target.join("restore-replaced"))
        .unwrap()
        .map(|folder| std::fs::read(folder.unwrap().path().join(&file)).unwrap())
        .collect();
    assert_eq!(copies, [replaced]);
}
