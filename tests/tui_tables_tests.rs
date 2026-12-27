//! What the terminal view's tables show of the data directory. The view has no
//! PIN, so private chains and chain-private skills stay hidden.
#![cfg(feature = "server")]

use ed25519_dalek::{Signer, SigningKey};
use mentisdb::access::{
    policy_thought_input, AccessMode, AllowedKey, KeyRegistrationProof, PolicyRecord,
};
use mentisdb::signing::{key_registration_payload, thought_payload_v2, StoredSignature};
use mentisdb::tui::{draw, load_tables, TuiState};
use mentisdb::{
    load_registered_chains, MentisDb, PublicKeyAlgorithm, SkillFormat, SkillRegistry, SkillUpload,
    StorageAdapterKind, ThoughtInput, ThoughtType,
};
use ratatui::{backend::TestBackend, Terminal};
use std::path::Path;

fn open(dir: &Path, key: &str) -> MentisDb {
    MentisDb::open_with_key_and_storage_kind(dir, key, StorageAdapterKind::Binary).unwrap()
}

fn note(chain: &mut MentisDb, agent: &str) {
    chain
        .append(agent, ThoughtType::Insight, "a public note")
        .unwrap();
}

fn key() -> SigningKey {
    SigningKey::from_bytes(&[7u8; 32])
}

fn head(chain: &MentisDb) -> String {
    chain
        .thoughts()
        .last()
        .map(|t| t.hash.clone())
        .unwrap_or_default()
}

/// Makes `chain` private and appends one thought only a key holder may read.
fn add_private_segment(chain: &mut MentisDb) {
    chain
        .upsert_agent("gov", Some("gov"), None, None, None)
        .unwrap();
    let now = chrono::Utc::now().timestamp();
    let public = key().verifying_key().to_bytes().to_vec();
    let payload = key_registration_payload(chain.chain_key(), "gov", "gov-1", &public, now);
    let proof = KeyRegistrationProof {
        registered_at_unix_secs: now,
        signature: key().sign(&payload).to_bytes().to_vec(),
    };
    chain
        .add_agent_key("gov", "gov-1", PublicKeyAlgorithm::Ed25519, public, &proof)
        .unwrap();
    let allowed = vec![AllowedKey::new(
        "gov",
        "gov-1",
        &key().verifying_key().to_bytes(),
    )];
    let record = PolicyRecord::new(0, AccessMode::Allowlist, allowed, "").unwrap();
    let payload = thought_payload_v2(
        chain.chain_key(),
        "gov",
        &head(chain),
        &policy_thought_input(&record),
    );
    chain
        .set_access_policy(
            "gov",
            &record,
            "gov-1",
            StoredSignature::encode_v2(&key().sign(&payload).to_bytes()),
        )
        .unwrap();
    let mut secret = ThoughtInput::new(ThoughtType::Insight, "SECRET zebra plan");
    let payload = thought_payload_v2(chain.chain_key(), "gov", &head(chain), &secret);
    secret.signing_key_id = Some("gov-1".into());
    secret.thought_signature = Some(StoredSignature::encode_v2(&key().sign(&payload).to_bytes()));
    chain.append_thought("gov", secret).unwrap();
}

/// A public chain `notes` and a chain `vault` with a private segment, plus one
/// global skill and one private to `vault`.
fn seed(dir: &Path) {
    let mut notes = open(dir, "notes");
    note(&mut notes, "ash");
    note(&mut notes, "ash");
    note(&mut notes, "birch");
    let mut vault = open(dir, "vault");
    note(&mut vault, "walker");
    add_private_segment(&mut vault);

    let mut skills = SkillRegistry::open(dir).unwrap();
    let markdown = |name: &str| {
        format!("---\nschema_version: 1\nname: {name}\ndescription: d\n---\n\n# Steps\n\nx\n")
    };
    let global = markdown("shared-rules");
    skills
        .upload_skill(SkillUpload::new("ash", SkillFormat::Markdown, &global))
        .unwrap();
    let private = markdown("family-rules");
    skills
        .upload_skill(
            SkillUpload::new("ash", SkillFormat::Markdown, &private).with_chain_scope("vault"),
        )
        .unwrap();
}

fn screen(state: &mut TuiState) -> String {
    let mut terminal = Terminal::new(TestBackend::new(200, 70)).unwrap();
    terminal.draw(|frame| draw(frame, state)).unwrap();
    let buffer = terminal.backend().buffer();
    buffer.content.iter().map(|cell| cell.symbol()).collect()
}

/// A private chain shows its public count and nothing about who wrote to it.
#[test]
fn a_private_chain_shows_only_public_data() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let tables = load_tables(dir.path());

    let vault = tables.chains.iter().find(|c| c.key == "vault").unwrap();
    assert!(vault.private);
    assert_eq!(vault.thoughts, 1);
    assert_eq!((vault.agents, vault.total_storage.as_str()), (0, ""));
    assert!(tables.agents.iter().all(|agent| agent.chain_key == "notes"));

    let notes = tables.chains.iter().find(|c| c.key == "notes").unwrap();
    assert!(!notes.private);
    assert_eq!((notes.thoughts, notes.agents), (3, 2));
    let memories: Vec<(&str, usize)> = tables
        .agents
        .iter()
        .map(|agent| (agent.id.as_str(), agent.memories))
        .collect();
    assert_eq!(memories, [("ash", 2), ("birch", 1)]);

    let skills: Vec<&str> = tables.skills.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(skills, ["shared-rules"]);

    let mut state = TuiState::new("1.0.0");
    state.started = true;
    state.set_tables(tables);
    assert!(screen(&mut state).contains("private"));
    state.tab_index = 1;
    let agents = screen(&mut state);
    assert!(!agents.contains("walker") && !agents.contains("gov"));
}

/// A private chain whose file cannot be read stays private, from the registry.
#[test]
fn an_unreadable_private_chain_stays_private() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let registry = load_registered_chains(dir.path()).unwrap();
    let file = Path::new(&registry.chains["vault"].storage_location);
    std::fs::remove_file(file).unwrap();
    std::fs::create_dir(file).unwrap();

    let tables = load_tables(dir.path());
    let vault = tables.chains.iter().find(|c| c.key == "vault").unwrap();
    assert!(vault.private);
    assert_eq!(vault.thoughts, 1);
    assert_eq!((vault.agents, vault.total_storage.as_str()), (0, ""));
}
