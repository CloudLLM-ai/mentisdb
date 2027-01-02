//! What the terminal view's tables show of the data directory. The view has no
//! PIN, so private chains and chain-private skills stay hidden.
#![cfg(feature = "server")]

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ed25519_dalek::{Signer, SigningKey};
use mentisdb::access::{
    policy_thought_input, AccessMode, AllowedKey, KeyRegistrationProof, PolicyRecord,
};
use mentisdb::operator::OperatorIdentity;
use mentisdb::signing::{key_registration_payload, thought_payload_v2, StoredSignature};
use mentisdb::tui::{draw, TableReader, Tables, TuiState};
use mentisdb::{
    deregister_chain, load_registered_chains, AgentStatus, MentisDb, PublicKeyAlgorithm,
    SkillFormat, SkillRegistry, SkillUpload, StorageAdapterKind, ThoughtInput, ThoughtType,
};
use ratatui::{backend::TestBackend, Terminal};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::RwLock;

type Loaded = dashmap::DashMap<String, Arc<RwLock<MentisDb>>>;
type OpenLocks = dashmap::DashMap<String, Arc<tokio::sync::Mutex<()>>>;

/// The tables as a reader that has just started sees them.
fn first_read(dir: &Path) -> Tables {
    read(&mut TableReader::new(dir, None), dir, &Loaded::new())
}

fn read(reader: &mut TableReader, dir: &Path, loaded: &Loaded) -> Tables {
    let skills = RwLock::new(SkillRegistry::open(dir).unwrap());
    reader.read(loaded, &OpenLocks::new(), &skills)
}

/// Opens `key` as the daemon would hold it, and returns the held chain.
fn load(dir: &Path, loaded: &Loaded, key: &str) -> Arc<RwLock<MentisDb>> {
    let chain = Arc::new(RwLock::new(open(dir, key)));
    loaded.insert(key.to_string(), Arc::clone(&chain));
    chain
}

fn thoughts_of(tables: &Tables, key: &str) -> Option<usize> {
    tables
        .chains
        .iter()
        .find(|chain| chain.key == key)
        .map(|chain| chain.thoughts)
}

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
    add_private_thought(chain);
}

/// Appends a signed thought to the private segment of `chain`.
fn add_private_thought(chain: &mut MentisDb) {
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
    let tables = first_read(dir.path());

    let vault = tables.chains.iter().find(|c| c.key == "vault").unwrap();
    assert!(vault.private);
    assert_eq!(vault.thoughts, 1);
    assert_eq!((vault.agents, vault.storage_bytes), (0, 0));
    assert!(vault.latest.is_empty() && !vault.unread);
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
    screen(&mut state);
    state.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    assert!(screen(&mut state).contains("1 public thought · private"));
    state.tab_index = 1;
    let agents = screen(&mut state);
    assert!(!agents.contains("walker") && !agents.contains("gov"));
}

/// The newest public thoughts come with a chain's row, and none with a private
/// one, on screen either.
#[test]
fn the_chains_tab_holds_no_thought_of_a_private_chain() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let tables = first_read(dir.path());

    let notes = tables.chains.iter().find(|c| c.key == "notes").unwrap();
    let writers: Vec<&str> = notes.latest.iter().map(|t| t.agent.as_str()).collect();
    assert_eq!(writers, ["birch", "ash", "ash"]);
    assert_eq!(notes.latest[0].kind, "Insight");
    assert_eq!(notes.latest[0].text, "a public note");

    let mut state = TuiState::new("1.0.0");
    state.started = true;
    state.set_tables(tables);
    assert!(screen(&mut state).contains("a public note"));
    state.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    let shown = screen(&mut state);
    assert!(shown.contains("Private chain."), "{shown}");
    for text in ["SECRET", "zebra", "walker", "gov", "a public note"] {
        assert!(!shown.contains(text), "{text} is on screen");
    }
}

/// A chain that was not read is offered, and reading it on request does not
/// load it into the daemon.
#[test]
fn a_chain_that_was_not_read_is_read_when_asked() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let loaded = Loaded::new();
    let mut reader = TableReader::new(dir.path(), None);
    read(&mut reader, dir.path(), &loaded);

    note(&mut open(dir.path(), "later"), "ash");
    let row = |tables: &Tables| {
        tables
            .chains
            .iter()
            .find(|c| c.key == "later")
            .cloned()
            .unwrap()
    };
    let offered = row(&read(&mut reader, dir.path(), &loaded));
    assert!(offered.unread && offered.latest.is_empty());

    reader.request("later");
    let tables = read(&mut reader, dir.path(), &loaded);
    let asked = row(&tables);
    assert!(!asked.unread);
    assert_eq!(asked.latest.len(), 1);
    assert!(tables.agents.iter().any(|a| a.chain_key == "later"));
    assert!(loaded.is_empty());
}

/// A loaded chain's latest thoughts keep up with appends, the newest first and
/// no more than a hundred.
#[test]
fn latest_thoughts_follow_a_loaded_chain() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let loaded = Loaded::new();
    let mut reader = TableReader::new(dir.path(), None);
    let notes = load(dir.path(), &loaded, "notes");
    read(&mut reader, dir.path(), &loaded);

    {
        let mut chain = notes.try_write().unwrap();
        for i in 0..105 {
            chain
                .append("birch", ThoughtType::Decision, &format!("decision {i}"))
                .unwrap();
        }
    }
    let tables = read(&mut reader, dir.path(), &loaded);
    let row = tables.chains.iter().find(|c| c.key == "notes").unwrap();
    assert_eq!(row.latest.len(), 100);
    assert_eq!(row.latest[0].text, "decision 104");
    assert_eq!(row.latest[99].text, "decision 5");
    assert_eq!(row.latest[0].kind, "Decision");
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

    let tables = first_read(dir.path());
    let vault = tables.chains.iter().find(|c| c.key == "vault").unwrap();
    assert!(vault.private);
    assert_eq!(vault.thoughts, 1);
    assert_eq!((vault.agents, vault.storage_bytes), (0, 0));
}

/// A later read follows the daemon's loaded chains: appends, agent changes, new
/// chains and deleted ones.
#[test]
fn a_later_read_follows_the_loaded_chains() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let loaded = Loaded::new();
    let mut reader = TableReader::new(dir.path(), None);
    let notes = load(dir.path(), &loaded, "notes");
    assert_eq!(
        thoughts_of(&read(&mut reader, dir.path(), &loaded), "notes"),
        Some(3)
    );

    {
        let mut notes = notes.blocking_write();
        note(&mut notes, "cedar");
        notes
            .upsert_agent(
                "birch",
                Some("Birch"),
                None,
                Some("files the notes"),
                Some(AgentStatus::Revoked),
            )
            .unwrap();
    }
    load(dir.path(), &loaded, "fresh")
        .blocking_write()
        .append("elm", ThoughtType::Insight, "first")
        .unwrap();
    let tables = read(&mut reader, dir.path(), &loaded);
    assert_eq!(thoughts_of(&tables, "notes"), Some(4));
    assert_eq!(thoughts_of(&tables, "fresh"), Some(1));
    let birch = tables.agents.iter().find(|a| a.id == "birch").unwrap();
    assert_eq!(birch.name, "Birch");
    assert_eq!(birch.description, "files the notes");
    assert_eq!(birch.status, AgentStatus::Revoked.to_string());
    let cedar = tables.agents.iter().find(|a| a.id == "cedar").unwrap();
    assert_eq!(cedar.memories, 1);

    // What deleting or merging away a chain does.
    loaded.remove("notes");
    deregister_chain(dir.path(), "notes").unwrap();
    let tables = read(&mut reader, dir.path(), &loaded);
    assert_eq!(thoughts_of(&tables, "notes"), None);
    assert!(tables.agents.iter().all(|a| a.chain_key != "notes"));
}

/// A loaded chain's own count wins over the registry's, which can lag.
#[test]
fn a_loaded_chain_is_counted_exactly() {
    let dir = tempfile::tempdir().unwrap();
    let loaded = Loaded::new();
    let chain = load(dir.path(), &loaded, "busy");
    let mut reader = TableReader::new(dir.path(), None);
    for _ in 0..5 {
        note(&mut chain.blocking_write(), "ash");
    }
    let registry = load_registered_chains(dir.path()).unwrap();
    assert!(
        registry.chains["busy"].thought_count < 5,
        "the registry lags"
    );
    let tables = read(&mut reader, dir.path(), &loaded);
    assert_eq!(thoughts_of(&tables, "busy"), Some(5));
    assert_eq!(tables.agents[0].memories, 5);
}

/// A chain being written keeps its previous rows, and one replaced by a shorter
/// chain under the same key is counted again.
#[test]
fn busy_and_replaced_chains_are_handled() {
    let dir = tempfile::tempdir().unwrap();
    let loaded = Loaded::new();
    let chain = load(dir.path(), &loaded, "notes");
    let mut reader = TableReader::new(dir.path(), None);
    for _ in 0..3 {
        note(&mut chain.blocking_write(), "ash");
    }
    assert_eq!(
        thoughts_of(&read(&mut reader, dir.path(), &loaded), "notes"),
        Some(3)
    );
    {
        let mut writing = chain.blocking_write();
        note(&mut writing, "ash");
        let tables = read(&mut reader, dir.path(), &loaded);
        assert_eq!(thoughts_of(&tables, "notes"), Some(3));
    }

    let other = tempfile::tempdir().unwrap();
    let replacement = load(other.path(), &loaded, "notes");
    note(&mut replacement.blocking_write(), "birch");
    let tables = read(&mut reader, dir.path(), &loaded);
    assert_eq!(thoughts_of(&tables, "notes"), Some(1));
    let agents: Vec<_> = tables
        .agents
        .iter()
        .map(|a| (a.id.as_str(), a.memories))
        .collect();
    assert_eq!(agents, [("birch", 1)]);
}

/// A chain registered after the first read and never loaded shows the registry's
/// counts, and is not opened to learn more.
#[test]
fn a_chain_the_daemon_has_not_loaded_is_not_opened_later() {
    let dir = tempfile::tempdir().unwrap();
    let mut reader = TableReader::new(dir.path(), None);
    assert!(read(&mut reader, dir.path(), &Loaded::new())
        .chains
        .is_empty());
    note(&mut open(dir.path(), "later"), "ash");
    let tables = read(&mut reader, dir.path(), &Loaded::new());
    assert_eq!(thoughts_of(&tables, "later"), Some(1));
    assert!(tables.agents.is_empty());
}

/// Each selection stays on its item when rows appear above it.
#[test]
fn a_refresh_keeps_the_selection() {
    let dir = tempfile::tempdir().unwrap();
    note(&mut open(dir.path(), "middle"), "birch");
    note(&mut open(dir.path(), "zoo"), "walrus");
    let mut state = TuiState::new("1.0.0");
    state.set_tables(first_read(dir.path()));
    state.chain_table_state.select(Some(0));
    state.agent_table_state.select(Some(1));

    note(&mut open(dir.path(), "apex"), "ash");
    state.set_tables(first_read(dir.path()));
    assert_eq!(state.selected_item_text().as_deref(), Some("middle"));
    state.tab_index = 1;
    assert_eq!(state.selected_item_text().as_deref(), Some("walrus"));

    // A selected row that goes leaves the selection next to where it was.
    deregister_chain(dir.path(), "zoo").unwrap();
    state.set_tables(first_read(dir.path()));
    assert_eq!(state.agent_table_state.selected(), Some(1));
}

/// A chain the daemon is opening is not opened a second time: the reader waits
/// for the daemon's lock, then counts the daemon's copy.
#[test]
fn the_first_read_waits_for_the_daemons_open_lock() {
    let dir = tempfile::tempdir().unwrap();
    note(&mut open(dir.path(), "notes"), "ash");
    let loaded = Arc::new(Loaded::new());
    let open_locks = Arc::new(OpenLocks::new());
    let lock = Arc::clone(&open_locks.entry("notes".to_string()).or_default());
    let opening = lock.blocking_lock();

    let (done, tables) = std::sync::mpsc::channel();
    let reading = {
        let (loaded, open_locks) = (Arc::clone(&loaded), Arc::clone(&open_locks));
        let dir = dir.path().to_path_buf();
        std::thread::spawn(move || {
            let skills = RwLock::new(SkillRegistry::open(&dir).unwrap());
            let mut reader = TableReader::new(&dir, None);
            done.send(reader.read(&loaded, &open_locks, &skills)).ok();
        })
    };
    assert!(
        tables.recv_timeout(Duration::from_millis(300)).is_err(),
        "the reader did not wait"
    );
    // What the daemon holds is ahead of the file.
    let mut held = open(dir.path(), "notes");
    held.set_auto_flush(false).unwrap();
    note(&mut held, "ash");
    loaded.insert("notes".to_string(), Arc::new(RwLock::new(held)));
    drop(opening);

    let tables = tables.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(thoughts_of(&tables, "notes"), Some(2));
    reading.join().unwrap();
}

/// A private chain whose new copy is locked shows nothing, whatever an earlier
/// copy of the same length showed.
#[test]
fn a_locked_private_chain_loses_its_count() {
    let dir = tempfile::tempdir().unwrap();
    // Verification checkpoints are signed by the operator.
    OperatorIdentity::load_or_create(dir.path()).unwrap();
    seed(dir.path());
    let loaded = Loaded::new();
    let mut reader = TableReader::new(dir.path(), None);
    let file = load(dir.path(), &loaded, "vault")
        .blocking_read()
        .storage_location();
    assert_eq!(
        thoughts_of(&read(&mut reader, dir.path(), &loaded), "vault"),
        Some(1)
    );

    // Verifying a longer chain and then cutting it back makes the next open
    // lock it, with the same length and last thought as before.
    let earlier = std::fs::read(&file).unwrap();
    add_private_thought(&mut open(dir.path(), "vault"));
    drop(open(dir.path(), "vault"));
    std::fs::write(&file, earlier).unwrap();
    let locked = load(dir.path(), &loaded, "vault");
    assert!(locked.blocking_read().segments().is_locked());

    let tables = read(&mut reader, dir.path(), &loaded);
    assert_eq!(thoughts_of(&tables, "vault"), Some(0));
}

/// A read that is told to stop opens no further chain.
#[test]
fn a_stopping_read_gives_up_between_chains() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let asked = Arc::new(AtomicUsize::new(0));
    let mut reader = TableReader::new(dir.path(), None).stop_when({
        let asked = Arc::clone(&asked);
        move || asked.fetch_add(1, Ordering::SeqCst) > 0
    });
    let tables = read(&mut reader, dir.path(), &Loaded::new());
    assert_eq!(tables.chains.len(), 1);
}

/// How many warnings about the chain registry have been logged.
static REGISTRY_WARNINGS: AtomicUsize = AtomicUsize::new(0);

struct CountWarnings;

impl log::Log for CountWarnings {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }
    fn log(&self, record: &log::Record<'_>) {
        if record.args().to_string().starts_with("chain registry") {
            REGISTRY_WARNINGS.fetch_add(1, Ordering::SeqCst);
        }
    }
    fn flush(&self) {}
}

/// A chain made private loses its agents and thoughts at once, also while it is
/// being written and when the daemon does not hold it.
#[test]
fn a_chain_that_becomes_private_is_hidden_at_once() {
    let hidden = |tables: &Tables| {
        let row = tables.chains.iter().find(|c| c.key == "notes").unwrap();
        assert!(row.private && row.latest.is_empty() && row.agents == 0);
        assert_eq!(row.thoughts, 1);
        assert!(tables.agents.is_empty());
    };
    let dir = tempfile::tempdir().unwrap();
    note(&mut open(dir.path(), "notes"), "ash");
    let loaded = Loaded::new();
    let chain = load(dir.path(), &loaded, "notes");
    let mut reader = TableReader::new(dir.path(), None);
    assert_eq!(read(&mut reader, dir.path(), &loaded).agents.len(), 1);
    {
        let mut writing = chain.blocking_write();
        add_private_segment(&mut writing);
        hidden(&read(&mut reader, dir.path(), &loaded));
    }
    hidden(&read(&mut reader, dir.path(), &loaded));

    let dir = tempfile::tempdir().unwrap();
    note(&mut open(dir.path(), "notes"), "ash");
    let mut reader = TableReader::new(dir.path(), None);
    let nothing = Loaded::new();
    assert_eq!(read(&mut reader, dir.path(), &nothing).agents.len(), 1);
    add_private_segment(&mut open(dir.path(), "notes"));
    hidden(&read(&mut reader, dir.path(), &nothing));
}

/// The registry's chains can be listed before any is opened, private ones
/// with their public count alone.
#[test]
fn chains_are_listed_before_they_are_read() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let tables = TableReader::new(dir.path(), None).registered();
    assert_eq!(thoughts_of(&tables, "notes"), Some(3));
    assert_eq!(thoughts_of(&tables, "vault"), Some(1));
    let row = |key: &str| tables.chains.iter().find(|c| c.key == key).unwrap();
    assert!(row("notes").unread && row("notes").storage_bytes > 0);
    assert!(row("vault").private && row("vault").storage_bytes == 0);
    assert_eq!(row("vault").agents, 0);
    assert!(tables.agents.is_empty());
}

/// A chain with an agent and no thoughts has no chain file; it is read like any.
#[test]
fn a_chain_without_thoughts_is_read() {
    let dir = tempfile::tempdir().unwrap();
    open(dir.path(), "fresh")
        .upsert_agent("ash", Some("Ash"), None, None, None)
        .unwrap();
    let tables = first_read(dir.path());
    assert!(!tables.chains[0].unread);
    assert_eq!(tables.agents.len(), 1);
}

/// A chain deleted while the reader waits for its lock is not brought back.
#[test]
fn a_chain_deleted_during_the_wait_is_not_opened() {
    let dir = tempfile::tempdir().unwrap();
    note(&mut open(dir.path(), "notes"), "ash");
    let open_locks = Arc::new(OpenLocks::new());
    let lock = Arc::clone(&open_locks.entry("notes".to_string()).or_default());
    let deleting = lock.blocking_lock();
    let reading = {
        let (open_locks, dir) = (Arc::clone(&open_locks), dir.path().to_path_buf());
        std::thread::spawn(move || {
            let skills = RwLock::new(SkillRegistry::open(&dir).unwrap());
            TableReader::new(&dir, None).read(&Loaded::new(), &open_locks, &skills)
        })
    };
    // The map's reference, this test's and the reader's.
    while Arc::strong_count(&lock) < 3 {
        std::thread::sleep(Duration::from_millis(5));
    }
    deregister_chain(dir.path(), "notes").unwrap();
    drop(deleting);
    let tables = reading.join().unwrap();
    assert!(tables.chains.iter().all(|chain| chain.unread));
    let registry = load_registered_chains(dir.path()).unwrap();
    assert!(!registry.chains.contains_key("notes"));
}

/// A registry that cannot be read is reported when it starts failing, not on
/// every read.
#[test]
fn an_unreadable_registry_is_reported_once() {
    log::set_logger(&CountWarnings).unwrap();
    log::set_max_level(log::LevelFilter::Warn);
    let dir = tempfile::tempdir().unwrap();
    note(&mut open(dir.path(), "notes"), "ash");
    let mut reader = TableReader::new(dir.path(), None);
    let loaded = Loaded::new();
    read(&mut reader, dir.path(), &loaded);
    let registry = dir.path().join("mentisdb-registry.json");
    let good = std::fs::read(&registry).unwrap();
    std::fs::write(&registry, "not json").unwrap();
    for _ in 0..3 {
        let tables = read(&mut reader, dir.path(), &loaded);
        assert_eq!(thoughts_of(&tables, "notes"), Some(1), "rows are kept");
    }
    assert_eq!(REGISTRY_WARNINGS.load(Ordering::SeqCst), 1);
    std::fs::write(&registry, good).unwrap();
    read(&mut reader, dir.path(), &loaded);
    std::fs::write(&registry, "not json").unwrap();
    read(&mut reader, dir.path(), &loaded);
    assert_eq!(REGISTRY_WARNINGS.load(Ordering::SeqCst), 2);
}

/// The daemon keeps the view's tables current while it serves.
#[tokio::test(flavor = "multi_thread")]
async fn the_daemon_refreshes_the_view() {
    use mentisdb::server::{start_servers, MentisDbServerConfig, MentisDbServiceConfig};
    use std::net::SocketAddr;
    use std::sync::Mutex;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let _ = rustls::crypto::ring::default_provider().install_default();
    let dir = tempfile::tempdir().unwrap();
    note(&mut open(dir.path(), "notes"), "ash");
    let service =
        MentisDbServiceConfig::new(dir.path().into(), "notes", StorageAdapterKind::Binary);
    let any_port = SocketAddr::from(([127, 0, 0, 1], 0));
    let config = MentisDbServerConfig {
        service,
        mcp_addr: any_port,
        rest_addr: any_port,
        https_mcp_addr: None,
        https_rest_addr: None,
        tls_cert_path: dir.path().join("cert.pem"),
        tls_key_path: dir.path().join("key.pem"),
        dashboard_addr: None,
        dashboard_pin: None,
    };
    let view = Arc::new(Mutex::new(TuiState::new("1.0.0")));
    let handles = start_servers(config, Some(Arc::clone(&view)))
        .await
        .unwrap();
    let shows = |thoughts: usize| {
        let view = Arc::clone(&view);
        async move {
            let count = || {
                let view = view.lock().unwrap();
                view.chains
                    .iter()
                    .find(|c| c.key == "notes")
                    .map(|c| c.thoughts)
            };
            for _ in 0..200 {
                if count() == Some(thoughts) {
                    return true;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            false
        }
    };
    assert!(shows(1).await, "the first read");

    let body =
        r#"{"chain_key":"notes","agent_id":"ash","thought_type":"Insight","content":"more"}"#;
    let request = format!(
        "POST /v1/thoughts HTTP/1.1\r\nhost: localhost\r\ncontent-type: application/json\r\n\
         content-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    let mut socket = tokio::net::TcpStream::connect(handles.rest.local_addr())
        .await
        .unwrap();
    socket.write_all(request.as_bytes()).await.unwrap();
    let mut answer = String::new();
    socket.read_to_string(&mut answer).await.unwrap();
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    assert!(shows(2).await, "a later read");

    // A chain another process writes is read when it is asked for.
    note(&mut open(dir.path(), "zulu"), "ash");
    let zulu = || {
        let view = view.lock().unwrap();
        view.chains.iter().find(|c| c.key == "zulu").cloned()
    };
    let wait = |unread: bool| async move {
        for _ in 0..200 {
            if zulu().is_some_and(|c| c.unread == unread) {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        false
    };
    assert!(wait(true).await, "the chain is listed");
    {
        let mut view = view.lock().unwrap();
        view.started = true;
        screen(&mut view);
        view.handle_key(KeyEvent::new(KeyCode::End, KeyModifiers::NONE));
        view.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(view.requested_chain(), Some("zulu"));
    }
    assert!(wait(false).await, "the chain is read");
    assert_eq!(view.lock().unwrap().requested_chain(), None);
    view.lock().unwrap().should_quit = true;
}

/// Leave `key`'s chain as an earlier version did: listed under the name its file
/// carries, with no name file.
fn listed_as_its_file_is(dir: &Path, key: &str, listed: &str) {
    let file = dir.join(mentisdb::chain_storage_filename(
        key,
        StorageAdapterKind::Binary,
    ));
    std::fs::remove_file(file.with_extension("name.json")).unwrap();
    let registry = dir.join("mentisdb-registry.json");
    let mut entries: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&registry).unwrap()).unwrap();
    let chains = entries["chains"].as_object_mut().unwrap();
    let mut entry = chains.remove(key).unwrap();
    entry["chain_key"] = listed.into();
    chains.insert(listed.into(), entry);
    std::fs::write(registry, entries.to_string()).unwrap();
}

/// `team/a` was registered as `team_a`, under the file name of `team/a`.
#[test]
fn a_key_with_special_characters_has_one_row_with_its_count() {
    let dir = tempfile::tempdir().unwrap();
    let mut chain = open(dir.path(), "team/a");
    note(&mut chain, "birch");
    note(&mut chain, "birch");
    drop(chain);
    // Opening it by its key writes the name file again.
    let files = std::fs::read_dir(dir.path()).unwrap().count();
    listed_as_its_file_is(dir.path(), "team/a", "team_a");
    let rows = |tables: &Tables| -> Vec<(String, usize, bool)> {
        let row =
            |chain: &mentisdb::tui::ChainInfo| (chain.key.clone(), chain.thoughts, chain.private);
        tables.chains.iter().map(row).collect()
    };
    let mut reader = TableReader::new(dir.path(), None);
    let loaded = Loaded::new();

    let tables = read(&mut reader, dir.path(), &loaded);
    assert_eq!(rows(&tables), [("team_a".to_string(), 2, false)]);

    let chain = load(dir.path(), &loaded, "team/a");
    let tables = read(&mut reader, dir.path(), &loaded);
    assert_eq!(rows(&tables), [("team/a".to_string(), 2, false)]);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), files);

    // It turns private, and stays busy while the tables are read.
    let mut writing = chain.try_write().unwrap();
    add_private_segment(&mut writing);
    let tables = read(&mut reader, dir.path(), &loaded);
    assert!(
        tables.chains.iter().all(|chain| chain.private),
        "still shown as public"
    );
    assert!(tables.agents.is_empty());
}
