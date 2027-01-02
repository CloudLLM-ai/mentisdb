//! Restoring a chain written in an older format keeps the original and upgrades it.

use mentisdb::backup::{
    create_backup, restore_backup_with_report, BackupOptions, RestoreOptions, RestoreOutcome,
};
use mentisdb::migration::fixtures::{
    expected_after_migration, semantic_chain, write_fixture, FixtureFormat,
};
use mentisdb::{chain_storage_filename, MentisDb, StorageAdapterKind, ThoughtType};
use std::path::Path;

const KEY: &str = "demo";

fn holds_a_file_with(dir: &Path, bytes: &[u8]) -> bool {
    std::fs::read_dir(dir).unwrap().any(|entry| {
        let path = entry.unwrap().path();
        if path.is_dir() {
            holds_a_file_with(&path, bytes)
        } else {
            std::fs::read(path).unwrap() == bytes
        }
    })
}

#[test]
fn an_old_chain_is_restored_with_its_original_kept() {
    let formats = FixtureFormat::ALL
        .into_iter()
        .filter(|format| !format.is_current() && !format.is_jsonl());
    for format in formats {
        for used in [false, true] {
            let tmp = tempfile::tempdir().unwrap();
            let (source, target) = (tmp.path().join("source"), tmp.path().join("target"));
            std::fs::create_dir_all(&source).unwrap();
            let file = chain_storage_filename(KEY, StorageAdapterKind::Binary);
            write_fixture(&source.join(&file), format, &semantic_chain(8)).unwrap();
            let original = std::fs::read(source.join(&file)).unwrap();
            let archive = tmp.path().join("old.mentis");
            create_backup(&BackupOptions {
                source_dir: source,
                output_path: Some(archive.clone()),
                flush_before_backup: false,
                include_tls: false,
            })
            .unwrap();
            if used {
                MentisDb::open_with_key(&target, "other")
                    .unwrap()
                    .append("a", ThoughtType::Insight, "already here")
                    .unwrap();
            }

            let report = restore_backup_with_report(
                archive,
                target.clone(),
                RestoreOptions { overwrite: false },
            )
            .unwrap();

            let label = format!("{format:?}, used directory: {used}");
            assert_eq!(report.chains.len(), 1, "{label}");
            assert_eq!(
                report.chains[0].outcome,
                RestoreOutcome::Restored,
                "{label}"
            );
            let restored = MentisDb::open_with_key(&target, KEY).unwrap();
            let expected = expected_after_migration(format, &semantic_chain(8));
            assert_eq!(
                serde_json::to_value(restored.thoughts()).unwrap(),
                serde_json::to_value(&expected).unwrap(),
                "{label}"
            );
            assert!(
                holds_a_file_with(&target, &original),
                "{label}: the original is not kept"
            );
        }
    }
}
