//! Deleting a chain removes its vector, overlay and checkpoint files, and no other chain's.

use ed25519_dalek::{Signer, SigningKey};
use mentisdb::access::AccessMode;
use mentisdb::audience::Audience;
use mentisdb::operator::{apply, OperatorIdentity, OperatorOp};
use mentisdb::search::LocalTextEmbeddingProvider;
use mentisdb::signing::{thought_payload_v2, to_hex, StoredSignature};
use mentisdb::{
    chain_storage_filename, deregister_chain, MentisDb, StorageAdapterKind, ThoughtInput,
    ThoughtType,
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
