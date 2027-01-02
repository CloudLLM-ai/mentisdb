//! Deleting a chain removes its vector, overlay and checkpoint files, and no other chain's.

use ed25519_dalek::{Signer, SigningKey};
use mentisdb::access::AccessMode;
use mentisdb::audience::Audience;
use mentisdb::operator::{apply, OperatorIdentity, OperatorOp};
use mentisdb::search::LocalTextEmbeddingProvider;
use mentisdb::signing::{thought_payload_v2, to_hex, StoredSignature};
use mentisdb::{
    chain_storage_filename, deregister_chain, load_registered_chains, MentisDb, StorageAdapterKind,
    ThoughtInput, ThoughtType,
};
use std::path::Path;

const KIND: StorageAdapterKind = StorageAdapterKind::Binary;

fn open(dir: &Path, key: &str) -> MentisDb {
    MentisDb::open_with_key_and_storage_kind(dir, key, KIND).unwrap()
}

/// The part of the file name that all files of the chain share.
fn stem(key: &str) -> String {
    let file = chain_storage_filename(key, KIND);
    file.strip_suffix(&format!(".{}", KIND.file_extension()))
        .unwrap()
        .to_string()
}

/// Every file in `dir` that belongs to the chain, whatever its kind.
fn files_of(dir: &Path, key: &str) -> Vec<String> {
    let stem = stem(key);
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(&stem))
        .collect();
    names.sort();
    names
}

/// A chain with a real vector log, plus the derived files that need a crash, a large index or an
/// operator key to appear.
fn chain_with_derived_files(dir: &Path, key: &str) {
    let mut chain = open(dir, key);
    chain
        .append("alice", ThoughtType::Insight, "first")
        .unwrap();
    chain
        .manage_vector_sidecar(LocalTextEmbeddingProvider::new())
        .unwrap();
    for text in ["second", "third"] {
        chain.append("alice", ThoughtType::Insight, text).unwrap();
    }
    chain.flush().unwrap();
    drop(chain);

    let log = files_of(dir, key)
        .into_iter()
        .find(|name| name.ends_with(".json.wal"))
        .expect("appending to a chain with managed vectors writes a log");
    let index = log.strip_suffix(".json.wal").unwrap();
    let stem = stem(key);
    for name in [
        format!("{index}.hnsw.bin"),
        format!("{log}.compact.tmp"),
        format!("{stem}.auto_edges.bin"),
        format!("{stem}.verified.json"),
        format!("{stem}.verified.json.tmp"),
    ] {
        let path = dir.join(name);
        if !path.exists() {
            std::fs::write(path, b"derived").unwrap();
        }
    }
}

#[test]
fn deleting_a_chain_removes_all_its_files_and_no_other_chains() {
    let dir = tempfile::tempdir().unwrap();
    chain_with_derived_files(dir.path(), "demo");
    chain_with_derived_files(dir.path(), "demo-2");
    let kept = files_of(dir.path(), "demo-2");

    deregister_chain(dir.path(), "demo").unwrap();

    assert_eq!(files_of(dir.path(), "demo"), Vec::<String>::new());
    assert_eq!(files_of(dir.path(), "demo-2"), kept);
}

fn sign(chain: &MentisDb, key: &SigningKey, text: &str) -> ThoughtInput {
    let head = chain
        .thoughts()
        .last()
        .map(|t| t.hash.clone())
        .unwrap_or_default();
    let mut input = ThoughtInput::new(ThoughtType::Insight, text);
    let payload = thought_payload_v2("vault", "builder", &head, &input);
    input.signing_key_id = Some("b1".into());
    input.thought_signature = Some(StoredSignature::encode_v2(&key.sign(&payload).to_bytes()));
    input
}

#[test]
fn a_private_chain_made_again_after_a_delete_is_readable() {
    let dir = tempfile::tempdir().unwrap();
    let key = SigningKey::from_bytes(&[44u8; 32]);
    let operator = OperatorIdentity::load_or_create(dir.path()).unwrap();
    let mut chain = open(dir.path(), "vault");
    chain
        .append("alice", ThoughtType::Insight, "public")
        .unwrap();
    for op in [
        OperatorOp::SetMode {
            mode: AccessMode::Allowlist,
            keys: vec![],
        },
        OperatorOp::AllowKey {
            agent_id: "builder".into(),
            key_id: "b1".into(),
            public_key: to_hex(&key.verifying_key().to_bytes()),
        },
    ] {
        apply(&mut chain, &operator, &op).unwrap();
    }
    let input = sign(&chain, &key, "private");
    chain.append_thought("builder", input).unwrap();
    chain.flush().unwrap();
    drop(chain);
    // Opening it verifies the chain and writes the signed checkpoint.
    drop(open(dir.path(), "vault"));
    let checkpoint = format!("{}.verified.json", stem("vault"));
    assert!(dir.path().join(&checkpoint).exists());

    deregister_chain(dir.path(), "vault").unwrap();

    let mut again = open(dir.path(), "vault");
    again
        .append("alice", ThoughtType::Insight, "a new start")
        .unwrap();
    again.flush().unwrap();
    for chain in [again, open(dir.path(), "vault")] {
        assert!(!chain.verification().diverged_from_checkpoint);
        let seen: Vec<_> = chain
            .visible_thoughts(Audience::Authorized)
            .map(|t| t.content.as_str())
            .collect();
        assert_eq!(seen, ["a new start"]);
    }
}

/// The registry may name a file elsewhere: a copied data directory still points at the original.
/// A delete removes the chain's file here and leaves the other instance alone.
#[test]
fn a_delete_never_leaves_its_own_data_directory() {
    let original = tempfile::tempdir().unwrap();
    let mut chain = open(original.path(), "demo");
    chain.append("alice", ThoughtType::Insight, "kept").unwrap();
    chain.flush().unwrap();
    drop(chain);

    let copy = tempfile::tempdir().unwrap();
    for file in std::fs::read_dir(original.path()).unwrap() {
        let file = file.unwrap();
        if file.path().is_file() {
            std::fs::copy(file.path(), copy.path().join(file.file_name())).unwrap();
        }
    }
    let kept = files_of(original.path(), "demo");
    assert!(!kept.is_empty());

    deregister_chain(copy.path(), "demo").unwrap();

    assert_eq!(files_of(copy.path(), "demo"), Vec::<String>::new());
    assert_eq!(files_of(original.path(), "demo"), kept);
}

/// A recorded name that is not this chain's is not deleted, and the chain's own file is.
#[test]
fn a_delete_removes_only_the_chains_own_file() {
    let dir = tempfile::tempdir().unwrap();
    for key in ["demo", "other"] {
        let mut chain = open(dir.path(), key);
        chain.append("alice", ThoughtType::Insight, "kept").unwrap();
        chain.flush().unwrap();
    }
    let other = dir.path().join(chain_storage_filename("other", KIND));
    let notes = dir.path().join("notes.txt");
    std::fs::write(&notes, "mine").unwrap();
    let own = std::fs::read(dir.path().join(chain_storage_filename("demo", KIND))).unwrap();
    let registry = dir.path().join("mentisdb-registry.json");
    let entries: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&registry).unwrap()).unwrap();
    for wrong in [&notes, &other] {
        let mut entries = entries.clone();
        entries["chains"]["demo"]["storage_location"] = wrong.display().to_string().into();
        std::fs::write(&registry, entries.to_string()).unwrap();
        std::fs::write(dir.path().join(chain_storage_filename("demo", KIND)), &own).unwrap();

        deregister_chain(dir.path(), "demo").unwrap();

        assert!(wrong.exists());
        assert_eq!(files_of(dir.path(), "demo"), Vec::<String>::new());
    }
}

/// An earlier version registered a chain under the name its file has: `a/b` as
/// `a_b`. It is deleted under either name.
#[test]
fn a_delete_removes_the_file_of_a_key_with_special_characters() {
    let dir = tempfile::tempdir().unwrap();
    let mut chain = open(dir.path(), "a/b");
    chain.append("alice", ThoughtType::Insight, "kept").unwrap();
    chain.flush().unwrap();
    drop(chain);
    let file = dir.path().join(chain_storage_filename("a/b", KIND));
    assert!(file.exists());

    let chains = load_registered_chains(dir.path()).unwrap().chains;
    assert_eq!(chains.keys().collect::<Vec<_>>(), ["a/b"]);
    let bytes = std::fs::read(&file).unwrap();
    deregister_chain(dir.path(), "a/b").unwrap();
    assert!(!file.exists());

    // As an earlier version left it: no name file, listed as `a_b`.
    std::fs::write(&file, bytes).unwrap();
    let mut registry = chains.into_values().next().unwrap();
    registry.chain_key = "a_b".into();
    std::fs::write(
        dir.path().join("mentisdb-registry.json"),
        serde_json::json!({"version": 1, "chains": {"a_b": registry}}).to_string(),
    )
    .unwrap();
    deregister_chain(dir.path(), "a_b").unwrap();

    assert!(!file.exists());
}

/// Deleting a chain and saving to another both rewrite the registry; neither may undo the other.
#[test]
fn deleting_chains_while_others_are_saved_loses_no_registry_change() {
    let dir = tempfile::tempdir().unwrap();
    let save = |key: &str| {
        let mut chain = open(dir.path(), key);
        chain.append("alice", ThoughtType::Insight, "one").unwrap();
    };
    let old: Vec<String> = (0..60).map(|n| format!("old-{n}")).collect();
    old.iter().for_each(|key| save(key));
    let new: Vec<String> = (0..60).map(|n| format!("new-{n}")).collect();

    std::thread::scope(|scope| {
        scope.spawn(|| {
            for key in &old {
                deregister_chain(dir.path(), key).unwrap();
            }
        });
        for keys in new.chunks(20) {
            scope.spawn(move || keys.iter().for_each(|key| save(key)));
        }
    });

    let mut listed: Vec<String> = load_registered_chains(dir.path())
        .unwrap()
        .chains
        .into_keys()
        .collect();
    let mut expected = new.clone();
    listed.sort();
    expected.sort();
    assert_eq!(listed, expected);
}

/// `team notes` and `team_notes` were listed under one entry, which named the
/// file of the one written last.
#[test]
fn a_delete_removes_its_own_file_when_the_entry_names_another() {
    let dir = tempfile::tempdir().unwrap();
    for key in ["team_notes", "team notes"] {
        let mut chain = open(dir.path(), key);
        chain.append("alice", ThoughtType::Insight, key).unwrap();
        chain.flush().unwrap();
    }
    let own = dir.path().join(chain_storage_filename("team_notes", KIND));
    let theirs = dir.path().join(chain_storage_filename("team notes", KIND));
    let mut chains = load_registered_chains(dir.path()).unwrap().chains;
    let mut entry = chains.remove("team_notes").unwrap();
    entry.storage_location = theirs.display().to_string();
    let registry = serde_json::json!({"version": 1, "chains": {"team_notes": entry}});
    std::fs::write(
        dir.path().join("mentisdb-registry.json"),
        registry.to_string(),
    )
    .unwrap();

    deregister_chain(dir.path(), "team_notes").unwrap();

    assert!(!own.exists());
    assert!(theirs.exists());
}
