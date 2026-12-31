//! The rows of the Chains, Agents and Skills tables.
//!
//! The view has no PIN, so it shows what a dashboard without one shows: the
//! public thought count of a private chain, none of its agents or its size, and
//! no skill that is private to a chain.

use super::{AgentInfo, ChainInfo, SkillInfo, ThoughtInfo, TuiState};
use crate::audience::Audience;
use crate::migration::MigrationManager;
use crate::{
    has_file_of, load_registered_chains, registration_of, skill_chain_scope, MentisDb,
    MentisDbRegistration, SkillRegistry, Thought,
};
use dashmap::DashMap;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;
use tokio::sync::{Mutex as OpenLock, RwLock};

/// How often the daemon reads the tables again.
const REFRESH_EVERY: Duration = Duration::from_secs(2);

/// How often the wait between two reads looks for a request.
const WAIT_STEP: Duration = Duration::from_millis(100);

/// The thoughts kept of each chain, and the characters kept of each.
const LATEST_KEPT: usize = 100;
const TEXT_KEPT: usize = 4000;

/// The rows of the three tables.
#[derive(Clone, Default)]
pub struct Tables {
    /// One row per chain, ordered by key.
    pub chains: Vec<ChainInfo>,
    /// The agents of every public chain, ordered by chain key then agent id.
    pub agents: Vec<AgentInfo>,
    /// The global skills.
    pub skills: Vec<SkillInfo>,
}

/// Reads the tables, remembering what it counted so that a later read looks
/// only at what is new.
///
/// The first read opens each registered chain the daemon has not loaded, to
/// learn its agents. Opening can rewrite an old chain's file, so it holds the
/// daemon's lock for that chain. After that a chain is read only from the
/// daemon's loaded chains; one that appears in the registry without being
/// loaded shows the registry's counts, which can be some appends behind, until
/// [`TableReader::request`] asks for it.
/// Writes by another process to the same data directory are not seen until a
/// restart.
///
/// # Examples
///
/// ```
/// use dashmap::DashMap;
/// use mentisdb::{tui::TableReader, SkillRegistry};
/// use tokio::sync::RwLock;
///
/// let dir = std::env::temp_dir().join("mentisdb-doc-tables");
/// let skills = RwLock::new(SkillRegistry::open(&dir)?);
/// let mut reader = TableReader::new(&dir, None);
/// let tables = reader.read(&DashMap::new(), &DashMap::new(), &skills);
/// assert!(tables.chains.is_empty());
/// # Ok::<(), std::io::Error>(())
/// ```
pub struct TableReader {
    chain_dir: PathBuf,
    migrations: Option<MigrationManager>,
    chains: BTreeMap<String, ChainRead>,
    /// Chains still to be opened from disk; `None` before the first read.
    unopened: Option<BTreeSet<String>>,
    skills: Vec<SkillInfo>,
    registry_unreadable: bool,
    stop: Box<dyn Fn() -> bool + Send>,
}

/// The rows last read for one chain.
struct ChainRead {
    row: ChainInfo,
    agents: Vec<AgentInfo>,
    /// Set when the rows came from the chain itself, not from the registry.
    counted: Option<Counted>,
}

/// What has been counted of a chain: chains only grow, so a later read counts
/// from `len` on.
#[derive(Default)]
struct Counted {
    len: usize,
    last_hash: String,
    public: usize,
    written: HashMap<String, usize>,
    /// The newest public thoughts, oldest first, naming their writers by id.
    latest: VecDeque<ThoughtInfo>,
}

impl TableReader {
    /// A reader of the data directory `chain_dir`. A chain that `migrations`
    /// is rewriting is left alone until it is done.
    pub fn new(chain_dir: impl Into<PathBuf>, migrations: Option<MigrationManager>) -> Self {
        Self {
            chain_dir: chain_dir.into(),
            migrations,
            chains: BTreeMap::new(),
            unopened: None,
            skills: Vec::new(),
            registry_unreadable: false,
            stop: Box::new(|| false),
        }
    }

    /// Makes a read give up between two chains once `stop` returns `true`, so
    /// that a long first read does not delay the daemon's exit.
    #[must_use]
    pub fn stop_when(mut self, stop: impl Fn() -> bool + Send + 'static) -> Self {
        self.stop = Box::new(stop);
        self
    }

    /// Has the next read open `chain_key`, whose thoughts have not been read,
    /// unless the daemon holds it by then.
    pub fn request(&mut self, chain_key: &str) {
        if let Some(unopened) = &mut self.unopened {
            unopened.insert(chain_key.to_string());
        }
    }

    /// The chains as the registry lists them, without opening any: something to
    /// show while a long first [`TableReader::read`] runs. The size is the
    /// chain file's alone, and a chain's thoughts are not read.
    pub fn registered(&self) -> Tables {
        let registry = load_registered_chains(&self.chain_dir).unwrap_or_default();
        let row = |(key, registration): (&String, &MentisDbRegistration)| {
            let size = std::fs::metadata(&registration.storage_location);
            registry_row(key, registration, size.map_or(0, |file| file.len()))
        };
        Tables {
            chains: registry.chains.iter().map(row).collect(),
            ..Tables::default()
        }
    }

    /// The tables as they stand. `loaded` holds the daemon's open chains and
    /// `open_locks` its per-chain open locks; a chain or skill registry that is
    /// being written keeps its previous rows.
    ///
    /// This does file and chain work: call it off the UI and async threads.
    pub fn read(
        &mut self,
        loaded: &DashMap<String, Arc<RwLock<MentisDb>>>,
        open_locks: &DashMap<String, Arc<OpenLock<()>>>,
        skills: &RwLock<SkillRegistry>,
    ) -> Tables {
        // The chains are cloned out so that no shard of the map stays locked.
        let held: BTreeMap<String, Arc<RwLock<MentisDb>>> = loaded
            .iter()
            .map(|entry| (entry.key().clone(), Arc::clone(entry.value())))
            .collect();
        match load_registered_chains(&self.chain_dir) {
            Ok(registry) => {
                self.registry_unreadable = false;
                // A held `team/a` is the registry's `team_a`: one row, not two.
                let elsewhere: BTreeSet<&String> = held
                    .keys()
                    .filter(|key| !registry.chains.contains_key(*key))
                    .filter_map(|key| registration_of(&registry, key))
                    .map(|registration| &registration.chain_key)
                    .collect();
                let keys: BTreeSet<&String> = registry
                    .chains
                    .keys()
                    .filter(|key| !elsewhere.contains(key))
                    .chain(held.keys())
                    .collect();
                self.chains.retain(|key, _| keys.contains(key));
                if self.unopened.is_none() {
                    self.unopened = Some(registry.chains.keys().cloned().collect());
                }
                for key in keys {
                    if (self.stop)() {
                        break;
                    }
                    let registration = registration_of(&registry, key);
                    match held.get(key) {
                        Some(chain) => self.read_held(key, chain, registration),
                        None => self.read_unheld(key, registration, loaded, open_locks),
                    }
                }
            }
            // The rows stay as they were until the registry can be read.
            Err(error) => {
                if !self.registry_unreadable {
                    log::warn!("chain registry could not be read: {error}");
                }
                self.registry_unreadable = true;
            }
        }
        if let Ok(registry) = skills.try_read() {
            self.skills = skill_rows(&registry);
        }
        Tables {
            chains: self.chains.values().map(|read| read.row.clone()).collect(),
            agents: self
                .chains
                .values()
                .flat_map(|read| read.agents.iter().cloned())
                .collect(),
            skills: self.skills.clone(),
        }
    }

    fn read_held(
        &mut self,
        key: &str,
        chain: &RwLock<MentisDb>,
        registration: Option<&MentisDbRegistration>,
    ) {
        let Ok(chain) = chain.try_read() else {
            return self.fall_back(key, registration);
        };
        let grown = self.count(key, &chain, registration);
        drop(chain);
        self.size(key, grown);
    }

    /// Reads a chain the daemon did not hold when this read began.
    fn read_unheld(
        &mut self,
        key: &str,
        registration: Option<&MentisDbRegistration>,
        loaded: &DashMap<String, Arc<RwLock<MentisDb>>>,
        open_locks: &DashMap<String, Arc<OpenLock<()>>>,
    ) {
        if self
            .chains
            .get(key)
            .is_some_and(|read| read.counted.is_some() && !became_private(read, registration))
        {
            return;
        }
        let migrating = self
            .migrations
            .as_ref()
            .is_some_and(|manager| manager.gate(key).is_some());
        let first_time = !migrating
            && self
                .unopened
                .as_mut()
                .is_some_and(|unopened| unopened.remove(key));
        // The key that opens `team_a` is not known, only that its file is another's.
        let Some(registration) =
            registration.filter(|registration| first_time && has_file_of(registration, key))
        else {
            return self.fall_back(key, registration);
        };
        // The entry stays in the map: removing it here could let two openers
        // through, and the daemon removes it after it next takes the lock.
        let lock = Arc::clone(&open_locks.entry(key.to_string()).or_default());
        let guard = lock.blocking_lock();
        let held = loaded.get(key).map(|chain| Arc::clone(chain.value()));
        if let Some(chain) = held {
            drop(guard);
            return self.read_held(key, &chain, Some(registration));
        }
        let adapter = registration.storage_adapter;
        // Deleted while this read waited: opening it would bring it back. A
        // chain without thoughts has no file yet, so the registry decides.
        let registered = load_registered_chains(&self.chain_dir)
            .is_ok_and(|registry| registry.chains.contains_key(key));
        if !registered {
            return self.fall_back(key, Some(registration));
        }
        let opened = MentisDb::open_with_storage(adapter.for_chain_key(&self.chain_dir, key))
            .inspect_err(|error| log::warn!("chain '{key}' could not be read: {error}"));
        drop(guard);
        match opened {
            Ok(chain) => {
                let grown = self.count(key, &chain, Some(registration));
                self.size(key, grown);
            }
            Err(_) => self.fall_back(key, Some(registration)),
        }
    }

    /// Rows for a chain that was not read: those it had if it was ever read,
    /// otherwise the registry's.
    fn fall_back(&mut self, key: &str, registration: Option<&MentisDbRegistration>) {
        let Some(registration) = registration else {
            return;
        };
        match self.chains.get(key) {
            Some(read) if read.counted.is_some() && !became_private(read, Some(registration)) => {}
            // Sizing a chain scans the data directory, so only on a change.
            Some(read) if read.row == registry_row(key, registration, read.row.storage_bytes) => {}
            _ => {
                let size = chain_bytes(Path::new(&registration.storage_location));
                let read = ChainRead {
                    row: registry_row(key, registration, size),
                    agents: Vec::new(),
                    counted: None,
                };
                self.chains.insert(key.to_string(), read);
            }
        }
    }

    /// Measures a chain's files, which lists the data directory: not while the
    /// chain is locked, because appends would wait.
    fn size(&mut self, key: &str, grown: Option<PathBuf>) {
        if let (Some(path), Some(read)) = (grown, self.chains.get_mut(key)) {
            read.row.storage_bytes = chain_bytes(&path);
        }
    }

    /// Rows for an open chain, counting what was appended since the last read.
    /// Returns the chain's file when its size has to be measured again.
    fn count(
        &mut self,
        key: &str,
        chain: &MentisDb,
        registration: Option<&MentisDbRegistration>,
    ) -> Option<PathBuf> {
        let thoughts = chain.thoughts();
        let previous = self.chains.remove(key);
        let (previous_row, counted) = match previous {
            Some(read) => (Some(read.row), read.counted),
            None => (None, None),
        };
        // A chain that shrank or was replaced is counted again from the start.
        let continues = counted.as_ref().is_some_and(|counted| {
            counted.len <= thoughts.len()
                && (counted.len == 0 || thoughts[counted.len - 1].hash == counted.last_hash)
        });
        let mut counted = counted.filter(|_| continues).unwrap_or_default();
        let grew = !continues || counted.len < thoughts.len();
        for thought in &thoughts[counted.len..] {
            if chain.is_visible(thought, Audience::Public) {
                counted.public += 1;
                *counted.written.entry(thought.agent_id.clone()).or_default() += 1;
            }
        }
        let newest: Vec<&Thought> = thoughts[counted.len..]
            .iter()
            .rev()
            .filter(|thought| chain.is_visible(thought, Audience::Public))
            .take(LATEST_KEPT)
            .collect();
        counted.latest.extend(newest.into_iter().rev().map(kept));
        let excess = counted.latest.len().saturating_sub(LATEST_KEPT);
        counted.latest.drain(..excess);
        counted.len = thoughts.len();
        counted.last_hash = thoughts.last().map_or_else(String::new, |t| t.hash.clone());

        let private = chain.segments().has_private();
        let records = &chain.agent_registry().agents;
        let storage_path = registration.map_or_else(
            || chain.storage_location(),
            |registration| registration.storage_location.clone(),
        );
        let latest = match &previous_row {
            _ if private => Arc::default(),
            Some(row) if !grew && !row.unread => Arc::clone(&row.latest),
            _ => counted
                .latest
                .iter()
                .rev()
                .map(|thought| ThoughtInfo {
                    agent: records
                        .get(&thought.agent)
                        .map_or(&thought.agent, |agent| &agent.display_name)
                        .clone(),
                    ..thought.clone()
                })
                .collect(),
        };
        let measure = !private && (grew || previous_row.is_none());
        let row = ChainInfo {
            key: key.to_string(),
            // A private chain's copy can be locked when it is opened, which
            // hides thoughts already counted.
            thoughts: if private {
                chain.visible_thought_count(Audience::Public)
            } else {
                counted.public
            },
            agents: if private { 0 } else { records.len() },
            storage_bytes: match &previous_row {
                Some(row) if !private => row.storage_bytes,
                _ => 0,
            },
            private,
            latest,
            unread: false,
        };
        let agents = records
            .values()
            .filter(|_| !private)
            .map(|agent| AgentInfo {
                chain_key: key.to_string(),
                name: agent.display_name.clone(),
                id: agent.agent_id.clone(),
                status: agent.status.to_string(),
                memories: counted.written.get(&agent.agent_id).copied().unwrap_or(0),
                description: agent
                    .description
                    .as_deref()
                    .filter(|text| !text.trim().is_empty())
                    .unwrap_or("—")
                    .to_string(),
            })
            .collect();
        let read = ChainRead {
            row,
            agents,
            counted: Some(counted),
        };
        self.chains.insert(key.to_string(), read);
        measure.then(|| PathBuf::from(storage_path))
    }
}

/// Reads the tables into the view every [`REFRESH_EVERY`], and at once when a
/// chain's thoughts are asked for, until the view quits or is dropped.
pub(crate) fn keep_tables_current(
    view: Weak<Mutex<TuiState>>,
    mut reader: TableReader,
    chains: Arc<DashMap<String, Arc<RwLock<MentisDb>>>>,
    open_locks: Arc<DashMap<String, Arc<OpenLock<()>>>>,
    skills: Arc<RwLock<SkillRegistry>>,
) {
    let quitting = {
        let view = view.clone();
        move || {
            view.upgrade()
                .is_none_or(|view| view.lock().map_or(true, |view| view.should_quit))
        }
    };
    reader = reader.stop_when(quitting.clone());
    let requested = {
        let view = view.clone();
        move || {
            let view = view.upgrade()?;
            let requested = view.lock().ok()?.requested.clone();
            requested
        }
    };
    tokio::spawn(async move {
        let listed = tokio::task::spawn_blocking(move || {
            let tables = reader.registered();
            (reader, tables)
        });
        let Ok((mut reader, tables)) = listed.await else {
            log::error!("the tables stay empty: reading the chain registry failed");
            return;
        };
        if let Some(view) = view.upgrade() {
            if let Ok(mut view) = view.lock() {
                view.set_tables(tables);
            }
        }
        while !quitting() {
            let (chains, skills) = (Arc::clone(&chains), Arc::clone(&skills));
            let open_locks = Arc::clone(&open_locks);
            let asked = requested();
            if let Some(key) = &asked {
                reader.request(key);
            }
            let read = tokio::task::spawn_blocking(move || {
                let tables = reader.read(&chains, &open_locks, &skills);
                (reader, tables)
            });
            let Ok((used, tables)) = read.await else {
                log::error!("the tables stopped refreshing: reading them failed");
                break;
            };
            reader = used;
            let Some(view) = view.upgrade() else { break };
            if let Ok(mut view) = view.lock() {
                view.set_tables(tables);
                if view.requested == asked {
                    view.requested = None;
                }
            }
            drop(view);
            let mut waited = Duration::ZERO;
            while waited < REFRESH_EVERY && !quitting() && requested().is_none() {
                tokio::time::sleep(WAIT_STEP).await;
                waited += WAIT_STEP;
            }
        }
    });
}

/// The registry says the chain is private, and `read` still shows it public.
fn became_private(read: &ChainRead, registration: Option<&MentisDbRegistration>) -> bool {
    !read.row.private && registration.is_some_and(|registration| registration.has_private)
}

/// The row of a chain from the registry alone.
fn registry_row(chain_key: &str, registration: &MentisDbRegistration, size: u64) -> ChainInfo {
    let private = registration.has_private;
    ChainInfo {
        key: chain_key.to_string(),
        thoughts: if private {
            registration.public_thought_count as usize
        } else {
            registration.thought_count as usize
        },
        agents: if private { 0 } else { registration.agent_count },
        storage_bytes: if private { 0 } else { size },
        private,
        latest: Arc::default(),
        unread: !private,
    }
}

/// What is kept of a thought for the Chains tab.
fn kept(thought: &Thought) -> ThoughtInfo {
    ThoughtInfo {
        at: thought.timestamp,
        agent: thought.agent_id.clone(),
        kind: thought.thought_type.to_string(),
        text: kept_text(&thought.content),
    }
}

/// The start of `content`, ending in `…` when some was left out.
fn kept_text(content: &str) -> String {
    match content.char_indices().nth(TEXT_KEPT) {
        Some((end, _)) => format!("{}…", &content[..end]),
        None => content.to_string(),
    }
}

/// The global skills: one private to a chain needs a dashboard PIN to be seen.
fn skill_rows(registry: &SkillRegistry) -> Vec<SkillInfo> {
    registry
        .list_skills()
        .into_iter()
        .filter(|skill| skill_chain_scope(&skill.skill_id).is_none())
        .map(|skill| SkillInfo {
            uploaded_by: skill
                .latest_uploaded_by_agent_name
                .unwrap_or(skill.latest_uploaded_by_agent_id),
            name: skill.name,
            status: skill.status.to_string(),
            versions: skill.version_count,
            tags: skill.tags,
        })
        .collect()
}

fn chain_bytes(chain_file: &Path) -> u64 {
    let size = |path: &Path| std::fs::metadata(path).map_or(0, |meta| meta.len());
    let directory = chain_file.parent().unwrap_or(Path::new(""));
    let stem = chain_file
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("");
    let sidecars: u64 = ["agents.json", "entity-types.json", "auto_edges.bin"]
        .iter()
        .map(|suffix| size(&directory.join(format!("{stem}.{suffix}"))))
        .sum();
    let vector_prefix = format!("{stem}.vectors.");
    let vectors: u64 = std::fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            name.starts_with(&vector_prefix) && name.ends_with(".json")
        })
        .map(|entry| entry.metadata().map_or(0, |meta| meta.len()))
        .sum();
    size(chain_file) + sidecars + vectors
}

pub(super) fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let kb = bytes as f64 / 1024.0;
    if kb < 1024.0 {
        return format!("{:.0} KB", kb.ceil());
    }
    let mb = kb / 1024.0;
    if mb < 1024.0 {
        return format!("{mb:.1} MB");
    }
    format!("{:.2} GB", mb / 1024.0)
}
