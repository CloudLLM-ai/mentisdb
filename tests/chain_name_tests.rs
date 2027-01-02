//! A chain whose key holds other characters than letters, digits, `-` and `_`
//! keeps its name and its own side files, also when an earlier version made it.

use mentisdb::backup::{create_backup, restore_backup, BackupOptions, RestoreOptions};
use mentisdb::{
    chain_storage_filename, deregister_chain, load_registered_chains, MentisDb, PublicKeyAlgorithm,
    StorageAdapterKind, ThoughtType,
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const KIND: StorageAdapterKind = StorageAdapterKind::Binary;
/// Two keys that versions up to 0.15.0 filed under the same side files.
const SPACED: &str = "team notes";
const UNDER: &str = "team_notes";

fn open(dir: &Path, key: &str) -> MentisDb {
    MentisDb::open_with_key_and_storage_kind(dir, key, KIND).unwrap()
}

fn stem(key: &str) -> String {
    let file = chain_storage_filename(key, KIND);
    file.strip_suffix(".tcbin").unwrap().to_string()
}

fn contents(chain: &MentisDb) -> Vec<&str> {
    chain
        .thoughts()
        .iter()
        .map(|thought| thought.content.as_str())
        .collect()
}

fn described(chain: &MentisDb) -> Option<&str> {
    chain.get_agent("red")?.description.as_deref()
}

fn listed(dir: &Path) -> Vec<String> {
    load_registered_chains(dir)
        .unwrap()
        .chains
        .into_keys()
        .collect()
}

/// A data directory as 0.15.0 left it, holding the chains of `keys`: each has
/// its own chain file, and the side files and the registry entry are under
/// `team_notes`, written last by the last of them.
fn old_folder(dir: &Path, keys: &[&str]) {
    std::fs::create_dir_all(dir).unwrap();
    let shared = stem(UNDER);
    let mut registry = None;
    for key in keys {
        let made = tempfile::tempdir().unwrap();
        let mut chain = open(made.path(), "made");
        chain
            .upsert_agent("red", None, None, Some("the reviewer"), None)
            .unwrap();
        let public = ed25519_dalek::SigningKey::from_bytes(&[3; 32]).verifying_key();
        chain
            .add_agent_key_as_operator(
                "red",
                "red-1",
                PublicKeyAlgorithm::Ed25519,
                public.to_bytes().to_vec(),
            )
            .unwrap();
        chain
            .append("red", ThoughtType::Insight, &format!("in {key}"))
            .unwrap();
        drop(chain);

        let file = dir.join(chain_storage_filename(key, KIND));
        std::fs::copy(
            made.path().join(chain_storage_filename("made", KIND)),
            &file,
        )
        .unwrap();
        std::fs::copy(
            made.path().join(format!("{}.agents.json", stem("made"))),
            dir.join(format!("{shared}.agents.json")),
        )
        .unwrap();
        let mut made = load_registered_chains(made.path()).unwrap();
        let mut entry = made.chains.remove("made").unwrap();
        entry.chain_key = UNDER.into();
        entry.storage_location = file.display().to_string();
        made.chains.insert(UNDER.into(), entry);
        registry = Some(made);
    }
    std::fs::write(
        dir.join("mentisdb-registry.json"),
        serde_json::to_vec(&registry.unwrap()).unwrap(),
    )
    .unwrap();
}

fn assert_whole(dir: &Path, key: &str, label: &str) {
    let chain = open(dir, key);
    assert_eq!(contents(&chain), [format!("in {key}")], "{label}: {key}");
    assert_eq!(described(&chain), Some("the reviewer"), "{label}: {key}");
}

#[test]
fn old_twins_open_with_their_own_thoughts_and_agents_in_either_order() {
    for order in [[SPACED, UNDER], [UNDER, SPACED]] {
        let dir = tempfile::tempdir().unwrap();
        old_folder(dir.path(), &[UNDER, SPACED]);
        for key in order {
            assert_whole(dir.path(), key, "first");
        }
        assert_eq!(listed(dir.path()), [SPACED, UNDER]);
        for key in order {
            assert_whole(dir.path(), key, "again");
        }
    }
}

#[test]
fn an_old_chain_is_not_opened_as_empty_under_its_listed_name() {
    let dir = tempfile::tempdir().unwrap();
    old_folder(dir.path(), &[SPACED]);

    let error = MentisDb::open_with_key(dir.path(), UNDER)
        .err()
        .expect("the name of another chain's file")
        .to_string();

    assert!(
        error.contains(&chain_storage_filename(SPACED, KIND)),
        "{error}"
    );
    assert!(!dir
        .path()
        .join(chain_storage_filename(UNDER, KIND))
        .exists());
    assert_whole(dir.path(), SPACED, "by its name");
    assert_eq!(listed(dir.path()), [SPACED]);
}

#[test]
fn a_new_chain_takes_nothing_from_the_one_whose_file_name_it_shares() {
    let dir = tempfile::tempdir().unwrap();
    old_folder(dir.path(), &[UNDER]);

    let chain = open(dir.path(), SPACED);

    assert_eq!(chain.thoughts().len(), 0);
    assert_eq!(described(&chain), None);
}

#[test]
fn deleting_either_twin_leaves_the_other_whole() {
    for (gone, kept) in [(UNDER, SPACED), (SPACED, UNDER)] {
        for reopened_first in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            old_folder(dir.path(), &[SPACED, UNDER]);
            if reopened_first {
                assert_whole(dir.path(), kept, "before");
            }
            assert_whole(dir.path(), gone, "before");

            deregister_chain(dir.path(), gone).unwrap();
            deregister_chain(dir.path(), gone).unwrap();

            let label = format!("{gone} gone, {kept} reopened first: {reopened_first}");
            assert!(
                !dir.path().join(chain_storage_filename(gone, KIND)).exists(),
                "{label}"
            );
            assert_whole(dir.path(), kept, &label);
            assert_eq!(listed(dir.path()), [kept], "{label}");
        }
    }
}

/// The plain name is deleted while its twin has not been opened since the
/// upgrade, and is still only known by the shared side files.
#[test]
fn a_delete_before_the_twin_is_reopened_keeps_its_agents() {
    let dir = tempfile::tempdir().unwrap();
    old_folder(dir.path(), &[SPACED, UNDER]);

    deregister_chain(dir.path(), UNDER).unwrap();

    assert_whole(dir.path(), SPACED, "after the delete");
}

#[test]
fn old_twins_are_restored_under_their_names() {
    for used in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let (source, target) = (tmp.path().join("source"), tmp.path().join("target"));
        old_folder(&source, &[SPACED, UNDER]);
        let archive = tmp.path().join("old.mentis");
        create_backup(&BackupOptions {
            source_dir: source,
            output_path: Some(archive.clone()),
            flush_before_backup: false,
            include_tls: false,
        })
        .unwrap();
        if used {
            open(&target, "other")
                .append("a", ThoughtType::Insight, "already here")
                .unwrap();
        }

        restore_backup(archive, target.clone(), RestoreOptions { overwrite: false }).unwrap();

        for key in [SPACED, UNDER] {
            assert_whole(&target, key, &format!("used directory: {used}"));
        }
    }
}

/// The side files travel with a restore even when the archive holds no chain of
/// the name they are filed under.
#[test]
fn an_old_chain_restored_alone_keeps_its_agents() {
    let tmp = tempfile::tempdir().unwrap();
    let (source, target) = (tmp.path().join("source"), tmp.path().join("target"));
    old_folder(&source, &[SPACED]);
    let archive = tmp.path().join("old.mentis");
    create_backup(&BackupOptions {
        source_dir: source,
        output_path: Some(archive.clone()),
        flush_before_backup: false,
        include_tls: false,
    })
    .unwrap();
    open(&target, "other")
        .append("a", ThoughtType::Insight, "already here")
        .unwrap();

    restore_backup(archive, target.clone(), RestoreOptions { overwrite: false }).unwrap();

    assert_whole(&target, SPACED, "restored alone");
}

fn archive_of(source: PathBuf, into: &Path) -> PathBuf {
    let path = into.join("old.mentis");
    create_backup(&BackupOptions {
        source_dir: source,
        output_path: Some(path.clone()),
        flush_before_backup: false,
        include_tls: false,
    })
    .unwrap();
    path
}

#[test]
fn restoring_an_old_chain_leaves_the_local_twin_s_agents_alone() {
    for overwrite in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let (source, target) = (tmp.path().join("source"), tmp.path().join("target"));
        old_folder(&source, &[SPACED]);
        {
            let mut local = open(&target, UNDER);
            local
                .upsert_agent("red", None, None, Some("the local one"), None)
                .unwrap();
            local.append("red", ThoughtType::Insight, "local").unwrap();
        }
        let agents = target.join(format!("{}.agents.json", stem(UNDER)));
        let local = std::fs::read(&agents).unwrap();

        restore_backup(
            archive_of(source, tmp.path()),
            target.clone(),
            RestoreOptions { overwrite },
        )
        .unwrap();

        let label = format!("overwrite: {overwrite}");
        assert_eq!(std::fs::read(&agents).unwrap(), local, "{label}");
        assert_whole(&target, SPACED, &label);
        let restored = open(&target, SPACED);
        let keys = &restored.get_agent("red").unwrap().public_keys;
        assert_eq!(keys.len(), 1, "{label}");
        assert_eq!(keys[0].key_id, "red-1", "{label}");
    }
}

#[test]
fn a_damaged_twin_takes_no_agents_from_an_old_chain_in_a_restore() {
    for used in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let (source, target) = (tmp.path().join("source"), tmp.path().join("target"));
        old_folder(&source, &[UNDER, SPACED]);
        let damaged = source.join(chain_storage_filename(UNDER, KIND));
        let mut bytes = std::fs::read(&damaged).unwrap();
        let at = bytes
            .windows(13)
            .position(|window| window == b"in team_notes")
            .unwrap();
        bytes[at] = b'I';
        std::fs::write(&damaged, bytes).unwrap();
        if used {
            open(&target, "other")
                .append("a", ThoughtType::Insight, "already here")
                .unwrap();
        }

        let restored = restore_backup(
            archive_of(source, tmp.path()),
            target.clone(),
            RestoreOptions { overwrite: false },
        );

        let label = format!("used directory: {used}");
        assert!(restored.is_err(), "{label}");
        assert!(!target.join(chain_storage_filename(UNDER, KIND)).exists());
        assert_whole(&target, SPACED, &label);
    }
}

/// Restored into an empty folder it is listed as `team_notes`, with side files
/// under its own file's stem.
#[test]
fn deleting_a_restored_old_chain_by_its_listed_name_leaves_none_of_its_files() {
    let tmp = tempfile::tempdir().unwrap();
    let (source, target) = (tmp.path().join("source"), tmp.path().join("target"));
    old_folder(&source, &[SPACED]);
    restore_backup(
        archive_of(source, tmp.path()),
        target.clone(),
        RestoreOptions { overwrite: false },
    )
    .unwrap();
    assert_eq!(listed(&target), [UNDER]);

    deregister_chain(&target, UNDER).unwrap();

    let left: Vec<String> = files(&target)
        .into_keys()
        .filter(|name| name.starts_with(&stem(SPACED)))
        .collect();
    assert_eq!(left, Vec::<String>::new());
}

#[cfg(feature = "server")]
mod merging {
    use super::*;
    use mcp::ToolProtocol;
    use mentisdb::server::{MentisDbMcpProtocol, MentisDbService, MentisDbServiceConfig};
    use std::sync::Arc;

    fn service(dir: &Path) -> Arc<MentisDbService> {
        Arc::new(MentisDbService::new(MentisDbServiceConfig::new(
            dir.into(),
            "default",
            KIND,
        )))
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn merging_either_twin_leaves_the_other_whole() {
        for (gone, kept) in [(UNDER, SPACED), (SPACED, UNDER)] {
            for (reopened_first, restart) in [(false, false), (true, false), (true, true)] {
                let dir = tempfile::tempdir().unwrap();
                old_folder(dir.path(), &[SPACED, UNDER]);
                open(dir.path(), "target")
                    .append("red", ThoughtType::Insight, "there")
                    .unwrap();
                let mut daemon = service(dir.path());
                if reopened_first {
                    daemon.existing_chain_handle(kept).await.unwrap();
                }
                if restart {
                    daemon = service(dir.path());
                }

                MentisDbMcpProtocol::new(Arc::clone(&daemon))
                    .execute(
                        "mentisdb_merge_chains",
                        serde_json::json!({"source_chain_key": gone, "target_chain_key": "target"}),
                    )
                    .await
                    .unwrap();
                drop(daemon);

                let label = format!("{gone} merged, reopened: {reopened_first}, {restart}");
                assert_eq!(
                    contents(&open(dir.path(), "target")),
                    ["there".to_string(), format!("in {gone}")],
                    "{label}"
                );
                assert_whole(dir.path(), kept, &label);
                assert_eq!(listed(dir.path()), ["target", kept], "{label}");
            }
        }
    }

    #[tokio::test]
    async fn a_relation_that_uses_the_full_name_follows_the_merge() {
        use mentisdb::{ThoughtInput, ThoughtRelation, ThoughtRelationKind};
        let dir = tempfile::tempdir().unwrap();
        open(dir.path(), "target")
            .append("red", ThoughtType::Insight, "there")
            .unwrap();
        {
            let mut source = open(dir.path(), SPACED);
            let old = source
                .append("red", ThoughtType::Insight, "old")
                .unwrap()
                .id;
            let mut relation = ThoughtRelation::new(ThoughtRelationKind::Supersedes, old);
            relation.chain_key = Some(SPACED.into());
            let mut newer = ThoughtInput::new(ThoughtType::Correction, "newer");
            newer.relations = vec![relation];
            source.append_thought("red", newer).unwrap();
        }

        MentisDbMcpProtocol::new(service(dir.path()))
            .execute(
                "mentisdb_merge_chains",
                serde_json::json!({"source_chain_key": SPACED, "target_chain_key": "target"}),
            )
            .await
            .unwrap();

        let target = open(dir.path(), "target");
        let [_, old, newer] = target.thoughts() else {
            panic!("three thoughts");
        };
        assert_eq!(newer.relations[0].target_id, old.id);
        assert_eq!(newer.relations[0].chain_key, None);
    }

    /// `team_notes` is the name of another chain here, not the filed name of the
    /// chain being merged: the relation still points there afterwards.
    #[tokio::test]
    async fn a_relation_to_the_twin_survives_a_merge() {
        use mentisdb::{ThoughtInput, ThoughtRelation, ThoughtRelationKind};
        let dir = tempfile::tempdir().unwrap();
        open(dir.path(), "target")
            .append("red", ThoughtType::Insight, "there")
            .unwrap();
        let theirs = open(dir.path(), UNDER)
            .append("red", ThoughtType::Insight, "theirs")
            .unwrap()
            .id;
        {
            let mut source = open(dir.path(), SPACED);
            let mut relation = ThoughtRelation::new(ThoughtRelationKind::References, theirs);
            relation.chain_key = Some(UNDER.into());
            let mut mine = ThoughtInput::new(ThoughtType::Insight, "mine");
            mine.relations = vec![relation];
            source.append_thought("red", mine).unwrap();
        }

        MentisDbMcpProtocol::new(service(dir.path()))
            .execute(
                "mentisdb_merge_chains",
                serde_json::json!({"source_chain_key": SPACED, "target_chain_key": "target"}),
            )
            .await
            .unwrap();

        let target = open(dir.path(), "target");
        let relations = &target.thoughts()[1].relations;
        assert_eq!(relations.len(), 1);
        assert_eq!(relations[0].chain_key.as_deref(), Some(UNDER));
        assert_eq!(relations[0].target_id, theirs);
    }
}

#[test]
fn a_chain_keeps_its_name_in_the_list_and_through_a_restore() {
    let tmp = tempfile::tempdir().unwrap();
    let (source, target) = (tmp.path().join("source"), tmp.path().join("target"));
    open(&source, SPACED)
        .append("red", ThoughtType::Insight, "in team notes")
        .unwrap();
    assert_eq!(listed(&source), [SPACED]);
    let archive = tmp.path().join("new.mentis");
    create_backup(&BackupOptions {
        source_dir: source,
        output_path: Some(archive.clone()),
        flush_before_backup: false,
        include_tls: false,
    })
    .unwrap();

    restore_backup(archive, target.clone(), RestoreOptions { overwrite: false }).unwrap();

    assert_eq!(listed(&target), [SPACED]);
    assert_eq!(contents(&open(&target, SPACED)), ["in team notes"]);
}

fn files(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap())
        .filter(|entry| entry.file_type().unwrap().is_file())
        .map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            (name, std::fs::read(entry.path()).unwrap())
        })
        // The registry records when each entry was last written.
        .filter(|(name, _)| name != "mentisdb-registry.json")
        .collect()
}

#[test]
fn chains_with_plain_names_are_left_byte_for_byte() {
    let dir = tempfile::tempdir().unwrap();
    for key in ["alpha", "beta-2", "team_notes"] {
        open(dir.path(), key)
            .append("red", ThoughtType::Insight, key)
            .unwrap();
    }
    let before = files(dir.path());

    for key in ["alpha", "beta-2", "team_notes"] {
        drop(open(dir.path(), key));
    }
    assert_eq!(listed(dir.path()), ["alpha", "beta-2", "team_notes"]);

    assert_eq!(files(dir.path()), before);
}
