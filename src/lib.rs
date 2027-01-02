//! # MentisDB
//!
//! **Durable, semantic, hash-chained memory for long-running and multi-agent systems.**
//!
//! MentisDB is a standalone Rust crate that gives AI agents (and the harnesses that run them)
//! a persistent, queryable, cryptographically verifiable memory substrate.
//!
//! It stores semantically typed thoughts in an append-only, hash-chained log. Every thought
//! carries type, role, timestamp, optional relations to prior thoughts, importance, confidence,
//! and cryptographic integrity. The system supports powerful hybrid retrieval (lexical + vector
//! + graph) with automatic synonym expansion via a built-in thesaurus.
//!
//! ## When to Use This Crate Directly
//!
//! Use `mentisdb` as a library when you are building a **custom integration** into an agentic
//! harness and want one or more of the following:
//!
//! - Full control over the memory lifecycle inside your process
//! - Custom storage backends (database, S3, encrypted volumes, in-memory, etc.)
//! - Lowest possible latency (no IPC to a daemon)
//! - Tight integration with your existing runtime, scheduler, or agent framework
//! - Ability to extend or replace parts of the retrieval pipeline
//!
//! If you just want to give existing agents (Claude Code, Cursor, Codex, etc.) durable memory,
//! the [`mentisdb` daemon](https://github.com/MentisWare/mentisdb) + MCP/REST is usually simpler.
//!
//! ## Core Concepts
//!
//! - **[`Thought`]** — The fundamental unit. A typed, attributed, hash-chained record.
//! - **[`ThoughtInput`]** — What you provide when appending. The crate handles hashing, relations, and signing.
//! - **[`MentisDb`]** — The main handle. Owns the in-memory chain + indexes + storage adapter.
//! - **[`StorageAdapter`]** — The pluggable persistence layer. Implement this for custom backends.
//! - **Ranked Retrieval** — [`RankedSearchQuery`] + [`query_ranked`](MentisDb::query_ranked) gives you the full
//!   hybrid (lexical + vector + graph + thesaurus + RRF) experience.
//! - **Skill Registry** — Versioned, immutable instruction bundles for agents (git-like).
//!
//! ## Getting Started — Embedding in Your Harness
//!
//! ```rust,no_run
//! use std::path::PathBuf;
//! use mentisdb::{MentisDb, ThoughtInput, ThoughtType};
//!
//! # fn main() -> std::io::Result<()> {
//! // Open (or create) a durable chain
//! let mut chain = MentisDb::open_with_key(
//!     PathBuf::from("/var/lib/my-agent/memories"),
//!     "project-alpha"
//! )?;
//!
//! // Append a decision
//! chain.append_thought(
//!     "planner",
//!     ThoughtInput::new(
//!         ThoughtType::Decision,
//!         "We will use MentisDB as the single source of truth for project memory"
//!     )
//! )?;
//!
//! // Powerful ranked search (thesaurus is automatic since 0.9.9)
//! let results = chain.query_ranked(
//!     &mentisdb::RankedSearchQuery::new()
//!         .with_text("memory durability")
//!         .with_limit(10)
//! );
//!
//! for hit in results.hits {
//!     println!("{}: {}", hit.thought.id, hit.thought.content);
//! }
//! # Ok(())
//! # }
//! ```
//!
//! ## Extension Points for Custom Integrations
//!
//! | Need                              | Extension Point                          |
//! |-----------------------------------|------------------------------------------|
//! | Custom persistence                | [`StorageAdapter`] trait                 |
//! | Custom vector / embedding backend | Managed vector sidecars + [`search`] module |
//! | Custom retrieval logic            | Build on top of [`RankedSearchQuery`] + indexes |
//! | Versioned agent instructions      | [`SkillRegistry`]                        |
//! | Cryptographic provenance          | [`signable_thought_payload`] + Ed25519 keys |
//! | Real-time notifications           | Webhooks (`webhooks` module)             |
//!
//! ## Concurrency Model
//!
//! - `&MentisDb` is `Send + Sync`.
//! - Multiple threads can safely perform reads concurrently.
//! - Writes require `&mut self`. For highly concurrent write workloads, either
//!   serialize through a single writer task or run the daemon and talk to it over HTTP/MCP.
//!
//! ## Error Handling
//!
//! Most fallible operations return `std::io::Result`. Storage errors, hash-chain
//! integrity violations, and invalid references surface as `io::Error`. Higher-level
//! semantic errors (e.g. LLM extraction) use dedicated error types in the `llm` module.
//!
//! ## Custom Integration Patterns
//!
//! ### Direct Embedding vs Daemon
//!
//! | Approach              | Best For                                      | Trade-offs |
//! |-----------------------|-----------------------------------------------|----------|
//! | Embed the crate       | Custom harnesses, maximum control, low latency | You manage storage, concurrency, lifecycle |
//! | Use the daemon (MCP/REST) | Existing agent tools, quick integration     | Small IPC overhead, simpler for most users |
//!
//! Most serious custom integrations embed the crate directly.
//!
//! ### Recommended Architecture
//!
//! ```text
//! Your Agent Runtime
//!        │
//!        ▼
//! MentisDb (in-process)
//!   ├── StorageAdapter (your choice)
//!   ├── Vector Sidecars (optional)
//!   └── Skill Registry
//! ```
//!
//! Keep one long-lived `MentisDb` instance per logical "brain" (usually per project or user).
//!
//! ### Working with Skills from Rust
//!
//! ```rust,ignore
//! use mentisdb::SkillRegistry;
//!
//! let registry = SkillRegistry::open(&path)?;
//! let skill = registry.read_latest("my-agent-primer")?;
//! ```
//!
//! Skills are versioned and immutable — perfect for agent instruction management.
//!
//! ### Thought Signing & Provenance
//!
//! For multi-tenant or high-trust environments you can sign thoughts:
//!
//! ```rust,ignore
//! let payload = mentisdb::signable_thought_payload("agent-42", &input);
//! let signature = ed25519_sign(&payload, &private_key);
//! input.signing_key_id = Some("key-7".into());
//! input.thought_signature = Some(signature);
//! ```
//!
//! ### Vector Sidecars when Embedding
//!
//! You can register embedding providers directly:
//!
//! ```rust,ignore
//! use mentisdb::search::LocalTextEmbeddingProvider;
//!
//! chain.register_managed_vector_sidecar(
//!     ManagedVectorProviderKind::LocalTextV1,
//!     None, // use default model
//! )?;
//! ```
//!
//! ## Advanced Topics
//!
//! - **Deduplication**: Set `dedup_threshold` at open time for automatic `Supersedes` relations.
//! - **Implicit Graph**: The `ImplicitEdgeOverlay` adds semantic edges based on vector similarity.
//! - **RRF Reranking**: Enable on `RankedSearchQuery` when lexical and vector signals disagree.
//! - **Federated Search**: Search across multiple chains (including branches) in one call.
//!
//! ## Testing Custom Integrations
//!
//! The crate is designed to be highly testable:
//!
//! - Use `BinaryStorageAdapter` with a temp directory for realistic integration tests.
//! - Implement a simple in-memory `StorageAdapter` for fast unit tests.
//! - The search quality research harnesses (`tests/search_quality_research.rs`) are excellent real-world examples.
//!
//! ## Cookbook: Common Patterns
//!
//! ### Long-lived Brain
//!
//! Open once at startup and keep the handle for the lifetime of the process.
//!
//! ### Background Vector Work
//!
//! Rebuild vector sidecars in a background task so the main agent loop is never blocked.
//!
//! ### Self-Improving Loop
//!
//! Agent reads skill → runs → reflects → uploads improved skill version (history is preserved forever).
//!
//! ## Skill Registry from Rust
//!
//! MentisDB includes a powerful, versioned skill registry (git-like for agent instructions).
//!
//! ```rust,ignore
//! use mentisdb::SkillRegistry;
//!
//! let mut registry = SkillRegistry::open(&path)?;
//!
//! // Upload a new version of a skill
//! let upload = SkillUpload {
//!     skill_id: Some("my-agent-system-prompt".into()),
//!     content: include_str!("skills/system.md").to_string(),
//!     format: SkillFormat::Markdown,
//!     ..Default::default()
//! };
//!
//! registry.upload(&upload, "planner-agent")?;
//!
//! // Read the latest version for an agent at runtime
//! let skill = registry.read_latest("my-agent-system-prompt")?;
//! println!("{}", skill.latest_content);
//! ```
//!
//! Skills are immutable once uploaded. Old versions remain available forever for audit and rollback.
//!
//! ## Thought Signing & Cryptographic Provenance
//!
//! For multi-tenant systems or high-trust environments, you can cryptographically sign thoughts:
//!
//! ```rust,ignore
//! use mentisdb::signable_thought_payload;
//!
//! let payload = signable_thought_payload("agent-42", &input);
//! let signature = ed25519_sign(&payload, &my_private_key);
//!
//! input.signing_key_id = Some("key-7".to_string());
//! input.thought_signature = Some(signature);
//!
//! chain.append_thought("agent-42", input)?;
//! ```
//!
//! The daemon and clients can later verify signatures using the agent's registered public keys.
//!
//! ## Vector Sidecar Management (When Embedding)
//!
//! ```rust,ignore
//! // Register the built-in fastembed provider
//! chain.register_managed_vector_sidecar(
//!     ManagedVectorProviderKind::LocalTextV1,
//!     Some("all-MiniLM-L6-v2".to_string()), // model name
//! )?;
//!
//! // Later check status
//! let status = chain.vector_sidecar_status()?;
//! println!("Indexed {} thoughts", status.thought_count);
//! ```
//!
//! You can also bring your own embedding provider by implementing the traits in the `search` module.
//!
//! ## Error Handling & Durability
//!
//! - Most operations return `std::io::Result`.
//! - Storage errors, I/O failures, and hash-chain integrity violations are `io::Error`.
//! - Always call `flush()` before process exit if `auto_flush` is disabled.
//! - Use `dedup_threshold` for automatic `Supersedes` relations on near-duplicate content.
//!
//! ## Production Considerations for Custom Harnesses
//!
//! - Open the chain once at startup and keep the handle alive for the lifetime of the process.
//! - Consider running vector sidecar rebuilds in a background task on large chains.
//! - For extremely high write throughput from many threads, either serialize writes or use the daemon over HTTP/MCP.
//! - Monitor implicit edge overlay size on chains with >50k thoughts.
//! - Prefer the provided environment variable configuration (`MENTISDB_*`) for consistency with the daemon.
//! - Always call `flush()` before shutdown unless `auto_flush` is enabled.
//! - Use the backup/restore APIs (`backup` module) for disaster recovery and chain migration.
//!
//! ## Resilience & Durability
//!
//! MentisDB is designed for durability:
//!
//! - Every append produces a cryptographic hash chained to the previous thought.
//! - The `invalidated_thought_ids` set provides O(1) exclusion of superseded content
//!   from default search, ranked search, context bundles, and related retrieval.
//! - The skill registry is itself versioned and immutable.
//! - Full chain backups (`.mentis` files) are self-contained and verifiable.
//!
//! When building a custom integration, treat `MentisDb` as the source of truth
//! for agent state. Combine it with your own replication/backup strategy if you
//! need geographic redundancy.
//!
//! ## Next Steps for Integrators
//!
//! 1. Start with the examples above.
//! 2. Read the [Whitepaper](https://github.com/MentisWare/mentisdb/blob/master/WHITEPAPER.md).
//! 3. Study the test suite — it is full of realistic, battle-tested patterns.
//! 4. Explore the `search` module if you need advanced retrieval control.
//! 5. Reach out on GitHub if you're designing something unusual — we're happy to help shape the APIs.
//!
//! ## Common Pitfalls for New Integrators
//!
//! - Using the legacy `open()` method instead of `open_with_key`.
//! - Forgetting to call `flush()` on shutdown when `auto_flush` is false.
//! - Expecting `Thought` to be mutable (it is not — always append new thoughts).
//! - Trying to do very high-concurrency writes directly on a single `MentisDb` instance without serialization.
//! - Not using `refs` / relations when there is clear causality between thoughts.
//!
//! ---
//!
//! This crate is the foundation of the MentisDB ecosystem. Everything else
//! (daemon, MCP/REST server, dashboard, Python client, etc.) is built on top
//! of the stable, well-documented APIs you see here.
//!
//! We designed MentisDB to be infrastructure you can trust for years. Welcome.
#![warn(missing_docs)]

// Lets files that tests also compile through `#[path]` (the dashboard) name
// this crate as `mentisdb::...` and resolve identically in both builds.
extern crate self as mentisdb;

pub mod access;
pub mod audience;
pub mod auth;
pub mod backup;
#[cfg(feature = "server")]
pub mod cli;
#[cfg(feature = "server")]
pub(crate) mod dashboard;
#[cfg(feature = "server")]
#[cfg(test)]
mod dashboard_settings_tests;
pub(crate) mod decode_limits;
pub mod integrations;
pub mod lineage;
#[cfg(feature = "llm-extraction")]
pub mod llm;
pub mod migration;
pub mod operator;
pub mod paths;
pub(crate) mod private_fs;
pub mod prompt_text;
pub mod provenance;
pub mod read_auth;
pub mod search;
#[cfg(feature = "server")]
pub mod server;
#[cfg(feature = "server")]
pub mod server_body;
#[cfg(feature = "server")]
mod server_conn;
#[cfg(feature = "server")]
pub mod server_lean;
#[cfg(feature = "server")]
pub mod server_lens;
pub mod signing;
mod skills;
pub mod standing;
#[cfg(feature = "server")]
pub mod tui;
#[cfg(feature = "server")]
/// Webhook notification system for notifying external HTTP endpoints on thought append events.
pub mod webhooks;
pub use lineage::{
    contest_kind, AdviceCode, AppendAdvice, ParseSuccessorKindError, SuccessorKind, SuccessorNote,
    SuggestedTarget, VersionInfo, VersionStatus, MAX_LINEAGE_DEPTH,
};
#[cfg(feature = "server")]
pub use webhooks::{WebhookManager, WebhookPayload, WebhookRegistration, WebhookThought};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize, Serializer};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::{
    mpsc::{self, SyncSender},
    Arc, Mutex,
};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use uuid::Uuid;

use crate::search::vector::VectorSearchBackend;

pub use skills::{
    chain_scoped_skill_id, skill_chain_scope, SkillView, SKILL_CHAIN_SCOPE_SEPARATOR,
};
pub use skills::{
    export_skill, import_skill, migrate_skill_registry, SkillDocument, SkillEntry, SkillFormat,
    SkillQuery, SkillReadOutput, SkillRegistry, SkillRegistryCounts, SkillRegistryManifest,
    SkillRegistryMigrationReport, SkillSection, SkillStatus, SkillSummary, SkillUpload,
    SkillVersion, SkillVersionContent, SkillVersionSummary, MENTISDB_SKILL_CURRENT_SCHEMA_VERSION,
    MENTISDB_SKILL_REGISTRY_CURRENT_VERSION, MENTISDB_SKILL_REGISTRY_V1,
    MENTISDB_SKILL_REGISTRY_V2,
};
pub use standing::{
    StandingContext, StandingContextQuery, StandingEntry, StandingGroup,
    DEFAULT_STANDING_PER_TYPE_CAP, DEFAULT_STANDING_TOTAL_CAP, STANDING_DUPLICATE_THRESHOLD,
    UNVERIFIED_IMPORTANCE_CAP,
};

/// Persistence interface for MentisDb storage backends.
///
/// Storage adapters are responsible only for durable read and append
/// operations. The in-memory chain model, hashing, querying, and replay logic
/// remain inside [`MentisDb`].
///
/// # Example
///
/// ```
/// use std::path::PathBuf;
/// use mentisdb::{BinaryStorageAdapter, StorageAdapter};
///
/// let adapter = BinaryStorageAdapter::for_chain_key(PathBuf::from("/tmp/tc_store"), "demo");
/// let location = adapter.storage_location();
///
/// assert!(location.ends_with(".tcbin"));
/// ```
/// Trait for custom persistence backends.
///
/// Implement this trait if you are building a custom integration of MentisDB
/// into an agentic harness and need non-standard storage (e.g. database-backed,
/// S3, in-memory for testing, encrypted at rest, etc.).
///
/// The default on-disk implementation is [`BinaryStorageAdapter`].
///
/// # Example Use Case
///
/// A harness that wants to store all memory inside an existing Postgres
/// instance instead of local files can implement `StorageAdapter` and pass
/// it to [`MentisDb::open_with_storage`].
/// Pluggable persistence backend for a MentisDB chain.
///
/// The default implementation is [`BinaryStorageAdapter`], which writes
/// length-prefixed bincode to a local file. You can implement this trait
/// to store chains in a remote database, distributed filesystem, or any
/// other durable medium.
///
/// Implementations must be `Send + Sync` because `MentisDb` is shared
/// across threads. All methods are called synchronously; if your backend
/// is async, block on the runtime inside the implementation.
///
/// # When to Implement a Custom Adapter
///
/// - You need replication across multiple machines.
/// - You want to store chains in an existing database (PostgreSQL, SQLite, etc.).
/// - You need encryption-at-rest that the default adapter does not provide.
/// - You are building a hosted MentisDB service with multi-tenant storage.
pub trait StorageAdapter: Send + Sync {
    /// The error of the last write, if no write has succeeded since.
    fn write_failure(&self) -> Option<String> {
        None
    }

    /// Load all persisted thoughts in append order.
    fn load_thoughts(&self) -> io::Result<Vec<Thought>>;

    /// Persist a newly appended thought (must be durable after this call
    /// returns, or after a subsequent `flush()` depending on `auto_flush`).
    fn append_thought(&self, thought: &Thought) -> io::Result<()>;

    /// Flush any pending buffered writes.
    ///
    /// Adapters that do not buffer may leave the default no-op implementation.
    fn flush(&self) -> io::Result<()> {
        Ok(())
    }

    /// Reconfigure whether appends should be flushed immediately.
    fn set_auto_flush(&self, _auto_flush: bool) -> io::Result<()> {
        Ok(())
    }

    /// Human-readable description of where data lives (for logging / UI).
    fn storage_location(&self) -> String;

    /// The kind of storage this adapter represents.
    fn storage_kind(&self) -> StorageAdapterKind;

    /// Return the filesystem path if this adapter is file-backed.
    fn storage_path(&self) -> Option<&Path>;
}

/// Legacy MentisDb storage schema version.
pub const MENTISDB_SCHEMA_V0: u32 = 0;
/// First registry-backed MentisDb storage schema version.
pub const MENTISDB_SCHEMA_V1: u32 = 1;
/// Schema version 2: adds [`ThoughtType::Reframe`], [`ThoughtRelationKind::Supersedes`],
/// and optional cross-chain [`ThoughtRelation::chain_key`].
pub const MENTISDB_SCHEMA_V2: u32 = 2;
/// Schema version 3: adds temporal validity fields [`ThoughtRelation::valid_at`]
/// and [`ThoughtRelation::invalid_at`] for time-bounded fact management.
pub const MENTISDB_SCHEMA_V3: u32 = 3;
/// Alias for the latest supported MentisDb storage schema version.
pub const MENTISDB_CURRENT_VERSION: u32 = MENTISDB_SCHEMA_V3;
/// A `schema_version` of `4` stamped by MentisDB builds from March and April
/// 2026 on records that have the schema-3 layout.
///
/// Every release up to 0.10.10 decoded any `schema_version >= 3` as schema 3,
/// so real chains (the oldest chain of at least one installation has hundreds
/// of such records) were written and read this way. Readers keep accepting `4`
/// as schema 3 and normalize it in memory. The stored hash of such a record was
/// computed with `schema_version = 4`, so verification keeps the stored value
/// (see `migration::HashRebuilder`) and the migration engine rebuilds the hashes
/// under schema 3.
///
/// `4` is therefore taken: the next thought schema must be `5`, and only values
/// above this alias are "newer than supported".
///
/// ```
/// use mentisdb::{MENTISDB_CURRENT_VERSION, MENTISDB_LEGACY_SCHEMA_V4_ALIAS};
/// assert_eq!(MENTISDB_LEGACY_SCHEMA_V4_ALIAS, MENTISDB_CURRENT_VERSION + 1);
/// ```
pub const MENTISDB_LEGACY_SCHEMA_V4_ALIAS: u32 = 4;
const MENTISDB_REGISTRY_FILENAME: &str = "mentisdb-registry.json";
const LEGACY_THOUGHTCHAIN_REGISTRY_FILENAME: &str = "thoughtchain-registry.json";

fn current_schema_version() -> u32 {
    MENTISDB_CURRENT_VERSION
}

/// Supported durable storage formats for MentisDb.
///
/// This enum selects the backend for new chains. `Binary` is the only
/// supported format for creating new chains; JSONL files written by older
/// versions can still be read and migrated but cannot be used for new chains.
///
/// # Example
///
/// ```
/// use std::str::FromStr;
/// use mentisdb::StorageAdapterKind;
///
/// let kind = StorageAdapterKind::from_str("binary").unwrap();
/// assert_eq!(kind.as_str(), "binary");
/// ```
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash, Default)]
pub enum StorageAdapterKind {
    /// Length-prefixed binary serialization of `Thought` records.
    #[default]
    Binary,
    /// Legacy newline-delimited JSON storage. Kept in the registry schema for
    /// backwards-compatibility only; cannot be used to create new chains.
    Jsonl,
}

impl StorageAdapterKind {
    /// Return the stable lowercase name of this adapter kind.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Binary => "binary",
            Self::Jsonl => "jsonl",
        }
    }

    /// Return the file extension used by this adapter kind.
    pub fn file_extension(self) -> &'static str {
        match self {
            Self::Binary => "tcbin",
            Self::Jsonl => "jsonl",
        }
    }

    /// Create a boxed storage adapter for a durable chain key.
    ///
    /// Returns an error if called with [`StorageAdapterKind::Jsonl`]; use
    /// `migrate_registered_chains` to convert legacy JSONL chains to binary
    /// before opening them.
    ///
    /// # Example
    ///
    /// ```rust,no_run
    /// use std::path::PathBuf;
    /// use mentisdb::{StorageAdapter, StorageAdapterKind};
    ///
    /// let adapter = StorageAdapterKind::Binary
    ///     .for_chain_key(PathBuf::from("/tmp/tc_kind"), "demo");
    /// assert!(adapter.storage_location().ends_with(".tcbin"));
    /// ```
    pub fn for_chain_key<P: AsRef<Path>>(
        self,
        chain_dir: P,
        chain_key: &str,
    ) -> Box<dyn StorageAdapter> {
        Box::new(BinaryStorageAdapter::for_chain_key(chain_dir, chain_key))
    }
}

impl fmt::Display for StorageAdapterKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for StorageAdapterKind {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "binary" => Ok(Self::Binary),
            "jsonl" => Ok(Self::Jsonl),
            other => Err(format!(
                "Unsupported MentisDb storage adapter '{other}'. Expected 'binary'"
            )),
        }
    }
}

/// Private read-only adapter for legacy JSONL files.
///
/// Used only during migration; cannot be constructed outside this module.
#[derive(Debug)]
struct LegacyJsonlReadAdapter {
    file_path: PathBuf,
}

impl LegacyJsonlReadAdapter {
    fn new(file_path: PathBuf) -> Self {
        Self { file_path }
    }
}

impl StorageAdapter for LegacyJsonlReadAdapter {
    fn load_thoughts(&self) -> io::Result<Vec<Thought>> {
        if !self.file_path.exists() {
            return Ok(Vec::new());
        }
        let file = fs::File::open(&self.file_path)?;
        let reader = BufReader::new(file);
        let mut entries = Vec::new();
        for line in reader.lines() {
            let line = line?;
            if line.trim().is_empty() {
                continue;
            }
            let thought: Thought = serde_json::from_str(&line).map_err(|e| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("Failed to parse thought: {e}"),
                )
            })?;
            entries.push(thought);
        }
        Ok(entries)
    }

    fn append_thought(&self, _thought: &Thought) -> io::Result<()> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "JSONL chains are read-only; run `mentisdb migrate` to convert to binary.",
        ))
    }

    fn storage_location(&self) -> String {
        self.file_path.display().to_string()
    }

    fn storage_kind(&self) -> StorageAdapterKind {
        StorageAdapterKind::Jsonl
    }

    fn storage_path(&self) -> Option<&Path> {
        Some(self.file_path.as_path())
    }
}

/// Append-only binary storage adapter for MentisDb.
///
/// Each record is stored as a length-prefixed bincode-serialized [`Thought`],
/// keeping append operations simple while avoiding JSON parse overhead on
/// reload.
///
/// ## Write buffering
///
/// When `auto_flush = true` (the default), appends are queued to a dedicated
/// background writer and the caller blocks until the writer flushes them to the
/// OS. Concurrent requests can share a short group-commit window, preserving
/// durable-ack semantics while reducing contention on highly concurrent write
/// workloads.
///
/// When `auto_flush = false`, appends are handed to a bounded background-writer
/// queue. The worker batches records and flushes them to disk every
/// [`FLUSH_THRESHOLD`] entries (or when the adapter is explicitly flushed or
/// dropped). This mode dramatically increases batch-append throughput at the
/// cost of potentially losing the current in-memory batch plus any queued
/// acknowleded appends on a hard crash.
///
/// ## Clone behaviour
///
/// Cloning creates a *new* adapter for the same file path with a fresh, empty
/// write state (no background writer). The clone shares no state with the
/// original. **Do not use both the original and the clone for writes
/// concurrently** — each maintains its own in-memory view of the chain tip
/// (`prev_hash`), so concurrent appends will produce records whose `prev_hash`
/// values don't link, corrupting the hash chain. Use clones only as read-only
/// views of the same file.
///
/// # Example
///
/// ```rust,no_run
/// use std::path::PathBuf;
/// use mentisdb::{BinaryStorageAdapter, StorageAdapter};
///
/// let adapter = BinaryStorageAdapter::for_chain_key(PathBuf::from("/tmp/tc_bin"), "agent-memory");
/// assert!(adapter.storage_location().ends_with(".tcbin"));
/// ```
pub struct BinaryStorageAdapter {
    file_path: PathBuf,
    /// Interior-mutable write state.  The `Mutex` allows `&self` calls in the
    /// [`StorageAdapter`] trait to mutate the file handle and background writer.
    state: Mutex<WriterState>,
    background_error: Arc<Mutex<Option<BackgroundWriteError>>>,
}

impl std::fmt::Debug for BinaryStorageAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let auto_flush = self
            .state
            .lock()
            .expect("BinaryStorageAdapter state mutex poisoned")
            .auto_flush;
        f.debug_struct("BinaryStorageAdapter")
            .field("file_path", &self.file_path)
            .field("auto_flush", &auto_flush)
            .finish_non_exhaustive()
    }
}

/// Manual `Clone`: produces a fresh adapter for the same path.
///
/// The clone does **not** share the open file handle or any buffered bytes —
/// it starts with a clean writer state, identical to a newly constructed
/// adapter.
impl Clone for BinaryStorageAdapter {
    fn clone(&self) -> Self {
        Self::with_auto_flush(self.file_path.clone(), self.is_auto_flush())
    }
}

/// Number of deferred appends before the write buffer is flushed to disk.
///
/// Only relevant when `BinaryStorageAdapter::auto_flush = false`.
pub const FLUSH_THRESHOLD: usize = 16;

/// Number of queued append requests allowed before writers backpressure callers.
///
/// 8× FLUSH_THRESHOLD gives bursts of 128 queued records before back-pressure,
/// reducing stalls when multiple callers append concurrently.
const BACKGROUND_WRITE_QUEUE_CAPACITY: usize = FLUSH_THRESHOLD * 8;

/// Maximum time a durable append waits for more work before forcing a flush.
///
/// Defaults to 2 ms. Override with `MENTISDB_GROUP_COMMIT_MS` environment variable.
/// Setting to 0 disables batching entirely (lowest latency, lowest throughput).
const GROUP_COMMIT_WINDOW_DEFAULT_MS: u64 = 2;

fn group_commit_window() -> Duration {
    let ms = std::env::var("MENTISDB_GROUP_COMMIT_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(GROUP_COMMIT_WINDOW_DEFAULT_MS);
    Duration::from_millis(ms)
}

/// Whether each durable group commit is followed by `sync_data` (power-loss
/// durability).
///
/// Off by default: on macOS `sync_data` is `F_FULLFSYNC` and costs several
/// milliseconds per commit, which cut ingestion throughput roughly in half in
/// measurements. Enable with `MENTISDB_FSYNC=1` (also `true`, `on`, `yes`).
/// Explicit [`BinaryStorageAdapter::flush`], shutdown and drop always sync.
fn fsync_on_commit() -> bool {
    std::env::var("MENTISDB_FSYNC").is_ok_and(|value| {
        matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "on" | "yes"
        )
    })
}

/// Number of append-driven chain-registration count updates to batch before
/// rewriting the global registry file.
const CHAIN_REGISTRATION_FLUSH_THRESHOLD: usize = FLUSH_THRESHOLD;

/// Number of append-driven agent-registry sidecar updates to batch before
/// rewriting the per-chain registry JSON when buffered writes are enabled.
const AGENT_REGISTRY_FLUSH_THRESHOLD: usize = FLUSH_THRESHOLD;
const ENTITY_TYPE_REGISTRY_FLUSH_THRESHOLD: usize = FLUSH_THRESHOLD;

/// Maximum allowed bincode payload size for a single thought record (DoS protection).
const MAX_THOUGHT_PAYLOAD_BYTES: u64 = 10 * 1024 * 1024; // 10 MB

/// The `InvalidInput` error for a thought whose record would exceed
/// [`MAX_THOUGHT_PAYLOAD_BYTES`]. `bytes` is the exact record size at the
/// storage backstop, or the lower bound found by the early reject in
/// `MentisDb::append_thought_inner`; either way it is over the limit.
fn thought_too_large_error(bytes: u64) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        format!(
            "thought is too large: its record is {bytes} bytes, the limit is \
             {MAX_THOUGHT_PAYLOAD_BYTES} (content, tags, concepts and the other fields together)"
        ),
    )
}

#[derive(Debug, Clone)]
struct BackgroundWriteError {
    kind: io::ErrorKind,
    message: String,
    /// A new writer may carry on: the file holds nothing of the failed batch
    /// and every record of it had a caller waiting, who was told it failed.
    carry_on: bool,
}

impl BackgroundWriteError {
    fn from_io_error(error: &io::Error) -> Self {
        Self {
            kind: error.kind(),
            message: error.to_string(),
            carry_on: false,
        }
    }

    fn to_io_error(&self) -> io::Error {
        io::Error::new(self.kind, self.message.clone())
    }
}

enum WriteCommand {
    Append {
        payload: Vec<u8>,
        ack_tx: Option<mpsc::Sender<io::Result<()>>>,
    },
    Flush(mpsc::Sender<io::Result<()>>),
    Shutdown(mpsc::Sender<io::Result<()>>),
}

struct BackgroundWriter {
    tx: SyncSender<WriteCommand>,
    join: JoinHandle<()>,
}

/// Mutable write state held inside [`BinaryStorageAdapter`].
struct WriterState {
    auto_flush: bool,
    /// Background writer used for both strict and buffered modes.
    background_writer: Option<BackgroundWriter>,
}

impl WriterState {
    fn new(auto_flush: bool) -> Self {
        Self {
            auto_flush,
            background_writer: None,
        }
    }

    fn ensure_background_writer(
        &mut self,
        file_path: &Path,
        error_state: &Arc<Mutex<Option<BackgroundWriteError>>>,
    ) -> io::Result<&BackgroundWriter> {
        if failed_cleanly(error_state) {
            if let Some(worker) = self.background_writer.take() {
                // It has already reported the failure it stops on.
                let _ = worker.shutdown(error_state);
            }
        }
        if self.background_writer.is_none() {
            clear_background_error(error_state);
            self.background_writer = Some(BackgroundWriter::spawn(
                file_path.to_path_buf(),
                error_state.clone(),
            )?);
        }
        Ok(self.background_writer.as_ref().unwrap())
    }
}

fn open_append_writer(file_path: &Path) -> io::Result<File> {
    if let Some(parent) = file_path.parent() {
        if !parent.as_os_str().is_empty() {
            private_fs::create_dir_all(parent)?;
        }
    }
    private_fs::options()
        .create(true)
        .append(true)
        .open(file_path)
}

/// What a group commit needs from the chain file: append bytes, learn the
/// committed length, roll a failed write back, and force data to disk.
///
/// A trait (rather than `File`) so tests can inject write and sync failures.
trait CommitFile: Write {
    /// Current length of the file in bytes.
    fn committed_len(&self) -> io::Result<u64>;
    /// Cut the file back to `len` bytes.
    fn truncate_to(&mut self, len: u64) -> io::Result<()>;
    /// Flush file data (not necessarily metadata) to stable storage.
    fn sync_data(&self) -> io::Result<()>;
}

impl CommitFile for File {
    fn committed_len(&self) -> io::Result<u64> {
        Ok(self.metadata()?.len())
    }

    fn truncate_to(&mut self, len: u64) -> io::Result<()> {
        self.set_len(len)
    }

    fn sync_data(&self) -> io::Result<()> {
        File::sync_data(self)
    }
}

/// Write the pending group commit to the chain file.
///
/// The buffer is cleared on *every* outcome. Retaining it after a failure made
/// the writer's shutdown flush append the same bytes a second time, so a full
/// disk (partial write) or a failed `fsync` left a torn record followed by a
/// duplicate of it, which no torn-tail repair can read past. Instead a failed
/// write is rolled back to the pre-commit length so the file never holds a
/// partial record, and a failed sync leaves the (complete) records in place;
/// either way the caller reports the error to every waiting append.
fn flush_background_buffer(
    file: &mut Option<File>,
    file_path: &Path,
    write_buffer: &mut Vec<u8>,
    dirty_count: &mut usize,
    sync: bool,
) -> io::Result<()> {
    if write_buffer.is_empty() {
        return Ok(());
    }
    let result = match file {
        Some(file) => commit_group(file, write_buffer, sync),
        None => open_append_writer(file_path)
            .and_then(|opened| commit_group(file.insert(opened), write_buffer, sync)),
    };
    write_buffer.clear();
    *dirty_count = 0;
    result
}

/// Append `buffer` to `file`, rolling the file back if the write fails.
fn commit_group<F: CommitFile>(file: &mut F, buffer: &[u8], sync: bool) -> io::Result<()> {
    let start = file.committed_len()?;
    if let Err(error) = file.write_all(buffer).and_then(|()| file.flush()) {
        // Best effort: a failed rollback leaves a torn tail that the next open
        // repairs, which is no worse than before.
        let _ = file.truncate_to(start);
        return Err(error);
    }
    if sync {
        // One fsync per group commit: acknowledged durable appends survive
        // power loss, not just process crashes.
        file.sync_data()?;
    }
    Ok(())
}

/// The length of the file at `path`, 0 if there is none yet, or `None` if it
/// cannot be told.
fn file_length(path: &Path) -> Option<u64> {
    match fs::metadata(path) {
        Ok(metadata) => Some(metadata.len()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Some(0),
        Err(_) => None,
    }
}

fn set_background_error(error_state: &Arc<Mutex<Option<BackgroundWriteError>>>, error: &io::Error) {
    if let Ok(mut slot) = error_state.lock() {
        if slot.is_none() {
            *slot = Some(BackgroundWriteError::from_io_error(error));
        }
    }
}

fn clear_background_error(error_state: &Arc<Mutex<Option<BackgroundWriteError>>>) {
    if let Ok(mut slot) = error_state.lock() {
        *slot = None;
    }
}

fn current_background_error(
    error_state: &Arc<Mutex<Option<BackgroundWriteError>>>,
) -> Option<io::Error> {
    error_state
        .lock()
        .ok()
        .and_then(|slot| slot.as_ref().map(BackgroundWriteError::to_io_error))
}

/// Record a failed commit that left memory and disk agreeing.
fn set_recoverable_background_error(
    error_state: &Arc<Mutex<Option<BackgroundWriteError>>>,
    error: &io::Error,
) {
    if let Ok(mut slot) = error_state.lock() {
        slot.get_or_insert_with(|| BackgroundWriteError::from_io_error(error))
            .carry_on = true;
    }
}

fn failed_cleanly(error_state: &Arc<Mutex<Option<BackgroundWriteError>>>) -> bool {
    error_state
        .lock()
        .is_ok_and(|slot| slot.as_ref().is_some_and(|error| error.carry_on))
}

fn clone_io_error(error: &io::Error) -> io::Error {
    io::Error::new(error.kind(), error.to_string())
}

fn clone_io_result(result: &io::Result<()>) -> io::Result<()> {
    match result {
        Ok(()) => Ok(()),
        Err(error) => Err(clone_io_error(error)),
    }
}

impl BackgroundWriter {
    fn spawn(
        file_path: PathBuf,
        error_state: Arc<Mutex<Option<BackgroundWriteError>>>,
    ) -> io::Result<Self> {
        repair_torn_binary_tail(&file_path)?;
        let (tx, rx) = mpsc::sync_channel(BACKGROUND_WRITE_QUEUE_CAPACITY);
        let join = thread::Builder::new()
            .name("mentisdb-binary-writer".to_string())
            .spawn(move || {
                enum PostFlushAction {
                    Flush(mpsc::Sender<io::Result<()>>),
                    Shutdown(Option<mpsc::Sender<io::Result<()>>>),
                }

                let mut file: Option<File> = None;
                // Pre-reserve enough for a typical group commit (16 thoughts × ~512 bytes each).
                let mut write_buffer = Vec::with_capacity(FLUSH_THRESHOLD * 512);
                let mut dirty_count = 0usize;
                let mut durable_acks: Vec<mpsc::Sender<io::Result<()>>> = Vec::new();
                // Read once at thread start so every append in this writer uses
                // the same window. Avoids env::var() calls in the hot path.
                let commit_window = group_commit_window();
                let sync_commits = fsync_on_commit();
                while let Ok(command) = rx.recv() {
                    let result = match command {
                        WriteCommand::Append { payload, ack_tx } => {
                            write_buffer.extend_from_slice(&payload);
                            dirty_count += 1;
                            if let Some(ack_tx) = ack_tx {
                                durable_acks.push(ack_tx);
                                let mut follow_up: Option<PostFlushAction> = None;
                                // Drain whatever is already queued without
                                // waiting. Only when more work actually arrived
                                // is it worth holding the group open for the
                                // commit window; a lone append flushes at once.
                                let mut deadline: Option<Instant> = None;
                                loop {
                                    let next = match deadline {
                                        None => rx.try_recv().map_err(|error| match error {
                                            mpsc::TryRecvError::Empty => {
                                                mpsc::RecvTimeoutError::Timeout
                                            }
                                            mpsc::TryRecvError::Disconnected => {
                                                mpsc::RecvTimeoutError::Disconnected
                                            }
                                        }),
                                        Some(deadline) => {
                                            let remaining =
                                                deadline.saturating_duration_since(Instant::now());
                                            if remaining.is_zero() {
                                                break;
                                            }
                                            rx.recv_timeout(remaining)
                                        }
                                    };
                                    match next {
                                        Ok(WriteCommand::Append { payload, ack_tx }) => {
                                            write_buffer.extend_from_slice(&payload);
                                            dirty_count += 1;
                                            if let Some(ack_tx) = ack_tx {
                                                durable_acks.push(ack_tx);
                                            }
                                            if deadline.is_none() && !commit_window.is_zero() {
                                                deadline = Some(Instant::now() + commit_window);
                                            }
                                        }
                                        Ok(WriteCommand::Flush(ack_tx)) => {
                                            follow_up = Some(PostFlushAction::Flush(ack_tx));
                                            break;
                                        }
                                        Ok(WriteCommand::Shutdown(ack_tx)) => {
                                            follow_up =
                                                Some(PostFlushAction::Shutdown(Some(ack_tx)));
                                            break;
                                        }
                                        Err(mpsc::RecvTimeoutError::Timeout) => break,
                                        Err(mpsc::RecvTimeoutError::Disconnected) => {
                                            follow_up = Some(PostFlushAction::Shutdown(None));
                                            break;
                                        }
                                    }
                                }
                                let all_waiting = dirty_count == durable_acks.len();
                                let length = file_length(&file_path);
                                let result = flush_background_buffer(
                                    &mut file,
                                    &file_path,
                                    &mut write_buffer,
                                    &mut dirty_count,
                                    sync_commits,
                                );
                                if let Err(error) = &result {
                                    // A failed sync leaves its records in the
                                    // file, which memory does not have.
                                    if all_waiting
                                        && length.is_some()
                                        && file_length(&file_path) == length
                                    {
                                        set_recoverable_background_error(&error_state, error);
                                    } else {
                                        set_background_error(&error_state, error);
                                    }
                                }
                                for ack in durable_acks.drain(..) {
                                    let _ = ack.send(clone_io_result(&result));
                                }
                                match follow_up {
                                    Some(PostFlushAction::Flush(ack_tx)) => {
                                        let _ = ack_tx.send(clone_io_result(&result));
                                        result
                                    }
                                    Some(PostFlushAction::Shutdown(ack_tx)) => {
                                        if let Some(ack_tx) = ack_tx {
                                            let _ = ack_tx.send(clone_io_result(&result));
                                        }
                                        break;
                                    }
                                    None => result,
                                }
                            } else if dirty_count >= FLUSH_THRESHOLD {
                                flush_background_buffer(
                                    &mut file,
                                    &file_path,
                                    &mut write_buffer,
                                    &mut dirty_count,
                                    false,
                                )
                            } else {
                                Ok(())
                            }
                        }
                        WriteCommand::Flush(ack_tx) => {
                            let result = flush_background_buffer(
                                &mut file,
                                &file_path,
                                &mut write_buffer,
                                &mut dirty_count,
                                true,
                            );
                            let response = match &result {
                                Ok(()) => Ok(()),
                                Err(error) => {
                                    set_background_error(&error_state, error);
                                    Err(io::Error::new(error.kind(), error.to_string()))
                                }
                            };
                            let _ = ack_tx.send(response);
                            result
                        }
                        WriteCommand::Shutdown(ack_tx) => {
                            let result = flush_background_buffer(
                                &mut file,
                                &file_path,
                                &mut write_buffer,
                                &mut dirty_count,
                                true,
                            );
                            let response = match &result {
                                Ok(()) => Ok(()),
                                Err(error) => {
                                    set_background_error(&error_state, error);
                                    Err(io::Error::new(error.kind(), error.to_string()))
                                }
                            };
                            let _ = ack_tx.send(response);
                            break;
                        }
                    };
                    if let Err(error) = result {
                        set_background_error(&error_state, &error);
                        break;
                    }
                }
                if let Err(error) = flush_background_buffer(
                    &mut file,
                    &file_path,
                    &mut write_buffer,
                    &mut dirty_count,
                    true,
                ) {
                    set_background_error(&error_state, &error);
                }
            })
            .map_err(|error| io::Error::other(format!("Failed to spawn binary writer: {error}")))?;
        Ok(Self { tx, join })
    }

    fn append(
        &self,
        payload: Vec<u8>,
        durable: bool,
        error_state: &Arc<Mutex<Option<BackgroundWriteError>>>,
    ) -> io::Result<()> {
        if let Some(error) = current_background_error(error_state) {
            return Err(error);
        }
        if durable {
            let (ack_tx, ack_rx) = mpsc::channel();
            self.tx
                .send(WriteCommand::Append {
                    payload,
                    ack_tx: Some(ack_tx),
                })
                .map_err(|_| {
                    current_background_error(error_state).unwrap_or_else(|| {
                        io::Error::new(
                            io::ErrorKind::BrokenPipe,
                            "Binary background writer thread stopped",
                        )
                    })
                })?;
            ack_rx.recv().unwrap_or_else(|_| {
                Err(current_background_error(error_state).unwrap_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::BrokenPipe,
                        "Binary background writer acknowledgement channel closed",
                    )
                }))
            })
        } else {
            self.tx
                .send(WriteCommand::Append {
                    payload,
                    ack_tx: None,
                })
                .map_err(|_| {
                    current_background_error(error_state).unwrap_or_else(|| {
                        io::Error::new(
                            io::ErrorKind::BrokenPipe,
                            "Binary background writer thread stopped",
                        )
                    })
                })
        }
    }

    fn flush(&self, error_state: &Arc<Mutex<Option<BackgroundWriteError>>>) -> io::Result<()> {
        let (ack_tx, ack_rx) = mpsc::channel();
        self.tx.send(WriteCommand::Flush(ack_tx)).map_err(|_| {
            current_background_error(error_state).unwrap_or_else(|| {
                io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "Binary background writer thread stopped",
                )
            })
        })?;
        ack_rx.recv().unwrap_or_else(|_| {
            Err(current_background_error(error_state).unwrap_or_else(|| {
                io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "Binary background writer acknowledgement channel closed",
                )
            }))
        })
    }

    fn shutdown(self, error_state: &Arc<Mutex<Option<BackgroundWriteError>>>) -> io::Result<()> {
        let (ack_tx, ack_rx) = mpsc::channel();
        let send_result = self.tx.send(WriteCommand::Shutdown(ack_tx));
        let ack_result = match send_result {
            Ok(()) => ack_rx.recv().unwrap_or_else(|_| {
                Err(current_background_error(error_state).unwrap_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::BrokenPipe,
                        "Binary background writer acknowledgement channel closed",
                    )
                }))
            }),
            Err(_) => Err(current_background_error(error_state).unwrap_or_else(|| {
                io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "Binary background writer thread stopped",
                )
            })),
        };
        let join_result = self.join.join();
        if join_result.is_err() {
            return Err(io::Error::other("Binary background writer thread panicked"));
        }
        ack_result
    }
}

impl BinaryStorageAdapter {
    /// Create a binary adapter for an explicit file path with `auto_flush = true`.
    pub fn new(file_path: PathBuf) -> Self {
        Self::with_auto_flush(file_path, true)
    }

    /// Create a binary adapter with an explicit `auto_flush` setting.
    ///
    /// Pass `auto_flush = true` for durable group-commit acknowledgements or
    /// `auto_flush = false` for fire-and-forget batching. Call
    /// [`flush`][Self::flush] or rely on the `Drop` impl to persist the final
    /// buffered batch before shutdown.
    pub fn with_auto_flush(file_path: PathBuf, auto_flush: bool) -> Self {
        Self {
            file_path,
            state: Mutex::new(WriterState::new(auto_flush)),
            background_error: Arc::new(Mutex::new(None)),
        }
    }

    /// Create a binary adapter using the stable MentisDb filename for a chain key.
    pub fn for_chain_key<P: AsRef<Path>>(chain_dir: P, chain_key: &str) -> Self {
        let file_path = chain_dir.as_ref().join(chain_storage_filename(
            chain_key,
            StorageAdapterKind::Binary,
        ));
        Self::new(file_path)
    }

    /// Return the underlying binary path.
    pub fn file_path(&self) -> &PathBuf {
        &self.file_path
    }

    /// Return whether this adapter requires a durable flush acknowledgement for
    /// every append.
    pub fn is_auto_flush(&self) -> bool {
        self.state
            .lock()
            .expect("BinaryStorageAdapter state mutex poisoned")
            .auto_flush
    }

    /// Flush any queued or buffered bytes to disk immediately.
    ///
    /// In both modes this blocks until the background writer drains its queue
    /// and flushes all pending records to the OS. In `auto_flush = true`, each
    /// append already waits for a durable flush, so this is usually only needed
    /// as an explicit barrier before reads or shutdown.
    ///
    /// # Errors
    ///
    /// Returns an [`io::Error`] if the underlying write or flush fails.
    pub fn flush(&self) -> io::Result<()> {
        let state = self
            .state
            .lock()
            .expect("BinaryStorageAdapter state mutex poisoned");
        // After a clean failure nothing is waiting to be written.
        if failed_cleanly(&self.background_error) {
            return Ok(());
        }
        if let Some(worker) = state.background_writer.as_ref() {
            return worker.flush(&self.background_error);
        }
        if let Some(error) = current_background_error(&self.background_error) {
            return Err(error);
        }
        Ok(())
    }
}

impl Drop for BinaryStorageAdapter {
    /// Flush any remaining buffered bytes to disk on drop.
    ///
    /// Errors are silently ignored here (we cannot propagate them from `Drop`).
    /// Callers that require guaranteed durability should call [`flush`][BinaryStorageAdapter::flush]
    /// explicitly before dropping.
    fn drop(&mut self) {
        if let Ok(mut state) = self.state.lock() {
            if let Some(worker) = state.background_writer.take() {
                let _ = worker.shutdown(&self.background_error);
            }
        }
    }
}

impl StorageAdapter for BinaryStorageAdapter {
    fn load_thoughts(&self) -> io::Result<Vec<Thought>> {
        // Flush any buffered writes so the file reflects the full chain state
        // before we re-read it.
        BinaryStorageAdapter::flush(self)?;
        load_binary_thoughts(&self.file_path)
    }

    fn append_thought(&self, thought: &Thought) -> io::Result<()> {
        // Serialize directly into a length-prefixed wire record in one allocation.
        // Reserve 8 bytes for the u64 length prefix, then write the bincode payload
        // into the same buffer so we never copy bytes a second time.
        let mut record = Vec::with_capacity(8 + 256); // 256 = typical thought size estimate
        record.extend_from_slice(&[0u8; 8]); // placeholder for length prefix
        bincode::serde::encode_into_std_write(thought, &mut record, bincode::config::standard())
            .map_err(|e| io::Error::other(format!("Failed to serialize thought: {e}")))?;
        let payload_len = (record.len() - 8) as u64;
        // The loader refuses a record over the cap (DoS protection), and one
        // such record makes the whole chain fail to open. So the cap is
        // enforced here too, before anything is written: the append fails
        // with `InvalidInput` (400 over REST/MCP) and the chain, on disk and
        // in memory, is untouched (the caller pushes only after this
        // succeeds).
        if payload_len > MAX_THOUGHT_PAYLOAD_BYTES {
            return Err(thought_too_large_error(payload_len));
        }
        record[..8].copy_from_slice(&payload_len.to_le_bytes());

        let mut state = self
            .state
            .lock()
            .expect("BinaryStorageAdapter state mutex poisoned");
        let durable = state.auto_flush;
        let worker = state.ensure_background_writer(&self.file_path, &self.background_error)?;
        worker.append(record, durable, &self.background_error)
    }

    fn flush(&self) -> io::Result<()> {
        BinaryStorageAdapter::flush(self)
    }

    fn set_auto_flush(&self, auto_flush: bool) -> io::Result<()> {
        let mut state = self
            .state
            .lock()
            .expect("BinaryStorageAdapter state mutex poisoned");
        if state.auto_flush == auto_flush {
            if auto_flush {
                state.ensure_background_writer(&self.file_path, &self.background_error)?;
            }
            return Ok(());
        }

        if auto_flush {
            if let Some(worker) = state.background_writer.as_ref() {
                worker.flush(&self.background_error)?;
            }
            state.auto_flush = true;
            return Ok(());
        }

        state.ensure_background_writer(&self.file_path, &self.background_error)?;
        state.auto_flush = false;
        Ok(())
    }

    fn storage_location(&self) -> String {
        self.file_path.display().to_string()
    }

    fn storage_kind(&self) -> StorageAdapterKind {
        StorageAdapterKind::Binary
    }

    fn storage_path(&self) -> Option<&Path> {
        Some(self.file_path.as_path())
    }

    fn write_failure(&self) -> Option<String> {
        current_background_error(&self.background_error).map(|error| error.to_string())
    }
}

/// Supported public-key algorithms for agent identity records.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum PublicKeyAlgorithm {
    /// Ed25519 signing keys.
    Ed25519,
}

impl PublicKeyAlgorithm {
    /// Return the stable lowercase name of this key algorithm.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ed25519 => "ed25519",
        }
    }
}

impl fmt::Display for PublicKeyAlgorithm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for PublicKeyAlgorithm {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "ed25519" => Ok(Self::Ed25519),
            other => Err(format!(
                "Unsupported MentisDb public-key algorithm '{other}'. Expected 'ed25519'"
            )),
        }
    }
}

/// Public verification key associated with an agent identity.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AgentPublicKey {
    /// Stable identifier for the key.
    pub key_id: String,
    /// Cryptographic algorithm used by the key.
    pub algorithm: PublicKeyAlgorithm,
    /// Raw public-key bytes.
    pub public_key_bytes: Vec<u8>,
    /// UTC timestamp when the key was registered.
    pub added_at: DateTime<Utc>,
    /// UTC timestamp when the key was revoked, if any.
    pub revoked_at: Option<DateTime<Utc>>,
}

/// Current status of an agent record in the registry.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum AgentStatus {
    /// The agent is active.
    Active,
    /// The agent has been revoked or retired.
    Revoked,
}

impl AgentStatus {
    /// Return the stable lowercase name of this agent status.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Revoked => "revoked",
        }
    }
}

impl fmt::Display for AgentStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for AgentStatus {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "active" => Ok(Self::Active),
            "revoked" | "disabled" => Ok(Self::Revoked),
            other => Err(format!(
                "Unsupported MentisDb agent status '{other}'. Expected 'active' or 'revoked'"
            )),
        }
    }
}

/// Registry entry describing one durable agent identity.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AgentRecord {
    /// Stable producer identifier used in thoughts.
    pub agent_id: String,
    /// Friendly display label for the agent.
    pub display_name: String,
    /// Optional owner, tenant, or grouping label.
    pub owner: Option<String>,
    /// Optional summary of what the agent does.
    pub description: Option<String>,
    /// Historical display-name aliases.
    pub aliases: Vec<String>,
    /// Public verification keys associated with the agent.
    pub public_keys: Vec<AgentPublicKey>,
    /// Lifecycle status of the agent identity.
    pub status: AgentStatus,
    /// First thought index observed for this agent in the chain.
    pub first_seen_index: Option<u64>,
    /// Most recent thought index observed for this agent in the chain.
    pub last_seen_index: Option<u64>,
    /// First observed timestamp for this agent in the chain.
    pub first_seen_at: Option<DateTime<Utc>>,
    /// Most recent observed timestamp for this agent in the chain.
    pub last_seen_at: Option<DateTime<Utc>>,
    /// Number of thoughts attributed to this agent in the chain.
    pub thought_count: u64,
}

impl AgentRecord {
    fn stub(agent_id: &str) -> Self {
        Self {
            agent_id: agent_id.to_string(),
            display_name: agent_id.to_string(),
            owner: None,
            description: None,
            aliases: Vec::new(),
            public_keys: Vec::new(),
            status: AgentStatus::Active,
            first_seen_index: None,
            last_seen_index: None,
            first_seen_at: None,
            last_seen_at: None,
            thought_count: 0,
        }
    }

    fn new(
        agent_id: &str,
        display_name: &str,
        owner: Option<&str>,
        index: u64,
        timestamp: DateTime<Utc>,
    ) -> Self {
        Self {
            agent_id: agent_id.to_string(),
            display_name: if display_name.trim().is_empty() {
                agent_id.to_string()
            } else {
                display_name.trim().to_string()
            },
            owner: owner
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(ToOwned::to_owned),
            description: None,
            aliases: Vec::new(),
            public_keys: Vec::new(),
            status: AgentStatus::Active,
            first_seen_index: Some(index),
            last_seen_index: Some(index),
            first_seen_at: Some(timestamp),
            last_seen_at: Some(timestamp),
            thought_count: 1,
        }
    }

    /// Fold one observed thought into the record.
    ///
    /// Returns `true` when an *identity* field (display name, aliases, owner)
    /// changed. The activity counters (`thought_count`, `last_seen_*`) always
    /// move but are derived from the chain on every open, so callers only
    /// need to rewrite the registry file for identity changes.
    fn observe(
        &mut self,
        display_name: Option<&str>,
        owner: Option<&str>,
        index: u64,
        timestamp: DateTime<Utc>,
    ) -> bool {
        let mut identity_changed = false;
        if let Some(display_name) = display_name
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            if !equals_case_insensitive(display_name, &self.display_name)
                && !self
                    .aliases
                    .iter()
                    .any(|alias| equals_case_insensitive(alias, display_name))
            {
                self.aliases.push(self.display_name.clone());
                self.display_name = display_name.to_string();
                identity_changed = true;
            }
        }

        if self.owner.is_none() {
            self.owner = owner
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(ToOwned::to_owned);
            identity_changed |= self.owner.is_some();
        }

        self.last_seen_index = Some(index);
        self.last_seen_at = Some(timestamp);
        self.thought_count += 1;
        identity_changed
    }

    fn set_display_name(&mut self, display_name: &str) {
        let display_name = display_name.trim();
        if display_name.is_empty() || display_name == self.display_name {
            return;
        }
        if !equals_case_insensitive(display_name, &self.display_name)
            && !self
                .aliases
                .iter()
                .any(|alias| equals_case_insensitive(alias, display_name))
        {
            self.aliases.push(self.display_name.clone());
        }
        self.display_name = display_name.to_string();
    }

    fn set_owner(&mut self, owner: Option<&str>) {
        self.owner = owner
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned);
    }

    fn set_description(&mut self, description: Option<&str>) {
        self.description = description
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned);
    }

    fn add_alias(&mut self, alias: &str) {
        let alias = alias.trim();
        if alias.is_empty()
            || equals_case_insensitive(alias, &self.display_name)
            || self
                .aliases
                .iter()
                .any(|existing| equals_case_insensitive(existing, alias))
        {
            return;
        }
        self.aliases.push(alias.to_string());
    }

    /// File `key` unless its id is already taken: an id is never rebound here,
    /// so a caller that forgot to check cannot replace or revive a key.
    fn add_public_key(&mut self, key: AgentPublicKey) {
        if !self.public_keys.iter().any(|k| k.key_id == key.key_id) {
            self.public_keys.push(key);
        }
    }

    fn revoke_key(&mut self, key_id: &str, revoked_at: DateTime<Utc>) -> bool {
        if let Some(existing) = self.public_keys.iter_mut().find(|key| key.key_id == key_id) {
            existing.revoked_at = Some(revoked_at);
            true
        } else {
            false
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
/// Per-chain registry of agents that have written thoughts.
///
/// When you append a thought with a new `agent_id`, MentisDB automatically
/// creates or updates an entry in this registry. This is extremely useful
/// for custom integrations that need to know "which agents have been active
/// on this chain".
///
/// The registry is persisted alongside the chain and is always kept in sync.
pub struct AgentRegistry {
    /// Registry entries keyed by stable `agent_id`.
    pub agents: BTreeMap<String, AgentRecord>,
}

impl AgentRegistry {
    /// Fold one observed thought into the registry; returns `true` when the
    /// registry gained an agent or an agent's identity changed (see
    /// [`AgentRecord::observe`]), i.e. when the file on disk is out of date in
    /// a way a reload cannot reconstruct.
    fn observe(
        &mut self,
        agent_id: &str,
        display_name: Option<&str>,
        owner: Option<&str>,
        index: u64,
        timestamp: DateTime<Utc>,
    ) -> bool {
        match self.agents.get_mut(agent_id) {
            Some(record) => record.observe(display_name, owner, index, timestamp),
            None => {
                let display_name = display_name.unwrap_or(agent_id);
                let record = AgentRecord::new(agent_id, display_name, owner, index, timestamp);
                self.agents.insert(agent_id.to_string(), record);
                true
            }
        }
    }
}

/// Registry entry describing one observed entity type in a chain.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EntityTypeRecord {
    /// The entity type label.
    pub entity_type: String,
    /// First thought index where this entity type was observed.
    pub first_seen_index: Option<u64>,
    /// Most recent thought index where this entity type was observed.
    pub last_seen_index: Option<u64>,
    /// First observed timestamp for this entity type in the chain.
    pub first_seen_at: Option<DateTime<Utc>>,
    /// Most recent observed timestamp for this entity type in the chain.
    pub last_seen_at: Option<DateTime<Utc>>,
    /// Number of thoughts attributed to this entity type in the chain.
    pub thought_count: u64,
}

impl EntityTypeRecord {
    fn new(entity_type: &str, index: u64, timestamp: DateTime<Utc>) -> Self {
        Self {
            entity_type: entity_type.to_string(),
            first_seen_index: Some(index),
            last_seen_index: Some(index),
            first_seen_at: Some(timestamp),
            last_seen_at: Some(timestamp),
            thought_count: 1,
        }
    }

    fn observe(&mut self, index: u64, timestamp: DateTime<Utc>) {
        self.last_seen_index = Some(index);
        self.last_seen_at = Some(timestamp);
        self.thought_count += 1;
    }
}

/// Per-chain registry of the entity types that have been observed on thoughts.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EntityTypeRegistry {
    /// Registry entries keyed by entity type label.
    pub entity_types: BTreeMap<String, EntityTypeRecord>,
}

impl EntityTypeRegistry {
    fn observe(&mut self, entity_type: &str, index: u64, timestamp: DateTime<Utc>) {
        match self.entity_types.get_mut(entity_type) {
            Some(record) => record.observe(index, timestamp),
            None => {
                let record = EntityTypeRecord::new(entity_type, index, timestamp);
                self.entity_types.insert(entity_type.to_string(), record);
            }
        }
    }
}

/// Result of the signature verification a chain goes through when it opens.
///
/// Only chains with governance records are verified. Thoughts that fail are
/// **quarantined**: hidden from every reader, never returned by any route, and
/// listed here and in the signature report, like invalid policy records. A
/// chain is served only after verification finished (it runs inside `open`),
/// so there is no window in which unverified private thoughts are readable.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerificationReport {
    /// Thoughts examined by this run (the whole chain, or what is newer than
    /// the checkpoint).
    pub checked: usize,
    /// Whether a valid signed checkpoint let this run skip the verified prefix.
    pub checkpoint_used: bool,
    /// A valid signed checkpoint says the chain once had more thoughts than it
    /// has now: records were removed from the file.
    pub truncated_since_checkpoint: bool,
    /// A valid signed checkpoint exists but the chain file no longer matches it
    /// (shorter, or the verified prefix changed): the file was truncated or
    /// rewritten. The chain is **locked**: nothing is served to any reader.
    /// After checking the file, the operator deletes `<chain>.verified.json`
    /// to re-seal it.
    pub diverged_from_checkpoint: bool,
    /// Positions quarantined (this run and inherited from the checkpoint).
    pub quarantined: Vec<u64>,
    /// Why each newly quarantined position failed.
    pub reasons: Vec<(u64, String)>,
}

#[derive(Serialize, Deserialize)]
struct VerifiedCheckpoint {
    format: String,
    chain_key: String,
    count: usize,
    head_hash: String,
    keys_root: String,
    seq: Option<u64>,
    quarantined: Vec<u64>,
    operator_public_key: String,
    signature: String,
}

/// Metadata describing one registered thought chain.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
/// Metadata record for a single chain in the daemon registry.
///
/// Every time a chain is opened or modified, the daemon updates its
/// registration in the global `MentisDbRegistry`. This lets the dashboard
/// and CLI list chains without opening every file.
///
/// Custom integrations typically do not construct this directly; it is
/// produced by `MentisDb::open` and `load_registered_chains`.
pub struct MentisDbRegistration {
    /// Stable chain identifier.
    pub chain_key: String,
    /// Storage schema version for the active chain file.
    pub version: u32,
    /// Storage adapter used by the active chain file.
    pub storage_adapter: StorageAdapterKind,
    /// Human-readable location of the active chain file.
    pub storage_location: String,
    /// Number of persisted thoughts in the chain.
    pub thought_count: u64,
    /// Number of agents in the per-chain registry.
    pub agent_count: usize,
    /// Number of distinct entity types in the per-chain registry.
    #[serde(default)]
    pub entity_type_count: usize,
    /// Whether the chain has private segments (see [`audience`]). Lets listings
    /// show only public counts for a chain without opening it. Absent in
    /// registries written before this field existed, which reads as `false`.
    #[serde(default)]
    pub has_private: bool,
    /// Number of thoughts in public segments; meaningful when `has_private`.
    #[serde(default)]
    pub public_thought_count: u64,
    /// UTC timestamp when the registration was created.
    pub created_at: DateTime<Utc>,
    /// UTC timestamp when the registration was last updated.
    pub updated_at: DateTime<Utc>,
}

/// Registry of all known thought chains in one storage directory.
///
/// The daemon maintains this registry at `$MENTISDB_DIR/chains.json`. It
/// stores a [`MentisDbRegistration`] for every chain that has ever been
/// opened, allowing fast listing without touching individual chain files.
///
/// Use `load_registered_chains()` to read the registry, and
/// `deregister_chain()` to remove an entry together with the chain's files.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MentisDbRegistry {
    /// Version of the registry file itself.
    pub version: u32,
    /// Registered chains keyed by stable `chain_key`.
    pub chains: BTreeMap<String, MentisDbRegistration>,
}

/// Summary of a successful chain schema migration.
///
/// When MentisDB bumps its on-disk format (e.g. V2 → V3), existing chains
/// are transparently upgraded on open. This struct captures what happened
/// so callers can log or audit the change.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MentisDbMigrationReport {
    /// Stable chain identifier.
    pub chain_key: String,
    /// Previous storage schema version.
    pub from_version: u32,
    /// New storage schema version.
    pub to_version: u32,
    /// Storage adapter used by the source chain file.
    pub source_storage_adapter: StorageAdapterKind,
    /// Storage adapter used by the migrated chain.
    pub storage_adapter: StorageAdapterKind,
    /// Number of migrated thoughts.
    pub thought_count: u64,
    /// Path where the legacy chain file was archived.
    pub archived_legacy_path: Option<PathBuf>,
}

/// Progress notifications emitted during migration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MentisDbMigrationEvent {
    /// A migration run is starting for a chain.
    Started {
        /// Stable chain identifier.
        chain_key: String,
        /// Previous storage schema version.
        from_version: u32,
        /// Target storage schema version.
        to_version: u32,
        /// One-based chain counter within this migration run.
        current: usize,
        /// Total number of chains in this migration run.
        total: usize,
    },
    /// A chain finished migrating successfully.
    Completed {
        /// Stable chain identifier.
        chain_key: String,
        /// Previous storage schema version.
        from_version: u32,
        /// Target storage schema version.
        to_version: u32,
        /// One-based chain counter within this migration run.
        current: usize,
        /// Total number of chains in this migration run.
        total: usize,
    },
    /// A current-version chain is being reconciled to the target storage adapter
    /// or repaired after an integrity/storage mismatch.
    StartedReconciliation {
        /// Stable chain identifier.
        chain_key: String,
        /// Storage adapter used by the source chain file.
        from_storage_adapter: StorageAdapterKind,
        /// Storage adapter expected after reconciliation.
        to_storage_adapter: StorageAdapterKind,
        /// One-based chain counter within this reconciliation run.
        current: usize,
        /// Total number of chains in this reconciliation run.
        total: usize,
    },
    /// A current-version chain finished reconciling successfully.
    CompletedReconciliation {
        /// Stable chain identifier.
        chain_key: String,
        /// Storage adapter used by the source chain file.
        from_storage_adapter: StorageAdapterKind,
        /// Storage adapter expected after reconciliation.
        to_storage_adapter: StorageAdapterKind,
        /// One-based chain counter within this reconciliation run.
        current: usize,
        /// Total number of chains in this reconciliation run.
        total: usize,
    },
    /// A chain's stored hashes are being recomputed to the canonical bincode algorithm.
    ///
    /// Emitted once per chain when upgrading from a version that used JSON-based hashing
    /// (≤ 0.7.7) to the faster bincode-based algorithm (≥ 0.7.8).
    StartedHashRehash {
        /// Stable chain identifier.
        chain_key: String,
        /// One-based chain counter within this rehash run.
        current: usize,
        /// Total number of chains being rehashed.
        total: usize,
    },
    /// A chain finished hash rehashing successfully.
    CompletedHashRehash {
        /// Stable chain identifier.
        chain_key: String,
        /// One-based chain counter within this rehash run.
        current: usize,
        /// Total number of chains being rehashed.
        total: usize,
    },
}

/// Semantic category describing what changed in the agent's internal model.
///
/// `ThoughtType` is intentionally semantic rather than operational. For example,
/// `Summary` describes the meaning of the thought, while
/// [`ThoughtRole::Compression`] captures why it was emitted.
///
/// # Example
///
/// ```
/// use mentisdb::ThoughtType;
///
/// let thought_type = ThoughtType::Constraint;
/// let json = serde_json::to_string(&thought_type).unwrap();
///
/// assert_eq!(json, "\"Constraint\"");
/// ```
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
/// Semantic classification of a thought.
///
/// `ThoughtType` answers the question "What *kind* of memory is this?"
/// It is one of the most important fields for filtering and understanding
/// the contents of a chain in custom integrations.
///
/// The variants are designed to be useful across many different agent
/// architectures while still being specific enough to enable powerful
/// retrieval and analysis.
pub enum ThoughtType {
    /// A user's stated preference changed or became explicit.
    PreferenceUpdate,
    /// A durable characteristic of the user was learned.
    UserTrait,
    /// The agent's model of its relationship with the user changed.
    RelationshipUpdate,
    /// A concrete observation was recorded.
    Finding,
    /// A higher-level synthesis or realization was recorded.
    Insight,
    /// A factual piece of information was learned.
    FactLearned,
    /// A recurring pattern was detected across events or interactions.
    PatternDetected,
    /// A tentative explanation or prediction was formed.
    Hypothesis,
    /// The agent recorded an error in its prior reasoning or action.
    Mistake,
    /// The agent recorded the corrected version of a prior mistake.
    Correction,
    /// A durable lesson or operating heuristic was distilled from prior work.
    LessonLearned,
    /// A previously trusted assumption was invalidated.
    AssumptionInvalidated,
    /// A requirement or hard limit was identified.
    Constraint,
    /// A plan for future work was created or updated.
    Plan,
    /// A smaller unit of work was carved out from a broader plan.
    Subgoal,
    /// A concrete choice was made.
    Decision,
    /// The agent changed its overall approach.
    StrategyShift,
    /// An open-ended curiosity or line of exploration was recorded.
    Wonder,
    /// An unresolved question was recorded.
    Question,
    /// A possible future direction or design concept was proposed.
    Idea,
    /// An experiment or trial was proposed or executed.
    Experiment,
    /// A meaningful action was performed.
    ActionTaken,
    /// A task or milestone was completed.
    TaskComplete,
    /// A checkpoint suitable for resumption was recorded.
    Checkpoint,
    /// A broader snapshot of current state was recorded.
    StateSnapshot,
    /// Work or context was explicitly handed to another actor.
    Handoff,
    /// A summary view of prior thoughts was recorded.
    Summary,
    /// An unexpected outcome or mismatch was observed.
    Surprise,
    /// The agent recontextualised a prior thought, negative pattern, or anchoring
    /// error without denying or deleting it.  Use `Reframe` when the original
    /// thought was accurate but its framing was unhelpful, and a durable shift in
    /// interpretation should be recorded alongside the original.
    ///
    /// # NOTE FOR MAINTAINERS
    /// New variants must ALWAYS be appended at the END of this enum.
    /// Bincode encodes variants by their integer index; inserting mid-enum
    /// shifts all subsequent indices and silently corrupts persisted data.
    Reframe,
    /// A high-level objective or desired outcome that the agent or team is
    /// working toward. Broader than a `Plan` (which describes *how*) and
    /// broader than a `Subgoal` (which is a component of a plan). Use `Goal`
    /// to capture *what* the agent is trying to achieve so that future
    /// sessions can orient quickly even if the plan details have changed.
    Goal,
    /// A memory record produced by the LLM-extracted memories pipeline.
    ///
    /// This variant marks thoughts that were automatically extracted from
    /// free-form agent text via an LLM. It allows filtering for
    /// LLM-origin memories during retrieval.
    ///
    /// Note: the pipeline itself assigns more specific semantic types
    /// (e.g. `Decision`, `PreferenceUpdate`) to individual extracted
    /// memories. `LLMExtracted` is used when the pipeline itself needs
    /// to be recorded as the source of the memory.
    LLMExtracted,
    /// A signed access-policy governance record (see [`access`]).
    ///
    /// Reserved: it cannot be appended through [`MentisDb::append_thought`];
    /// only [`MentisDb::set_access_policy`] writes it, after verifying the
    /// signature and the signer's authority. Chains containing it cannot be
    /// read by MentisDB versions that predate this variant.
    AccessPolicy,
}

/// Error returned when a string cannot be parsed as a [`ThoughtType`].
///
/// The [`Display`](std::fmt::Display) implementation lists every valid type, so
/// CLI and service callers can surface an actionable message instead of an
/// opaque schema rejection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseThoughtTypeError {
    input: String,
}

impl ParseThoughtTypeError {
    /// The original input string that failed to parse.
    pub fn input(&self) -> &str {
        &self.input
    }
}

impl std::fmt::Display for ParseThoughtTypeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "Unknown ThoughtType '{}'. Valid types: {}",
            self.input,
            ThoughtType::ALL
                .iter()
                .map(ThoughtType::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        )
    }
}

impl std::error::Error for ParseThoughtTypeError {}

impl ThoughtType {
    /// Every valid [`ThoughtType`], in declaration order.
    ///
    /// Useful for validating user input, generating help text, or building
    /// filter UIs without hard-coding the variant list.
    pub const ALL: [ThoughtType; 32] = [
        ThoughtType::PreferenceUpdate,
        ThoughtType::UserTrait,
        ThoughtType::RelationshipUpdate,
        ThoughtType::Finding,
        ThoughtType::Insight,
        ThoughtType::FactLearned,
        ThoughtType::PatternDetected,
        ThoughtType::Hypothesis,
        ThoughtType::Mistake,
        ThoughtType::Correction,
        ThoughtType::LessonLearned,
        ThoughtType::AssumptionInvalidated,
        ThoughtType::Constraint,
        ThoughtType::Plan,
        ThoughtType::Subgoal,
        ThoughtType::Decision,
        ThoughtType::StrategyShift,
        ThoughtType::Wonder,
        ThoughtType::Question,
        ThoughtType::Idea,
        ThoughtType::Experiment,
        ThoughtType::ActionTaken,
        ThoughtType::TaskComplete,
        ThoughtType::Checkpoint,
        ThoughtType::StateSnapshot,
        ThoughtType::Handoff,
        ThoughtType::Summary,
        ThoughtType::Surprise,
        ThoughtType::Reframe,
        ThoughtType::Goal,
        ThoughtType::LLMExtracted,
        ThoughtType::AccessPolicy,
    ];

    /// Canonical PascalCase name for this thought type.
    ///
    /// This is the value accepted and emitted by the REST and MCP APIs.
    /// Parsing is case-insensitive and ignores non-alphanumeric characters, so
    /// `"fact-learned"`, `"factlearned"`, and `"FactLearned"` all resolve to
    /// [`ThoughtType::FactLearned`].
    ///
    /// # Examples
    ///
    /// ```
    /// use mentisdb::ThoughtType;
    ///
    /// assert_eq!(ThoughtType::FactLearned.as_str(), "FactLearned");
    /// assert_eq!(
    ///     "fact-learned".parse::<ThoughtType>().unwrap(),
    ///     ThoughtType::FactLearned
    /// );
    /// ```
    pub fn as_str(&self) -> &'static str {
        match self {
            ThoughtType::PreferenceUpdate => "PreferenceUpdate",
            ThoughtType::UserTrait => "UserTrait",
            ThoughtType::RelationshipUpdate => "RelationshipUpdate",
            ThoughtType::Finding => "Finding",
            ThoughtType::Insight => "Insight",
            ThoughtType::FactLearned => "FactLearned",
            ThoughtType::PatternDetected => "PatternDetected",
            ThoughtType::Hypothesis => "Hypothesis",
            ThoughtType::Mistake => "Mistake",
            ThoughtType::Correction => "Correction",
            ThoughtType::LessonLearned => "LessonLearned",
            ThoughtType::AssumptionInvalidated => "AssumptionInvalidated",
            ThoughtType::Constraint => "Constraint",
            ThoughtType::Plan => "Plan",
            ThoughtType::Subgoal => "Subgoal",
            ThoughtType::Decision => "Decision",
            ThoughtType::StrategyShift => "StrategyShift",
            ThoughtType::Wonder => "Wonder",
            ThoughtType::Question => "Question",
            ThoughtType::Idea => "Idea",
            ThoughtType::Experiment => "Experiment",
            ThoughtType::ActionTaken => "ActionTaken",
            ThoughtType::TaskComplete => "TaskComplete",
            ThoughtType::Checkpoint => "Checkpoint",
            ThoughtType::StateSnapshot => "StateSnapshot",
            ThoughtType::Handoff => "Handoff",
            ThoughtType::Summary => "Summary",
            ThoughtType::Surprise => "Surprise",
            ThoughtType::Reframe => "Reframe",
            ThoughtType::Goal => "Goal",
            ThoughtType::LLMExtracted => "LLMExtracted",
            ThoughtType::AccessPolicy => "AccessPolicy",
        }
    }
}

impl std::fmt::Display for ThoughtType {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl std::str::FromStr for ThoughtType {
    type Err = ParseThoughtTypeError;

    /// Parse a [`ThoughtType`] from a case-insensitive, separator-insensitive
    /// label such as `"FactLearned"`, `"fact-learned"`, or `"fact learned"`.
    ///
    /// # Errors
    ///
    /// Returns [`ParseThoughtTypeError`] when the label does not match any
    /// variant. The error message lists every valid type.
    fn from_str(input: &str) -> Result<Self, Self::Err> {
        let normalized: String = input
            .chars()
            .filter(|character| character.is_ascii_alphanumeric())
            .collect::<String>()
            .to_lowercase();
        let thought_type = match normalized.as_str() {
            "preferenceupdate" => ThoughtType::PreferenceUpdate,
            "usertrait" => ThoughtType::UserTrait,
            "relationshipupdate" => ThoughtType::RelationshipUpdate,
            "finding" => ThoughtType::Finding,
            "insight" => ThoughtType::Insight,
            "factlearned" => ThoughtType::FactLearned,
            "patterndetected" => ThoughtType::PatternDetected,
            "hypothesis" => ThoughtType::Hypothesis,
            "mistake" => ThoughtType::Mistake,
            "correction" => ThoughtType::Correction,
            "lessonlearned" => ThoughtType::LessonLearned,
            "assumptioninvalidated" => ThoughtType::AssumptionInvalidated,
            "constraint" => ThoughtType::Constraint,
            "plan" => ThoughtType::Plan,
            "subgoal" => ThoughtType::Subgoal,
            "decision" => ThoughtType::Decision,
            "strategyshift" => ThoughtType::StrategyShift,
            "wonder" => ThoughtType::Wonder,
            "question" => ThoughtType::Question,
            "idea" => ThoughtType::Idea,
            "experiment" => ThoughtType::Experiment,
            "actiontaken" => ThoughtType::ActionTaken,
            "taskcomplete" => ThoughtType::TaskComplete,
            "checkpoint" => ThoughtType::Checkpoint,
            "statesnapshot" => ThoughtType::StateSnapshot,
            "handoff" => ThoughtType::Handoff,
            "summary" => ThoughtType::Summary,
            "surprise" => ThoughtType::Surprise,
            "reframe" => ThoughtType::Reframe,
            "goal" => ThoughtType::Goal,
            "llmextracted" => ThoughtType::LLMExtracted,
            "accesspolicy" => ThoughtType::AccessPolicy,
            _ => {
                return Err(ParseThoughtTypeError {
                    input: input.to_string(),
                })
            }
        };
        Ok(thought_type)
    }
}

/// Operational role of a thought inside the system.
///
/// Roles answer how a thought is being used by the system, which lets callers
/// distinguish semantic meaning from lifecycle mechanics.
///
/// # Example
///
/// ```
/// use mentisdb::ThoughtRole;
///
/// assert_eq!(ThoughtRole::default(), ThoughtRole::Memory);
/// ```
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash, Default)]
/// The operational role a thought plays in an agent's cognitive process.
///
/// Roles are orthogonal to `ThoughtType`. While `ThoughtType` describes *what*
/// the thought means semantically, `ThoughtRole` describes *how* it is intended
/// to be used (e.g. as long-term memory vs a temporary checkpoint).
///
/// This distinction is very useful in custom integrations for filtering and
/// prioritizing retrieval.
pub enum ThoughtRole {
    /// Durable long-term memory.
    #[default]
    Memory,
    /// Shorter-lived or more speculative working memory.
    WorkingMemory,
    /// A synthesized summary role.
    Summary,
    /// A role emitted during context compression.
    Compression,
    /// A role intended primarily for resumption checkpoints.
    Checkpoint,
    /// A role intended for handoff to another actor or process.
    Handoff,
    /// A role intended mainly for traceability or audit logs.
    Audit,
    /// A role emitted during deliberate post-incident or post-struggle reflection.
    Retrospective,
}

/// Visibility scope for a thought.
///
/// Scopes control which agents or sessions can see a thought during
/// retrieval. They are stored as a `scope:{variant}` tag on the thought
/// (e.g. `"scope:user"`, `"scope:session"`, `"scope:agent"`) so no schema
/// migration is required.
///
/// # Example
///
/// ```
/// use mentisdb::MemoryScope;
///
/// assert_eq!(MemoryScope::User.as_tag(), "scope:user");
/// assert_eq!(MemoryScope::Session.as_tag(), "scope:session");
/// assert_eq!(MemoryScope::Agent.as_tag(), "scope:agent");
/// ```
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash, Default)]
/// Visibility scope for a thought.
///
/// Scopes are stored as tags (`scope:user`, `scope:session`, `scope:agent`) and
/// can be used to filter results in ranked search and other queries.
///
/// This is particularly useful in multi-agent or multi-user harnesses where
/// you want to control what different agents can "see" in shared chains.
pub enum MemoryScope {
    /// Visible to all agents sharing the same user identity.
    #[default]
    User,
    /// Visible only within the session that created it.
    Session,
    /// Visible only to the agent that created it.
    Agent,
}

impl MemoryScope {
    /// Return the tag string used to mark this scope on a thought.
    pub fn as_tag(&self) -> &'static str {
        match self {
            MemoryScope::User => "scope:user",
            MemoryScope::Session => "scope:session",
            MemoryScope::Agent => "scope:agent",
        }
    }

    /// Parse a scope tag string back to a `MemoryScope`.
    ///
    /// Returns `None` if the string is not a recognized scope tag.
    pub fn from_tag(tag: &str) -> Option<Self> {
        match tag {
            "scope:user" => Some(MemoryScope::User),
            "scope:session" => Some(MemoryScope::Session),
            "scope:agent" => Some(MemoryScope::Agent),
            _ => None,
        }
    }
}

impl fmt::Display for MemoryScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_tag())
    }
}

/// Why a thought points to another thought.
///
/// # Example
///
/// ```
/// use mentisdb::ThoughtRelationKind;
///
/// assert_eq!(ThoughtRelationKind::Corrects as u8, ThoughtRelationKind::Corrects as u8);
/// ```
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
/// The semantic meaning of a relation between two thoughts.
///
/// These relation kinds form the basis of the thought graph and are used
/// heavily during graph expansion in ranked search.
///
/// Custom integrations often use these to model causality, corrections,
/// summaries, and branching between different lines of agent reasoning.
pub enum ThoughtRelationKind {
    /// A general back-reference.
    References,
    /// The source thought summarizes the target thought.
    Summarizes,
    /// The source thought corrects the target thought.
    Corrects,
    /// The source thought invalidates the target thought.
    Invalidates,
    /// The source thought was caused by the target thought.
    CausedBy,
    /// The source thought supports the target thought.
    Supports,
    /// The source thought contradicts the target thought.
    Contradicts,
    /// The source thought was derived from the target thought.
    DerivedFrom,
    /// The source thought continues the work or state of the target thought.
    ContinuesFrom,
    /// The source thought is the genesis of a branch chain that diverged from
    /// the target thought on another chain. The target lives on the source
    /// chain identified by [`ThoughtRelation::chain_key`].
    BranchesFrom,
    /// A generic semantic relation exists between source and target.
    RelatedTo,
    /// The source thought supersedes the target thought.
    ///
    /// Use when the source thought replaces a prior belief, plan, or fact
    /// without the prior being a clear *error* (use [`ThoughtRelationKind::Corrects`] or
    /// [`ThoughtRelationKind::Invalidates`] for errors).  The target thought is retained for
    /// audit. Default retrieval excludes the superseded target unless the caller
    /// opts into [`ThoughtQuery::with_include_invalidated`].
    Supersedes,
}

/// Return `true` when `kind` marks its relation target as superseded for retrieval.
///
/// Used when building the invalidation set and when filtering search candidates.
#[inline]
pub const fn is_invalidating_relation_kind(kind: ThoughtRelationKind) -> bool {
    matches!(
        kind,
        ThoughtRelationKind::Supersedes
            | ThoughtRelationKind::Corrects
            | ThoughtRelationKind::Invalidates
    )
}

/// Configuration for the LLM-extracted memories pipeline.
///
/// Pass this to [`MentisDb::extract_memories`] to configure the OpenAI-compatible
/// LLM endpoint that transforms free-form text into structured memory records.
///
/// # Example
///
/// ```
/// use mentisdb::LlmExtractionConfig;
///
/// let config = LlmExtractionConfig {
///     base_url: "https://api.openai.com/v1".to_string(),
///     api_key: std::env::var("OPENAI_API_KEY").unwrap_or_else(|_| "sk-placeholder".to_string()),
///     model: "gpt-4".to_string(),
/// };
/// ```
#[derive(Debug, Clone)]
/// Configuration for LLM-based memory extraction.
///
/// Used with [`extract_memories_from_text`](crate::llm::extract_memories_from_text) and related functions
/// when you want to turn raw agent text, logs, or reasoning traces into
/// structured `ThoughtInput` records.
///
/// This is an opt-in feature (behind the `llm-extraction` feature flag).
pub struct LlmExtractionConfig {
    /// OpenAI-compatible API base URL.
    ///
    /// Defaults to `https://api.openai.com/v1` when empty.
    pub base_url: String,
    /// API key for authentication.
    ///
    /// Required. Must not be empty.
    pub api_key: String,
    /// Model identifier (e.g., "gpt-4o", "claude-3-sonnet").
    ///
    /// Defaults to `gpt-4o` when empty.
    pub model: String,
}

impl LlmExtractionConfig {
    /// Create a new LLM extraction config from environment variables.
    ///
    /// Reads:
    /// - `OPENAI_API_KEY` (required)
    /// - `LLM_BASE_URL` (defaults to `https://api.openai.com/v1`)
    /// - `LLM_MODEL` (defaults to `gpt-4o`)
    pub fn from_env() -> Result<Self, LlmExtractionError> {
        let api_key = std::env::var("OPENAI_API_KEY").map_err(|_| {
            LlmExtractionError::NotConfigured("OPENAI_API_KEY is not set".to_string())
        })?;

        Ok(Self {
            base_url: std::env::var("LLM_BASE_URL")
                .unwrap_or_else(|_| "https://api.openai.com/v1".to_string()),
            api_key,
            model: std::env::var("LLM_MODEL").unwrap_or_else(|_| "gpt-4".to_string()),
        })
    }
}

/// Token usage statistics from an LLM API call.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default)]
pub struct TokenUsage {
    /// Number of tokens in the prompt.
    pub prompt_tokens: u32,
    /// Number of tokens in the completion.
    pub completion_tokens: u32,
    /// Total tokens used.
    pub total_tokens: u32,
}

/// Result of extracting structured memories from free-form text.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtractionResult {
    /// Extracted thought inputs ready for append.
    ///
    /// These are **not** automatically appended. Callers should review,
    /// validate, and optionally sign each thought before appending.
    pub thoughts: Vec<ThoughtInput>,
    /// Model identifier that produced the extraction.
    pub model: String,
    /// Token usage statistics from the LLM API call.
    pub usage: TokenUsage,
}

/// Errors that can occur during LLM-based memory extraction.
#[derive(Debug)]
pub enum LlmExtractionError {
    /// LLM configuration is missing or invalid.
    NotConfigured(String),
    /// LLM API returned an HTTP error.
    ApiError {
        /// HTTP status code.
        status: u16,
        /// Error message from the API.
        message: String,
    },
    /// LLM output could not be parsed as valid JSON.
    ParseError(String),
    /// LLM output JSON does not match the expected schema.
    SchemaMismatch(String),
    /// I/O error (network failure, etc.).
    IoError(io::Error),
}

impl fmt::Display for LlmExtractionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotConfigured(msg) => write!(f, "LLM not configured: {}", msg),
            Self::ApiError { status, message } => {
                write!(f, "LLM API error ({}): {}", status, message)
            }
            Self::ParseError(msg) => write!(f, "Failed to parse LLM response: {}", msg),
            Self::SchemaMismatch(msg) => write!(f, "LLM schema mismatch: {}", msg),
            Self::IoError(e) => write!(f, "I/O error: {}", e),
        }
    }
}

impl std::error::Error for LlmExtractionError {}

/// Typed edge in the thought graph.
///
/// A relation explains why one thought points to another thought. This avoids
/// a common misconception: not every link is just a generic "reference". A
/// later thought may correct, summarize, support, or continue an earlier one,
/// and that semantic meaning matters during replay, inspection, and retrieval.
///
/// `ThoughtRelation` is more expressive than raw `refs`. Use `refs` when a
/// simple positional backlink is enough. Use relations when the meaning of the
/// link should survive into downstream tools, summaries, and audits.
///
/// # Example
///
/// ```
/// use mentisdb::{ThoughtRelation, ThoughtRelationKind};
/// use uuid::Uuid;
///
/// // Intra-chain relation (chain_key is None)
/// let intra = ThoughtRelation::new(ThoughtRelationKind::Supports, Uuid::nil());
/// assert_eq!(intra.kind, ThoughtRelationKind::Supports);
/// assert!(intra.chain_key.is_none());
///
/// // Cross-chain relation
/// let cross = ThoughtRelation {
///     kind: ThoughtRelationKind::Supersedes,
///     target_id: Uuid::nil(),
///     chain_key: Some("other-chain".to_string()),
///     valid_at: None,
///     invalid_at: None,
/// };
/// assert_eq!(cross.chain_key.as_deref(), Some("other-chain"));
/// ```
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
/// A directed semantic link from one thought to another.
///
/// Relations are the edges in MentisDB's thought graph. They enable powerful
/// graph traversal during retrieval (see `RankedSearchGraph`) and are essential
/// for modeling causality, corrections, summaries, and branching in agent
/// reasoning.
///
/// Custom integrations should create relations whenever there is a clear
/// semantic connection between two pieces of memory.
pub struct ThoughtRelation {
    /// Semantic meaning of the edge.
    pub kind: ThoughtRelationKind,
    /// Stable id of the target thought.
    pub target_id: Uuid,
    /// Optional chain key for cross-chain relations.
    ///
    /// When `None` (the default) this relation is intra-chain.
    /// When `Some(key)` this relation points to a thought on a different chain.
    ///
    /// In JSON output this field is omitted when `None` (backward compatible).
    /// In binary storage it is always written so that the sequential binary
    /// layout stays consistent across schema versions.
    #[serde(default)]
    pub chain_key: Option<String>,
    /// Timestamp when this relation became valid.
    ///
    /// When `None`, the relation is considered valid from the beginning of time
    /// (i.e., always valid unless `invalid_at` is set).
    /// When present, the relation only applies from this timestamp onward.
    #[serde(default)]
    pub valid_at: Option<DateTime<Utc>>,
    /// Timestamp when this relation stopped being valid.
    ///
    /// When `None`, the relation is still currently valid.
    /// When present, the relation was superseded or corrected at this timestamp.
    /// Querying with `as_of` will exclude relations where `invalid_at` is
    /// earlier than the query timestamp.
    #[serde(default)]
    pub invalid_at: Option<DateTime<Utc>>,
}

impl Serialize for ThoughtRelation {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        if serializer.is_human_readable() {
            let mut field_count = 2;
            if self.chain_key.is_some() {
                field_count += 1;
            }
            if self.valid_at.is_some() {
                field_count += 1;
            }
            if self.invalid_at.is_some() {
                field_count += 1;
            }
            let mut s = serializer.serialize_struct("ThoughtRelation", field_count)?;
            s.serialize_field("kind", &self.kind)?;
            s.serialize_field("target_id", &self.target_id)?;
            if let Some(ref ck) = self.chain_key {
                s.serialize_field("chain_key", ck)?;
            }
            if let Some(ref va) = self.valid_at {
                s.serialize_field("valid_at", va)?;
            }
            if let Some(ref ia) = self.invalid_at {
                s.serialize_field("invalid_at", ia)?;
            }
            s.end()
        } else {
            let mut s = serializer.serialize_struct("ThoughtRelation", 5)?;
            s.serialize_field("kind", &self.kind)?;
            s.serialize_field("target_id", &self.target_id)?;
            s.serialize_field("chain_key", &self.chain_key)?;
            s.serialize_field("valid_at", &self.valid_at)?;
            s.serialize_field("invalid_at", &self.invalid_at)?;
            s.end()
        }
    }
}

impl ThoughtRelation {
    /// Create a new intra-chain relation with no temporal bounds.
    pub fn new(kind: ThoughtRelationKind, target_id: Uuid) -> Self {
        Self {
            kind,
            target_id,
            chain_key: None,
            valid_at: None,
            invalid_at: None,
        }
    }
}

/// Builder-like input struct used to append rich thoughts.
///
/// `ThoughtInput` is the caller-authored description of a memory to be
/// committed. It is not yet part of the durable chain. Callers use it to say
/// what the thought means, how important it is, which earlier thoughts it
/// refers to, and which optional metadata should accompany it.
///
/// MentisDb then turns that input into a persisted [`Thought`] by adding
/// the system-managed fields that callers should not forge directly, such as:
///
/// - the stable thought `id`
/// - the chain `index`
/// - the commit `timestamp`
/// - the writer `agent_id`
/// - the `prev_hash`
/// - the final `hash`
///
/// In short:
///
/// - `ThoughtInput` is the proposed memory payload
/// - [`Thought`] is the committed memory record
///
/// Use `ThoughtInput` when you want richer metadata than the simple
/// [`MentisDb::append`] helper allows.
///
/// # Example
///
/// ```
/// use mentisdb::{ThoughtInput, ThoughtRole, ThoughtType};
///
/// let input = ThoughtInput::new(ThoughtType::Insight, "Rate limiting is the real bottleneck.")
///     .with_role(ThoughtRole::Summary)
///     .with_importance(0.9)
///     .with_tags(["api", "performance"]);
///
/// assert_eq!(input.thought_type, ThoughtType::Insight);
/// assert_eq!(input.role, ThoughtRole::Summary);
/// ```
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThoughtInput {
    /// Optional session identifier associated with the thought.
    ///
    /// This groups related thoughts from one run without changing the chain's
    /// durable identity.
    pub session_id: Option<Uuid>,
    /// Optional human-readable name of the producing agent.
    ///
    /// This populates the per-chain [`AgentRegistry`] entry for `agent_id`.
    pub agent_name: Option<String>,
    /// Optional owner or grouping label for the producing agent.
    ///
    /// Useful for shared chains, tenants, or human ownership models. This is
    /// stored in the agent registry rather than inline on every thought.
    pub agent_owner: Option<String>,
    /// Optional identifier of the key used to sign this thought payload.
    pub signing_key_id: Option<String>,
    /// Optional detached signature over the thought's signable payload.
    pub thought_signature: Option<Vec<u8>>,
    /// Semantic meaning of the thought.
    ///
    /// This answers "what kind of memory is this?"
    pub thought_type: ThoughtType,
    /// Operational role played by this thought.
    ///
    /// This answers "why is the system emitting or using this memory?"
    pub role: ThoughtRole,
    /// Primary human-readable content.
    ///
    /// This should be a durable memory statement, not hidden chain-of-thought.
    pub content: String,
    /// Optional confidence score between `0.0` and `1.0`.
    ///
    /// Use this when the content is uncertain or speculative.
    pub confidence: Option<f32>,
    /// Importance score between `0.0` and `1.0`.
    ///
    /// Higher values indicate memories that should matter more during
    /// retrieval, summarization, or pruning.
    pub importance: f32,
    /// Free-form tags for retrieval.
    ///
    /// Tags are lightweight labels supplied by the caller.
    pub tags: Vec<String>,
    /// Concept labels or semantic anchors for retrieval.
    ///
    /// Concepts are intended to be more semantic and reusable than ad hoc
    /// tags, though both can coexist.
    pub concepts: Vec<String>,
    /// Back-references to prior thought indices.
    ///
    /// These are compact positional links into the same chain.
    pub refs: Vec<u64>,
    /// Typed graph relations to prior thoughts.
    ///
    /// These preserve the meaning of the link, not just the fact that a link
    /// exists.
    pub relations: Vec<ThoughtRelation>,
    /// Optional entity type label for this thought.
    ///
    /// When set, this thought represents a typed entity (e.g. "person",
    /// "project", "api-endpoint") rather than a generic memory. Entity types
    /// are auto-registered in the per-chain [`EntityTypeRegistry`] on append.
    pub entity_type: Option<String>,
    /// Optional episode or conversational context identifier.
    ///
    /// Trimmed at append, and a blank value is stored as `None`, the same way
    /// `entity_type` is. There is no length cap yet.
    #[serde(default)]
    pub source_episode: Option<String>,
}

impl ThoughtInput {
    /// A lower bound, in bytes, on this input's serialized record.
    ///
    /// Sums the variable-length fields that reach the record unchanged:
    /// `content`, the signature, the trimmed `entity_type`, `source_episode`
    /// and `signing_key_id`, and at least one byte per reference. Tags and
    /// concepts are left out because normalisation deduplicates them, so their
    /// raw size can exceed what is stored. Every term is `len()`, so this is
    /// O(1) and allocation free, and it never exceeds the real record size.
    fn record_size_floor(&self) -> u64 {
        let trimmed = |value: &Option<String>| value.as_deref().map_or(0, |v| v.trim().len());
        (self.content.len()
            + self.thought_signature.as_ref().map_or(0, Vec::len)
            + trimmed(&self.entity_type)
            + trimmed(&self.source_episode)
            + trimmed(&self.signing_key_id)
            + self.refs.len()) as u64
    }

    /// Check that `content` can be saved as a new thought: it must hold more
    /// than whitespace.
    ///
    /// An empty thought says nothing, and one that supersedes, corrects or
    /// invalidates another would hide it. [`MentisDb::append_thought`] makes this
    /// check; call it earlier to refuse a save before a chain is created for it.
    ///
    /// # Errors
    ///
    /// `InvalidInput` when `content` is empty or only whitespace.
    ///
    /// # Examples
    ///
    /// ```
    /// use mentisdb::ThoughtInput;
    ///
    /// assert!(ThoughtInput::check_content("The cache is warm.").is_ok());
    /// assert!(ThoughtInput::check_content(" \n").is_err());
    /// ```
    pub fn check_content(content: &str) -> io::Result<()> {
        if content.trim().is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "thought content is empty: nothing was saved",
            ));
        }
        Ok(())
    }

    /// Create a new input with default metadata.
    ///
    /// Defaults:
    /// - `role`: [`ThoughtRole::Memory`]
    /// - `importance`: `0.5`
    /// - `confidence`: `None`
    ///
    /// # Example
    ///
    /// ```
    /// use mentisdb::{ThoughtInput, ThoughtRole, ThoughtType};
    ///
    /// let input = ThoughtInput::new(ThoughtType::Plan, "Build a query index first.");
    ///
    /// assert_eq!(input.role, ThoughtRole::Memory);
    /// assert_eq!(input.importance, 0.5);
    /// ```
    pub fn new(thought_type: ThoughtType, content: impl Into<String>) -> Self {
        Self {
            session_id: None,
            agent_name: None,
            agent_owner: None,
            signing_key_id: None,
            thought_signature: None,
            thought_type,
            role: ThoughtRole::Memory,
            content: content.into(),
            confidence: None,
            importance: 0.5,
            tags: Vec::new(),
            concepts: Vec::new(),
            refs: Vec::new(),
            relations: Vec::new(),
            entity_type: None,
            source_episode: None,
        }
    }

    /// Attach a session identifier to the thought.
    pub fn with_session_id(mut self, session_id: Uuid) -> Self {
        self.session_id = Some(session_id);
        self
    }

    /// Attach a human-readable agent name to the thought.
    pub fn with_agent_name(mut self, agent_name: impl Into<String>) -> Self {
        self.agent_name = Some(agent_name.into());
        self
    }

    /// Attach an owner or grouping label to the thought.
    pub fn with_agent_owner(mut self, agent_owner: impl Into<String>) -> Self {
        self.agent_owner = Some(agent_owner.into());
        self
    }

    /// Attach the key identifier used to sign this thought payload.
    pub fn with_signing_key_id(mut self, signing_key_id: impl Into<String>) -> Self {
        self.signing_key_id = Some(signing_key_id.into());
        self
    }

    /// Attach a detached signature over the signable thought payload.
    pub fn with_thought_signature(mut self, thought_signature: Vec<u8>) -> Self {
        self.thought_signature = Some(thought_signature);
        self
    }

    /// Override the operational role of the thought.
    pub fn with_role(mut self, role: ThoughtRole) -> Self {
        self.role = role;
        self
    }

    /// Attach a confidence score between `0.0` and `1.0`.
    /// Non-finite values (NaN, Infinity) are silently ignored.
    pub fn with_confidence(mut self, confidence: f32) -> Self {
        if confidence.is_finite() {
            self.confidence = Some(confidence.clamp(0.0, 1.0));
        }
        self
    }

    /// Attach an importance score between `0.0` and `1.0`.
    /// Non-finite values (NaN, Infinity) default to `0.5`.
    pub fn with_importance(mut self, importance: f32) -> Self {
        self.importance = if importance.is_finite() {
            importance.clamp(0.0, 1.0)
        } else {
            0.5
        };
        self
    }

    /// Replace the thought's tags.
    pub fn with_tags<I, S>(mut self, tags: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.tags = tags.into_iter().map(Into::into).collect();
        self
    }

    /// Replace the thought's concept labels.
    pub fn with_concepts<I, S>(mut self, concepts: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.concepts = concepts.into_iter().map(Into::into).collect();
        self
    }

    /// Add back-references to prior thought indices.
    pub fn with_refs(mut self, refs: Vec<u64>) -> Self {
        self.refs = refs;
        self
    }

    /// Add typed graph relations to prior thoughts.
    pub fn with_relations(mut self, relations: Vec<ThoughtRelation>) -> Self {
        self.relations = relations;
        self
    }

    /// Set the entity type label for this thought.
    pub fn with_entity_type(mut self, entity_type: impl Into<String>) -> Self {
        self.entity_type = Some(entity_type.into());
        self
    }

    /// Set the episode or conversational context identifier for this thought.
    pub fn with_source_episode(mut self, source_episode: impl Into<String>) -> Self {
        self.source_episode = Some(source_episode.into());
        self
    }

    /// Set the visibility scope for this thought.
    ///
    /// The scope is stored as a `scope:{variant}` tag (e.g. `"scope:user"`)
    /// and can be filtered during retrieval. See [`MemoryScope`] for the
    /// available levels.
    pub fn with_scope(mut self, scope: MemoryScope) -> Self {
        let tag = scope.as_tag().to_string();
        if !self.tags.iter().any(|t| t == &tag) {
            self.tags.push(tag);
        }
        self
    }

    /// Add a typed relation pointing to a thought on another chain.
    ///
    /// `chain_key` is the target chain's key.  `target_id` is the stable UUID
    /// of the thought on that chain.  Use the normal `with_relations` builder
    /// for intra-chain relations.
    pub fn with_cross_chain_relation(
        mut self,
        kind: ThoughtRelationKind,
        chain_key: impl Into<String>,
        target_id: Uuid,
    ) -> Self {
        self.relations.push(ThoughtRelation {
            kind,
            target_id,
            chain_key: Some(chain_key.into()),
            valid_at: None,
            invalid_at: None,
        });
        self
    }
}

/// Render the deterministic signable payload for a proposed thought append.
///
/// This payload is intended to be signed by the producing agent before the
/// server commits the final thought record. It deliberately excludes
/// system-assigned fields such as `id`, `index`, `timestamp`, `prev_hash`, and
/// `hash`.
pub fn signable_thought_payload(agent_id: &str, input: &ThoughtInput) -> Vec<u8> {
    #[derive(Serialize)]
    struct SignableThoughtPayload<'a> {
        schema_version: u32,
        agent_id: &'a str,
        session_id: Option<Uuid>,
        thought_type: ThoughtType,
        role: ThoughtRole,
        content: &'a str,
        confidence: Option<f32>,
        importance: f32,
        tags: Vec<String>,
        concepts: Vec<String>,
        refs: &'a [u64],
        relations: &'a [ThoughtRelation],
    }

    let payload = SignableThoughtPayload {
        schema_version: MENTISDB_CURRENT_VERSION,
        agent_id,
        session_id: input.session_id,
        thought_type: input.thought_type,
        role: input.role,
        content: &input.content,
        confidence: input.confidence.map(|value| value.clamp(0.0, 1.0)),
        importance: input.importance.clamp(0.0, 1.0),
        tags: normalize_strings(input.tags.clone()),
        concepts: normalize_strings(input.concepts.clone()),
        refs: &input.refs,
        relations: &input.relations,
    };

    serde_json::to_vec(&payload).unwrap_or_default()
}

/// A single durable thought record.
///
/// `Thought` is the committed record that MentisDb stores and returns. It
/// contains the semantic memory payload together with the fields required for
/// ordering, attribution, and integrity verification.
///
/// A caller typically does not construct this type directly. Instead, the
/// caller provides a [`ThoughtInput`], and MentisDb produces a `Thought`
/// with system-managed fields filled in. This distinction prevents accidental
/// confusion between "memory content proposed by an agent" and "memory record
/// accepted into the chain".
///
/// # Example
///
/// ```rust,no_run
/// use std::path::PathBuf;
/// use mentisdb::{MentisDb, ThoughtType};
///
/// # fn main() -> std::io::Result<()> {
/// let mut chain = MentisDb::open(&PathBuf::from("/tmp/tc_doc"), "agent1", "Agent", None, None)?;
/// let thought = chain.append("agent1", ThoughtType::Finding, "The cache hit rate is 97%.")?;
///
/// assert_eq!(thought.index, 0);
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Thought {
    /// Thought schema version used by this record.
    #[serde(default = "current_schema_version")]
    pub schema_version: u32,
    /// Stable unique identifier for this thought.
    ///
    /// This is the canonical target for future semantic relations.
    pub id: Uuid,
    /// Zero-based position within the chain.
    ///
    /// This reflects append order inside one chain. It is not a global ID.
    pub index: u64,
    /// UTC timestamp when the thought was recorded.
    ///
    /// Assigned at commit time by MentisDb.
    pub timestamp: DateTime<Utc>,
    /// Optional session identifier associated with the thought.
    pub session_id: Option<Uuid>,
    /// Stable identifier of the producing agent.
    ///
    /// This answers who wrote the record in a shared chain.
    pub agent_id: String,
    /// Optional identifier of the public key used to sign the thought payload.
    #[serde(default)]
    pub signing_key_id: Option<String>,
    /// Optional detached signature over the signable thought payload.
    #[serde(default)]
    pub thought_signature: Option<Vec<u8>>,
    /// Semantic meaning of the thought.
    pub thought_type: ThoughtType,
    /// Operational role played by this thought.
    pub role: ThoughtRole,
    /// Primary human-readable content.
    pub content: String,
    /// Optional confidence score between `0.0` and `1.0`.
    pub confidence: Option<f32>,
    /// Importance score between `0.0` and `1.0`.
    pub importance: f32,
    /// Free-form tags for retrieval.
    pub tags: Vec<String>,
    /// Concept labels or semantic anchors for retrieval.
    pub concepts: Vec<String>,
    /// Back-references to prior thought indices.
    pub refs: Vec<u64>,
    /// Typed graph relations to prior thoughts.
    pub relations: Vec<ThoughtRelation>,
    /// Optional entity type label for this thought.
    ///
    /// When set, this thought represents a typed entity rather than a generic
    /// memory. The per-chain [`EntityTypeRegistry`] tracks all entity types
    /// that have been observed across the chain.
    #[serde(default)]
    pub entity_type: Option<String>,
    /// Optional episode or conversational context identifier this thought originated from.
    ///
    /// This groups thoughts that belong to the same episode (e.g., a conversation turn,
    /// a debugging session, a planning meeting). Episodes can be used to retrieve all
    /// thoughts from a specific context — useful for session replay, episode summaries,
    /// and tracing a line of reasoning across time.
    #[serde(default)]
    pub source_episode: Option<String>,
    /// Hash of the previous thought in the chain.
    ///
    /// This links the record to the prior committed chain state.
    pub prev_hash: String,
    /// SHA-256 hash of this thought's canonical contents.
    ///
    /// This is the record's integrity fingerprint.
    pub hash: String,
}

impl Thought {
    /// The detached signature bytes, or `None` when the thought is unsigned.
    ///
    /// A stored zero-length signature is not a signature: older clients sent
    /// an empty `thought_signature` as a placeholder and it was stored as
    /// `Some(vec![])`. Every verifier, provenance report and audience check
    /// reads the signature through this method so such a thought counts as
    /// unsigned instead of as a signature that fails to verify. The stored
    /// bytes are never rewritten, because the hash covers them.
    ///
    /// # Examples
    ///
    /// ```
    /// use mentisdb::{MentisDb, ThoughtType};
    ///
    /// let dir = std::env::temp_dir().join(format!("mentisdb_doc_sigbytes_{}", std::process::id()));
    /// let mut chain = MentisDb::open(&dir, "doc-agent", "Doc", None, None).unwrap();
    /// let thought = chain.append("doc-agent", ThoughtType::Insight, "plain").unwrap();
    /// assert!(thought.signature_bytes().is_none());
    /// let mut placeholder = thought.clone();
    /// placeholder.thought_signature = Some(Vec::new());
    /// assert!(placeholder.signature_bytes().is_none());
    /// # let _ = std::fs::remove_dir_all(&dir);
    /// ```
    #[must_use]
    pub fn signature_bytes(&self) -> Option<&[u8]> {
        self.thought_signature
            .as_deref()
            .filter(|bytes| !bytes.is_empty())
    }
}

/// Retrieval filter for semantic memory queries.
///
/// `ThoughtQuery` lets callers ask for slices of memory without replaying the
/// entire chain.
///
/// `ThoughtQuery` is read-only. It does not create or modify thoughts. Its job
/// is to select already-committed [`Thought`] records by semantic type,
/// operational role, agent identity, tags, concepts, text, confidence,
/// importance, and time range.
///
/// The relationship between the three main data shapes is:
///
/// - `ThoughtInput`: proposed memory to append
/// - `Thought`: committed durable memory
/// - `ThoughtQuery`: retrieval filter over committed memory
///
/// # Example
///
/// ```
/// use mentisdb::{ThoughtQuery, ThoughtType};
///
/// let query = ThoughtQuery::new()
///     .with_types(vec![ThoughtType::Decision, ThoughtType::Constraint])
///     .with_min_importance(0.8);
///
/// assert!(query.min_importance.is_some());
/// ```
#[derive(Debug, Clone, Default)]
pub struct ThoughtQuery {
    /// Semantic thought types to match.
    pub thought_types: Option<Vec<ThoughtType>>,
    /// Operational roles to match.
    pub roles: Option<Vec<ThoughtRole>>,
    /// Agent ids to match.
    pub agent_ids: Option<Vec<String>>,
    /// Agent names to match.
    pub agent_names: Option<Vec<String>>,
    /// Agent owners to match.
    pub agent_owners: Option<Vec<String>>,
    /// Match if any tag matches.
    pub tags_any: Vec<String>,
    /// Match if any concept matches.
    pub concepts_any: Vec<String>,
    /// Text filter applied to content, tags, and concepts.
    pub text_contains: Option<String>,
    /// Minimum importance threshold.
    pub min_importance: Option<f32>,
    /// Minimum confidence threshold.
    pub min_confidence: Option<f32>,
    /// Start of the timestamp window, inclusive.
    pub since: Option<DateTime<Utc>>,
    /// End of the timestamp window, inclusive.
    pub until: Option<DateTime<Utc>>,
    /// Maximum number of thoughts to return.
    pub limit: Option<usize>,
    /// Match thoughts with a specific entity type.
    pub entity_type: Option<String>,
    /// Match thoughts with a specific source episode.
    pub source_episode: Option<String>,
    /// When `true`, include thoughts that have been superseded, corrected, or
    /// invalidated by a later thought.
    ///
    /// Defaults to `false`: normal search, ranked search, context bundles, and
    /// other retrieval paths hide those thoughts so agents see current memory
    /// rather than audit history. Set this for archaeology, debugging, or
    /// point-in-time analysis that needs the full chain.
    ///
    /// # Example
    ///
    /// ```rust
    /// use mentisdb::ThoughtQuery;
    /// let audit = ThoughtQuery::new().with_include_invalidated(true);
    /// assert!(audit.include_invalidated);
    /// ```
    pub include_invalidated: bool,
    /// Which segments of the chain the query may see. Defaults to
    /// [`audience::Audience::Authorized`] (every segment); the server sets it
    /// from the caller's proof. With [`audience::Audience::Public`] only
    /// thoughts of public segments can match, on every path that takes a
    /// query (plain, ranked, traversal, context bundles, summaries, standing
    /// context). See [`audience`].
    ///
    /// # Example
    ///
    /// ```rust
    /// use mentisdb::{audience::Audience, ThoughtQuery};
    /// let query = ThoughtQuery::new().with_audience(Audience::Public);
    /// assert_eq!(query.audience, Audience::Public);
    /// ```
    pub audience: audience::Audience,
}

impl ThoughtQuery {
    /// Restrict the query to what `audience` may see. See [`ThoughtQuery::audience`].
    pub fn with_audience(mut self, audience: audience::Audience) -> Self {
        self.audience = audience;
        self
    }

    /// Create an empty query that matches every thought.
    pub fn new() -> Self {
        Self::default()
    }

    /// Limit matches to the provided semantic thought types.
    ///
    /// # Example
    ///
    /// ```rust
    /// use mentisdb::{ThoughtQuery, ThoughtType};
    /// let query = ThoughtQuery::new().with_types(vec![ThoughtType::Decision, ThoughtType::Constraint]);
    /// ```
    pub fn with_types(mut self, thought_types: Vec<ThoughtType>) -> Self {
        self.thought_types = Some(thought_types);
        self
    }

    /// Limit matches to the provided thought roles.
    ///
    /// # Example
    ///
    /// ```rust
    /// use mentisdb::{ThoughtQuery, ThoughtRole};
    /// let query = ThoughtQuery::new().with_roles(vec![ThoughtRole::Checkpoint, ThoughtRole::Summary]);
    /// ```
    pub fn with_roles(mut self, roles: Vec<ThoughtRole>) -> Self {
        self.roles = Some(roles);
        self
    }

    /// Limit matches to the provided agent identifiers.
    pub fn with_agent_ids<I, S>(mut self, agent_ids: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.agent_ids = Some(agent_ids.into_iter().map(Into::into).collect());
        self
    }

    /// Limit matches to the provided agent names.
    pub fn with_agent_names<I, S>(mut self, agent_names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.agent_names = Some(agent_names.into_iter().map(Into::into).collect());
        self
    }

    /// Limit matches to the provided agent owner labels.
    pub fn with_agent_owners<I, S>(mut self, agent_owners: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.agent_owners = Some(agent_owners.into_iter().map(Into::into).collect());
        self
    }

    /// Match thoughts that have at least one of the provided tags.
    ///
    /// # Example
    ///
    /// ```rust
    /// use mentisdb::ThoughtQuery;
    /// let query = ThoughtQuery::new().with_tags_any(["offline", "ops"]);
    /// ```
    pub fn with_tags_any<I, S>(mut self, tags: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.tags_any = tags.into_iter().map(Into::into).collect();
        self
    }

    /// Match thoughts that have at least one of the provided concepts.
    pub fn with_concepts_any<I, S>(mut self, concepts: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.concepts_any = concepts.into_iter().map(Into::into).collect();
        self
    }

    /// Match thoughts whose content, tags, or concepts contain the provided text.
    ///
    /// # Example
    ///
    /// ```rust
    /// use mentisdb::ThoughtQuery;
    /// let query = ThoughtQuery::new().with_text("cache invalidation");
    /// ```
    pub fn with_text(mut self, text: impl Into<String>) -> Self {
        self.text_contains = Some(text.into());
        self
    }

    /// Only match thoughts whose importance is at least this value.
    ///
    /// Values are clamped to the 0.0–1.0 range.
    ///
    /// # Example
    ///
    /// ```rust
    /// use mentisdb::ThoughtQuery;
    /// let query = ThoughtQuery::new().with_min_importance(0.85);
    /// ```
    pub fn with_min_importance(mut self, importance: f32) -> Self {
        self.min_importance = Some(importance.clamp(0.0, 1.0));
        self
    }

    /// Only match thoughts whose confidence is at least this value.
    pub fn with_min_confidence(mut self, confidence: f32) -> Self {
        self.min_confidence = Some(confidence.clamp(0.0, 1.0));
        self
    }

    /// Only match thoughts at or after the given timestamp.
    ///
    /// # Example
    ///
    /// ```rust
    /// use mentisdb::ThoughtQuery;
    /// use chrono::Utc;
    ///
    /// let query = ThoughtQuery::new()
    ///     .with_since(Utc::now() - chrono::Duration::hours(24));
    /// ```
    pub fn with_since(mut self, since: DateTime<Utc>) -> Self {
        self.since = Some(since);
        self
    }

    /// Only match thoughts at or before the given timestamp.
    ///
    /// # Example
    ///
    /// ```rust
    /// use mentisdb::ThoughtQuery;
    /// use chrono::Utc;
    ///
    /// let query = ThoughtQuery::new()
    ///     .with_until(Utc::now());
    /// ```
    pub fn with_until(mut self, until: DateTime<Utc>) -> Self {
        self.until = Some(until);
        self
    }

    /// Apply an inclusive numeric time window expressed in Unix seconds or milliseconds.
    pub fn with_time_window(mut self, window: ThoughtTimeWindow) -> io::Result<Self> {
        let (since, until) = window.to_bounds()?;
        self.since = Some(since);
        self.until = Some(until);
        Ok(self)
    }

    /// Limit the number of returned thoughts.
    pub fn with_limit(mut self, limit: usize) -> Self {
        self.limit = Some(limit);
        self
    }

    /// Limit matches to thoughts with the specified entity type.
    ///
    /// The comparison is exact after trimming surrounding whitespace from the
    /// filter, because the stored value was trimmed at append: `"person "`
    /// finds `"person"`. A blank filter matches nothing (no stored thought has
    /// a blank entity type); leave the filter off to match all.
    pub fn with_entity_type(mut self, entity_type: impl Into<String>) -> Self {
        self.entity_type = Some(entity_type.into());
        self
    }

    /// Limit matches to thoughts with the specified source episode.
    ///
    /// The comparison is exact after trimming surrounding whitespace from the
    /// filter, because the stored value was trimmed at append: `"X "` finds
    /// `"X"`. Thoughts stored by older versions with padding are not found by
    /// either spelling: the filter is trimmed and the stored value is not. (The
    /// hash does not cover this field, so nothing in the chain stops a padded
    /// value from being rewritten; it is simply left as stored.) A blank filter
    /// matches nothing; leave the filter off to match all.
    pub fn with_source_episode(mut self, source_episode: impl Into<String>) -> Self {
        self.source_episode = Some(source_episode.into());
        self
    }

    /// Include or exclude superseded / corrected / invalidated thoughts.
    ///
    /// Default retrieval excludes them (`false`). Pass `true` only when you
    /// need the full audit trail.
    pub fn with_include_invalidated(mut self, include_invalidated: bool) -> Self {
        self.include_invalidated = include_invalidated;
        self
    }

    fn candidate_position_bounds(&self, thoughts: &[Thought]) -> (usize, usize) {
        let start = self
            .since
            .map(|since| thoughts.partition_point(|thought| thought.timestamp < since))
            .unwrap_or(0);
        let end = self
            .until
            .map(|until| thoughts.partition_point(|thought| thought.timestamp <= until))
            .unwrap_or(thoughts.len());

        (start.min(end), end)
    }

    fn matches(&self, thought: &Thought) -> bool {
        if let Some(types) = &self.thought_types {
            if !types.contains(&thought.thought_type) {
                return false;
            }
        }

        if let Some(roles) = &self.roles {
            if !roles.contains(&thought.role) {
                return false;
            }
        }

        if let Some(agent_ids) = &self.agent_ids {
            if !agent_ids
                .iter()
                .any(|agent_id| agent_id == &thought.agent_id)
            {
                return false;
            }
        }

        if !self.tags_any.is_empty()
            && !self
                .tags_any
                .iter()
                .any(|tag| contains_case_insensitive(&thought.tags, tag))
        {
            return false;
        }

        if !self.concepts_any.is_empty()
            && !self
                .concepts_any
                .iter()
                .any(|concept| contains_case_insensitive(&thought.concepts, concept))
        {
            return false;
        }

        self.matches_post_index_filters(thought)
    }

    /// Checks every filter that no index narrows: the exact-match
    /// `entity_type` / `source_episode` fields, importance, confidence and the
    /// time window.
    ///
    /// This is the single source of truth for those fields. [`Self::matches`]
    /// calls it after the index-backed checks, and the indexed query and
    /// traversal paths call it directly on candidates the indexes already
    /// narrowed. A field checked only in `matches` would be silently dropped
    /// whenever an index filter is also present, so any new filter that has no
    /// index belongs here. Every check is an `Option` compare, because this
    /// runs once per candidate.
    fn matches_post_index_filters(&self, thought: &Thought) -> bool {
        if let Some(entity_type) = &self.entity_type {
            // Stored values are trimmed at append, so trim the filter to match.
            if thought.entity_type.as_deref() != Some(entity_type.trim()) {
                return false;
            }
        }

        if let Some(source_episode) = &self.source_episode {
            // Stored values are trimmed at append, so trim the filter to match.
            if thought.source_episode.as_deref() != Some(source_episode.trim()) {
                return false;
            }
        }

        if let Some(min_importance) = self.min_importance {
            if thought.importance < min_importance {
                return false;
            }
        }

        if let Some(min_confidence) = self.min_confidence {
            match thought.confidence {
                Some(confidence) if confidence >= min_confidence => {}
                _ => return false,
            }
        }

        if let Some(since) = self.since {
            if thought.timestamp < since {
                return false;
            }
        }

        if let Some(until) = self.until {
            if thought.timestamp > until {
                return false;
            }
        }

        true
    }
}

/// Ranking backend used to order ranked-search results.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RankedSearchBackend {
    /// In-process lexical scoring over thought and agent-registry text.
    Lexical,
    /// Lexical scoring blended with vector sidecar similarity.
    Hybrid,
    /// Lexical seed retrieval plus graph expansion over explicit refs and
    /// typed relations.
    LexicalGraph,
    /// Lexical and vector scoring blended with graph expansion over explicit
    /// refs and typed relations.
    HybridGraph,
    /// Metadata-only fallback when no ranked text query is provided.
    Heuristic,
}

impl RankedSearchBackend {
    /// Return the stable lowercase name of this backend.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Lexical => "lexical",
            Self::Hybrid => "hybrid",
            Self::LexicalGraph => "lexical_graph",
            Self::HybridGraph => "hybrid_graph",
            Self::Heuristic => "heuristic",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
/// Configuration for graph-aware expansion during ranked search.
///
/// When attached to a `RankedSearchQuery` via `with_graph()`, MentisDB will
/// traverse the thought graph (using `refs` / `ThoughtRelation` links) starting
/// from the initial lexical matches. This dramatically improves recall for
/// queries where the best answers are connected by chains of reasoning,
/// corrections, or summaries.
///
/// Highly recommended for sophisticated custom agent harnesses.
pub struct RankedSearchGraph {
    /// Maximum graph distance explored from each lexical seed.
    pub max_depth: usize,
    /// Maximum number of unique graph nodes visited while expanding.
    pub max_visited: usize,
    /// Whether lexical seed thoughts should appear as depth-0 graph hits.
    pub include_seeds: bool,
    /// Direction policy used while traversing the thought graph.
    pub mode: crate::search::GraphExpansionMode,
}

impl RankedSearchGraph {
    /// Create a graph-expansion request with default limits.
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the maximum graph distance explored from each lexical seed.
    pub fn with_max_depth(mut self, max_depth: usize) -> Self {
        self.max_depth = max_depth;
        self
    }

    /// Set the visit budget for expansion.
    pub fn with_max_visited(mut self, max_visited: usize) -> Self {
        self.max_visited = max_visited.max(1);
        self
    }

    /// Control whether lexical seeds are included in graph-expansion hits.
    pub fn with_include_seeds(mut self, include_seeds: bool) -> Self {
        self.include_seeds = include_seeds;
        self
    }

    /// Replace the graph traversal direction mode.
    pub fn with_mode(mut self, mode: crate::search::GraphExpansionMode) -> Self {
        self.mode = mode;
        self
    }
}

impl Default for RankedSearchGraph {
    fn default() -> Self {
        Self {
            max_depth: 2,
            max_visited: 128,
            include_seeds: true,
            mode: crate::search::GraphExpansionMode::Bidirectional,
        }
    }
}

/// Largest vector multiplier granted to a candidate with no lexical signal.
const VECTOR_ONLY_BOOST: f32 = 35.0;
/// Decay rate (in units of "fraction of the best lexical score") of the vector
/// multiplier under [`VectorFusion::Relative`]. Chosen by sweep on LoCoMo and
/// LongMemEval: R@10 / R@5 rose monotonically from 0.10 to about 1.5 and
/// plateaued above it. 0.8 keeps most of the gain (+2.1 and +1.4 points) while
/// leaving lexical differences able to order strong matches; larger values make
/// the order essentially vector-only.
const RELATIVE_DECAY_RATE: f32 = 0.8;
/// Decay rate (in raw BM25 units) of the vector multiplier under
/// [`VectorFusion::Absolute`].
const VECTOR_DECAY_RATE: f32 = 3.0;

/// How a hit's vector similarity is blended into its lexical score.
///
/// The vector multiplier is `1 + 35 * exp(-x / r)` and decays as the lexical
/// signal grows (under `Relative` it falls from 36x with no lexical match to
/// about 11x at the best lexical match). The strategies differ in what `x / r` is.
///
/// * [`Absolute`](Self::Absolute): `x` is the raw BM25 score and `r = 3`. BM25
///   grows with the number of query terms, so a paraphrase question of ten
///   words gives even weak lexical matches a score of 10 or more and the
///   vector channel is silenced exactly when the wording differs from the
///   stored text.
/// * [`Relative`](Self::Relative) (default): `x` is the candidate's lexical score
///   divided by the best lexical score of the query and `r = 0.8`, so the decay
///   does not depend on query length. On LoCoMo R@10 and LongMemEval R@5 it
///   scored 75.2% and 69.4% against 73.1% and 68.0% for `Absolute`.
///
/// # Examples
///
/// ```
/// use mentisdb::VectorFusion;
///
/// assert_eq!("relative".parse::<VectorFusion>().unwrap(), VectorFusion::Relative);
/// assert_eq!(VectorFusion::Absolute.to_string(), "absolute");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VectorFusion {
    /// Raw BM25 decay (the behaviour before this change).
    Absolute,
    /// Decay on the lexical score relative to the query's best lexical score
    /// (the default).
    Relative,
}

/// Name of the environment variable read by [`VectorFusion::from_env`].
pub const VECTOR_FUSION_ENV: &str = "MENTISDB_VECTOR_FUSION";

/// Built-in default of [`VectorFusion::from_env`].
pub const DEFAULT_VECTOR_FUSION: VectorFusion = VectorFusion::Relative;

impl VectorFusion {
    /// Read `MENTISDB_VECTOR_FUSION` (`absolute` or `relative`), falling back
    /// to the built-in default for unset or unknown values.
    pub fn from_env() -> Self {
        std::env::var(VECTOR_FUSION_ENV)
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(DEFAULT_VECTOR_FUSION)
    }

    fn bind(self, best_lexical: f32) -> BoundVectorFusion {
        match self {
            Self::Absolute => BoundVectorFusion::Legacy,
            Self::Relative => BoundVectorFusion::Relative { best_lexical },
        }
    }
}

impl std::fmt::Display for VectorFusion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Absolute => "absolute",
            Self::Relative => "relative",
        })
    }
}

/// Error returned when a string is not a [`VectorFusion`] name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseVectorFusionError(pub String);

impl std::fmt::Display for ParseVectorFusionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "unknown vector fusion {:?} (expected \"absolute\" or \"relative\")",
            self.0
        )
    }
}

impl std::error::Error for ParseVectorFusionError {}

impl std::str::FromStr for VectorFusion {
    type Err = ParseVectorFusionError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim() {
            "absolute" => Ok(Self::Absolute),
            "relative" => Ok(Self::Relative),
            other => Err(ParseVectorFusionError(other.to_owned())),
        }
    }
}

/// Per-query values every candidate score needs.
#[derive(Debug, Clone, Copy)]
struct ScoreContext {
    /// Index of the newest thought visible to the caller, the recency anchor.
    newest_index: usize,
    /// Vector blend with the query's best lexical score resolved.
    fusion: BoundVectorFusion,
}

/// [`VectorFusion`] with the per-query best lexical score resolved.
#[derive(Debug, Clone, Copy)]
enum BoundVectorFusion {
    Legacy,
    Relative { best_lexical: f32 },
}

impl BoundVectorFusion {
    /// Extra vector multiplier for a candidate with lexical score `lexical`.
    fn extra(self, lexical: f32) -> f32 {
        match self {
            Self::Legacy => VECTOR_ONLY_BOOST * (-lexical / VECTOR_DECAY_RATE).exp(),
            Self::Relative { best_lexical } => {
                let rel = if best_lexical > 0.0 {
                    (lexical / best_lexical).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                VECTOR_ONLY_BOOST * (-rel / RELATIVE_DECAY_RATE).exp()
            }
        }
    }
}

#[derive(Debug, Clone)]
/// The primary query builder for high-quality retrieval.
///
/// This is the main type most custom integrations should use for searching
/// memory. It supports the full hybrid retrieval pipeline:
///
/// - Lexical (BM25 + automatic thesaurus expansion since 0.9.9)
/// - Vector similarity (when sidecars are registered)
/// - Graph expansion (explicit + implicit edges)
/// - Session cohesion, importance, recency
/// - Optional RRF reranking
///
/// ## Recommended Default Usage
///
/// ```rust,ignore
/// let results = chain.query_ranked(
///     &RankedSearchQuery::new()
///         .with_text("project decisions about caching")
///         .with_limit(15)
///         .with_graph(RankedSearchGraph::default())
/// );
/// ```
///
/// For most agent memory use cases, this + the automatic thesaurus gives
/// excellent results with very little configuration.
pub struct RankedSearchQuery {
    /// Deterministic semantic filter applied before ranked ordering.
    ///
    /// `ThoughtQuery::limit` on this filter is ignored for ranking: ranked
    /// retrieval scores every thought that passes the filter and truncates
    /// with [`RankedSearchQuery::limit`] afterwards.
    pub filter: ThoughtQuery,
    /// Optional lexical text query used for ranked scoring.
    pub text: Option<String>,
    /// Optional graph-expansion pass seeded from lexical matches.
    ///
    /// This configuration is only used when `text` normalizes to a non-empty
    /// lexical query. When `text` is absent or blank, ranked search falls back
    /// to metadata heuristics and graph expansion is ignored.
    pub graph: Option<RankedSearchGraph>,
    /// Maximum number of ranked hits to return.
    pub limit: usize,
    /// Optional point-in-time query: only consider relations and thoughts
    /// that were valid at this timestamp.
    ///
    /// When set, thoughts appended after `as_of` are excluded, and relations
    /// with `valid_at` after `as_of` or `invalid_at` before `as_of` are
    /// treated as non-existent. Thoughts that are targets of Supersedes,
    /// Corrects, or Invalidates relations from thoughts appended at or before
    /// `as_of` are also excluded (unless [`Self::include_invalidated`] is set).
    pub as_of: Option<DateTime<Utc>>,
    /// When `true`, keep superseded / corrected / invalidated thoughts in
    /// ranked results.
    ///
    /// Defaults to `false`. Also set when `filter.include_invalidated` is true.
    /// Point-in-time (`as_of`) queries still exclude thoughts that were already
    /// invalidated at that timestamp unless this flag is set.
    pub include_invalidated: bool,
    /// When `true` (the default) and `include_invalidated` is `false`, a
    /// superseded thought that would have ranked is replaced by its live
    /// successor and a contested thought is preceded by the thought contesting
    /// it, so hiding the old version never leaves the agent with nothing.
    /// See [`crate::lineage`]. Set `false` to silently drop superseded
    /// thoughts instead.
    pub resolve_successors: bool,
    /// Collapse near-duplicate hits: when `Some(t)`, a hit whose normalized
    /// token set has Jaccard similarity of at least `t` with a higher-ranked hit
    /// is dropped from the page (its id is listed in the survivor's
    /// [`RankedSearchHit::collapsed`]), so exact and near copies stop filling
    /// the top ranks. Defaults from `MENTISDB_COLLAPSE_DUPLICATES`, see
    /// [`crate::lineage::collapse_duplicates_from_env`].
    pub collapse_duplicates: Option<f32>,
    /// How the vector score is blended with the lexical score, see
    /// [`VectorFusion`]. Defaults from `MENTISDB_VECTOR_FUSION`.
    pub vector_fusion: VectorFusion,
    /// Optional memory scope filter.
    ///
    /// When set, only thoughts tagged with the matching `scope:{variant}` tag
    /// are included in results. See [`MemoryScope`] for the available levels.
    pub scope: Option<MemoryScope>,
    /// When `true`, apply Reciprocal Rank Fusion (RRF) reranking to the
    /// top `rerank_k` candidates after the initial scoring pass.
    ///
    /// RRF produces separate lexical, vector, and graph rankings over the
    /// candidate set (only candidates with a positive score for a signal
    /// enter that signal's list), then merges them via
    /// `score = 1/(k + rank_lexical) + 1/(k + rank_vector) + 1/(k + rank_graph)`
    /// (standard `k = 60`). The fused score is exposed as `score.rrf` and,
    /// scaled by [`RRF_SCORE_SCALE`](crate::search::ranked::RRF_SCORE_SCALE),
    /// added to the candidate's default total as a rank-consensus bonus, so
    /// reranking refines the default ordering instead of replacing it.
    pub enable_reranking: bool,
    /// Number of top candidates to rerank when [`enable_reranking`](Self::enable_reranking)
    /// is `true`.
    ///
    /// Defaults to 50. Larger values improve recall for queries where the
    /// best match is ranked low by one signal but high by another, at the
    /// cost of a second scoring pass over more documents.
    pub rerank_k: usize,
    /// **Deprecated no-op.** LLM reranking was never implemented: setting this
    /// has no effect and no LLM call is ever made. Kept only so existing struct
    /// users still compile; removed in the next breaking release.
    #[deprecated(
        since = "0.10.11",
        note = "LLM reranking is not implemented: this has no effect and will be removed in the next breaking release"
    )]
    pub llm_rerank: bool,
    /// **Deprecated no-op**, see [`RankedSearchQuery::llm_rerank`].
    #[deprecated(
        since = "0.10.11",
        note = "LLM reranking is not implemented: this has no effect and will be removed in the next breaking release"
    )]
    pub llm_model: Option<String>,
    /// **Deprecated no-op**, see [`RankedSearchQuery::llm_rerank`].
    #[deprecated(
        since = "0.10.11",
        note = "LLM reranking is not implemented: this has no effect and will be removed in the next breaking release"
    )]
    pub llm_rerank_top_k: usize,
    /// Optional synonym expansion map for lexical queries.
    ///
    /// Each original term maps to a list of synonyms that are also searched
    /// with reduced weight. When empty and [`RankedSearchQuery::thesaurus`] is
    /// `true`, the built-in thesaurus supplies the map automatically.
    pub synonyms: std::collections::HashMap<String, Vec<String>>,
    /// Weight applied to synonym matches relative to original term matches.
    ///
    /// Defaults to [`crate::search::thesaurus::AUTO_SYNONYM_WEIGHT`] (0.3), the
    /// weight the server has always used, so library and server rank alike. On
    /// LoCoMo R@10 / LongMemEval R@5: no expansion 75.3 / 69.6, weight 0.3
    /// 75.2 / 70.0, weight 0.7 74.8 / 68.2. Must be non-negative.
    pub synonym_weight: f32,
    /// Expand the query with the built-in thesaurus when `synonyms` is empty
    /// (default `true`, matching the server). Set `false` for literal-term
    /// matching only.
    pub thesaurus: bool,
    /// Which document frequency the lexical stop-word gate compares against.
    ///
    /// Defaults to [`DfScope::from_env`](crate::search::lexical::DfScope::from_env) (`MENTISDB_DF_SCOPE`), which is
    /// [`DfScope::Global`](crate::search::lexical::DfScope::Global) unless the operator opts in. See
    /// [`Bm25DfCutoffs`](crate::search::lexical::Bm25DfCutoffs) for what the
    /// gate does.
    pub df_scope: crate::search::lexical::DfScope,
    /// Override the lexical gate's per-field cutoffs; `None` keeps the
    /// defaults (30% for content, tags and concepts).
    pub df_cutoffs: Option<crate::search::lexical::Bm25DfCutoffs>,
}

impl RankedSearchQuery {
    /// Create an empty ranked-search request.
    pub fn new() -> Self {
        Self::default()
    }

    /// Apply a deterministic semantic filter before ranking.
    ///
    /// # Example
    ///
    /// ```rust
    /// use mentisdb::{RankedSearchQuery, ThoughtQuery, ThoughtType};
    /// let query = RankedSearchQuery::new()
    ///     .with_filter(ThoughtQuery::new().with_types(vec![ThoughtType::Decision]));
    /// ```
    pub fn with_filter(mut self, filter: ThoughtQuery) -> Self {
        self.filter = filter;
        self
    }

    /// Set the ranked lexical query text.
    ///
    /// # Example
    ///
    /// ```rust
    /// use mentisdb::RankedSearchQuery;
    /// let query = RankedSearchQuery::new().with_text("cache invalidation strategy");
    /// ```
    pub fn with_text(mut self, text: impl Into<String>) -> Self {
        self.text = Some(text.into());
        self
    }

    /// Enable graph-aware ranked retrieval seeded from lexical matches.
    ///
    /// # Example
    ///
    /// ```rust
    /// use mentisdb::{RankedSearchQuery, RankedSearchGraph};
    /// let query = RankedSearchQuery::new()
    ///     .with_graph(RankedSearchGraph::new().with_max_depth(3));
    /// ```
    pub fn with_graph(mut self, graph: RankedSearchGraph) -> Self {
        self.graph = Some(graph);
        self
    }

    /// Limit the number of ranked hits returned.
    ///
    /// # Example
    ///
    /// ```rust
    /// use mentisdb::RankedSearchQuery;
    /// let query = RankedSearchQuery::new().with_limit(25);
    /// ```
    pub fn with_limit(mut self, limit: usize) -> Self {
        self.limit = limit.max(1);
        self
    }

    /// Set a point-in-time query timestamp.
    pub fn with_as_of(mut self, as_of: DateTime<Utc>) -> Self {
        self.as_of = Some(as_of);
        self
    }

    /// Include superseded / corrected / invalidated thoughts in ranked results.
    ///
    /// # Example
    ///
    /// ```rust
    /// use mentisdb::RankedSearchQuery;
    /// let query = RankedSearchQuery::new()
    ///     .with_text("old lesson")
    ///     .with_include_invalidated(true);
    /// assert!(query.include_invalidated);
    /// ```
    pub fn with_include_invalidated(mut self, include_invalidated: bool) -> Self {
        self.include_invalidated = include_invalidated;
        self.filter.include_invalidated = include_invalidated;
        self
    }

    /// Choose how vector and lexical scores are blended, see [`VectorFusion`].
    pub fn with_vector_fusion(mut self, fusion: VectorFusion) -> Self {
        self.vector_fusion = fusion;
        self
    }

    /// Set the near-duplicate collapse threshold, see
    /// [`RankedSearchQuery::collapse_duplicates`]. `None` disables collapsing.
    pub fn with_collapse_duplicates(mut self, threshold: Option<f32>) -> Self {
        self.collapse_duplicates = threshold;
        self
    }

    /// Enable or disable successor redirection, see
    /// [`RankedSearchQuery::resolve_successors`].
    pub fn with_resolve_successors(mut self, resolve: bool) -> Self {
        self.resolve_successors = resolve;
        self
    }

    /// Filter results to a specific memory scope.
    ///
    /// Only thoughts tagged with the matching `scope:{variant}` tag are
    /// returned. The scope is required **in addition to** every condition of
    /// [`RankedSearchQuery::filter`]: with `tags_any`, a thought needs one of
    /// those tags and the scope tag.
    ///
    /// # Examples
    ///
    /// ```
    /// use mentisdb::{MemoryScope, RankedSearchQuery, ThoughtQuery};
    ///
    /// let query = RankedSearchQuery::new()
    ///     .with_filter(ThoughtQuery::new().with_tags_any(["ops"]))
    ///     .with_scope(MemoryScope::User);
    /// assert_eq!(query.scope, Some(MemoryScope::User));
    /// assert_eq!(query.filter.tags_any, ["ops"]);
    /// ```
    pub fn with_scope(mut self, scope: MemoryScope) -> Self {
        self.scope = Some(scope);
        self
    }

    /// Whether `thought` is in the asked scope; every thought is when no scope
    /// was asked for.
    pub(crate) fn scope_allows(&self, thought: &Thought) -> bool {
        self.scope
            .is_none_or(|scope| contains_case_insensitive(&thought.tags, scope.as_tag()))
    }

    /// Enable Reciprocal Rank Fusion reranking on this query.
    pub fn with_reranking(mut self, rerank_k: usize) -> Self {
        self.enable_reranking = true;
        self.rerank_k = rerank_k.max(1);
        self
    }

    /// **Deprecated no-op.** LLM reranking is not implemented; this only sets
    /// fields nothing reads. Removed in the next breaking release.
    #[deprecated(
        since = "0.10.11",
        note = "LLM reranking is not implemented; this has no effect"
    )]
    #[allow(deprecated)]
    pub fn with_llm_reranking(mut self, model: impl Into<String>, top_k: usize) -> Self {
        self.llm_rerank = true;
        self.llm_model = Some(model.into());
        self.llm_rerank_top_k = top_k.max(1);
        self
    }

    /// Choose how the lexical stop-word gate measures document frequency.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use mentisdb::RankedSearchQuery;
    /// use mentisdb::search::lexical::DfScope;
    ///
    /// let query = RankedSearchQuery::new().with_df_scope(DfScope::PerField);
    /// assert_eq!(query.df_scope, DfScope::PerField);
    /// ```
    pub fn with_df_scope(mut self, scope: crate::search::lexical::DfScope) -> Self {
        self.df_scope = scope;
        self
    }

    /// Override the lexical gate's per-field cutoffs for this query.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use mentisdb::RankedSearchQuery;
    /// use mentisdb::search::lexical::Bm25DfCutoffs;
    ///
    /// let query = RankedSearchQuery::new().with_df_cutoffs(Bm25DfCutoffs {
    ///     content: 0.5,
    ///     ..Bm25DfCutoffs::default()
    /// });
    /// assert_eq!(query.df_cutoffs.unwrap().content, 0.5);
    /// ```
    pub fn with_df_cutoffs(mut self, cutoffs: crate::search::lexical::Bm25DfCutoffs) -> Self {
        self.df_cutoffs = Some(cutoffs);
        self
    }

    /// Turn automatic built-in thesaurus expansion on or off, see
    /// [`RankedSearchQuery::thesaurus`].
    pub fn with_thesaurus(mut self, thesaurus: bool) -> Self {
        self.thesaurus = thesaurus;
        self
    }

    /// Set the weight of synonym matches without changing the synonym map.
    pub fn with_synonym_weight(mut self, weight: f32) -> Self {
        self.synonym_weight = weight.max(0.0);
        self
    }

    /// Enable synonym expansion with a custom map and weight.
    pub fn with_synonyms(
        mut self,
        synonyms: std::collections::HashMap<String, Vec<String>>,
        weight: f32,
    ) -> Self {
        self.synonyms = synonyms;
        self.synonym_weight = weight.max(0.0);
        self
    }
}

#[allow(deprecated)]
impl Default for RankedSearchQuery {
    fn default() -> Self {
        Self {
            filter: ThoughtQuery::new(),
            text: None,
            graph: None,
            limit: 10,
            as_of: None,
            include_invalidated: false,
            resolve_successors: true,
            collapse_duplicates: crate::lineage::collapse_duplicates_from_env(),
            vector_fusion: VectorFusion::from_env(),
            scope: None,
            enable_reranking: false,
            rerank_k: 50,
            llm_rerank: false,
            llm_model: None,
            llm_rerank_top_k: 20,
            synonyms: std::collections::HashMap::new(),
            synonym_weight: crate::search::thesaurus::AUTO_SYNONYM_WEIGHT,
            thesaurus: true,
            df_scope: crate::search::lexical::DfScope::from_env(),
            df_cutoffs: None,
        }
    }
}

/// Score breakdown for one ranked-search hit.
///
/// MentisDB's ranked search fuses multiple independent signals into a single
/// ranking. This struct exposes the contribution of each signal so you can
/// inspect why a particular thought scored highly.
///
/// The `total` field is the final fused score used for sorting. The other
/// fields show the raw or adjusted contributions from each subsystem.
///
/// # Example
///
/// ```rust,ignore
/// let result = chain.query_ranked(&query)?;
/// for hit in &result.hits {
///     println!("thought #{} — total: {:.3}", hit.thought.index, hit.score.total);
///     println!("  lexical: {:.3}  vector: {:.3}  graph: {:.3}",
///              hit.score.lexical, hit.score.vector, hit.score.graph);
/// }
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct RankedSearchScore {
    /// Score contributed by lexical matching.
    pub lexical: f32,
    /// Score contributed by vector-sidecar similarity.
    pub vector: f32,
    /// Score contributed by graph proximity to a lexical seed.
    pub graph: f32,
    /// Score contributed by semantic relation kinds along the chosen graph path.
    pub relation: f32,
    /// Score contributed by multiple distinct lexical seeds reaching this hit.
    pub seed_support: f32,
    /// Score contributed by the thought's importance value.
    pub importance: f32,
    /// Score contributed by the thought's confidence value.
    pub confidence: f32,
    /// Small recency tie-breaker derived from append order.
    pub recency: f32,
    /// Score contributed by session-level cohesion with top lexical hits.
    pub session_cohesion: f32,
    /// Reciprocal Rank Fusion score (set when `enable_reranking` is true).
    pub rrf: f32,
    /// **Deprecated:** always `0.0`, LLM reranking is not implemented. Removed in
    /// the next breaking release.
    #[deprecated(
        since = "0.10.11",
        note = "always 0.0; LLM reranking is not implemented"
    )]
    pub llm_score: f32,
    /// Final combined score used for ranking.
    pub total: f32,
}

/// One ranked-search hit.
///
/// A hit is a single [`Thought`] that matched a [`RankedSearchQuery`],
/// together with its score breakdown and provenance metadata.
///
/// The `graph_distance`, `graph_path`, and `graph_relation_kinds` fields
/// are only populated when graph expansion was enabled on the query.
#[derive(Debug, Clone)]
pub struct RankedSearchHit<'a> {
    /// Matching thought.
    pub thought: &'a Thought,
    /// Score breakdown for this hit.
    pub score: RankedSearchScore,
    /// Graph distance from the lexical seed that surfaced this hit.
    pub graph_distance: Option<usize>,
    /// Number of distinct lexical seeds whose expansion reached this hit.
    pub graph_seed_paths: usize,
    /// Distinct relation kinds observed along supporting graph paths.
    pub graph_relation_kinds: Vec<ThoughtRelationKind>,
    /// Provenance path from the originating lexical seed to this hit.
    pub graph_path: Option<crate::search::GraphExpansionPath>,
    /// Unique normalized query terms that matched this hit.
    pub matched_terms: Vec<String>,
    /// Indexed field sources that contributed to the lexical score.
    pub match_sources: Vec<crate::search::lexical::LexicalMatchSource>,
    /// Whether this hit is the current version, who superseded or contests
    /// it, and which older hits it stands in for.
    pub version: VersionInfo,
    /// Ids of lower-ranked near-duplicates collapsed into this hit, see
    /// [`RankedSearchQuery::collapse_duplicates`].
    pub collapsed: Vec<Uuid>,
}

/// Ranked-search response over committed thoughts.
///
/// Returned by `MentisDb::query_ranked`. Contains the ranked hits plus
/// metadata about how many candidates were considered.
///
/// # Example
///
/// ```rust,ignore
/// let result = chain.query_ranked(
///     RankedSearchQuery::new("deployment rollback")
///         .with_limit(5)
/// )?;
/// println!("Found {} candidates, showing top {}:",
///          result.total_candidates, result.hits.len());
/// for hit in &result.hits {
///     println!("  [{:.3}] {}", hit.score.total, hit.thought.content);
/// }
/// ```
#[derive(Debug, Clone)]
pub struct RankedSearchResult<'a> {
    /// Ranking backend used to score the hits.
    pub backend: RankedSearchBackend,
    /// Number of matching candidates considered after filtering and ranked-signal gating.
    pub total_candidates: usize,
    /// Top ranked hits in descending score order.
    pub hits: Vec<RankedSearchHit<'a>>,
}

/// A single hit from a federated ranked search across chains.
#[derive(Debug, Clone)]
pub struct FederatedSearchHit<'a> {
    /// Chain key of the source chain for this hit.
    pub chain_key: &'a str,
    /// Matching thought.
    pub thought: &'a Thought,
    /// Score breakdown for this hit.
    pub score: RankedSearchScore,
    /// Graph distance from the lexical seed that surfaced this hit.
    pub graph_distance: Option<usize>,
    /// Number of distinct lexical seeds whose expansion reached this hit.
    pub graph_seed_paths: usize,
    /// Distinct relation kinds observed along supporting graph paths.
    pub graph_relation_kinds: Vec<ThoughtRelationKind>,
    /// Provenance path from the originating lexical seed to this hit.
    pub graph_path: Option<crate::search::GraphExpansionPath>,
    /// Unique normalized query terms that matched this hit.
    pub matched_terms: Vec<String>,
    /// Indexed field sources that contributed to the lexical score.
    pub match_sources: Vec<crate::search::lexical::LexicalMatchSource>,
    /// Version annotation resolved on the chain that owns the thought.
    pub version: VersionInfo,
}

/// Federated search result over multiple chains.
///
/// Merges ranked hits from multiple chains into a single ordered list,
/// deduplicates by thought UUID, and tags each hit with its source chain key.
#[derive(Debug, Clone)]
pub struct FederatedSearchResult<'a> {
    /// Dominant ranking backend among the searched chains.
    pub backend: RankedSearchBackend,
    /// Total number of matching candidates across all chains before deduplication.
    pub total_candidates: usize,
    /// Merged and deduplicated hits in descending score order.
    pub hits: Vec<FederatedSearchHit<'a>>,
}

/// Request for vector similarity retrieval over committed thoughts.
///
/// This API is additive. The embedded [`ThoughtQuery`] still applies the same
/// deterministic filter semantics as [`MentisDb::query`]; vector search only
/// reorders the eligible thoughts that already have embeddings in the selected
/// sidecar.
#[derive(Debug, Clone)]
pub struct VectorSearchQuery {
    /// Deterministic semantic filter applied before vector ranking.
    pub filter: ThoughtQuery,
    /// Query text to embed in the selected embedding space.
    pub text: String,
    /// Maximum number of hits to return.
    pub limit: usize,
    /// Optional floor for cosine similarity scores.
    pub min_score: Option<f32>,
}

impl VectorSearchQuery {
    /// Create an empty vector-search request.
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            filter: ThoughtQuery::new(),
            text: text.into(),
            limit: 10,
            min_score: None,
        }
    }

    /// Apply a deterministic semantic filter before vector ranking.
    pub fn with_filter(mut self, filter: ThoughtQuery) -> Self {
        self.filter = filter;
        self
    }

    /// Limit the number of vector hits returned.
    pub fn with_limit(mut self, limit: usize) -> Self {
        self.limit = limit.max(1);
        self
    }

    /// Ignore hits below a minimum cosine similarity score.
    pub fn with_min_score(mut self, min_score: f32) -> Self {
        self.min_score = Some(min_score);
        self
    }
}

/// One vector-search hit.
#[derive(Debug, Clone)]
pub struct VectorSearchHit<'a> {
    /// Matching thought.
    pub thought: &'a Thought,
    /// Cosine similarity score for this hit.
    pub score: f32,
    /// Freshness state of the sidecar that produced this hit.
    pub freshness: crate::search::VectorSidecarFreshness,
}

/// Vector-search response over committed thoughts.
#[derive(Debug, Clone)]
pub struct VectorSearchResult<'a> {
    /// Embedding-space metadata used for the search.
    pub metadata: crate::search::EmbeddingMetadata,
    /// Freshness state of the sidecar used to serve this result.
    pub freshness: crate::search::VectorSidecarFreshness,
    /// Number of indexed candidates considered after filter application.
    pub total_candidates: usize,
    /// Top vector-ranked hits in descending cosine score order.
    pub hits: Vec<VectorSearchHit<'a>>,
}

/// Failure while rebuilding or querying a vector sidecar.
#[derive(Debug)]
pub enum VectorSearchError<E> {
    /// Building embeddings for the query or sidecar failed.
    Embedding(crate::search::EmbeddingBuildError<E>),
    /// Sidecar persistence failed.
    Io(io::Error),
    /// Vector-index validation or similarity search failed.
    Index(crate::search::VectorIndexError),
    /// The current chain does not expose stable persistence metadata.
    MissingPersistenceMetadata,
    /// No sidecar exists yet for the requested embedding space.
    MissingSidecar(PathBuf),
}

impl<E: fmt::Display> fmt::Display for VectorSearchError<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Embedding(error) => write!(f, "{error}"),
            Self::Io(error) => write!(f, "{error}"),
            Self::Index(error) => write!(f, "{error}"),
            Self::MissingPersistenceMetadata => {
                write!(
                    f,
                    "this MentisDb handle does not expose stable persistence metadata"
                )
            }
            Self::MissingSidecar(path) => {
                write!(f, "no vector sidecar exists at {}", path.display())
            }
        }
    }
}

impl<E: std::error::Error + 'static> std::error::Error for VectorSearchError<E> {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Embedding(error) => Some(error),
            Self::Io(error) => Some(error),
            Self::Index(error) => Some(error),
            Self::MissingPersistenceMetadata | Self::MissingSidecar(_) => None,
        }
    }
}

/// Lightweight per-candidate scoring record used by [`MentisDb::query_ranked`].
///
/// The score-only pass builds one of these per matching thought (a few `f32`s
/// and a reference). Heavy hit data (matched terms, match sources, graph
/// paths) is materialized only for the candidates that survive top-k
/// selection.
#[derive(Clone, Copy)]
struct ScoredCandidate<'a> {
    thought: &'a Thought,
    lexical: f32,
    vector: f32,
    graph: f32,
    relation: f32,
    seed_support: f32,
    importance: f32,
    confidence: f32,
    recency: f32,
    session_cohesion: f32,
    rrf: f32,
    total: f32,
}

/// Output of the score-only phase of ranked search (see
/// [`MentisDb::score_pass`]): every matching candidate's score plus the lexical
/// and graph state needed to materialize a hit later.
struct ScoredPass<'a> {
    /// Retrieval backend that produced the scores.
    backend: RankedSearchBackend,
    /// Number of scored candidates, before any page selection.
    total_candidates: usize,
    /// How many of `scored` are superseded, corrected or invalidated; only
    /// computed when the caller asked for it (otherwise `0`).
    invalidated: usize,
    /// One record per matching thought, in no particular order until the
    /// caller sorts it with [`compare_scored_candidates`].
    scored: Vec<ScoredCandidate<'a>>,
    /// Lexical scan the scores came from, for matched-term reporting.
    lexical_scan: Option<crate::search::lexical::LexicalScan>,
    /// Graph-expansion hits keyed by thought position.
    graph_scores: HashMap<usize, RankedGraphHit>,
}

impl<'a> ScoredPass<'a> {
    /// Build the full hit for one scored candidate.
    fn materialize(&self, db: &MentisDb, candidate: ScoredCandidate<'a>) -> RankedSearchHit<'a> {
        db.materialize_ranked_hit(candidate, self.lexical_scan.as_ref(), &self.graph_scores)
    }

    /// Build hits for every remaining candidate, in their current order.
    fn materialize_all(&self, db: &MentisDb) -> Vec<RankedSearchHit<'a>> {
        self.scored
            .iter()
            .map(|candidate| self.materialize(db, *candidate))
            .collect()
    }
}

/// Total order over scored candidates: best first.
///
/// Ties fall through the historical key chain and end with a unique
/// descending thought index, so the order is fully deterministic.
fn compare_scored_candidates(
    left: &ScoredCandidate<'_>,
    right: &ScoredCandidate<'_>,
) -> std::cmp::Ordering {
    right
        .total
        .total_cmp(&left.total)
        .then_with(|| right.lexical.total_cmp(&left.lexical))
        .then_with(|| right.vector.total_cmp(&left.vector))
        .then_with(|| right.graph.total_cmp(&left.graph))
        .then_with(|| right.relation.total_cmp(&left.relation))
        .then_with(|| right.seed_support.total_cmp(&left.seed_support))
        .then_with(|| right.thought.importance.total_cmp(&left.thought.importance))
        .then_with(|| {
            right
                .thought
                .confidence
                .unwrap_or_default()
                .total_cmp(&left.thought.confidence.unwrap_or_default())
        })
        .then_with(|| right.thought.index.cmp(&left.thought.index))
}

/// Session cohesion: thoughts near high-scoring lexical hits in the
/// append-order index are likely part of the same conversation and are
/// boosted. This helps LoCoMo-style benchmarks where evidence sits in turns
/// adjacent to the matching turn but shares no lexical terms.
///
/// Seeds are sorted once and the nearest seed of each candidate is found with
/// a binary search, so the cost is `O((hits + seeds) log seeds)` rather than
/// `O(hits * seeds)`.
fn apply_session_cohesion(scored: &mut [ScoredCandidate<'_>]) {
    const SESSION_COHESION_RADIUS: u64 = 12;
    const SESSION_COHESION_BOOST: f32 = 1.2;
    const SESSION_COHESION_MIN_SEED_LEXICAL: f32 = 3.0;
    const SESSION_COHESION_MAX_HIT_LEXICAL: f32 = 5.0;

    let mut seeds: Vec<u64> = scored
        .iter()
        .filter(|c| c.lexical >= SESSION_COHESION_MIN_SEED_LEXICAL)
        .map(|c| c.thought.index)
        .collect();
    if seeds.is_empty() {
        return;
    }
    seeds.sort_unstable();
    for candidate in scored.iter_mut() {
        if candidate.lexical >= SESSION_COHESION_MAX_HIT_LEXICAL {
            continue;
        }
        let idx = candidate.thought.index;
        let nearest = crate::search::ranked::nearest_sorted_distance(&seeds, idx);
        if nearest > 0 && nearest <= SESSION_COHESION_RADIUS {
            let distance_fraction = 1.0 - (nearest as f32 / SESSION_COHESION_RADIUS as f32);
            candidate.session_cohesion = SESSION_COHESION_BOOST * distance_fraction;
            candidate.total += candidate.session_cohesion;
        }
    }
}

/// RRF reranking: build lexical, vector and graph rank lists over the top
/// `rerank_k` candidates that actually have a positive score for that signal,
/// merge them with Reciprocal Rank Fusion, and add the fused score, scaled by
/// [`RRF_SCORE_SCALE`](crate::search::ranked::RRF_SCORE_SCALE), to the default
/// total of every union member.
///
/// RRF scores live in `0.0..~0.05`, orders of magnitude below BM25-scale
/// totals, so replacing the total with the raw RRF score makes the ordering
/// depend on the small additive signals instead of on the fused ranking (and
/// pushes union members below the unreranked tail). Adding the scaled RRF
/// consensus bonus to the default total keeps every candidate on one scale:
/// the default ordering is preserved except where the lexical, vector and
/// graph rankings agree, and `score.rrf` holds the raw fused score.
fn apply_rrf_rerank(scored: &mut [ScoredCandidate<'_>], rerank_k: usize) {
    let lexical: Vec<(u64, f32)> = scored
        .iter()
        .map(|c| (c.thought.index, c.lexical))
        .collect();
    let vector: Vec<(u64, f32)> = scored.iter().map(|c| (c.thought.index, c.vector)).collect();
    let graph: Vec<(u64, f32)> = scored
        .iter()
        .map(|c| (c.thought.index, c.graph + c.relation + c.seed_support))
        .collect();
    let rrf_scores = crate::search::ranked::rrf_union_scores(&lexical, &vector, &graph, rerank_k);
    for candidate in scored.iter_mut() {
        if let Some(&rrf) = rrf_scores.get(&candidate.thought.index) {
            let rrf_f32 = rrf as f32;
            candidate.rrf = rrf_f32;
            candidate.total += crate::search::ranked::RRF_SCORE_SCALE * rrf_f32;
        }
    }
}

#[derive(Debug, Clone)]
struct RankedGraphHit {
    best_hit: crate::search::GraphExpansionHit,
    seed_paths: usize,
    relation_kinds: Vec<ThoughtRelationKind>,
    relation_score: f32,
}

/// Direction for append-order thought traversal.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash, Default)]
#[serde(rename_all = "lowercase")]
pub enum ThoughtTraversalDirection {
    /// Move from older thoughts toward newer thoughts.
    #[default]
    Forward,
    /// Move from newer thoughts toward older thoughts.
    Backward,
}

/// Stable locator for one committed thought.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum ThoughtTraversalAnchor {
    /// Locate a thought by stable UUID.
    Id(Uuid),
    /// Locate a thought by stable chain hash.
    Hash(String),
    /// Locate a thought by append-order index.
    Index(u64),
    /// Locate the first thought in the chain.
    Genesis,
    /// Locate the newest thought at the chain tip.
    Head,
}

/// Unit for numeric time-window traversal filters.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum TimeWindowUnit {
    /// Numeric values are interpreted as Unix seconds.
    Seconds,
    /// Numeric values are interpreted as Unix milliseconds.
    Milliseconds,
}

/// Numeric time window used to derive inclusive `since`/`until` bounds.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub struct ThoughtTimeWindow {
    /// Inclusive window start in Unix seconds or milliseconds.
    pub start: i64,
    /// Non-negative window length in the same unit as `start`.
    pub delta: u64,
    /// Unit for `start` and `delta`.
    pub unit: TimeWindowUnit,
}

impl ThoughtTimeWindow {
    /// Convert this numeric window into inclusive UTC timestamp bounds.
    pub fn to_bounds(self) -> io::Result<(DateTime<Utc>, DateTime<Utc>)> {
        fn datetime_from_parts(seconds: i64, nanos: u32) -> io::Result<DateTime<Utc>> {
            DateTime::<Utc>::from_timestamp(seconds, nanos).ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "time window falls outside the supported UTC timestamp range",
                )
            })
        }

        match self.unit {
            TimeWindowUnit::Seconds => {
                let until_seconds = self.start.checked_add(self.delta as i64).ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "second-based time window overflows i64",
                    )
                })?;
                Ok((
                    datetime_from_parts(self.start, 0)?,
                    datetime_from_parts(until_seconds, 999_999_999)?,
                ))
            }
            TimeWindowUnit::Milliseconds => {
                let until_millis = self.start.checked_add(self.delta as i64).ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "millisecond-based time window overflows i64",
                    )
                })?;
                let start_seconds = self.start.div_euclid(1_000);
                let start_nanos = (self.start.rem_euclid(1_000) as u32) * 1_000_000;
                let until_seconds = until_millis.div_euclid(1_000);
                let until_nanos = (until_millis.rem_euclid(1_000) as u32) * 1_000_000 + 999_999;
                Ok((
                    datetime_from_parts(start_seconds, start_nanos)?,
                    datetime_from_parts(until_seconds, until_nanos)?,
                ))
            }
        }
    }
}

/// Stable cursor for continuing append-order traversal.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub struct ThoughtTraversalCursor {
    /// Stable UUID of the referenced thought.
    pub id: Uuid,
    /// Append-order index of the referenced thought.
    pub index: u64,
    /// Stable content hash of the referenced thought.
    pub hash: String,
}

impl From<&Thought> for ThoughtTraversalCursor {
    fn from(thought: &Thought) -> Self {
        Self {
            id: thought.id,
            index: thought.index,
            hash: thought.hash.clone(),
        }
    }
}

/// Request for append-order traversal over committed thoughts.
#[derive(Debug, Clone)]
pub struct ThoughtTraversalRequest {
    /// Starting anchor for append-order traversal.
    pub anchor: ThoughtTraversalAnchor,
    /// Direction of sequential traversal.
    pub direction: ThoughtTraversalDirection,
    /// Whether to include the anchor thought when it matches the filter.
    pub include_anchor: bool,
    /// Maximum number of matching thoughts to return.
    pub chunk_size: usize,
    /// Semantic filters applied while traversing in append order.
    pub filter: ThoughtQuery,
}

impl ThoughtTraversalRequest {
    /// Create a traversal request with a chunk size and anchor.
    pub fn new(
        anchor: ThoughtTraversalAnchor,
        direction: ThoughtTraversalDirection,
        chunk_size: usize,
    ) -> Self {
        Self {
            anchor,
            direction,
            include_anchor: false,
            chunk_size,
            filter: ThoughtQuery::new(),
        }
    }

    /// Include the anchor thought in the returned chunk when it matches.
    pub fn with_include_anchor(mut self, include_anchor: bool) -> Self {
        self.include_anchor = include_anchor;
        self
    }

    /// Apply semantic filters while preserving traversal-specific chunking.
    pub fn with_filter(mut self, filter: ThoughtQuery) -> Self {
        self.filter = filter;
        self
    }
}

impl Default for ThoughtTraversalRequest {
    fn default() -> Self {
        Self {
            anchor: ThoughtTraversalAnchor::Genesis,
            direction: ThoughtTraversalDirection::Forward,
            include_anchor: false,
            chunk_size: 50,
            filter: ThoughtQuery::new(),
        }
    }
}

/// One page of append-order traversal results.
#[derive(Debug, Clone)]
pub struct ThoughtTraversalPage<'a> {
    /// Resolved anchor thought, if the chain was non-empty.
    pub anchor: Option<ThoughtTraversalCursor>,
    /// Matching thoughts in traversal order.
    pub thoughts: Vec<&'a Thought>,
    /// Whether additional matches exist in the requested traversal direction.
    pub has_more: bool,
    /// Cursor for continuing toward newer thoughts, if more matches exist.
    pub next_cursor: Option<ThoughtTraversalCursor>,
    /// Cursor for continuing toward older thoughts, if more matches exist.
    pub previous_cursor: Option<ThoughtTraversalCursor>,
}

#[derive(Default)]
struct QueryIndexes {
    by_agent_id: HashMap<String, Vec<usize>>,
    by_thought_type: HashMap<ThoughtType, Vec<usize>>,
    by_role: HashMap<ThoughtRole, Vec<usize>>,
    by_tag: HashMap<String, Vec<usize>>,
    by_concept: HashMap<String, Vec<usize>>,
}

impl QueryIndexes {
    fn from_thoughts(thoughts: &[Thought]) -> Self {
        let mut indexes = Self::default();
        for (position, thought) in thoughts.iter().enumerate() {
            indexes.observe(position, thought);
        }
        indexes
    }

    fn observe(&mut self, position: usize, thought: &Thought) {
        self.by_agent_id
            .entry(thought.agent_id.clone())
            .or_default()
            .push(position);
        self.by_thought_type
            .entry(thought.thought_type)
            .or_default()
            .push(position);
        self.by_role.entry(thought.role).or_default().push(position);
        for tag in &thought.tags {
            self.by_tag
                .entry(tag.to_lowercase())
                .or_default()
                .push(position);
        }
        for concept in &thought.concepts {
            self.by_concept
                .entry(concept.to_lowercase())
                .or_default()
                .push(position);
        }
    }
}

/// Append-only, hash-chained semantic memory store.
///
/// `MentisDb` stores thoughts in memory and persists them through a
/// [`StorageAdapter`]. Every record includes a SHA-256 hash of its canonical
/// contents plus the previous record hash, making offline tampering
/// detectable. The default backend is newline-delimited JSON via
/// [`BinaryStorageAdapter`].
///
/// # Example
///
/// ```rust,no_run
/// use std::path::PathBuf;
/// use mentisdb::{MentisDb, ThoughtType};
///
/// # fn main() -> std::io::Result<()> {
/// let mut chain = MentisDb::open(&PathBuf::from("/tmp/tc_chain"), "researcher", "Researcher", None, None)?;
/// chain.append("researcher", ThoughtType::FactLearned, "The corpus contains 4 million rows.")?;
///
/// assert!(chain.verify_integrity());
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone)]
struct ChainPersistenceMetadata {
    chain_key: String,
    chain_dir: PathBuf,
    storage_kind: StorageAdapterKind,
}

trait ManagedEmbeddingProvider: Send + Sync {
    fn metadata(&self) -> &crate::search::EmbeddingMetadata;

    fn embed_documents(
        &self,
        inputs: &[crate::search::EmbeddingInput],
    ) -> io::Result<Vec<crate::search::VectorDocument>>;
}

/// True the first time it is called for `chain_key` in this process, so
/// per-request diagnostics log once per chain instead of on every request.
fn log_once_per_chain(chain_key: &str) -> bool {
    static SEEN: std::sync::OnceLock<Mutex<HashSet<String>>> = std::sync::OnceLock::new();
    SEEN.get_or_init(|| Mutex::new(HashSet::new()))
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .insert(chain_key.to_owned())
}

/// Log a failed derived-state step that happened after the canonical write.
fn log_derived_failure(what: &str, error: &io::Error) {
    eprintln!("[mentisdb] {what} failed after the thought was persisted: {error}");
}

/// Return the parent chain key named by a genesis thought's `BranchesFrom`
/// relation, if any.
fn branch_parent_key(genesis: &Thought) -> Option<String> {
    genesis.relations.iter().find_map(|relation| {
        (relation.kind == ThoughtRelationKind::BranchesFrom)
            .then_some(relation.chain_key.as_deref())
            .flatten()
            .filter(|parent_key| !parent_key.is_empty())
            .map(str::to_owned)
    })
}

/// One invalidating relation (`Supersedes`, `Corrects`, `Invalidates`) aimed at
/// a thought, with the timestamps that decide whether it is in force at a
/// given point in time.
struct InvalidatingEdge {
    /// Append-order index of the thought that carries the relation, so a
    /// reader who may not see that thought can ignore the edge.
    source_index: u64,
    /// Timestamp of the thought that carries the relation.
    source_timestamp: DateTime<Utc>,
    valid_at: Option<DateTime<Utc>>,
    invalid_at: Option<DateTime<Utc>>,
}

impl InvalidatingEdge {
    /// Whether this edge was already in force at `as_of`.
    fn in_force_at(&self, as_of: DateTime<Utc>) -> bool {
        self.source_timestamp <= as_of
            && !self.valid_at.is_some_and(|valid_at| valid_at > as_of)
            && !self
                .invalid_at
                .is_some_and(|invalid_at| invalid_at <= as_of)
    }
}

/// Record every invalidating relation carried by `thought` in both the live
/// invalidated-id set and the per-target edge index.
fn observe_invalidating_relations(
    invalidated: &mut HashSet<Uuid>,
    edges: &mut HashMap<Uuid, Vec<InvalidatingEdge>>,
    thought: &Thought,
) {
    for relation in &thought.relations {
        if is_invalidating_relation_kind(relation.kind) {
            invalidated.insert(relation.target_id);
            edges
                .entry(relation.target_id)
                .or_default()
                .push(InvalidatingEdge {
                    source_index: thought.index,
                    source_timestamp: thought.timestamp,
                    valid_at: relation.valid_at,
                    invalid_at: relation.invalid_at,
                });
        }
    }
}

struct ManagedSidecarEntry {
    provider: Arc<dyn ManagedEmbeddingProvider>,
    auto_sync: bool,
    // In-memory vector backend rebuilt after each successful sidecar sync.
    // None until the first sidecar load/rebuild completes. Holds either the
    // deterministic Exact backend or an approximate HNSW backend depending on
    // corpus size.
    cached_index: Option<crate::search::VectorBackend>,
    /// Live sidecar document used to avoid reload+reparse on every append.
    cached_sidecar: Option<crate::search::VectorSidecar>,
    /// WAL records written since the last JSON snapshot compact.
    wal_uncompacted: usize,
    /// A background HNSW build that was started because the corpus is large
    /// enough to benefit from approximate search. While the build runs the
    /// cached index is an Exact placeholder so queries stay available.
    pending_hnsw_build: Option<PendingVectorBackendBuild>,
    /// Indices of appended thoughts whose [`EmbedTicket`] has been issued but
    /// whose [`EmbedOutcome`] has not been committed yet.
    in_flight: BTreeSet<u64>,
    /// Embedded vectors that arrived before an earlier thought's vector and
    /// wait for the sidecar to reach their position.
    parked: BTreeMap<u64, ParkedVector>,
    /// Thoughts that need a (re-)embedding because their vector will not
    /// arrive on its own: the ticket was dropped, the model call failed, or the
    /// pipeline was full when the thought was appended. A background gap repair
    /// embeds them again, a few at a time, without touching the rest of the
    /// sidecar.
    missing: BTreeSet<u64>,
    /// Failed attempts per thought index, to stop retrying a thought whose
    /// embedding keeps failing (see [`MAX_EMBED_ATTEMPTS`]).
    attempts: BTreeMap<u64, u32>,
    /// Indices of tickets dropped without being committed.
    ledger: Arc<TicketLedger>,
    /// Snapshot source of this sidecar's vectors for off-lock implicit-edge
    /// scans; built the first time one is needed and kept in step with the
    /// sidecar. It shares the sidecar's vector allocations instead of copying
    /// them (see [`crate::search::vector_scan`]).
    scan_store: Option<crate::search::vector_scan::VectorScanStore>,
}

/// Most embeddings a managed sidecar keeps in the pipeline between an append
/// and the moment its vector is applied: tickets issued but not committed plus
/// vectors parked behind a slower, earlier one.
///
/// Vectors are applied strictly in chain order, so one slow embedding holds
/// every later vector back. This bound keeps that backlog's memory finite (a
/// parked vector is `dimension x 4` bytes) when a provider stalls. An append
/// that finds the pipeline full is not embedded then: its thought is recorded
/// as missing and embedded again, alone, once the stall clears. That is
/// load shedding with a targeted catch-up, never a rebuild of the corpus.
///
/// The value covers a few seconds of a slow remote provider at hundreds of
/// appends per second; a stall longer than that costs one extra embedding per
/// shed thought.
pub const MAX_PIPELINED_EMBEDDINGS: usize = 512;

/// Failed embedding attempts for one thought (the first try included) after
/// which a managed sidecar stops retrying it alone and falls back to a full
/// background rebuild.
///
/// A transient provider error is retried for the one thought; a thought the
/// provider can never embed would otherwise hold every later vector back
/// forever.
pub const MAX_EMBED_ATTEMPTS: u32 = 4;

/// Thoughts embedded again per background gap repair job.
const EMBED_REPAIR_BATCH: usize = 16;

/// Most parked vectors one drain applies to a sidecar while the chain's write
/// lock is held.
///
/// Applying a vector is not free (it updates the vector index and the
/// implicit-edge overlay), and a straggler that finally arrives can release
/// hundreds at once. The rest stay parked and are applied by the next commit or
/// poll (see [`MentisDb::has_pending_sidecar_rebuilds`]), so one commit never
/// holds the lock for the whole backlog.
const MAX_DRAIN_PER_CALL: usize = 32;

/// Tickets of one sidecar that were dropped without being committed, shared
/// between the sidecar entry and every [`TicketGuard`] it handed out.
#[derive(Default)]
struct TicketLedger {
    abandoned: Mutex<BTreeSet<u64>>,
}

/// Rides inside an [`EmbedTicket`] and its [`EmbedOutcome`]. If it is dropped
/// before [`MentisDb::commit_embeddings`] consumes it, the thought's vector is
/// lost (a cancelled request, a panicking provider) and the sidecar entry is
/// told exactly which index to embed again.
struct TicketGuard {
    issued: Option<(Arc<TicketLedger>, u64)>,
}

impl TicketGuard {
    fn issued(ledger: &Arc<TicketLedger>, index: u64) -> Self {
        Self {
            issued: Some((Arc::clone(ledger), index)),
        }
    }

    /// A guard for work nobody waits on (gap repair results), which is
    /// accounted for by the job that produced it.
    fn detached() -> Self {
        Self { issued: None }
    }

    /// The outcome reached [`MentisDb::commit_embeddings`]; nothing was lost.
    fn disarm(mut self) {
        self.issued = None;
    }
}

impl Drop for TicketGuard {
    fn drop(&mut self) {
        if let Some((ledger, index)) = self.issued.take() {
            ledger
                .abandoned
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .insert(index);
        }
    }
}

/// Derived-state work a chain has not finished, summed over its managed
/// sidecars: the operator's view of how far vectors and implicit edges trail
/// the thoughts.
///
/// Returned by [`MentisDb::derived_backlog`] and reported per chain by the
/// daemon's chain listing (`GET /v1/chains`, `derived_backlog`). All zeros is
/// healthy. A `parked` or `missing` count that keeps growing means the embedding
/// provider is stalling (see [`MAX_PIPELINED_EMBEDDINGS`]); an `implicit_edges`
/// count that keeps growing means appends outrun the background neighbour scan
/// (see [`MentisDb::implicit_edge_backlog`]). Thoughts are never affected: both
/// are derived and only delay the vector and graph signals of recent thoughts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[non_exhaustive]
pub struct DerivedBacklog {
    /// Embedding tickets issued whose vectors have not been committed.
    pub embeddings_in_flight: usize,
    /// Vectors embedded and waiting for an earlier thought's vector.
    pub embeddings_parked: usize,
    /// Thoughts waiting to be embedded again.
    pub embeddings_missing: usize,
    /// Applied vectors whose implicit edges have not reached the overlay.
    pub implicit_edges: usize,
}

/// How many embeddings one managed sidecar has in flight, parked or waiting to
/// be embedded again.
///
/// Returned by [`MentisDb::embedding_backlog`]. All three are zero when every
/// appended thought's vector has been applied.
///
/// # Examples
///
/// ```rust
/// use mentisdb::search::{EmbeddingProvider, LocalTextEmbeddingProvider};
/// use mentisdb::{EmbeddingBacklog, MentisDb, ThoughtInput, ThoughtType};
///
/// # fn main() -> std::io::Result<()> {
/// let dir = tempfile::tempdir()?;
/// let provider = LocalTextEmbeddingProvider::new();
/// let metadata = provider.metadata().clone();
/// let mut chain = MentisDb::open_with_key(dir.path(), "demo")?;
/// chain.manage_vector_sidecar(provider).expect("manage sidecar");
///
/// chain.defer_next_embedding();
/// chain.append_thought("agent", ThoughtInput::new(ThoughtType::FactLearned, "hello"))?;
/// let tickets = chain.take_embed_tickets();
/// assert_eq!(chain.embedding_backlog(&metadata).unwrap().in_flight, 1);
///
/// let outcomes: Vec<_> = tickets.into_iter().map(|t| t.embed()).collect();
/// chain.commit_embeddings(outcomes);
/// assert_eq!(chain.embedding_backlog(&metadata), Some(EmbeddingBacklog::default()));
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct EmbeddingBacklog {
    /// Tickets issued whose outcome has not been committed (including tickets
    /// dropped without a commit that the next commit or append has not noticed
    /// yet).
    pub in_flight: usize,
    /// Vectors embedded and waiting for an earlier thought's vector.
    pub parked: usize,
    /// Thoughts waiting to be embedded again by a background gap repair.
    pub missing: usize,
}

/// A vector embedded outside the chain lock that cannot be appended to the
/// sidecar yet because an earlier thought's vector is still in flight.
struct ParkedVector {
    id: Uuid,
    hash: String,
    prev_hash: String,
    vector: Vec<f32>,
}

/// Embedding work for one freshly appended thought, meant to run **outside**
/// the chain lock.
///
/// A server that holds the chain's write lock across [`MentisDb::append_thought`]
/// would otherwise also hold it for the embedding model call (milliseconds for
/// a local model, seconds for a remote one), stalling every reader and writer
/// of that chain. The flow with tickets is:
///
/// 1. under the write lock: [`MentisDb::defer_next_embedding`], then
///    [`MentisDb::append_thought`], then [`MentisDb::take_embed_tickets`];
/// 2. with **no lock held**: [`EmbedTicket::embed`] for each ticket;
/// 3. under a brief write lock: [`MentisDb::commit_embeddings`];
/// 4. under a read lock: [`MentisDb::flush_pending_derived`].
///
/// The thought itself is durable after step 1. The vector is derived state:
/// if the process dies between steps 1 and 3 the sidecar is merely behind the
/// chain and is repaired by the background rebuild on the next open or append.
/// Vectors are applied to the sidecar strictly in chain order even when
/// concurrent appends finish embedding out of order.
///
/// # A ticket that is never committed
///
/// Dropping a ticket (or the [`EmbedOutcome`] it turns into) without handing
/// it to [`MentisDb::commit_embeddings`] is safe: the sidecar entry learns
/// which thought lost its vector and embeds that one thought again in the
/// background. It never rebuilds the corpus for it. A slow embedding is not a
/// lost one: later vectors wait for it (up to [`MAX_PIPELINED_EMBEDDINGS`]).
pub struct EmbedTicket {
    metadata: crate::search::EmbeddingMetadata,
    provider: Arc<dyn ManagedEmbeddingProvider>,
    id: Uuid,
    index: u64,
    hash: String,
    prev_hash: String,
    text: String,
    guard: TicketGuard,
}

/// The result of running an [`EmbedTicket`]; hand it to
/// [`MentisDb::commit_embeddings`].
pub struct EmbedOutcome {
    metadata: crate::search::EmbeddingMetadata,
    id: Uuid,
    index: u64,
    hash: String,
    prev_hash: String,
    vector: io::Result<Vec<f32>>,
    guard: TicketGuard,
}

impl EmbedTicket {
    /// Index of the thought this ticket embeds.
    pub fn thought_index(&self) -> u64 {
        self.index
    }

    /// Run the embedding model. Call this without holding any chain lock.
    ///
    /// A provider failure is carried inside the outcome rather than returned:
    /// [`MentisDb::commit_embeddings`] reacts by embedding that one thought
    /// again in the background, and the already-committed thought is
    /// unaffected.
    pub fn embed(self) -> EmbedOutcome {
        let vector = self
            .provider
            .embed_documents(&[crate::search::EmbeddingInput::new(
                self.id.to_string(),
                self.text,
            )])
            .and_then(|mut documents| {
                documents
                    .pop()
                    .map(|document| document.vector)
                    .ok_or_else(|| {
                        io::Error::other("managed embedding provider returned no vectors")
                    })
            });
        EmbedOutcome {
            metadata: self.metadata,
            id: self.id,
            index: self.index,
            hash: self.hash,
            prev_hash: self.prev_hash,
            vector,
            guard: self.guard,
        }
    }
}

impl ManagedSidecarEntry {
    fn new<P: crate::search::EmbeddingProvider + Send + Sync + 'static>(
        provider: P,
        auto_sync: bool,
        build_result: VectorBackendBuildResult,
    ) -> Self {
        Self::from_boxed(
            Arc::new(RegisteredEmbeddingProvider { provider }),
            auto_sync,
            build_result,
        )
    }

    fn from_boxed(
        provider: Arc<dyn ManagedEmbeddingProvider>,
        auto_sync: bool,
        build_result: VectorBackendBuildResult,
    ) -> Self {
        Self {
            provider,
            auto_sync,
            cached_index: build_result.backend,
            cached_sidecar: None,
            wal_uncompacted: 0,
            pending_hnsw_build: build_result.pending,
            in_flight: BTreeSet::new(),
            parked: BTreeMap::new(),
            missing: BTreeSet::new(),
            attempts: BTreeMap::new(),
            ledger: Arc::new(TicketLedger::default()),
            scan_store: None,
        }
    }

    /// Whether the earliest parked vector is not held back by an earlier one
    /// still in flight or waiting to be embedded again.
    fn has_drainable_parked(&self) -> bool {
        self.parked.first_key_value().is_some_and(|(&first, _)| {
            self.in_flight.range(..first).next().is_none()
                && self.missing.range(..first).next().is_none()
        })
    }

    /// Embeddings held between append and apply.
    fn pipelined(&self) -> usize {
        self.in_flight.len() + self.parked.len()
    }

    /// Forget everything in flight, parked or missing (a full rebuild covers
    /// it).
    fn reset_pipeline(&mut self) {
        self.in_flight.clear();
        self.parked.clear();
        self.missing.clear();
        self.attempts.clear();
    }

    /// Count one failed attempt at `index`. Returns `true` when the thought
    /// should be embedded again alone, `false` once it has failed
    /// [`MAX_EMBED_ATTEMPTS`] times.
    fn record_failure(&mut self, index: u64) -> bool {
        self.in_flight.remove(&index);
        let attempts = self.attempts.entry(index).or_insert(0);
        *attempts += 1;
        if *attempts >= MAX_EMBED_ATTEMPTS {
            return false;
        }
        self.missing.insert(index);
        true
    }

    /// Move tickets dropped without a commit from `in_flight` to `missing`.
    /// Returns `false` when one of them has now failed too often.
    fn reclaim_abandoned(&mut self) -> bool {
        let abandoned = std::mem::take(
            &mut *self
                .ledger
                .abandoned
                .lock()
                .unwrap_or_else(|error| error.into_inner()),
        );
        let mut retryable = true;
        for index in abandoned {
            if !self.parked.contains_key(&index) {
                retryable &= self.record_failure(index);
            }
        }
        retryable
    }

    fn with_sidecar(mut self, sidecar: crate::search::VectorSidecar) -> Self {
        self.cached_sidecar = Some(sidecar);
        self
    }
}

/// Sliding window of normalized token sets for the most recent thoughts.
///
/// Dedup compares each new thought with the last `dedup_scan_window` thoughts.
/// Tokenizing (stemming, lemmas) dominates that scan, so the sets are computed
/// once per thought and reused. The window self-validates against the chain
/// (length and tail hash) and rebuilds when it no longer lines up, which keeps
/// it correct across signed appends that skip dedup, window changes and any
/// operation that rewrites the thought list.
#[derive(Default)]
struct DedupTokenWindow {
    /// Chain position of the first cached set.
    start: usize,
    /// Token sets for positions `start..start + sets.len()`.
    sets: std::collections::VecDeque<HashSet<String>>,
    /// Hash of the last cached thought, to detect a rewritten chain.
    tail_hash: Option<String>,
}

impl DedupTokenWindow {
    /// Bring the window up to date with `thoughts` and return the position of
    /// its first set. Afterwards `self.sets` covers the last `window` thoughts.
    fn sync(&mut self, thoughts: &[Thought], window: usize) -> usize {
        let len = thoughts.len();
        let want_start = len.saturating_sub(window);
        let end = self.start + self.sets.len();
        // A cache that starts after `want_start` (the window grew) is missing
        // older thoughts, and one whose tail hash differs was rewritten.
        let aligned = self.sets.is_empty()
            || (end <= len
                && self.start <= want_start
                && thoughts.get(end - 1).map(|t| &t.hash) == self.tail_hash.as_ref());
        if !aligned {
            self.sets.clear();
            self.start = want_start;
        }
        while self.start < want_start && !self.sets.is_empty() {
            self.sets.pop_front();
            self.start += 1;
        }
        if self.sets.is_empty() {
            self.start = want_start;
        }
        for thought in &thoughts[self.start + self.sets.len()..] {
            self.sets.push_back(
                search::lexical::normalize_lexical_tokens(&thought.content, true)
                    .into_iter()
                    .collect(),
            );
        }
        self.tail_hash = thoughts.last().map(|thought| thought.hash.clone());
        self.start
    }
}

/// Entries up to which a managed sidecar's implicit edges are computed inline,
/// under the caller's lock, as they always were.
///
/// Below this a scan is a millisecond or less and a thread hand-off would cost
/// more than it saves. Above it the scan runs on a snapshot off the lock (see
/// [`MentisDb::with_inline_edge_scan_limit`]).
pub const DEFAULT_INLINE_EDGE_SCAN_LIMIT: usize = 4096;

/// Applied vectors whose implicit edges one background scan computes together.
const EDGE_SCAN_BATCH: usize = 32;

/// Threads a background implicit-edge scan may use.
const EDGE_SCAN_THREADS: usize = 4;

/// A run of consecutive applied vectors of one sidecar whose implicit edges
/// have not been computed yet.
///
/// The queue holds positions, not vectors: the vectors are already in the
/// sidecar (and in its scan store, which shares them), so a backlog costs a few
/// bytes per run however long it grows. Appends then never wait on, or drop,
/// edge work: the overlay just trails the chain by [`MentisDb::implicit_edge_backlog`]
/// vectors until the scan catches up.
struct EdgeRun {
    metadata: crate::search::EmbeddingMetadata,
    first_index: u64,
    len: usize,
}

/// One applied vector whose implicit edges are being computed.
struct EdgeWork {
    metadata: crate::search::EmbeddingMetadata,
    id: Uuid,
    index: u64,
    hash: String,
    vector: crate::search::flat_store::VectorRow,
}

/// How one queued vector relates to the snapshot its scan ran against.
struct EdgePlan {
    /// Stored vectors that precede it.
    prefix_len: usize,
    /// Stored vectors the snapshot (and so the background scan) covers.
    sealed_len: usize,
    /// Identity of the scan store the snapshot came from.
    epoch: u64,
}

/// Result slot of a background implicit-edge scan: empty until finished, then
/// the candidate list per queued vector, or `None` if the scan failed.
type EdgeScanSlot = Arc<Mutex<Option<Option<Vec<Vec<crate::search::ImplicitNeighbor>>>>>>;

/// A background scan this handle is waiting on.
struct PendingEdgeJob {
    /// [`MentisDb::edge_generation`] when it started; a result from an older
    /// generation belongs to an overlay that has since been replaced.
    generation: u64,
    items: Vec<EdgeWork>,
    plans: Vec<EdgePlan>,
    /// `None` until finished; `Some(None)` when the scan failed.
    slot: EdgeScanSlot,
}

/// Publishes a failure if the scan thread ends without publishing a result
/// (a panic), so the handle never waits on it forever.
struct EdgeJobGuard {
    slot: EdgeScanSlot,
}

impl Drop for EdgeJobGuard {
    fn drop(&mut self) {
        let mut slot = self.slot.lock().unwrap_or_else(|error| error.into_inner());
        if slot.is_none() {
            *slot = Some(None);
        }
    }
}

#[derive(Default)]
struct PendingDerivedWrite {
    sidecar_wals: Vec<(PathBuf, crate::search::VectorSidecarWalRecord)>,
    /// Snapshot paths whose WAL has grown past
    /// [`crate::search::wal_compact_threshold`]. The flush hands each to its own
    /// thread once the WAL records queued before it are on disk; nothing about
    /// the sidecar itself is copied, so queueing one is `O(1)`.
    sidecar_compactions: Vec<PathBuf>,
    overlay: Option<(PathBuf, crate::search::ImplicitEdgeOverlay)>,
}

/// How a chain handle obtains embeddings when it is opened by a service.
///
/// Selected process-wide with the `MENTISDB_EMBEDDINGS` environment variable
/// (see [`EmbeddingsMode::from_env`]) and applied by
/// [`MentisDb::apply_persisted_managed_vector_sidecars`]. The default,
/// [`EmbeddingsMode::Auto`], keeps the historical behaviour: use the
/// `fastembed` model when it is compiled in and fall back to the built-in
/// local text embeddings otherwise.
///
/// # Examples
///
/// ```rust
/// use mentisdb::EmbeddingsMode;
///
/// assert_eq!("off".parse::<EmbeddingsMode>().unwrap(), EmbeddingsMode::Off);
/// assert_eq!(EmbeddingsMode::LocalText.to_string(), "local-text");
/// assert!("bogus".parse::<EmbeddingsMode>().is_err());
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum EmbeddingsMode {
    /// Historical behaviour: `fastembed` when available, local text otherwise.
    #[default]
    Auto,
    /// No managed vector sidecars at all; retrieval stays lexical.
    Off,
    /// Only the deterministic built-in local text embeddings. Never loads an
    /// ONNX model.
    LocalText,
    /// Prefer the `fastembed` model (same as [`EmbeddingsMode::Auto`] when the
    /// `local-embeddings` feature is compiled in).
    FastEmbed,
}

impl EmbeddingsMode {
    /// Name of the environment variable read by [`EmbeddingsMode::from_env`].
    pub const ENV_VAR: &'static str = "MENTISDB_EMBEDDINGS";

    /// Read `MENTISDB_EMBEDDINGS` (`off`, `local-text` or `fastembed`).
    ///
    /// An unset or empty variable yields [`EmbeddingsMode::Auto`]. An
    /// unrecognised value is logged and also yields `Auto`, so a typo never
    /// disables search silently.
    pub fn from_env() -> Self {
        match std::env::var(Self::ENV_VAR) {
            Ok(value) if !value.trim().is_empty() => value.parse().unwrap_or_else(|error| {
                eprintln!("[mentisdb] {error}; using default embeddings mode");
                Self::Auto
            }),
            _ => Self::Auto,
        }
    }
}

impl std::fmt::Display for EmbeddingsMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Auto => "auto",
            Self::Off => "off",
            Self::LocalText => "local-text",
            Self::FastEmbed => "fastembed",
        })
    }
}

/// Error returned when parsing an [`EmbeddingsMode`] from text fails.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseEmbeddingsModeError(String);

impl std::fmt::Display for ParseEmbeddingsModeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "unknown MENTISDB_EMBEDDINGS value '{}' (expected off, local-text or fastembed)",
            self.0
        )
    }
}

impl std::error::Error for ParseEmbeddingsModeError {}

impl std::str::FromStr for EmbeddingsMode {
    type Err = ParseEmbeddingsModeError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "off" => Ok(Self::Off),
            "local-text" | "local_text" | "localtext" => Ok(Self::LocalText),
            "fastembed" | "fast-embed" => Ok(Self::FastEmbed),
            other => Err(ParseEmbeddingsModeError(other.to_owned())),
        }
    }
}

/// Number of thoughts embedded per call by the background sidecar rebuild, so
/// peak memory stays bounded regardless of chain size.
const SIDECAR_REBUILD_BATCH: usize = 32;

/// Chains with at most this many thoughts are embedded inline on open (one
/// bounded batch) instead of through the background worker.
const SIDECAR_INLINE_REBUILD_MAX_THOUGHTS: usize = 32;

/// Maximum number of thoughts appended while a background rebuild ran that
/// are embedded synchronously when the finished sidecar is adopted.
const SIDECAR_ADOPT_CATCHUP_LIMIT: usize = 256;

type SidecarRebuildJob = Box<dyn FnOnce() + Send + 'static>;

/// Queue feeding the single process-wide sidecar rebuild worker, or `None` if
/// the worker thread could not be spawned.
fn sidecar_rebuild_queue() -> Option<&'static mpsc::Sender<SidecarRebuildJob>> {
    static QUEUE: std::sync::OnceLock<Option<mpsc::Sender<SidecarRebuildJob>>> =
        std::sync::OnceLock::new();
    QUEUE
        .get_or_init(|| {
            // Intentionally unbounded: the queue is bounded in practice by the
            // per-sidecar single-flight guard (`SidecarRebuildGuard`). At most
            // one job per (chain, embedding space) is ever queued or running,
            // so depth is capped by the number of distinct sidecar paths, and a
            // bounded channel would block the open path behind a long rebuild.
            let (tx, rx) = mpsc::channel::<SidecarRebuildJob>();
            thread::Builder::new()
                .name("mentisdb-sidecar-rebuild".to_string())
                .spawn(move || {
                    // Concurrency 1: jobs run strictly one after another. A
                    // panicking job must not kill the worker.
                    while let Ok(job) = rx.recv() {
                        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
                    }
                })
                .ok()
                .map(|_| tx)
        })
        .as_ref()
}

/// Sidecar paths that currently have a rebuild queued or running.
static SIDECAR_REBUILDS_IN_FLIGHT: Mutex<Option<HashSet<PathBuf>>> = Mutex::new(None);

/// Single-flight token for one sidecar path; released on drop, including when
/// the job panics or is never run.
struct SidecarRebuildGuard(PathBuf);

impl SidecarRebuildGuard {
    fn try_acquire(path: &Path) -> Option<Self> {
        let mut in_flight = SIDECAR_REBUILDS_IN_FLIGHT
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        in_flight
            .get_or_insert_with(HashSet::new)
            .insert(path.to_path_buf())
            .then(|| Self(path.to_path_buf()))
    }
}

impl Drop for SidecarRebuildGuard {
    fn drop(&mut self) {
        let mut in_flight = SIDECAR_REBUILDS_IN_FLIGHT
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if let Some(set) = in_flight.as_mut() {
            set.remove(&self.0);
        }
    }
}

/// Result of one background sidecar rebuild: the provider that built it and
/// the persisted sidecar.
type SidecarRebuildOutcome = io::Result<(
    Arc<dyn ManagedEmbeddingProvider>,
    crate::search::VectorSidecar,
)>;

/// A rebuild this handle is waiting on.
struct PendingSidecarRebuild {
    metadata: crate::search::EmbeddingMetadata,
    slot: Arc<Mutex<Option<SidecarRebuildOutcome>>>,
    /// The sidecar in the slot was already adopted once and extended with
    /// some of the thoughts appended during the rebuild; its WAL has been
    /// started, so a later adoption continues it instead of restarting it.
    resumed: bool,
}

/// A gap repair this handle is waiting on.
struct PendingGapRepair {
    metadata: crate::search::EmbeddingMetadata,
    slot: Arc<Mutex<Option<Vec<EmbedOutcome>>>>,
}

/// One thought to embed again, captured under the lock so the worker needs no
/// chain state.
struct GapRow {
    id: Uuid,
    index: u64,
    hash: String,
    prev_hash: String,
    text: String,
}

/// Background work: embed a few thoughts again and report one
/// [`EmbedOutcome`] per thought, in the order given.
///
/// The slot is always filled. If the job is dropped without running (the
/// worker is gone) or panics, `Drop` reports every thought as failed so the
/// sidecar entry retries them instead of waiting forever.
struct GapRepairJob {
    metadata: crate::search::EmbeddingMetadata,
    provider: Arc<dyn ManagedEmbeddingProvider>,
    rows: Vec<GapRow>,
    slot: Arc<Mutex<Option<Vec<EmbedOutcome>>>>,
}

impl GapRepairJob {
    /// Embed every row in one provider call and publish the outcomes.
    fn run(self) {
        let inputs: Vec<crate::search::EmbeddingInput> = self
            .rows
            .iter()
            .map(|row| crate::search::EmbeddingInput::new(row.id.to_string(), row.text.clone()))
            .collect();
        let outcomes = match self.provider.embed_documents(&inputs) {
            Ok(documents) if documents.len() == self.rows.len() => self
                .rows
                .iter()
                .zip(documents)
                .map(|(row, document)| self.outcome(row, Ok(document.vector)))
                .collect(),
            Ok(documents) => self.failures(&format!(
                "managed embedding provider returned {} vectors for {} thoughts",
                documents.len(),
                self.rows.len()
            )),
            Err(error) => self.failures(&error.to_string()),
        };
        self.publish(outcomes);
    }

    fn outcome(&self, row: &GapRow, vector: io::Result<Vec<f32>>) -> EmbedOutcome {
        EmbedOutcome {
            metadata: self.metadata.clone(),
            id: row.id,
            index: row.index,
            hash: row.hash.clone(),
            prev_hash: row.prev_hash.clone(),
            vector,
            guard: TicketGuard::detached(),
        }
    }

    fn failures(&self, message: &str) -> Vec<EmbedOutcome> {
        self.rows
            .iter()
            .map(|row| self.outcome(row, Err(io::Error::other(message.to_owned()))))
            .collect()
    }

    fn publish(&self, outcomes: Vec<EmbedOutcome>) {
        *self.slot.lock().unwrap_or_else(|error| error.into_inner()) = Some(outcomes);
    }
}

impl Drop for GapRepairJob {
    fn drop(&mut self) {
        let unpublished = self
            .slot
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .is_none();
        if unpublished {
            self.publish(self.failures("gap repair did not run to completion"));
        }
    }
}

/// One thought's worth of input captured for a background rebuild.
struct SidecarRebuildRow {
    input: crate::search::EmbeddingInput,
    thought_id: Uuid,
    thought_index: u64,
    thought_hash: String,
}

/// Embed `rows` in bounded batches and persist the resulting sidecar.
fn build_sidecar_in_background<F>(
    make_provider: F,
    metadata: &crate::search::EmbeddingMetadata,
    chain_key: String,
    path: &Path,
    rows: Vec<SidecarRebuildRow>,
    head_hash: Option<String>,
    io_lock: &std::sync::Mutex<()>,
) -> SidecarRebuildOutcome
where
    F: FnOnce() -> io::Result<Arc<dyn ManagedEmbeddingProvider>>,
{
    let provider = make_provider()?;
    if provider.metadata() != metadata {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "background sidecar rebuild provider does not match the requested embedding space",
        ));
    }
    let mut entries = Vec::with_capacity(rows.len());
    // Rows go straight into packed chunks as they are embedded, so the corpus
    // is never held twice (once loose, once packed).
    let mut store = crate::search::flat_store::VectorStore::new(metadata.dimension);
    for chunk in rows.chunks(SIDECAR_REBUILD_BATCH) {
        let batch: Vec<crate::search::EmbeddingInput> =
            chunk.iter().map(|row| row.input.clone()).collect();
        let documents = provider.embed_documents(&batch)?;
        entries.extend(chunk.iter().zip(documents).map(|(row, document)| {
            crate::search::VectorSidecarEntry::new(
                row.thought_id,
                row.thought_index,
                row.thought_hash.clone(),
                store.push(&document.vector),
            )
        }));
    }
    let sidecar = crate::search::VectorSidecar::build(
        chain_key,
        metadata.clone(),
        rows.len(),
        head_hash,
        Utc::now(),
        entries,
    )?;
    sidecar.save_to_path_locked(path, io_lock)?;
    Ok((provider, sidecar))
}

struct PendingVectorBackendBuild {
    handle: std::thread::JoinHandle<Option<crate::search::VectorBackend>>,
}

impl PendingVectorBackendBuild {
    /// True when the background thread has finished building the graph.
    fn is_finished(&self) -> bool {
        self.handle.is_finished()
    }

    /// Take the finished backend, if any.
    fn join(self) -> Option<crate::search::VectorBackend> {
        self.handle.join().ok().flatten()
    }
}

struct RegisteredEmbeddingProvider<P> {
    provider: P,
}

impl<P> ManagedEmbeddingProvider for RegisteredEmbeddingProvider<P>
where
    P: crate::search::EmbeddingProvider + Send + Sync + 'static,
{
    fn metadata(&self) -> &crate::search::EmbeddingMetadata {
        self.provider.metadata()
    }

    fn embed_documents(
        &self,
        inputs: &[crate::search::EmbeddingInput],
    ) -> io::Result<Vec<crate::search::VectorDocument>> {
        crate::search::embed_batch_to_documents(&self.provider, inputs)
            .map_err(|error| io::Error::other(format!("Failed to build embeddings: {error}")))
    }
}

const MANAGED_VECTOR_SIDECAR_CONFIG_VERSION: u32 = 1;

/// Number of appends between implicit-edge overlay file rewrites.
const OVERLAY_PERSIST_INTERVAL: usize = 32;

const AUTO_EDGE_DEFAULT_THRESHOLD: f32 = 0.85;
const AUTO_EDGE_DEFAULT_K: usize = 5;
const AUTO_EDGE_MAX_CHAIN_FOR_FULL_BUILD: usize = 50_000;

/// Built-in provider kinds that MentisDB can manage persistently per chain.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[serde(rename_all = "kebab-case")]
pub enum ManagedVectorProviderKind {
    /// Deterministic in-process hashed text embeddings used by `mentisdb`.
    LocalTextV1,
    /// Real semantic embeddings via the `fastembed` AllMiniLML6V2 ONNX model.
    ///
    /// Only available when compiled with the `local-embeddings` feature.
    /// If a persisted config references this variant but the feature is absent,
    /// the variant deserializes successfully (serde knows the string) and the
    /// caller skips it with a log warning rather than panicking.
    #[cfg(feature = "local-embeddings")]
    FastEmbedMiniLM,
}

impl<'de> Deserialize<'de> for ManagedVectorProviderKind {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        match s.as_str() {
            "local-text-v1" => Ok(Self::LocalTextV1),
            #[cfg(feature = "local-embeddings")]
            "fastembed-minilm" | "fast-embed-mini-l-m" => Ok(Self::FastEmbedMiniLM),
            #[cfg(not(feature = "local-embeddings"))]
            "fastembed-minilm" | "fast-embed-mini-l-m" => {
                eprintln!(
                    "warning: sidecar config references fastembed-minilm but \
                     local-embeddings feature is not compiled; falling back to local-text-v1"
                );
                Ok(Self::LocalTextV1)
            }
            other => {
                eprintln!(
                    "warning: unknown managed vector provider kind '{other}', \
                     falling back to local-text-v1"
                );
                Ok(Self::LocalTextV1)
            }
        }
    }
}

impl ManagedVectorProviderKind {
    fn key(self) -> &'static str {
        match self {
            Self::LocalTextV1 => "local-text-v1",
            #[cfg(feature = "local-embeddings")]
            Self::FastEmbedMiniLM => "fastembed-minilm",
        }
    }

    fn metadata(self) -> crate::search::EmbeddingMetadata {
        match self {
            Self::LocalTextV1 => {
                <crate::search::LocalTextEmbeddingProvider as crate::search::EmbeddingProvider>::metadata(
                    &crate::search::LocalTextEmbeddingProvider::new(),
                )
                .clone()
            }
            #[cfg(feature = "local-embeddings")]
            Self::FastEmbedMiniLM => crate::search::EmbeddingMetadata::new(
                crate::search::FASTEMBED_MINILM_MODEL_ID,
                crate::search::FASTEMBED_MINILM_DIMENSION,
                crate::search::FASTEMBED_MINILM_VERSION,
            ),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct ManagedVectorSidecarConfig {
    pub provider_kind: ManagedVectorProviderKind,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct ManagedVectorSidecarConfigFile {
    version: u32,
    providers: Vec<ManagedVectorSidecarConfig>,
}

impl Default for ManagedVectorSidecarConfigFile {
    fn default() -> Self {
        Self {
            version: MANAGED_VECTOR_SIDECAR_CONFIG_VERSION,
            providers: vec![ManagedVectorSidecarConfig {
                provider_kind: ManagedVectorProviderKind::LocalTextV1,
                enabled: true,
            }],
        }
    }
}

/// Runtime status for one persistently managed vector sidecar.
#[derive(Debug, Clone, Serialize)]
pub struct ManagedVectorSidecarStatus {
    /// Stable provider kind identifier.
    pub provider_kind: ManagedVectorProviderKind,
    /// Stable lowercase provider key used by dashboard and REST-style routes.
    pub provider_key: String,
    /// Whether append-time auto-sync is enabled for this provider on the chain.
    pub enabled: bool,
    /// Whether this open handle is currently managing the provider in memory.
    pub managed_in_memory: bool,
    /// Embedding-space metadata for the sidecar.
    pub metadata: crate::search::EmbeddingMetadata,
    /// Deterministic on-disk path of the sidecar file.
    pub sidecar_path: String,
    /// Whether the sidecar file exists on disk.
    pub sidecar_exists: bool,
    /// Freshness state of the sidecar relative to the current chain, if it
    /// could be loaded successfully.
    pub freshness: Option<crate::search::VectorSidecarFreshness>,
    /// Sidecar load error when the file exists but failed validation or parsing.
    pub load_error: Option<String>,
    /// Current thought count in the live chain.
    pub thought_count: usize,
    /// Number of thought vectors currently indexed in the sidecar, when loaded.
    pub indexed_thought_count: Option<usize>,
    /// Timestamp when the current sidecar file was generated, when loaded.
    pub generated_at: Option<DateTime<Utc>>,
    /// Active vector backend kind, if the sidecar is loaded in memory.
    pub backend_kind: Option<crate::search::VectorBackendKind>,
    /// Whether an HNSW graph is currently being built in the background.
    pub backend_building: bool,
}

/// Legacy `ThoughtRelation` used when reading schema-v0 binary chains.
///
/// Schema-v0 binary chains serialise relations as two-field records:
/// `(kind, target_id)`.  The modern [`ThoughtRelation`] adds `chain_key`,
/// `valid_at`, and `invalid_at`; reading old binary data with the modern
/// struct would misalign the sequential decoder.  Migration code converts
/// these into canonical [`ThoughtRelation`] values with all new fields as
/// `None`.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct LegacyThoughtRelation {
    kind: ThoughtRelationKind,
    target_id: Uuid,
}

impl From<LegacyThoughtRelation> for ThoughtRelation {
    fn from(l: LegacyThoughtRelation) -> Self {
        ThoughtRelation {
            kind: l.kind,
            target_id: l.target_id,
            chain_key: None,
            valid_at: None,
            invalid_at: None,
        }
    }
}

/// Legacy `ThoughtRelation` used when reading schema-v2 binary chains.
///
/// Schema-v2 binary chains serialise relations as three-field records:
/// `(kind, target_id, chain_key)`.  The modern [`ThoughtRelation`] adds
/// `valid_at` and `invalid_at`; reading schema-v2 binary data with the
/// five-field struct would misalign the sequential decoder.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct LegacyThoughtRelationV2 {
    kind: ThoughtRelationKind,
    target_id: Uuid,
    #[serde(default)]
    chain_key: Option<String>,
}

impl From<LegacyThoughtRelationV2> for ThoughtRelation {
    fn from(l: LegacyThoughtRelationV2) -> Self {
        ThoughtRelation {
            kind: l.kind,
            target_id: l.target_id,
            chain_key: l.chain_key,
            valid_at: None,
            invalid_at: None,
        }
    }
}

fn merge_relation_kinds(
    existing: &mut Vec<ThoughtRelationKind>,
    additional: &[ThoughtRelationKind],
) {
    for kind in additional {
        if !existing.contains(kind) {
            existing.push(*kind);
        }
    }
}

/// Mirrors the `Thought` binary layout written by the 0.5.1 (schema-V1) daemon.
///
/// Field order MUST match the struct that was `#[derive(Serialize)]`d at write
/// time, because bincode encodes structs as positional sequences with no field
/// names.  Differences from the current [`Thought`]:
///
/// - Uses [`LegacyThoughtRelation`] (2-field) instead of the modern 3-field
///   [`ThoughtRelation`] so that the binary decoder stays aligned.
/// - `signing_key_id` and `thought_signature` are present but always `None` in
///   practice for V1 chains; they are preserved so the positional layout stays
///   correct during binary deserialization.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct LegacyThoughtV0 {
    schema_version: u32,
    id: Uuid,
    index: u64,
    timestamp: DateTime<Utc>,
    session_id: Option<Uuid>,
    agent_id: String,
    #[serde(default)]
    signing_key_id: Option<String>,
    #[serde(default)]
    thought_signature: Option<Vec<u8>>,
    thought_type: ThoughtType,
    role: ThoughtRole,
    content: String,
    confidence: Option<f32>,
    importance: f32,
    tags: Vec<String>,
    concepts: Vec<String>,
    refs: Vec<u64>,
    relations: Vec<LegacyThoughtRelation>,
    prev_hash: String,
    hash: String,
}

/// Mirrors the `Thought` binary layout written by schema-V2 daemons.
///
/// Field order MUST match the struct that was `#[derive(Serialize)]`d at write
/// time, because bincode encodes structs as positional sequences with no field
/// names.  Differences from the current [`Thought`]:
///
/// - Uses [`LegacyThoughtRelationV2`] (3-field: kind, target_id, chain_key)
///   instead of the modern 5-field [`ThoughtRelation`] so that the binary
///   decoder stays aligned when reading schema-v2 chains.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct LegacyThoughtV1 {
    schema_version: u32,
    id: Uuid,
    index: u64,
    timestamp: DateTime<Utc>,
    session_id: Option<Uuid>,
    agent_id: String,
    #[serde(default)]
    signing_key_id: Option<String>,
    #[serde(default)]
    thought_signature: Option<Vec<u8>>,
    thought_type: ThoughtType,
    role: ThoughtRole,
    content: String,
    confidence: Option<f32>,
    importance: f32,
    tags: Vec<String>,
    concepts: Vec<String>,
    refs: Vec<u64>,
    relations: Vec<LegacyThoughtRelationV2>,
    prev_hash: String,
    hash: String,
}

/// Mirrors the `Thought` binary layout written by schema-V3 daemons.
///
/// Field order MUST match the struct that was `#[derive(Serialize)]`d at write
/// time, because bincode encodes structs as positional sequences with no field
/// names. This is the V3 layout without `entity_type`.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct LegacyThoughtV2 {
    schema_version: u32,
    id: Uuid,
    index: u64,
    timestamp: DateTime<Utc>,
    session_id: Option<Uuid>,
    agent_id: String,
    #[serde(default)]
    signing_key_id: Option<String>,
    #[serde(default)]
    thought_signature: Option<Vec<u8>>,
    thought_type: ThoughtType,
    role: ThoughtRole,
    content: String,
    confidence: Option<f32>,
    importance: f32,
    tags: Vec<String>,
    concepts: Vec<String>,
    refs: Vec<u64>,
    relations: Vec<ThoughtRelation>,
    prev_hash: String,
    hash: String,
}

/// Mirrors the schema-3 layout written between the base layout and the current
/// one: `entity_type` exists but `source_episode` does not yet.
///
/// Found in real chains (the records appended after the March/April 2026
/// schema-4 era). Decoding such a record as the base layout reads the
/// `entity_type` byte as an empty `prev_hash` and shifts every following field,
/// so it needs its own mirror.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct LegacyThoughtV3b {
    schema_version: u32,
    id: Uuid,
    index: u64,
    timestamp: DateTime<Utc>,
    session_id: Option<Uuid>,
    agent_id: String,
    #[serde(default)]
    signing_key_id: Option<String>,
    #[serde(default)]
    thought_signature: Option<Vec<u8>>,
    thought_type: ThoughtType,
    role: ThoughtRole,
    content: String,
    confidence: Option<f32>,
    importance: f32,
    tags: Vec<String>,
    concepts: Vec<String>,
    refs: Vec<u64>,
    relations: Vec<ThoughtRelation>,
    entity_type: Option<String>,
    prev_hash: String,
    hash: String,
}

/// Append-only, hash-chained semantic memory store.
/// The main handle to a MentisDB memory chain.
///
/// This is the primary type you interact with when embedding MentisDB directly
/// into an agentic harness or custom runtime.
///
/// `MentisDb` owns:
/// - The full in-memory chain of thoughts
/// - All indexes (lexical, vector sidecars, implicit graph edges, invalidated set)
/// - The pluggable [`StorageAdapter`]
/// - Agent and entity type registries
/// - Optional webhook manager (when the `server` feature is enabled)
///
/// It is `Send + Sync`, so you can share `&MentisDb` across threads for reads.
/// Writes require `&mut self`.
///
/// # Typical Lifecycle in a Custom Harness
///
/// 1. Open once at harness startup using [`MentisDb::open_with_key`] or
///    [`MentisDb::open_with_storage`].
/// 2. Keep the handle alive for the lifetime of the process (or agent session).
/// 3. Append thoughts as your agents make decisions, observations, etc.
/// 4. Use [`query_ranked`](Self::query_ranked) (and friends) for retrieval.
/// 5. Call `flush()` before shutdown if you are not using `auto_flush`.
///
/// See the [crate-level documentation](crate) for a full integration guide.
pub struct MentisDb {
    thoughts: Vec<Thought>,
    id_to_index: HashMap<Uuid, usize>,
    hash_to_index: HashMap<String, usize>,
    agent_registry: AgentRegistry,
    entity_type_registry: EntityTypeRegistry,
    query_indexes: QueryIndexes,
    lexical_index: crate::search::lexical::LexicalIndex,
    /// Per-agent hash of the registry text baked into `lexical_index`, so an
    /// edit to an agent record triggers a rebuild instead of leaving earlier
    /// thoughts indexed under the old text.
    lexical_registry_hashes: HashMap<String, u64>,
    storage: Box<dyn StorageAdapter>,
    auto_flush: bool,
    persistence: Option<ChainPersistenceMetadata>,
    /// The chain was deleted or merged away while this handle was still held.
    removed: bool,
    managed_vector_sidecars: HashMap<crate::search::EmbeddingMetadata, ManagedSidecarEntry>,
    pending_agent_registry_sync: bool,
    pending_agent_registry_updates: usize,
    pending_entity_type_registry_sync: bool,
    pending_entity_type_registry_updates: usize,
    pending_chain_registration_sync: bool,
    pending_chain_registration_updates: usize,
    /// Set of thought IDs that have been superseded, corrected, or invalidated
    /// by a later thought in the chain. Built at chain open and updated on
    /// append from `Supersedes`, `Corrects`, and `Invalidates` relations.
    /// Default retrieval excludes these IDs in O(1); pass
    /// [`ThoughtQuery::with_include_invalidated`] to keep them.
    invalidated_thought_ids: HashSet<Uuid>,
    /// Per-target invalidating relations, so [`MentisDb::is_invalidated_as_of`]
    /// inspects only the edges aimed at one thought instead of scanning the
    /// whole chain. Built at open and updated on append.
    invalidating_edges: HashMap<Uuid, Vec<InvalidatingEdge>>,
    /// Reverse index of strong and weak successor links, see [`crate::lineage`].
    lineage: lineage::LineageIndex,
    /// Access policy derived from the chain's governance records.
    access_policy: access::AccessPolicy,
    /// Outcome of the signature verification run when the chain was opened.
    verification: VerificationReport,
    /// Optional deduplication threshold for automatic `Supersedes` relations.
    ///
    /// When set, each new thought's content is compared against recent thoughts
    /// in the chain using Jaccard similarity on normalized lexical tokens.
    /// If similarity exceeds this threshold, a `Supersedes` relation is
    /// automatically added pointing to the most similar prior thought.
    /// A value of `None` disables dedup (the default).
    dedup_threshold: Option<f32>,
    /// Maximum number of recent thoughts to scan during dedup checking.
    /// Limits the cost of the similarity comparison on large chains.
    dedup_scan_window: usize,
    /// Normalized token sets of the recent thoughts, so dedup tokenizes each
    /// thought once instead of re-tokenizing the whole window per append.
    dedup_tokens: DedupTokenWindow,
    /// In-memory overlay of vector-inferred semantic edges.
    implicit_edge_overlay: Option<crate::search::ImplicitEdgeOverlay>,
    /// Applied vectors waiting for their implicit edges, oldest first. Edges
    /// are applied strictly in this order so the overlay matches the one an
    /// inline scan per append would build.
    edge_queue: std::collections::VecDeque<EdgeRun>,
    /// The background scan computing the front of `edge_queue`, if any.
    edge_job: Option<PendingEdgeJob>,
    /// Bumped whenever the overlay is replaced, so a scan started against the
    /// old one is recognised and dropped.
    edge_generation: u64,
    /// See [`MentisDb::with_inline_edge_scan_limit`].
    edge_inline_limit: usize,
    /// Test hook: runs on the scan thread after the snapshot is taken.
    edge_scan_hook: Option<Arc<dyn Fn() + Send + Sync>>,
    /// Cached explicit-relation adjacency, keyed by `thoughts.len()`.
    /// Rebuilt on first graph-enabled query after the chain grows.
    adjacency_index: std::sync::Mutex<Option<(usize, Arc<crate::search::ThoughtAdjacencyIndex>)>>,
    /// Derived-artifact writes queued during append (sidecar WAL, overlay).
    pending_derived: std::sync::Mutex<PendingDerivedWrite>,
    /// Serializes [`Self::flush_pending_derived`] callers, and is the I/O lock
    /// background sidecar compactions take around their short file steps so
    /// they never observe a half-written WAL record.
    derived_flush_lock: Arc<std::sync::Mutex<()>>,
    /// Sidecar rebuilds handed to the process-wide background worker whose
    /// results this handle has not adopted yet.
    pending_sidecar_rebuilds: Vec<PendingSidecarRebuild>,
    /// Gap repairs (a few thoughts embedded again) handed to the same worker
    /// whose results this handle has not committed yet.
    pending_gap_repairs: Vec<PendingGapRepair>,
    /// Appends applied to the in-memory implicit-edge overlay since it was
    /// last written to disk.
    overlay_unsaved_appends: std::sync::atomic::AtomicUsize,
    /// When true, [`Self::append_thought`] skips [`Self::flush_pending_derived`].
    defer_derived_flush: bool,
    /// When true, the next append queues [`EmbedTicket`]s instead of embedding
    /// under the caller's lock.
    defer_embedding: bool,
    /// Tickets issued by deferred appends and not yet taken.
    embed_tickets: Vec<EmbedTicket>,
    /// Cosine similarity threshold for auto-inferred edges.
    auto_edge_threshold: f32,
    /// Max neighbors per thought for auto-inferred edges.
    auto_edge_k: usize,
    #[cfg(feature = "server")]
    webhook_manager: Option<crate::webhooks::WebhookManager>,
}

impl MentisDb {
    /// Open or create a chain.
    ///
    /// **Preferred for new custom integrations:** Use [`MentisDb::open_with_key`] instead.
    ///
    /// This method exists primarily for compatibility with older `cloudllm`-based
    /// code. The `agent_name`, `expertise`, and `personality` parameters are
    /// currently ignored — the durable chain identity is derived solely from
    /// `agent_id` (passed as the chain key).
    ///
    /// For building a custom integration into an agentic harness, prefer the
    /// more explicit [`open_with_key`](Self::open_with_key) or
    /// [`open_with_storage`](Self::open_with_storage) methods.
    pub fn open(
        chain_dir: &PathBuf,
        agent_id: &str,
        _agent_name: &str,
        _expertise: Option<&str>,
        _personality: Option<&str>,
    ) -> io::Result<Self> {
        Self::open_with_key(chain_dir, agent_id)
    }

    /// Open or create a chain using a caller-provided storage adapter.
    ///
    /// # Example
    ///
    /// ```rust,no_run
    /// use std::path::PathBuf;
    /// use mentisdb::{BinaryStorageAdapter, MentisDb};
    ///
    /// # fn main() -> std::io::Result<()> {
    /// let adapter = BinaryStorageAdapter::for_chain_key(PathBuf::from("/tmp/tc_custom"), "project-memory");
    /// let chain = MentisDb::open_with_storage(Box::new(adapter))?;
    /// assert!(chain.thoughts().is_empty());
    /// # Ok(())
    /// # }
    /// ```
    pub fn open_with_storage(storage: Box<dyn StorageAdapter>) -> io::Result<Self> {
        let thoughts = storage.load_thoughts()?;
        let persistence = derive_persistence_metadata(storage.as_ref());
        let mut agent_registry = if let Some(metadata) = &persistence {
            load_agent_registry(
                &metadata.chain_dir,
                &metadata.chain_key,
                metadata.storage_kind,
            )?
        } else {
            AgentRegistry::default()
        };

        let mut entity_type_registry = if let Some(metadata) = &persistence {
            load_entity_type_registry(
                &metadata.chain_dir,
                &metadata.chain_key,
                metadata.storage_kind,
            )?
        } else {
            EntityTypeRegistry::default()
        };

        let mut id_to_index = HashMap::new();
        let mut hash_to_index = HashMap::new();

        // Reset thought_count on all loaded records before re-observing.
        // The persisted registry already has the correct counts from the
        // last session; calling observe() would double them. By resetting
        // to 0, the observation loop rebuilds the correct count from
        // scratch while preserving display_name, aliases, public_keys, etc.
        for record in agent_registry.agents.values_mut() {
            record.thought_count = 0;
        }
        for record in entity_type_registry.entity_types.values_mut() {
            record.thought_count = 0;
        }

        for (position, thought) in thoughts.iter().enumerate() {
            if thought.index != position as u64 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "Thought index {} does not match position {}",
                        thought.index, position
                    ),
                ));
            }
            id_to_index.insert(thought.id, position);
            hash_to_index.insert(thought.hash.clone(), position);
            agent_registry.observe(
                &thought.agent_id,
                None,
                None,
                thought.index,
                thought.timestamp,
            );
            if let Some(et) = &thought.entity_type {
                entity_type_registry.observe(et, thought.index, thought.timestamp);
            }
        }

        let mut chain = Self {
            query_indexes: QueryIndexes::from_thoughts(&thoughts),
            lexical_index: crate::search::lexical::LexicalIndex::empty(),
            lexical_registry_hashes: HashMap::new(),
            thoughts,
            id_to_index,
            hash_to_index,
            agent_registry,
            entity_type_registry,
            storage,
            auto_flush: true,
            persistence,
            removed: false,
            managed_vector_sidecars: HashMap::new(),
            pending_agent_registry_sync: false,
            pending_agent_registry_updates: 0,
            pending_entity_type_registry_sync: false,
            pending_entity_type_registry_updates: 0,
            pending_chain_registration_sync: false,
            pending_chain_registration_updates: 0,
            invalidated_thought_ids: HashSet::new(),
            lineage: lineage::LineageIndex::default(),
            invalidating_edges: HashMap::new(),
            access_policy: access::AccessPolicy::default(),
            verification: VerificationReport::default(),
            dedup_threshold: None,
            dedup_scan_window: 64,
            dedup_tokens: DedupTokenWindow::default(),
            implicit_edge_overlay: None,
            edge_queue: std::collections::VecDeque::new(),
            edge_job: None,
            edge_generation: 0,
            edge_inline_limit: DEFAULT_INLINE_EDGE_SCAN_LIMIT,
            edge_scan_hook: None,
            adjacency_index: std::sync::Mutex::new(None),
            pending_derived: std::sync::Mutex::new(PendingDerivedWrite::default()),
            derived_flush_lock: Arc::new(std::sync::Mutex::new(())),
            pending_sidecar_rebuilds: Vec::new(),
            pending_gap_repairs: Vec::new(),
            overlay_unsaved_appends: std::sync::atomic::AtomicUsize::new(0),
            defer_derived_flush: false,
            defer_embedding: false,
            embed_tickets: Vec::new(),
            auto_edge_threshold: std::env::var("MENTISDB_AUTO_EDGE_THRESHOLD")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(AUTO_EDGE_DEFAULT_THRESHOLD),
            auto_edge_k: std::env::var("MENTISDB_AUTO_EDGE_K")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(AUTO_EDGE_DEFAULT_K),
            #[cfg(feature = "server")]
            webhook_manager: None,
        };

        // Build the invalidated-thoughts index: any thought that is the target
        // of a Supersedes, Corrects, or Invalidates relation is excluded from
        // default retrieval (see MentisDb::query / query_ranked).
        for thought in &chain.thoughts {
            observe_invalidating_relations(
                &mut chain.invalidated_thought_ids,
                &mut chain.invalidating_edges,
                thought,
            );
            chain
                .lineage
                .observe(thought, &chain.thoughts, &chain.id_to_index);
        }

        chain.access_policy = access::AccessPolicy::replay(chain.chain_key(), &chain.thoughts);

        if !chain.verify_integrity() {
            if chain.verify_integrity_legacy() {
                // Chain was written with the old JSON-based hash algorithm.
                // Transparently rehash to bincode and rewrite the file.
                rehash_chain_to_bincode(&mut chain.thoughts);
                // Rebuild the hash index now that hashes have changed.
                chain.hash_to_index.clear();
                for (pos, thought) in chain.thoughts.iter().enumerate() {
                    chain.hash_to_index.insert(thought.hash.clone(), pos);
                }
                if let Some(path) = chain.storage.storage_path() {
                    let kind = chain.storage.storage_kind();
                    migration::preserve_before_rewrite(path);
                    persist_thoughts_to_path(path, kind, &chain.thoughts)?;
                }
            } else {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Thought chain integrity verification failed",
                ));
            }
        } else if chain
            .thoughts
            .first()
            .is_some_and(|t| t.schema_version < MENTISDB_CURRENT_VERSION)
        {
            // Chain was migrated from an older schema (e.g., V2→V3) during
            // load but hashes are already correct. Persist the upgraded chain
            // so future opens use the native format directly.
            if let Some(path) = chain.storage.storage_path() {
                let kind = chain.storage.storage_kind();
                migration::preserve_before_rewrite(path);
                persist_thoughts_to_path(path, kind, &chain.thoughts)?;
            }
        }

        chain.verify_on_open();

        chain.lexical_index = crate::search::lexical::LexicalIndex::build_with_registry(
            &chain.thoughts,
            &chain.agent_registry,
        );
        chain.lexical_registry_hashes = chain
            .agent_registry
            .agents
            .iter()
            .map(|(id, record)| {
                (
                    id.clone(),
                    crate::search::lexical::agent_registry_text_hash(record),
                )
            })
            .collect();

        Ok(chain)
    }

    /// Open or create a chain using an explicit stable `chain_key`.
    ///
    /// This is a convenience wrapper around `open_with_key_and_storage_kind`
    /// that uses the default file-based storage adapter.
    ///
    /// Prefer this when you just want the normal durable on-disk chain.
    ///
    /// # Example
    ///
    /// ```rust,no_run
    /// use std::path::PathBuf;
    /// use mentisdb::MentisDb;
    ///
    /// # fn main() -> std::io::Result<()> {
    /// let chain = MentisDb::open_with_key(PathBuf::from("/tmp/tc_key"), "project-memory")?;
    /// assert!(chain.thoughts().is_empty());
    /// # Ok(())
    /// # }
    /// ```
    pub fn open_with_key<P: AsRef<Path>>(chain_dir: P, chain_key: &str) -> io::Result<Self> {
        Self::open_with_key_and_storage_kind(chain_dir, chain_key, StorageAdapterKind::default())
    }

    /// Open or create a chain using an explicit stable `chain_key`.
    ///
    /// This is the recommended entry point when embedding `mentisdb` directly
    /// into a custom agentic harness or integration.
    ///
    /// The `chain_key` becomes the stable identity of the memory chain (independent
    /// of any agent display name). Use the same key across restarts to resume
    /// the same durable memory.
    ///
    /// Returns an error if `default_storage_kind` is [`StorageAdapterKind::Jsonl`].
    /// JSONL is legacy-only; migrate existing chains with the CLI first.
    ///
    /// # Example — Direct embedding in a custom harness
    ///
    /// ```rust,no_run
    /// use std::path::PathBuf;
    /// use mentisdb::MentisDb;
    ///
    /// # fn main() -> std::io::Result<()> {
    /// // Typical pattern when integrating into your own agent runtime
    /// let chain = MentisDb::open_with_key(
    ///     PathBuf::from("/var/lib/my-harness/memory"),
    ///     "project-alpha-brain"
    /// )?;
    ///
    /// // Now use the chain for append + ranked search from your harness code
    /// # Ok(())
    /// # }
    /// ```
    pub fn open_with_key_and_storage_kind<P: AsRef<Path>>(
        chain_dir: P,
        chain_key: &str,
        default_storage_kind: StorageAdapterKind,
    ) -> io::Result<Self> {
        validate_chain_key(chain_key)?;
        if default_storage_kind == StorageAdapterKind::Jsonl {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                format!(
                    "JSONL chains are no longer supported for active use; \
                     please run `mentisdb migrate` first to convert chain '{chain_key}' to binary."
                ),
            ));
        }
        private_fs::create_dir_all(chain_dir.as_ref())?;
        let storage_kind =
            resolve_storage_kind_for_chain(chain_dir.as_ref(), chain_key, default_storage_kind)?;
        let chain = Self::open_with_storage(storage_kind.for_chain_key(&chain_dir, chain_key))?;
        chain.persist_chain_registration()?;
        Ok(chain)
    }

    /// Create a new branch chain that diverges from a thought on a source chain.
    ///
    /// The new chain receives a single genesis thought of type
    /// [`ThoughtType::StateSnapshot`] with a [`ThoughtRelationKind::BranchesFrom`]
    /// relation pointing back to the branch-point thought on the source chain.
    /// The source chain is not modified.
    ///
    /// # Errors
    ///
    /// Returns an error if:
    /// - `branch_thought_id` does not exist in the source chain
    /// - `branch_chain_key` is empty
    /// - `branch_chain_key` already names a non-empty chain
    ///   ([`io::ErrorKind::AlreadyExists`])
    /// - the new chain cannot be created or written to
    ///
    /// # Example
    ///
    /// ```rust,no_run
    /// use std::path::PathBuf;
    /// use mentisdb::MentisDb;
    /// use uuid::Uuid;
    ///
    /// # fn main() -> std::io::Result<()> {
    /// let dir = PathBuf::from("/tmp/tc_branch");
    /// let mut source = MentisDb::open_with_key(&dir, "main-chain")?;
    /// let thought = source.append("agent1", mentisdb::ThoughtType::Decision, "Go with plan A.")?;
    ///
    /// let branch = MentisDb::branch_from(&dir, "main-chain", thought.id, "experiment-1")?;
    /// assert_eq!(branch.thoughts().len(), 1);
    /// # Ok(())
    /// # }
    /// ```
    pub fn branch_from(
        chain_dir: &Path,
        source_chain_key: &str,
        branch_thought_id: Uuid,
        branch_chain_key: &str,
    ) -> io::Result<Self> {
        let source = Self::open_with_key(chain_dir, source_chain_key)?;
        source.branch_into(branch_thought_id, branch_chain_key)
    }

    /// Create a branch chain from this already-open chain.
    ///
    /// Same semantics as [`MentisDb::branch_from`] but reuses the open handle
    /// instead of opening the source chain's files a second time, which
    /// services that cache chains need so two handles never share one file.
    ///
    /// # Errors
    ///
    /// Fails with `NotFound` when the thought is absent, `InvalidInput` for an
    /// empty branch key, `AlreadyExists` when the branch chain already holds
    /// thoughts, and any I/O error from opening or appending to the branch.
    pub fn branch_into(&self, branch_thought_id: Uuid, branch_chain_key: &str) -> io::Result<Self> {
        let source = self;
        let source_chain_key = source.chain_key().to_owned();
        let chain_dir = source.chain_dir().to_path_buf();
        let (source_chain_key, chain_dir) = (source_chain_key.as_str(), chain_dir.as_path());
        if source.get_thought_by_id(branch_thought_id).is_none() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("Thought {branch_thought_id} not found in chain '{source_chain_key}'"),
            ));
        }
        validate_chain_key(branch_chain_key)?;
        let mut branch = Self::open_with_key(chain_dir, branch_chain_key)?;
        if !branch.thoughts.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!(
                    "branch chain '{branch_chain_key}' already contains {} thought(s); \
                     choose an unused chain key",
                    branch.thoughts.len()
                ),
            ));
        }
        let input = ThoughtInput::new(
            ThoughtType::StateSnapshot,
            format!(
                "Branch from chain '{}' at thought {}",
                source_chain_key, branch_thought_id
            ),
        )
        .with_importance(0.5)
        .with_relations(vec![ThoughtRelation {
            kind: ThoughtRelationKind::BranchesFrom,
            target_id: branch_thought_id,
            chain_key: Some(source_chain_key.to_string()),
            valid_at: None,
            invalid_at: None,
        }]);
        branch.append_thought("mentisdb", input)?;
        Ok(branch)
    }

    /// Return the chain key for this chain, or an empty string if persistence metadata is absent.
    pub fn chain_key(&self) -> &str {
        self.persistence
            .as_ref()
            .map(|p| p.chain_key.as_str())
            .unwrap_or("")
    }

    /// Return the chain directory for this chain, or an empty path if persistence metadata is absent.
    pub fn chain_dir(&self) -> &Path {
        self.persistence
            .as_ref()
            .map(|p| p.chain_dir.as_path())
            .unwrap_or(Path::new(""))
    }

    /// Return the parent chain keys discovered via `BranchesFrom` relations on the
    /// genesis thought, walking up through grandparent chains.
    ///
    /// This is used by the server layer to implement transparent cross-chain search:
    /// when searching a branch chain, the server also searches each ancestor chain
    /// and merges the results.
    pub fn ancestor_chain_keys(&self) -> Vec<String> {
        let mut ancestors = Vec::new();
        let mut current_parent = self.thoughts.first().and_then(branch_parent_key);

        while let Some(parent_key) = current_parent {
            if ancestors.contains(&parent_key) {
                break;
            }
            ancestors.push(parent_key.clone());
            // Peek only the parent's genesis record instead of fully opening
            // (loading, verifying and indexing) every ancestor chain.
            let parent_path = self.chain_dir().join(chain_storage_filename(
                &parent_key,
                StorageAdapterKind::Binary,
            ));
            current_parent = peek_first_binary_thought(&parent_path)
                .ok()
                .flatten()
                .as_ref()
                .and_then(branch_parent_key);
        }

        ancestors
    }

    /// Append a simple thought with default metadata and no references.
    ///
    /// # Example
    ///
    /// ```rust,no_run
    /// use std::path::PathBuf;
    /// use mentisdb::{MentisDb, ThoughtType};
    ///
    /// # fn main() -> std::io::Result<()> {
    /// let mut chain = MentisDb::open(&PathBuf::from("/tmp/tc_append"), "agent1", "Agent", None, None)?;
    /// let thought = chain.append("agent1", ThoughtType::Decision, "Use SQLite for local state.")?;
    ///
    /// assert_eq!(thought.index, 0);
    /// # Ok(())
    /// # }
    /// ```
    pub fn append(
        &mut self,
        agent_id: &str,
        thought_type: ThoughtType,
        content: &str,
    ) -> io::Result<&Thought> {
        self.append_thought(agent_id, ThoughtInput::new(thought_type, content))
    }

    /// Append a simple thought that references prior thought indices.
    ///
    /// # Example
    ///
    /// ```rust,no_run
    /// use std::path::PathBuf;
    /// use mentisdb::{MentisDb, ThoughtType};
    ///
    /// # fn main() -> std::io::Result<()> {
    /// let mut chain = MentisDb::open(&PathBuf::from("/tmp/tc_refs"), "agent1", "Agent", None, None)?;
    /// chain.append("agent1", ThoughtType::Finding, "Observed rising latency.")?;
    /// let summary = chain.append_with_refs("agent1", ThoughtType::Summary, "Latency issue captured.", vec![0])?;
    ///
    /// assert_eq!(summary.refs, vec![0]);
    /// # Ok(())
    /// # }
    /// ```
    pub fn append_with_refs(
        &mut self,
        agent_id: &str,
        thought_type: ThoughtType,
        content: &str,
        refs: Vec<u64>,
    ) -> io::Result<&Thought> {
        self.append_thought(
            agent_id,
            ThoughtInput::new(thought_type, content).with_refs(refs),
        )
    }

    /// Append a rich thought with semantic metadata, tags, concepts, and relations.
    ///
    /// # Example
    ///
    /// ```rust,no_run
    /// use std::path::PathBuf;
    /// use mentisdb::{MentisDb, ThoughtInput, ThoughtRole, ThoughtType};
    ///
    /// # fn main() -> std::io::Result<()> {
    /// let mut chain = MentisDb::open(&PathBuf::from("/tmp/tc_rich"), "agent1", "Agent", None, None)?;
    /// let input = ThoughtInput::new(ThoughtType::Constraint, "The system must work offline.")
    ///     .with_role(ThoughtRole::Checkpoint)
    ///     .with_importance(0.95)
    ///     .with_tags(["offline", "ops"]);
    /// chain.append_thought("agent1", input)?;
    ///
    /// assert_eq!(chain.thoughts().len(), 1);
    /// # Ok(())
    /// # }
    /// ```
    /// Append a new thought to the chain.
    ///
    /// This is the primary write method when using MentisDB from a custom integration.
    ///
    /// The method will:
    /// - Refuse content that is empty or only whitespace
    /// - Validate any `refs` (they must point to existing thoughts)
    /// - Automatically add `References` relations for any `refs`
    /// - Apply deduplication (if `dedup_threshold` was set at open time)
    /// - Generate the cryptographic hash
    /// - Persist via the `StorageAdapter`
    ///
    /// # Example
    ///
    /// ```rust,ignore
    /// let thought = chain.append_thought(
    ///     "planner",
    ///     ThoughtInput::new(ThoughtType::Decision, "Use MentisDB as source of truth")
    /// )?;
    /// ```
    ///
    /// # Access control
    ///
    /// A thought carrying a `thought_signature` must verify against an active key
    /// of `agent_id` (v1 or v2, see [`signing`]); the chain's [`access::AccessPolicy`]
    /// may additionally require signatures or an allowed key. A signed thought is
    /// committed exactly as signed (no automatic relations, `valid_at` or dedup
    /// edges). The reserved [`ThoughtType::AccessPolicy`] is refused here; use
    /// [`MentisDb::set_access_policy`].
    ///
    /// # Errors
    ///
    /// [`access::AccessError`] wrapped in `io::Error` (recover it with
    /// [`access::AccessError::from_io`]) when access control refuses the write;
    /// other `io::Error`s for empty content (`InvalidInput`), invalid references
    /// or storage failures.
    pub fn append_thought(&mut self, agent_id: &str, input: ThoughtInput) -> io::Result<&Thought> {
        ThoughtInput::check_content(&input.content)?;
        self.append_copied_thought(agent_id, input)
    }

    /// [`MentisDb::append_thought`] for a thought that is already stored on
    /// another chain, as when chains are merged.
    ///
    /// The one difference is that the content may be empty: a chain can hold
    /// such a thought, and it is copied like the rest. Use `append_thought` for
    /// everything new.
    ///
    /// # Errors
    ///
    /// Those of [`MentisDb::append_thought`], except the one for empty content.
    pub fn append_copied_thought(
        &mut self,
        agent_id: &str,
        input: ThoughtInput,
    ) -> io::Result<&Thought> {
        self.append_thought_inner(agent_id, input, false, None)
    }

    /// Append copies of `thoughts`, which all come from the chain `source`, in
    /// order, and return how many were added.
    ///
    /// Refs and relations among them lead to the copies. A relation to a
    /// thought of `source` that is not copied is dropped; one into a third
    /// chain is kept. With `keep_ids` (a merge, after which the source is gone)
    /// a copy has the id of its original, and one that is already here is not
    /// added again.
    ///
    /// # Errors
    ///
    /// Those of [`MentisDb::append_copied_thought`]. The copies made before the
    /// failed one stay.
    pub fn append_copies<'a>(
        &mut self,
        thoughts: impl IntoIterator<Item = &'a Thought>,
        source: &str,
        keep_ids: bool,
        agent_for: impl Fn(&str) -> String,
    ) -> io::Result<usize> {
        let here = self.chain_key().to_string();
        // Where each original is now: by id and by position.
        let mut ids: HashMap<Uuid, Uuid> = HashMap::new();
        let mut positions: HashMap<u64, u64> = HashMap::new();
        let mut added = 0;
        for original in thoughts {
            let agent_id = agent_for(&original.agent_id);
            let same_id = self.id_to_index.get(&original.id).copied();
            if keep_ids {
                // The same id and content: it was copied before, under whichever
                // agent the merge chose then.
                let copied = same_id
                    .map(|at| &self.thoughts[at])
                    .filter(|thought| thought.content == original.content);
                if let Some(copy) = copied {
                    ids.insert(original.id, copy.id);
                    positions.insert(original.index, copy.index);
                    continue;
                }
            }
            let id = if keep_ids && same_id.is_none() {
                original.id
            } else {
                Uuid::new_v4()
            };
            let mut input = ThoughtInput::new(original.thought_type, original.content.clone());
            input.session_id = original.session_id;
            input.role = original.role;
            input.importance = original.importance;
            input.confidence = original.confidence;
            input.tags = original.tags.clone();
            input.concepts = original.concepts.clone();
            input.entity_type = original.entity_type.clone();
            input.source_episode = original.source_episode.clone();
            input.refs = original
                .refs
                .iter()
                .filter_map(|position| positions.get(position).copied())
                .collect();
            input.relations = original
                .relations
                .iter()
                .filter_map(|relation| {
                    let mut relation = relation.clone();
                    match relation.chain_key.as_deref() {
                        Some(chain) if chain == here => {}
                        Some(chain) if chain != source => return Some(relation),
                        _ => relation.target_id = *ids.get(&relation.target_id)?,
                    }
                    relation.chain_key = None;
                    Some(relation)
                })
                .collect();
            let copy = self.append_thought_inner(&agent_id, input, false, Some(id))?;
            ids.insert(original.id, copy.id);
            positions.insert(original.index, copy.index);
            added += 1;
        }
        Ok(added)
    }

    /// Check the access rules for appending `input` as `agent_id` at the current head.
    fn check_append_access(
        &self,
        agent_id: &str,
        input: &ThoughtInput,
    ) -> Result<(), access::AccessError> {
        use access::AccessError;
        use signing::{SignatureVersion, StoredSignature};
        if input.thought_type == ThoughtType::AccessPolicy {
            return Err(AccessError::ReservedThoughtType);
        }
        let mode = self.access_policy.mode;
        let Some(raw) = input.thought_signature.as_deref().filter(|b| !b.is_empty()) else {
            return match mode {
                access::AccessMode::Open => Ok(()),
                _ => Err(AccessError::SignatureRequired),
            };
        };
        let key_id = input
            .signing_key_id
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .ok_or(AccessError::MissingSigningKeyId)?;
        let stored = StoredSignature::parse(raw).map_err(AccessError::UnsupportedSignature)?;
        if stored.version == SignatureVersion::V1 && mode != access::AccessMode::Open {
            return Err(AccessError::SignatureVersionNotAllowed(
                SignatureVersion::V1,
            ));
        }
        let agent = self
            .agent_registry
            .agents
            .get(agent_id)
            .ok_or_else(|| AccessError::UnknownAgent(agent_id.to_string()))?;
        if agent.status == AgentStatus::Revoked {
            return Err(AccessError::AgentDisabled {
                agent_id: agent_id.to_string(),
            });
        }
        let key = agent
            .public_keys
            .iter()
            .find(|k| k.key_id == key_id)
            .ok_or_else(|| AccessError::UnknownKey {
                agent_id: agent_id.to_string(),
                key_id: key_id.to_string(),
            })?;
        if key.revoked_at.is_some() {
            return Err(AccessError::KeyRevoked {
                agent_id: agent_id.to_string(),
                key_id: key_id.to_string(),
            });
        }
        let payload = match stored.version {
            SignatureVersion::V1 => signable_thought_payload(agent_id, input),
            SignatureVersion::V2 => {
                let prev = self.thoughts.last().map(|t| t.hash.as_str()).unwrap_or("");
                signing::thought_payload_v2(self.chain_key(), agent_id, prev, input)
            }
        };
        if let Err(error) =
            signing::verify_ed25519_signature(&key.public_key_bytes, &payload, &stored.signature)
        {
            if stored.version == SignatureVersion::V2 {
                // Distinguish "signed against an older head" (retry) from a
                // forged or corrupted signature. Bounded so a bad signature
                // cannot make the server do unbounded verification work.
                for older in self.thoughts.iter().rev().skip(1).take(8) {
                    let payload =
                        signing::thought_payload_v2(self.chain_key(), agent_id, &older.hash, input);
                    if signing::verify_ed25519_signature(
                        &key.public_key_bytes,
                        &payload,
                        &stored.signature,
                    )
                    .is_ok()
                    {
                        return Err(AccessError::StaleHead);
                    }
                }
                // Also the case where the signer saw the empty chain.
                if self.thoughts.len() <= 9 {
                    let payload =
                        signing::thought_payload_v2(self.chain_key(), agent_id, "", input);
                    if signing::verify_ed25519_signature(
                        &key.public_key_bytes,
                        &payload,
                        &stored.signature,
                    )
                    .is_ok()
                    {
                        return Err(AccessError::StaleHead);
                    }
                }
            }
            return Err(AccessError::BadSignature(error));
        }
        if mode == access::AccessMode::Allowlist
            && !self
                .access_policy
                .contains(agent_id, key_id, &key.public_key_bytes)
        {
            return Err(AccessError::KeyNotAllowed {
                agent_id: agent_id.to_string(),
                key_id: key_id.to_string(),
            });
        }
        Ok(())
    }

    fn append_thought_inner(
        &mut self,
        agent_id: &str,
        mut input: ThoughtInput,
        governance: bool,
        // The id of a copy of a stored thought, which keeps its relations as
        // they are given; `None` for a new thought.
        copy_id: Option<Uuid>,
    ) -> io::Result<&Thought> {
        if self.removed {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "chain was deleted or merged away",
            ));
        }
        // Cheap early reject, before signature verification, dedup
        // tokenization, hashing and serialization, all of which run under the
        // chain write lock. The storage adapter keeps the exact check as the
        // backstop; this one only has to be a lower bound, so a thought it
        // lets through is never refused here wrongly.
        let floor = input.record_size_floor();
        if floor > MAX_THOUGHT_PAYLOAD_BYTES {
            return Err(thought_too_large_error(floor));
        }
        // An empty signature is no signature (see `Thought::signature_bytes`).
        input.thought_signature.take_if(|bytes| bytes.is_empty());
        if !governance {
            self.check_append_access(agent_id, &input)
                .map_err(access::AccessError::into_io)?;
        }
        // Before the range check: for a writer who may not read the private
        // segments, a target that is private and a target that does not exist
        // must fail identically (see `check_private_targets`).
        if !governance {
            self.check_private_targets(agent_id, &input)
                .map_err(access::AccessError::into_io)?;
        }
        validate_refs(&self.thoughts, &input.refs)?;
        self.check_lineage_depth(&input)?;
        let signed = input.thought_signature.is_some();

        let mut relations = input.relations.clone();
        let now = Utc::now();
        if !signed && copy_id.is_none() {
            for &reference_index in &input.refs {
                if let Some(target) = self.thoughts.get(reference_index as usize) {
                    relations.push(ThoughtRelation {
                        kind: ThoughtRelationKind::References,
                        target_id: target.id,
                        chain_key: None,
                        valid_at: Some(now),
                        invalid_at: None,
                    });
                }
            }
            // Set valid_at on any caller-supplied relations that don't already have one.
            for relation in &mut relations {
                if relation.valid_at.is_none() {
                    relation.valid_at = Some(now);
                }
            }
            dedupe_relations(&mut relations);
        }

        // Automatic dedup: if dedup_threshold is set, check the new content
        // against recent thoughts. If similarity exceeds the threshold, auto-add
        // a Supersedes relation pointing to the most similar prior thought.
        // A prior thought the author rated more important than this one is
        // never a candidate: superseding it would hide the higher-value record
        // behind a near-copy that was filed as less important.
        let dedup_audience = self.writer_audience(agent_id, &input);
        if let Some(threshold) = self.dedup_threshold.filter(|_| !signed) {
            let new_tokens: HashSet<String> =
                search::lexical::normalize_lexical_tokens(&input.content, true)
                    .into_iter()
                    .collect();
            if !new_tokens.is_empty() {
                let scan_start = self
                    .dedup_tokens
                    .sync(&self.thoughts, self.dedup_scan_window);
                let mut best_similarity = 0.0_f32;
                let mut best_target_id = None;
                let new_importance = input.importance.clamp(0.0, 1.0);
                for (offset, prior_tokens) in self.dedup_tokens.sets.iter().enumerate() {
                    if self.thoughts[scan_start + offset].importance > new_importance {
                        continue;
                    }
                    // An unsigned thought is public. It must not collapse into
                    // a private one: that would leak the private thought's id
                    // in the response and hide it from its own readers.
                    if !self.is_visible(&self.thoughts[scan_start + offset], dedup_audience) {
                        continue;
                    }
                    if prior_tokens.is_empty() {
                        continue;
                    }
                    let intersection = new_tokens.intersection(prior_tokens).count();
                    let union = new_tokens.len() + prior_tokens.len() - intersection;
                    let similarity = intersection as f32 / union as f32;
                    if similarity > best_similarity {
                        best_similarity = similarity;
                        best_target_id = Some(self.thoughts[scan_start + offset].id);
                    }
                }
                if best_similarity >= threshold {
                    if let Some(target_id) = best_target_id {
                        relations.push(ThoughtRelation {
                            kind: ThoughtRelationKind::Supersedes,
                            target_id,
                            chain_key: None,
                            valid_at: Some(now),
                            invalid_at: None,
                        });
                    }
                }
            }
        }

        let index = self.thoughts.len() as u64;
        let prev_hash = self
            .thoughts
            .last()
            .map(|thought| thought.hash.clone())
            .unwrap_or_default();
        let timestamp = Utc::now();
        let display_name = input
            .agent_name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(ToOwned::to_owned);
        let owner = input
            .agent_owner
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned);
        let previous_agent_count = self.agent_registry.agents.len();
        input.importance = input.importance.clamp(0.0, 1.0);
        let thought = Thought {
            schema_version: MENTISDB_CURRENT_VERSION,
            id: copy_id.unwrap_or_else(Uuid::new_v4),
            index,
            timestamp,
            session_id: input.session_id,
            agent_id: agent_id.to_string(),
            signing_key_id: input
                .signing_key_id
                .take()
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty()),
            thought_signature: input.thought_signature.take(),
            thought_type: input.thought_type,
            role: input.role,
            content: input.content,
            confidence: input.confidence.map(|value| value.clamp(0.0, 1.0)),
            importance: input.importance,
            tags: normalize_strings(input.tags),
            concepts: normalize_strings(input.concepts),
            refs: input.refs,
            relations,
            entity_type: input
                .entity_type
                .take()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty()),
            source_episode: input
                .source_episode
                .take()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty()),
            prev_hash,
            hash: String::new(),
        };

        let hash = compute_thought_hash(&thought);
        let thought = Thought { hash, ..thought };

        self.storage.append_thought(&thought)?;

        let agent_identity_changed = self.agent_registry.observe(
            agent_id,
            display_name.as_deref(),
            owner.as_deref(),
            index,
            timestamp,
        );
        if let Some(et) = &thought.entity_type {
            self.entity_type_registry.observe(et, index, timestamp);
        }
        let agent_count_changed = self.agent_registry.agents.len() != previous_agent_count;
        // Insert into all in-memory indexes before pushing so that
        // self.thoughts.len() still equals `index` (the correct 0-based position).
        self.id_to_index.insert(thought.id, self.thoughts.len());
        self.hash_to_index
            .insert(thought.hash.clone(), self.thoughts.len());
        self.query_indexes.observe(self.thoughts.len(), &thought);
        self.lexical_index
            .observe(self.thoughts.len(), &thought, &self.agent_registry);
        let appended_agent = thought.agent_id.clone();
        self.thoughts.push(thought);
        self.sync_lexical_registry(Some(&appended_agent));
        if let Ok(mut cache) = self.adjacency_index.lock() {
            *cache = None;
        }

        // Update the invalidated-thoughts index if this thought contains
        // Supersedes, Corrects, or Invalidates relations.
        observe_invalidating_relations(
            &mut self.invalidated_thought_ids,
            &mut self.invalidating_edges,
            self.thoughts.last().unwrap(),
        );
        self.lineage.observe(
            self.thoughts.last().unwrap(),
            &self.thoughts,
            &self.id_to_index,
        );

        // The canonical record is durable and indexed from here on. Everything
        // below is derived or rebuildable state, so a failure is logged and
        // left stale (the sidecar rebuilds on the next append; registries keep
        // their dirty flag and are retried on the next append, flush or drop)
        // instead of returning `Err` for a thought that *was* persisted, which
        // would make clients retry and duplicate it.
        let last_thought = self.thoughts.last().unwrap().clone();
        let vector_result = if std::mem::take(&mut self.defer_embedding) {
            self.queue_embed_tickets(&last_thought)
        } else {
            self.sync_managed_vector_sidecars_for_append(&last_thought)
        };
        if let Err(error) = vector_result {
            log_derived_failure("vector sidecar sync", &error);
        }
        self.sync_implicit_edge_overlay_for_append(&last_thought);
        // Only an identity change (new agent, renamed agent, newly learned
        // owner) forces a rewrite. The per-agent counters move on every append
        // but are recomputed from the chain at open, so they ride along with
        // the next identity write, the flush threshold, `flush` or `Drop`
        // instead of rewriting and renaming the file once per append.
        self.mark_agent_registry_dirty(agent_identity_changed);
        if let Err(error) = self.maybe_flush_agent_registry(
            agent_identity_changed || self.thoughts.len() == 1 || agent_count_changed,
        ) {
            log_derived_failure("agent registry persist", &error);
        }
        // Only a thought that names an entity type changes the registry; with
        // `auto_flush` the unconditional mark rewrote and renamed the file on
        // every append of every chain, typed or not.
        if last_thought.entity_type.is_some() {
            self.mark_entity_type_registry_dirty();
        }
        if let Err(error) =
            self.maybe_flush_entity_type_registry(self.auto_flush || self.thoughts.len() == 1)
        {
            log_derived_failure("entity type registry persist", &error);
        }
        self.mark_chain_registration_dirty();
        if let Err(error) =
            self.maybe_flush_chain_registration(self.thoughts.len() == 1 || agent_count_changed)
        {
            log_derived_failure("chain registration persist", &error);
        }

        // Webhook URLs are registered without any proof of read access, so a
        // thought of a private segment (or a governance record) is never pushed
        // to one: the event would hand private text to whoever registered.
        #[cfg(feature = "server")]
        if let Some(webhook_manager) = self.webhook_manager.as_ref().filter(|_| {
            let last = self.thoughts.last();
            last.is_some_and(|thought| {
                thought.thought_type != ThoughtType::AccessPolicy
                    && self.is_visible(thought, audience::Audience::Public)
            })
        }) {
            let thought = self.thoughts.last().unwrap().clone();
            let chain_key = self.chain_key().to_string();
            let manager = webhook_manager.clone();
            tokio::spawn(async move {
                manager.deliver_for_thought(&chain_key, &thought);
            });
        }

        let defer_derived = self.defer_derived_flush;
        self.defer_derived_flush = false;
        if !defer_derived {
            if let Err(error) = self.flush_pending_derived() {
                log_derived_failure("derived sidecar flush", &error);
            }
        }

        Ok(self.thoughts.last().unwrap())
    }

    /// Persist sidecar WAL / overlay writes queued by the last append(s).
    ///
    /// Safe to call with only a shared lock: it does not mutate thought state.
    pub fn flush_pending_derived(&self) -> io::Result<()> {
        // Held across take + writes so concurrent callers (the server flushes
        // under a shared read lock) never interleave WAL records and a second
        // caller does not return before the first caller's writes finished.
        let _flush = self
            .derived_flush_lock
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let pending = {
            let mut guard = self
                .pending_derived
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            std::mem::take(&mut *guard)
        };
        let PendingDerivedWrite {
            sidecar_wals,
            sidecar_compactions,
            overlay,
        } = pending;
        let mut wals = sidecar_wals.into_iter();
        let mut compactions = sidecar_compactions.into_iter();
        let mut overlay = overlay;
        let result = (|| {
            for (path, record) in wals.by_ref() {
                crate::search::append_sidecar_wal_record(&path, &record)?;
            }
            // Only now, with every record queued before the request on disk:
            // the compaction folds what is there, and runs on its own thread so
            // neither this flush (which a service runs under a shared chain
            // lock that blocks the next writer) nor any lock waits for it.
            for path in compactions.by_ref() {
                crate::search::spawn_sidecar_compaction(path, Arc::clone(&self.derived_flush_lock));
            }
            if let Some((path, snapshot)) = overlay.take() {
                snapshot.save_to_path(&path)?;
            }
            Ok(())
        })();
        if result.is_err() {
            // Keep everything not yet attempted (the failing item itself is
            // dropped: a half-written WAL record must not be replayed). A
            // skipped WAL record breaks the digest chain, which makes the
            // rebuildable sidecar rebuild on next open rather than lose later
            // work silently.
            let mut guard = self
                .pending_derived
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            guard.sidecar_wals.splice(0..0, wals);
            guard.sidecar_compactions.splice(0..0, compactions);
            if guard.overlay.is_none() {
                guard.overlay = overlay;
            }
        }
        result
    }

    /// Queue derived sidecar/overlay I/O for [`Self::flush_pending_derived`].
    ///
    /// The next [`Self::append_thought`] will not write those files itself so
    /// a server can drop the exclusive chain lock first.
    pub fn defer_next_derived_flush(&mut self) {
        self.defer_derived_flush = true;
    }

    /// Clear a pending [`Self::defer_next_derived_flush`] after a failed append.
    pub fn cancel_deferred_derived_flush(&mut self) {
        self.defer_derived_flush = false;
    }

    /// Make the next [`Self::append_thought`] skip the embedding model call.
    ///
    /// Instead of embedding while the caller holds the chain's exclusive lock,
    /// the append records one [`EmbedTicket`] per managed sidecar. Collect them
    /// with [`Self::take_embed_tickets`], run [`EmbedTicket::embed`] with no
    /// lock held, then pass the outcomes to [`Self::commit_embeddings`]. See
    /// [`EmbedTicket`] for the full sequence and the durability argument.
    ///
    /// Callers that never call this keep the original behaviour: the vector is
    /// embedded and queued synchronously inside the append.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use mentisdb::search::LocalTextEmbeddingProvider;
    /// use mentisdb::{MentisDb, ThoughtInput, ThoughtType};
    ///
    /// # fn main() -> std::io::Result<()> {
    /// let dir = tempfile::tempdir()?;
    /// let mut chain = MentisDb::open_with_key(dir.path(), "demo")?;
    /// chain.manage_vector_sidecar(LocalTextEmbeddingProvider::new()).expect("manage sidecar");
    ///
    /// // 1. under the write lock
    /// chain.defer_next_embedding();
    /// chain.append_thought("agent", ThoughtInput::new(ThoughtType::FactLearned, "hello"))?;
    /// let tickets = chain.take_embed_tickets();
    /// assert_eq!(tickets.len(), 1);
    ///
    /// // 2. no lock held
    /// let outcomes: Vec<_> = tickets.into_iter().map(|t| t.embed()).collect();
    ///
    /// // 3. brief write lock, 4. read lock
    /// chain.commit_embeddings(outcomes);
    /// chain.flush_pending_derived()?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn defer_next_embedding(&mut self) {
        self.defer_embedding = true;
    }

    /// Clear a pending [`Self::defer_next_embedding`] after a failed append.
    pub fn cancel_deferred_embedding(&mut self) {
        self.defer_embedding = false;
    }

    /// Hand over the [`EmbedTicket`]s issued by deferred appends.
    pub fn take_embed_tickets(&mut self) -> Vec<EmbedTicket> {
        std::mem::take(&mut self.embed_tickets)
    }

    /// Derived-state work this chain has not finished, summed over its managed
    /// sidecars. See [`DerivedBacklog`].
    ///
    /// # Examples
    ///
    /// ```rust
    /// use mentisdb::{DerivedBacklog, MentisDb};
    ///
    /// # fn main() -> std::io::Result<()> {
    /// let dir = tempfile::tempdir()?;
    /// let chain = MentisDb::open_with_key(dir.path(), "demo")?;
    /// assert_eq!(chain.derived_backlog(), DerivedBacklog::default());
    /// # Ok(())
    /// # }
    /// ```
    pub fn derived_backlog(&self) -> DerivedBacklog {
        let mut backlog = DerivedBacklog {
            implicit_edges: self.implicit_edge_backlog(),
            ..DerivedBacklog::default()
        };
        for entry in self.managed_vector_sidecars.values() {
            // A ticket dropped without a commit (a cancelled request, a
            // panicking provider) stays in `in_flight` until the next commit or
            // append reclaims it, so an idle chain would report it in flight
            // forever. It is lost work waiting to be redone: count it as missing.
            let abandoned = entry
                .ledger
                .abandoned
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .iter()
                .filter(|index| {
                    entry.in_flight.contains(index) && !entry.parked.contains_key(index)
                })
                .count();
            backlog.embeddings_in_flight += entry.in_flight.len() - abandoned;
            backlog.embeddings_parked += entry.parked.len();
            backlog.embeddings_missing += entry.missing.len() + abandoned;
        }
        backlog
    }

    /// How many embeddings the managed sidecar for `metadata` has in flight,
    /// parked behind a slower one, or waiting to be embedded again.
    ///
    /// Returns `None` when no sidecar is managed for that embedding space. A
    /// steadily growing `parked` or `missing` means an embedding provider is
    /// stalling; see [`MAX_PIPELINED_EMBEDDINGS`].
    pub fn embedding_backlog(
        &self,
        metadata: &crate::search::EmbeddingMetadata,
    ) -> Option<EmbeddingBacklog> {
        self.managed_vector_sidecars
            .get(metadata)
            .map(|entry| EmbeddingBacklog {
                in_flight: entry.in_flight.len(),
                parked: entry.parked.len(),
                missing: entry.missing.len(),
            })
    }

    /// Record one ticket per auto-syncing managed sidecar for `thought`.
    ///
    /// Cheap and lock-friendly: no model call, no disk I/O. A sidecar with a
    /// background rebuild in flight is skipped, exactly as the synchronous
    /// path does; the adopted rebuild covers the thought. A sidecar whose
    /// pipeline already holds [`MAX_PIPELINED_EMBEDDINGS`] embeddings issues no
    /// ticket either: the thought is recorded as missing and embedded again,
    /// alone, once the stall clears.
    fn queue_embed_tickets(&mut self, thought: &Thought) -> io::Result<()> {
        self.poll_vector_backend_upgrades();
        if self.persistence.is_none() {
            return Ok(());
        }
        let text = self.thought_embedding_text(thought);
        let metadata_keys: Vec<crate::search::EmbeddingMetadata> = self
            .managed_vector_sidecars
            .iter()
            .filter(|(_, entry)| entry.auto_sync)
            .map(|(metadata, _)| metadata.clone())
            .collect();
        for metadata in metadata_keys {
            if self
                .pending_sidecar_rebuilds
                .iter()
                .any(|pending| pending.metadata == metadata)
            {
                continue;
            }
            let Some(entry) = self.managed_vector_sidecars.get_mut(&metadata) else {
                continue;
            };
            if !entry.reclaim_abandoned() {
                self.fall_back_to_full_repair(&metadata);
                continue;
            }
            if entry.pipelined() >= MAX_PIPELINED_EMBEDDINGS {
                entry.missing.insert(thought.index);
                continue;
            }
            entry.in_flight.insert(thought.index);
            self.embed_tickets.push(EmbedTicket {
                provider: Arc::clone(&entry.provider),
                guard: TicketGuard::issued(&entry.ledger, thought.index),
                metadata,
                id: thought.id,
                index: thought.index,
                hash: thought.hash.clone(),
                prev_hash: thought.prev_hash.clone(),
                text: text.clone(),
            });
        }
        self.schedule_pending_gap_repairs();
        Ok(())
    }

    /// Apply vectors embedded outside the lock to the managed sidecars.
    ///
    /// Run this under a short exclusive lock; it does no model calls and no
    /// disk I/O beyond queueing WAL records for
    /// [`Self::flush_pending_derived`]. Vectors are appended to a sidecar
    /// strictly in chain order: one that arrives before an earlier thought's
    /// vector is parked until the gap closes.
    ///
    /// A vector that never arrives (a failed model call, a ticket dropped
    /// without being committed, an append shed because
    /// [`MAX_PIPELINED_EMBEDDINGS`] were already pending) is embedded again on
    /// the background worker, that one thought at a time, while the vectors
    /// behind it wait. The sidecar is rebuilt from the whole chain only when
    /// the sidecar itself cannot be used (missing, unreadable, rejects a
    /// vector) or one thought has failed [`MAX_EMBED_ATTEMPTS`] times, so a
    /// slow or flaky provider never costs a corpus re-embed. Cost under the
    /// lock is bounded by the outcomes passed in plus at most
    /// `EMBED_REPAIR_BATCH` re-embedding requests.
    pub fn commit_embeddings(&mut self, mut outcomes: Vec<EmbedOutcome>) {
        outcomes.sort_by_key(|outcome| outcome.index);
        let mut touched: Vec<crate::search::EmbeddingMetadata> = Vec::new();
        let mut escalate: Vec<crate::search::EmbeddingMetadata> = Vec::new();
        for outcome in outcomes {
            let EmbedOutcome {
                metadata,
                id,
                index,
                hash,
                prev_hash,
                vector,
                guard,
            } = outcome;
            guard.disarm();
            let Some(entry) = self.managed_vector_sidecars.get_mut(&metadata) else {
                continue;
            };
            entry.in_flight.remove(&index);
            match vector {
                Ok(vector) => {
                    entry.attempts.remove(&index);
                    entry.parked.insert(
                        index,
                        ParkedVector {
                            id,
                            hash,
                            prev_hash,
                            vector,
                        },
                    );
                    if !touched.contains(&metadata) {
                        touched.push(metadata);
                    }
                }
                Err(error) => {
                    log_derived_failure("vector sidecar embed", &error);
                    if !entry.record_failure(index) && !escalate.contains(&metadata) {
                        escalate.push(metadata);
                    }
                }
            }
        }
        for entry_metadata in self
            .managed_vector_sidecars
            .keys()
            .cloned()
            .collect::<Vec<_>>()
        {
            let abandoned_too_often = self
                .managed_vector_sidecars
                .get_mut(&entry_metadata)
                .is_some_and(|entry| !entry.reclaim_abandoned());
            if abandoned_too_often && !escalate.contains(&entry_metadata) {
                escalate.push(entry_metadata);
            }
        }
        for metadata in &escalate {
            self.fall_back_to_full_repair(metadata);
        }
        for metadata in touched
            .iter()
            .filter(|metadata| !escalate.contains(metadata))
        {
            if let Err(error) = self.drain_parked_vectors(metadata) {
                log_derived_failure("vector sidecar sync", &error);
            }
        }
        self.schedule_pending_gap_repairs();
    }

    /// Give up on in-order catch-up for `metadata` and hand the whole sidecar
    /// to the background rebuild.
    ///
    /// The last resort: reached when the sidecar cannot be extended in place or
    /// one thought's embedding keeps failing. It builds one input row per
    /// thought of the chain, so it is never taken for a slow or occasionally
    /// failing provider (see [`Self::commit_embeddings`]).
    fn fall_back_to_full_repair(&mut self, metadata: &crate::search::EmbeddingMetadata) {
        if let Some(entry) = self.managed_vector_sidecars.get_mut(metadata) {
            entry.reset_pipeline();
        }
        self.schedule_repair_for(metadata);
    }

    /// Queue a background rebuild of the sidecar for `metadata`, logging (not
    /// returning) a scheduling failure.
    fn schedule_repair_for(&mut self, metadata: &crate::search::EmbeddingMetadata) {
        let Some(provider) = self
            .managed_vector_sidecars
            .get(metadata)
            .map(|entry| Arc::clone(&entry.provider))
        else {
            return;
        };
        if let Err(error) =
            self.schedule_sidecar_rebuild_job(metadata.clone(), move || Ok(provider))
        {
            log_derived_failure("vector sidecar repair scheduling", &error);
        }
    }

    /// Start a gap repair for every sidecar that has thoughts to embed again.
    fn schedule_pending_gap_repairs(&mut self) {
        let wanting: Vec<crate::search::EmbeddingMetadata> = self
            .managed_vector_sidecars
            .iter()
            .filter(|(_, entry)| !entry.missing.is_empty())
            .map(|(metadata, _)| metadata.clone())
            .collect();
        for metadata in wanting {
            self.schedule_gap_repair(&metadata);
        }
    }

    /// Embed up to `EMBED_REPAIR_BATCH` of the thoughts `metadata`'s sidecar is
    /// missing on the background worker; their vectors come back through
    /// [`Self::commit_embeddings`] when the worker finishes and a poll adopts
    /// the result.
    ///
    /// Only thoughts with no earlier embedding still in flight are picked:
    /// embedding a thought whose predecessor is still on its way would only
    /// park the result. At most one repair per sidecar runs at a time, and the
    /// work under the lock is the text of the few thoughts picked, never of the
    /// corpus.
    fn schedule_gap_repair(&mut self, metadata: &crate::search::EmbeddingMetadata) {
        if self
            .pending_gap_repairs
            .iter()
            .any(|pending| &pending.metadata == metadata)
        {
            return;
        }
        let rebuild_pending = self
            .pending_sidecar_rebuilds
            .iter()
            .any(|pending| &pending.metadata == metadata);
        let Some(entry) = self.managed_vector_sidecars.get_mut(metadata) else {
            return;
        };
        if rebuild_pending {
            // The adopted rebuild embeds every thought, these included.
            entry.reset_pipeline();
            return;
        }
        // A rebuild adopted meanwhile may already cover some of them.
        let covered = entry
            .cached_sidecar
            .as_ref()
            .map_or(0, |sidecar| sidecar.entries.len() as u64);
        entry.missing.retain(|&index| index >= covered);
        let floor = entry.in_flight.first().copied().unwrap_or(u64::MAX);
        let picked: Vec<u64> = entry
            .missing
            .range(..floor)
            .take(EMBED_REPAIR_BATCH)
            .copied()
            .collect();
        if picked.is_empty() {
            return;
        }
        let provider = Arc::clone(&entry.provider);
        let rows: Vec<GapRow> = picked
            .iter()
            .filter_map(|&index| self.thoughts.get(index as usize))
            .map(|thought| GapRow {
                id: thought.id,
                index: thought.index,
                hash: thought.hash.clone(),
                prev_hash: thought.prev_hash.clone(),
                text: self.thought_embedding_text(thought),
            })
            .collect();
        let Some(queue) = sidecar_rebuild_queue() else {
            log_derived_failure(
                "vector sidecar gap repair",
                &io::Error::other("sidecar rebuild worker thread is unavailable"),
            );
            return;
        };
        let Some(entry) = self.managed_vector_sidecars.get_mut(metadata) else {
            return;
        };
        for index in &picked {
            entry.missing.remove(index);
            entry.in_flight.insert(*index);
        }
        let slot: Arc<Mutex<Option<Vec<EmbedOutcome>>>> = Arc::new(Mutex::new(None));
        let job = GapRepairJob {
            metadata: metadata.clone(),
            provider,
            rows,
            slot: Arc::clone(&slot),
        };
        self.pending_gap_repairs.push(PendingGapRepair {
            metadata: metadata.clone(),
            slot,
        });
        // A send that fails drops the job, which reports every row as failed
        // (see `GapRepairJob`'s `Drop`), so the thoughts are retried rather
        // than stuck in flight.
        let _ = queue.send(Box::new(move || job.run()));
    }

    /// Whether some sidecar has parked vectors that nothing earlier blocks, so
    /// a drain would make progress.
    fn has_drainable_parked_vectors(&self) -> bool {
        self.managed_vector_sidecars
            .values()
            .any(ManagedSidecarEntry::has_drainable_parked)
    }

    /// Apply parked vectors a bounded drain left behind.
    fn drain_leftover_parked_vectors(&mut self) {
        let drainable: Vec<crate::search::EmbeddingMetadata> = self
            .managed_vector_sidecars
            .iter()
            .filter(|(_, entry)| entry.has_drainable_parked())
            .map(|(metadata, _)| metadata.clone())
            .collect();
        for metadata in drainable {
            if let Err(error) = self.drain_parked_vectors(&metadata) {
                log_derived_failure("vector sidecar sync", &error);
            }
        }
    }

    /// Commit the gap repairs the worker has finished.
    fn adopt_finished_gap_repairs(&mut self) {
        let mut finished: Vec<Vec<EmbedOutcome>> = Vec::new();
        for pending in std::mem::take(&mut self.pending_gap_repairs) {
            let outcomes = pending
                .slot
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .take();
            match outcomes {
                Some(outcomes) => finished.push(outcomes),
                None => self.pending_gap_repairs.push(pending),
            }
        }
        for outcomes in finished {
            self.commit_embeddings(outcomes);
        }
    }

    /// Append every parked vector that now directly follows the sidecar.
    fn drain_parked_vectors(
        &mut self,
        metadata: &crate::search::EmbeddingMetadata,
    ) -> io::Result<()> {
        let Some(persistence) = &self.persistence else {
            return Ok(());
        };
        let (dir, key, kind) = (
            persistence.chain_dir.clone(),
            persistence.chain_key.clone(),
            persistence.storage_kind,
        );
        if self
            .pending_sidecar_rebuilds
            .iter()
            .any(|pending| &pending.metadata == metadata)
        {
            // The adopted rebuild covers these thoughts.
            if let Some(entry) = self.managed_vector_sidecars.get_mut(metadata) {
                entry.reset_pipeline();
            }
            return Ok(());
        }
        let path = chain_vector_sidecar_path(&dir, &key, kind, metadata);
        let cached = self
            .managed_vector_sidecars
            .get_mut(metadata)
            .and_then(|entry| entry.cached_sidecar.take());
        let Some(mut sidecar) =
            cached.or_else(|| crate::search::VectorSidecar::load_from_path(&path).ok())
        else {
            self.fall_back_to_full_repair(metadata);
            return Ok(());
        };
        let mut result = Ok(());
        let mut needs_repair = false;
        let mut applied: Vec<(Uuid, u64, String, Vec<f32>)> = Vec::new();
        while let Some(entry) = self.managed_vector_sidecars.get_mut(metadata) {
            if applied.len() >= MAX_DRAIN_PER_CALL {
                break; // the rest drains on the next commit or poll
            }
            let Some((&index, _)) = entry.parked.iter().next() else {
                break;
            };
            let covered = sidecar.entries.len();
            if (index as usize) < covered {
                // Already covered (an adopted rebuild got there first).
                entry.parked.remove(&index);
                continue;
            }
            let parked = entry.parked.get(&index).expect("key just observed");
            let prev = (!parked.prev_hash.is_empty()).then_some(parked.prev_hash.as_str());
            let fresh = matches!(
                sidecar.freshness(&key, index as usize, prev, metadata),
                crate::search::VectorSidecarFreshness::Fresh
            );
            if !fresh {
                let earlier = |set: &BTreeSet<u64>| set.range(..index).next().is_some();
                if earlier(&entry.in_flight) || earlier(&entry.missing) {
                    break; // an earlier vector is on its way or being redone; wait
                }
                // Nothing accounts for the gap: the sidecar and the chain have
                // drifted apart in a way only a rebuild repairs.
                needs_repair = true;
                break;
            }
            let parked = entry.parked.remove(&index).expect("key just observed");
            applied.push((parked.id, index, parked.hash.clone(), parked.vector.clone()));
            let record = sidecar.extend_with_entry(
                crate::search::VectorSidecarEntry::new(
                    parked.id,
                    index,
                    parked.hash.clone(),
                    parked.vector,
                ),
                index as usize + 1,
                Some(parked.hash),
            );
            let record = match record {
                Ok(record) => record,
                Err(error) => {
                    entry.parked.clear();
                    needs_repair = true;
                    result = Err(error);
                    break;
                }
            };
            if let Some(cached) = entry.cached_index.as_mut() {
                if let Some(last) = sidecar.entries.last() {
                    if let Err(error) =
                        cached.upsert_row(last.thought_id.to_string(), last.vector.clone())
                    {
                        eprintln!(
                            "[mentisdb] commit_embeddings: failed to upsert into cached backend: {error}"
                        );
                    }
                }
            }
            if let Err(error) = self.queue_sidecar_wal(&path, record, &sidecar, metadata) {
                result = Err(error);
                needs_repair = true;
                break;
            }
        }
        if let Some(entry) = self.managed_vector_sidecars.get_mut(metadata) {
            entry.cached_sidecar = Some(sidecar);
        }
        self.queue_implicit_edges(metadata, applied);
        if needs_repair {
            self.fall_back_to_full_repair(metadata);
        }
        result
    }

    /// The error of the last write to this chain's storage, if no write has
    /// succeeded since.
    pub fn write_failure(&self) -> Option<String> {
        self.storage.write_failure()
    }

    /// Verify the entire hash chain and sequence invariants.
    ///
    /// Returns `false` if:
    /// - any `index` does not match its position
    /// - any `prev_hash` does not match the previous thought hash
    /// - any thought hash does not match its recomputed canonical hash
    pub fn verify_integrity(&self) -> bool {
        let mut prev_hash = String::new();
        for (position, thought) in self.thoughts.iter().enumerate() {
            if thought.index != position as u64 {
                return false;
            }
            if thought.prev_hash != prev_hash {
                return false;
            }
            if thought.hash != compute_thought_hash(thought) {
                return false;
            }
            prev_hash = thought.hash.clone();
        }
        true
    }

    /// Check integrity using the legacy JSON hash algorithm.
    ///
    /// Returns `true` if the chain was written with the old JSON-based hasher.
    /// Used during migration detection in `open_with_storage`.
    fn verify_integrity_legacy(&self) -> bool {
        let mut prev_hash = String::new();
        for (position, thought) in self.thoughts.iter().enumerate() {
            if thought.index != position as u64 {
                return false;
            }
            if thought.prev_hash != prev_hash {
                return false;
            }
            if thought.hash != compute_thought_hash_legacy(thought) {
                return false;
            }
            prev_hash = thought.hash.clone();
        }
        true
    }

    /// Resolve all context reachable from the target thought index.
    ///
    /// Traversal follows both explicit `refs` and typed relations.
    pub fn resolve_context(&self, target_index: u64) -> Vec<&Thought> {
        self.resolve_context_for(target_index, audience::Audience::Authorized)
    }

    /// [`MentisDb::resolve_context`] as seen by `audience`: the walk never
    /// enters a thought the audience may not see, so context cannot leak
    /// through a link from a public thought into a private one.
    pub fn resolve_context_for(
        &self,
        target_index: u64,
        audience: audience::Audience,
    ) -> Vec<&Thought> {
        let Some(target) = self.thoughts.get(target_index as usize) else {
            return Vec::new();
        };
        self.resolve_context_by_id_for(target.id, audience)
    }

    /// Resolve all context reachable from the target thought id.
    pub fn resolve_context_by_id(&self, target_id: Uuid) -> Vec<&Thought> {
        self.resolve_context_by_id_for(target_id, audience::Audience::Authorized)
    }

    /// [`MentisDb::resolve_context_by_id`] as seen by `audience`.
    pub fn resolve_context_by_id_for(
        &self,
        target_id: Uuid,
        audience: audience::Audience,
    ) -> Vec<&Thought> {
        let mut visited = HashSet::new();
        let mut stack = vec![target_id];

        while let Some(id) = stack.pop() {
            if !visited.insert(id) {
                continue;
            }

            if let Some(&position) = self.id_to_index.get(&id) {
                let thought = &self.thoughts[position];
                if !self.is_visible(thought, audience) {
                    visited.remove(&id);
                    continue;
                }
                for relation in &thought.relations {
                    if relation.chain_key.is_some() {
                        continue;
                    }
                    if !visited.contains(&relation.target_id) {
                        stack.push(relation.target_id);
                    }
                }
                for &reference_index in &thought.refs {
                    if let Some(reference) = self.thoughts.get(reference_index as usize) {
                        if !visited.contains(&reference.id) {
                            stack.push(reference.id);
                        }
                    }
                }
            }
        }

        let mut resolved: Vec<&Thought> = visited
            .into_iter()
            .filter_map(|id| self.id_to_index.get(&id).copied())
            .map(|position| &self.thoughts[position])
            .collect();
        resolved.sort_by_key(|thought| thought.index);
        resolved
    }

    /// Return the first thought in append order, if any.
    pub fn genesis_thought(&self) -> Option<&Thought> {
        self.thoughts.first()
    }

    /// Return the newest thought at the current chain tip, if any.
    /// Return the most recently appended thought, if any.
    ///
    /// # Example
    ///
    /// ```rust,ignore
    /// if let Some(tip) = chain.head_thought() {
    ///     println!("Latest thought #{}: {}", tip.index, tip.content);
    /// }
    /// ```
    pub fn head_thought(&self) -> Option<&Thought> {
        self.thoughts.last()
    }

    /// Return one thought by append-order index.
    ///
    /// # Example
    ///
    /// ```rust,ignore
    /// let thought = chain.get_thought_by_index(0)
    ///     .expect("chain has at least one thought");
    /// ```
    pub fn get_thought_by_index(&self, index: u64) -> Option<&Thought> {
        self.thoughts.get(index as usize)
    }

    /// Return one thought by stable UUID.
    ///
    /// # Example
    ///
    /// ```rust,ignore
    /// let thought = chain.get_thought_by_id(some_uuid)
    ///     .expect("thought exists");
    /// ```
    pub fn get_thought_by_id(&self, thought_id: Uuid) -> Option<&Thought> {
        self.id_to_index
            .get(&thought_id)
            .copied()
            .map(|position| &self.thoughts[position])
    }

    /// Return one thought by stable chain hash.
    ///
    /// # Example
    ///
    /// ```rust,ignore
    /// let thought = chain.get_thought_by_hash(&expected_hash)
    ///     .expect("hash exists in chain");
    /// ```
    pub fn get_thought_by_hash(&self, hash: &str) -> Option<&Thought> {
        self.hash_to_index
            .get(hash)
            .copied()
            .map(|position| &self.thoughts[position])
    }

    /// Resolve one thought locator to a committed thought.
    pub fn get_thought(&self, anchor: &ThoughtTraversalAnchor) -> Option<&Thought> {
        match anchor {
            ThoughtTraversalAnchor::Id(thought_id) => self.get_thought_by_id(*thought_id),
            ThoughtTraversalAnchor::Hash(hash) => self.get_thought_by_hash(hash),
            ThoughtTraversalAnchor::Index(index) => self.get_thought_by_index(*index),
            ThoughtTraversalAnchor::Genesis => self.genesis_thought(),
            ThoughtTraversalAnchor::Head => self.head_thought(),
        }
    }

    /// Traverse thoughts in append order from an anchor with optional filters.
    ///
    /// Results are returned in traversal order: forward traversal yields
    /// increasing append-order indexes, while backward traversal yields
    /// decreasing indexes.
    pub fn traverse_thoughts(
        &self,
        request: &ThoughtTraversalRequest,
    ) -> io::Result<ThoughtTraversalPage<'_>> {
        if request.chunk_size == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "chunk_size must be greater than zero",
            ));
        }

        let anchor_position = self.resolve_traversal_anchor_position(request);
        let anchor =
            anchor_position.map(|position| ThoughtTraversalCursor::from(&self.thoughts[position]));
        let Some(anchor_position) = anchor_position else {
            return Ok(ThoughtTraversalPage {
                anchor,
                thoughts: Vec::new(),
                has_more: false,
                next_cursor: None,
                previous_cursor: None,
            });
        };

        let mut filter = request.filter.clone();
        filter.limit = None;
        let (start, end) = filter.candidate_position_bounds(&self.thoughts);
        let mut positions =
            if let Some(candidate_positions) = self.indexed_candidate_positions(&filter) {
                let bounded_positions: Vec<usize> = candidate_positions
                    .into_iter()
                    .filter(|position| *position >= start && *position < end)
                    .collect();
                self.collect_traversal_matches_from_candidates(
                    &bounded_positions,
                    anchor_position,
                    request.direction,
                    request.include_anchor,
                    request.chunk_size,
                    &filter,
                )
            } else {
                self.collect_traversal_matches_linear(
                    anchor_position,
                    request.direction,
                    request.include_anchor,
                    request.chunk_size,
                    &filter,
                )
            };
        let has_more = positions.len() > request.chunk_size;
        if has_more {
            positions.pop();
        }

        let thoughts = positions
            .iter()
            .map(|&position| &self.thoughts[position])
            .collect::<Vec<_>>();

        let (next_cursor, previous_cursor) = if let (Some(first_position), Some(last_position)) =
            (positions.first().copied(), positions.last().copied())
        {
            (
                Some(ThoughtTraversalCursor::from(&self.thoughts[last_position])),
                Some(ThoughtTraversalCursor::from(&self.thoughts[first_position])),
            )
        } else {
            (None, None)
        };

        Ok(ThoughtTraversalPage {
            anchor,
            thoughts,
            has_more,
            next_cursor,
            previous_cursor,
        })
    }

    /// Return the per-chain registry of known agents.
    pub fn agent_registry(&self) -> &AgentRegistry {
        &self.agent_registry
    }

    /// Return one registered agent record by stable `agent_id`.
    pub fn get_agent(&self, agent_id: &str) -> Option<&AgentRecord> {
        self.agent_registry.agents.get(agent_id)
    }

    /// Return the full per-chain agent registry as an ordered list of records.
    pub fn list_agent_registry(&self) -> Vec<&AgentRecord> {
        self.agent_registry.agents.values().collect()
    }

    /// Create or update a durable agent record in the per-chain registry.
    ///
    /// This allows callers to register agents before they write thoughts or to
    /// enrich existing registry entries with descriptive metadata.
    pub fn upsert_agent(
        &mut self,
        agent_id: &str,
        display_name: Option<&str>,
        owner: Option<&str>,
        description: Option<&str>,
        status: Option<AgentStatus>,
    ) -> io::Result<AgentRecord> {
        let agent_id = normalize_non_empty_label(agent_id, "agent_id")?;
        let record = self
            .agent_registry
            .agents
            .entry(agent_id.clone())
            .or_insert_with(|| AgentRecord::stub(&agent_id));
        if let Some(display_name) = display_name {
            record.set_display_name(display_name);
        }
        if owner.is_some() {
            record.set_owner(owner);
        }
        if description.is_some() {
            record.set_description(description);
        }
        if let Some(status) = status {
            record.status = status;
        }
        let updated = record.clone();
        self.persist_registries()?;
        Ok(updated)
    }

    /// Set or clear the free-form description of one registered agent.
    pub fn set_agent_description(
        &mut self,
        agent_id: &str,
        description: Option<&str>,
    ) -> io::Result<AgentRecord> {
        let record = self.agent_record_mut(agent_id)?;
        record.set_description(description);
        let updated = record.clone();
        self.persist_registries()?;
        Ok(updated)
    }

    /// Add one alias to an existing registered agent.
    pub fn add_agent_alias(&mut self, agent_id: &str, alias: &str) -> io::Result<AgentRecord> {
        let alias = normalize_non_empty_label(alias, "alias")?;
        let record = self.agent_record_mut(agent_id)?;
        record.add_alias(&alias);
        let updated = record.clone();
        self.persist_registries()?;
        Ok(updated)
    }

    /// Add or replace one public verification key on an existing registered agent.
    ///
    /// The key must be a valid, non-weak Ed25519 public key and `proof` must be
    /// a fresh signature by that key over
    /// [`signing::key_registration_payload`] for this chain, agent and key id, so
    /// nobody can register a key they do not hold.
    ///
    /// # Errors
    ///
    /// An [`access::AccessError`] wrapped in `io::Error` for a malformed key, a
    /// stale or invalid proof; `NotFound`/`InvalidInput` for an unknown agent or
    /// empty key id; `InvalidInput` when the key id is already filed for the agent
    /// under another key, or was revoked (registering the same active key again is
    /// a no-op). A key id is never rebound: the proof shows possession of the new
    /// key only.
    ///
    /// # Examples
    ///
    /// ```
    /// use ed25519_dalek::{Signer, SigningKey};
    /// use mentisdb::access::KeyRegistrationProof;
    /// use mentisdb::signing::key_registration_payload;
    /// use mentisdb::{MentisDb, PublicKeyAlgorithm, StorageAdapterKind, ThoughtType};
    ///
    /// let dir = std::env::temp_dir().join(format!("mentisdb_doc_addkey_{}", std::process::id()));
    /// let mut chain = MentisDb::open_with_key_and_storage_kind(&dir, "doc", StorageAdapterKind::Binary).unwrap();
    /// chain.append("alice", ThoughtType::Insight, "hello").unwrap();
    ///
    /// let secret = SigningKey::from_bytes(&[5u8; 32]);
    /// let public = secret.verifying_key().to_bytes().to_vec();
    /// let now = chrono::Utc::now().timestamp();
    /// let payload = key_registration_payload("doc", "alice", "alice-1", &public, now);
    /// let proof = KeyRegistrationProof { registered_at_unix_secs: now, signature: secret.sign(&payload).to_bytes().to_vec() };
    /// chain.add_agent_key("alice", "alice-1", PublicKeyAlgorithm::Ed25519, public.clone(), &proof).unwrap();
    ///
    /// // Without the private key the registration is refused.
    /// let forged = KeyRegistrationProof { registered_at_unix_secs: now, signature: vec![0; 64] };
    /// assert!(chain.add_agent_key("alice", "alice-2", PublicKeyAlgorithm::Ed25519, public.clone(), &forged).is_err());
    ///
    /// // A key id is never rebound: another key, even with a valid proof of its own, is refused.
    /// let other = SigningKey::from_bytes(&[6u8; 32]);
    /// let other_public = other.verifying_key().to_bytes().to_vec();
    /// let payload = key_registration_payload("doc", "alice", "alice-1", &other_public, now);
    /// let proof = KeyRegistrationProof { registered_at_unix_secs: now, signature: other.sign(&payload).to_bytes().to_vec() };
    /// assert!(chain.add_agent_key("alice", "alice-1", PublicKeyAlgorithm::Ed25519, other_public, &proof).is_err());
    /// # let _ = std::fs::remove_dir_all(&dir);
    /// ```
    pub fn add_agent_key(
        &mut self,
        agent_id: &str,
        key_id: &str,
        algorithm: PublicKeyAlgorithm,
        public_key_bytes: Vec<u8>,
        proof: &access::KeyRegistrationProof,
    ) -> io::Result<AgentRecord> {
        let key_id = normalize_non_empty_label(key_id, "key_id")?;
        proof
            .verify(
                self.chain_key(),
                agent_id,
                &key_id,
                &public_key_bytes,
                Utc::now().timestamp(),
            )
            .map_err(access::AccessError::into_io)?;

        let record = self.agent_record_mut(agent_id)?;
        // A proof shows the registrant holds the NEW key; it says nothing about
        // the key already filed under this id. An id is never rebound, active or
        // revoked, or anyone could replace a victim's key (or revive a revoked
        // one) with a key of their own.
        if let Some(existing) = record.public_keys.iter().find(|k| k.key_id == key_id) {
            if existing.public_key_bytes == public_key_bytes && existing.revoked_at.is_none() {
                return Ok(record.clone());
            }
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("key id '{key_id}' is already bound to another key or was revoked; use a new key id"),
            ));
        }
        record.add_public_key(AgentPublicKey {
            key_id,
            algorithm,
            public_key_bytes,
            added_at: Utc::now(),
            revoked_at: None,
        });
        let updated = record.clone();
        self.persist_registries()?;
        Ok(updated)
    }

    /// Register a public key for an agent on the operator's authority, with no
    /// proof of possession. Creates the agent record when it does not exist.
    ///
    /// Only the operator may call this (see [`operator`]): REST and MCP never
    /// reach it. The key must be a valid, non-weak Ed25519 point. Registering
    /// the same key again is a no-op; registering a different key under an
    /// existing id is refused.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a malformed or weak key, or a key id already bound to
    /// another key.
    ///
    /// # Examples
    ///
    /// ```
    /// use mentisdb::{MentisDb, PublicKeyAlgorithm, StorageAdapterKind};
    ///
    /// let dir = std::env::temp_dir().join(format!("mentisdb_doc_opkey_{}", std::process::id()));
    /// let mut chain = MentisDb::open_with_key_and_storage_kind(&dir, "doc", StorageAdapterKind::Binary).unwrap();
    /// let public = ed25519_dalek::SigningKey::from_bytes(&[3u8; 32]).verifying_key().to_bytes().to_vec();
    /// chain.add_agent_key_as_operator("alice", "alice-1", PublicKeyAlgorithm::Ed25519, public.clone()).unwrap();
    /// // Idempotent for the same key, refused for a different key under the same id.
    /// chain.add_agent_key_as_operator("alice", "alice-1", PublicKeyAlgorithm::Ed25519, public).unwrap();
    /// assert!(chain.add_agent_key_as_operator("alice", "alice-1", PublicKeyAlgorithm::Ed25519, vec![9; 32]).is_err());
    /// # let _ = std::fs::remove_dir_all(&dir);
    /// ```
    pub fn add_agent_key_as_operator(
        &mut self,
        agent_id: &str,
        key_id: &str,
        algorithm: PublicKeyAlgorithm,
        public_key_bytes: Vec<u8>,
    ) -> io::Result<AgentRecord> {
        let key_id = normalize_non_empty_label(key_id, "key_id")?;
        signing::validate_public_key(&public_key_bytes)
            .map_err(|e| access::AccessError::InvalidPublicKey(e).into_io())?;
        let record = {
            let agent_id = normalize_non_empty_label(agent_id, "agent_id")?;
            self.agent_registry
                .agents
                .entry(agent_id.clone())
                .or_insert_with(|| AgentRecord::stub(&agent_id))
        };
        if let Some(existing) = record.public_keys.iter().find(|k| k.key_id == key_id) {
            if existing.public_key_bytes == public_key_bytes && existing.revoked_at.is_none() {
                return Ok(record.clone());
            }
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("key id '{key_id}' is already bound to another key or was revoked; use a new key id"),
            ));
        }
        record.add_public_key(AgentPublicKey {
            key_id,
            algorithm,
            public_key_bytes,
            added_at: Utc::now(),
            revoked_at: None,
        });
        let updated = record.clone();
        self.persist_registries()?;
        Ok(updated)
    }

    /// Revoke one public verification key on an existing registered agent.
    pub fn revoke_agent_key(&mut self, agent_id: &str, key_id: &str) -> io::Result<AgentRecord> {
        let key_id = normalize_non_empty_label(key_id, "key_id")?;
        let record = self.agent_record_mut(agent_id)?;
        if !record.revoke_key(&key_id, Utc::now()) {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("No key '{key_id}' found for agent '{agent_id}'"),
            ));
        }
        let updated = record.clone();
        self.persist_registries()?;
        Ok(updated)
    }

    /// The access policy in force on this chain, derived from its governance records.
    ///
    /// # Examples
    ///
    /// ```
    /// use mentisdb::access::AccessMode;
    /// use mentisdb::{MentisDb, StorageAdapterKind};
    ///
    /// let dir = std::env::temp_dir().join(format!("mentisdb_doc_policy_{}", std::process::id()));
    /// let chain = MentisDb::open_with_key_and_storage_kind(&dir, "doc", StorageAdapterKind::Binary).unwrap();
    /// assert_eq!(chain.access_policy().mode, AccessMode::Open);
    /// # let _ = std::fs::remove_dir_all(&dir);
    /// ```
    pub fn access_policy(&self) -> &access::AccessPolicy {
        &self.access_policy
    }

    /// The public and private segments of this chain, derived from its
    /// governance records. See [`audience`].
    pub fn segments(&self) -> &audience::SegmentMap {
        &self.access_policy.segments
    }

    /// Whether `(agent_id, key_id, public_key)` may read the private segments
    /// of this chain.
    ///
    /// The key must be active (the agent not disabled, the key not revoked) in
    /// this chain's registry with exactly this public key, and in the policy's
    /// key set. In the legacy `signed` mode every active registered key counts,
    /// because every such key may already write.
    ///
    /// # Examples
    ///
    /// ```
    /// use mentisdb::{MentisDb, StorageAdapterKind};
    ///
    /// let dir = std::env::temp_dir().join(format!("mentisdb_doc_readauth_{}", std::process::id()));
    /// let chain = MentisDb::open_with_key_and_storage_kind(&dir, "doc", StorageAdapterKind::Binary).unwrap();
    /// // Nobody is authorized on a chain with no policy.
    /// assert!(!chain.is_read_authorized("alice", "k1", &[1u8; 32]));
    /// # let _ = std::fs::remove_dir_all(&dir);
    /// ```
    pub fn is_read_authorized(&self, agent_id: &str, key_id: &str, public_key: &[u8; 32]) -> bool {
        let Some(agent) = self.agent_registry.agents.get(agent_id) else {
            return false;
        };
        if agent.status == AgentStatus::Revoked {
            return false;
        }
        let active = agent.public_keys.iter().any(|key| {
            key.key_id == key_id
                && key.revoked_at.is_none()
                && key.public_key_bytes.as_slice() == public_key.as_slice()
        });
        if !active {
            return false;
        }
        match self.access_policy.mode {
            access::AccessMode::Signed => true,
            _ => self.access_policy.contains(agent_id, key_id, public_key),
        }
    }

    /// The audience a writer of `input` belongs to: [`audience::Audience::Authorized`]
    /// when the thought carries a signature of a key that may read the private
    /// segments, otherwise [`audience::Audience::Public`].
    fn writer_audience(&self, agent_id: &str, input: &ThoughtInput) -> audience::Audience {
        if input
            .thought_signature
            .as_deref()
            .is_none_or(<[u8]>::is_empty)
        {
            return audience::Audience::Public;
        }
        self.signer_audience_of(agent_id, input.signing_key_id.as_deref())
    }

    /// The audience of whoever signed the stored `thought`: what the writer of
    /// a thought just appended may be shown in the response (advice, links).
    pub fn signer_audience(&self, thought: &Thought) -> audience::Audience {
        if thought.signature_bytes().is_none() {
            return audience::Audience::Public;
        }
        self.signer_audience_of(&thought.agent_id, thought.signing_key_id.as_deref())
    }

    /// Whether the thought at `source_index` may *replace* `target_id` through
    /// a `Supersedes`, `Corrects` or `Invalidates` link, or promote itself as
    /// its successor through a weaker one.
    ///
    /// On an open chain, and for any thought written while the chain accepted
    /// unsigned writes (a public segment), there is no privilege boundary:
    /// anyone could already have written a constraint, so any writer may
    /// replace any thought and the answer is `true`. A thought written while the
    /// chain required signatures (a private segment) replaces another only when
    /// it passed verification when the chain opened (it is not quarantined) and
    /// either it was written by the **same agent** as the target, or its signing
    /// key is **authorized on this chain** (a governor, the operator, or any key
    /// of the allowed set). Otherwise the link is shown as a contest and
    /// replaces nothing.
    pub fn strong_link_is_authorized(&self, source_index: u64, target_id: Uuid) -> bool {
        let target_agent = self
            .get_thought_by_id(target_id)
            .map(|target| target.agent_id.as_str());
        self.strong_link_is_authorized_for_agent(source_index, target_agent)
    }

    /// [`MentisDb::strong_link_is_authorized`] for a target that need not live
    /// on this chain: only the *agent that wrote the target* matters to the
    /// rule ("the same agent as the target"), so a link that targets a thought
    /// on another chain (a cross-chain `Supersedes`) is judged by passing that
    /// thought's `agent_id` here. `None` (target unknown) never counts as the
    /// same agent.
    pub fn strong_link_is_authorized_for_agent(
        &self,
        source_index: u64,
        target_agent: Option<&str>,
    ) -> bool {
        let segments = self.segments();
        if !segments.has_private()
            || segments.kind_at(source_index) == audience::SegmentKind::Public
        {
            return true;
        }
        let Some(source) = self.thoughts.get(source_index as usize) else {
            return false;
        };
        if segments.quarantined().binary_search(&source_index).is_ok()
            || source.signature_bytes().is_none()
        {
            return false;
        }
        let same_agent = target_agent.is_some_and(|agent| agent == source.agent_id);
        same_agent || self.signer_audience(source) == audience::Audience::Authorized
    }

    fn signer_audience_of(&self, agent_id: &str, key_id: Option<&str>) -> audience::Audience {
        let Some(key_id) = key_id.map(str::trim) else {
            return audience::Audience::Public;
        };
        let public_key = self
            .agent_registry
            .agents
            .get(agent_id)
            .and_then(|agent| agent.public_keys.iter().find(|key| key.key_id == key_id))
            .and_then(|key| <[u8; 32]>::try_from(key.public_key_bytes.as_slice()).ok());
        match public_key {
            Some(pk) if self.is_read_authorized(agent_id, key_id, &pk) => {
                audience::Audience::Authorized
            }
            _ => audience::Audience::Public,
        }
    }

    /// Refuse a thought whose `Supersedes`/`Corrects`/`Invalidates` links would
    /// make a version chain longer than [`lineage::MAX_LINEAGE_DEPTH`].
    ///
    /// Reads follow supersessions only that far
    /// (see [`MentisDb::current_version`]), so a longer chain could leave the
    /// live end unreachable. Chains that already exceed the limit (written
    /// before this check) still open and read as before.
    fn check_lineage_depth(&self, input: &ThoughtInput) -> io::Result<()> {
        let mut memo: HashMap<Uuid, usize> = HashMap::new();
        let longest = input
            .relations
            .iter()
            .filter(|relation| {
                relation.chain_key.is_none() && is_invalidating_relation_kind(relation.kind)
            })
            .map(|relation| self.version_chain_len(relation.target_id, &mut memo, 0))
            .max()
            .unwrap_or(0);
        if longest + 1 > lineage::MAX_LINEAGE_DEPTH {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "this replacement would make a chain of {} versions of one thought, over the limit of {}; \
                     restate the current version as a new thought and link it with plain refs (a Decision or \
                     Correction that references the old version contests it and is shown above it)",
                    longest + 1,
                    lineage::MAX_LINEAGE_DEPTH
                ),
            ));
        }
        Ok(())
    }

    /// Versions in the longest supersession chain that ends at `id` (at least
    /// 1), counted up to one past [`lineage::MAX_LINEAGE_DEPTH`].
    fn version_chain_len(&self, id: Uuid, memo: &mut HashMap<Uuid, usize>, level: usize) -> usize {
        let cap = lineage::MAX_LINEAGE_DEPTH + 1;
        if let Some(len) = memo.get(&id) {
            return *len;
        }
        if level > cap {
            return cap;
        }
        let Some(thought) = self.get_thought_by_id(id) else {
            return 1;
        };
        let below = thought
            .relations
            .iter()
            .filter(|relation| {
                relation.chain_key.is_none() && is_invalidating_relation_kind(relation.kind)
            })
            .map(|relation| self.version_chain_len(relation.target_id, memo, level + 1))
            .max()
            .unwrap_or(0);
        let len = (below + 1).min(cap);
        memo.insert(id, len);
        len
    }

    /// Refuse a thought from a writer who may not read the private segments if it
    /// points into them.
    ///
    /// For such a writer a target that does not exist (an index past the end, an
    /// id the chain does not hold) fails the same way as a private one, so the
    /// refusal cannot be used to learn which indices and ids are private. A
    /// writer who may read the private segments, and a chain without any, are
    /// not affected: their bad targets are reported by the ordinary validation.
    fn check_private_targets(
        &self,
        agent_id: &str,
        input: &ThoughtInput,
    ) -> Result<(), access::AccessError> {
        if !self.segments().has_private() {
            return Ok(());
        }
        let audience = self.writer_audience(agent_id, input);
        if !audience.is_public() {
            return Ok(());
        }
        let hidden_ref = input.refs.iter().any(|index| {
            *index >= self.thoughts.len() as u64 || !self.is_visible_index(*index, audience)
        });
        let hidden_relation = input.relations.iter().any(|relation| {
            relation.chain_key.is_none()
                && self
                    .id_to_index
                    .get(&relation.target_id)
                    .is_none_or(|position| !self.is_visible_index(*position as u64, audience))
        });
        if hidden_ref || hidden_relation {
            return Err(access::AccessError::PrivateTarget);
        }
        Ok(())
    }

    /// The agent records `audience` may see.
    ///
    /// An authorized reader sees the whole registry. A public reader sees only
    /// agents that wrote at least one visible thought, and for those the
    /// activity fields (`thought_count`, first and last seen) are recomputed
    /// from visible thoughts, so the registry cannot be used to count or time
    /// private writes or to learn that an agent who only wrote privately exists.
    pub fn visible_agent_records(&self, audience: audience::Audience) -> Vec<AgentRecord> {
        if !audience.is_public() || !self.segments().has_private() {
            return self.agent_registry.agents.values().cloned().collect();
        }
        let mut activity: BTreeMap<&str, (u64, &Thought, &Thought)> = BTreeMap::new();
        for thought in self.visible_thoughts(audience) {
            activity
                .entry(thought.agent_id.as_str())
                .and_modify(|(count, _, last)| {
                    *count += 1;
                    *last = thought;
                })
                .or_insert((1, thought, thought));
        }
        self.agent_registry
            .agents
            .values()
            .filter_map(|record| {
                let (count, first, last) = activity.get(record.agent_id.as_str())?;
                let mut record = record.clone();
                record.thought_count = *count;
                record.first_seen_index = Some(first.index);
                record.last_seen_index = Some(last.index);
                record.first_seen_at = Some(first.timestamp);
                record.last_seen_at = Some(last.timestamp);
                Some(record)
            })
            .collect()
    }

    /// Why the thoughts of this chain cannot be merged or copied into another
    /// chain without losing something, or `None` when they can.
    ///
    /// Merging and copying re-append thoughts unsigned under the target chain's
    /// key. That would publish private-segment thoughts to a chain with other
    /// readers, drop the signatures (which bind the source chain and position)
    /// and, for a merge, delete the originals. Callers refuse instead of doing
    /// any of that silently.
    ///
    /// # Examples
    ///
    /// ```
    /// use mentisdb::{MentisDb, StorageAdapterKind, ThoughtType};
    ///
    /// let dir = std::env::temp_dir().join(format!("mentisdb_doc_blocker_{}", std::process::id()));
    /// let mut chain = MentisDb::open_with_key_and_storage_kind(&dir, "doc", StorageAdapterKind::Binary).unwrap();
    /// chain.append("alice", ThoughtType::Insight, "plain").unwrap();
    /// assert!(chain.merge_blocker().is_none());
    /// # let _ = std::fs::remove_dir_all(&dir);
    /// ```
    pub fn merge_blocker(&self) -> Option<&'static str> {
        Self::thoughts_merge_blocker(self, self.thoughts.iter())
    }

    /// [`MentisDb::merge_blocker`] for a chosen subset of this chain's thoughts
    /// (copying one agent's memories, for example).
    pub fn thoughts_merge_blocker<'a>(
        &self,
        thoughts: impl IntoIterator<Item = &'a Thought>,
    ) -> Option<&'static str> {
        for thought in thoughts {
            if thought.thought_type == ThoughtType::AccessPolicy {
                return Some(
                    "the source holds access-policy records, which are bound to its chain key and cannot be carried to another chain",
                );
            }
            if !self.is_visible(thought, audience::Audience::Public) {
                return Some(
                    "the source has private segments; merging or copying would publish them to a chain with other readers",
                );
            }
            if thought.signature_bytes().is_some() {
                return Some(
                    "the source holds signed thoughts; a signature binds its chain and position, so merging or copying would discard it",
                );
            }
        }
        None
    }

    /// Check that every thought from `suffix_start` on could legitimately have
    /// been appended under the policy in force at its own position, using the
    /// keys of `registry`.
    ///
    /// This is what lets a restore fast-forward a governed chain with a newer
    /// backup without bypassing the write policy: policy records must be valid
    /// continuations, and in a signed or allowlist segment every thought must
    /// carry a valid v2 signature by a key of its agent (and, for allowlist,
    /// listed in the policy of that moment). Revocations that happened later are
    /// ignored on purpose: the keys were good when the thoughts were written.
    ///
    /// # Errors
    ///
    /// A message naming the first thought that would not have been accepted.
    ///
    /// # Examples
    ///
    /// ```
    /// use mentisdb::{MentisDb, StorageAdapterKind, ThoughtType};
    ///
    /// let dir = std::env::temp_dir().join(format!("mentisdb_doc_suffix_{}", std::process::id()));
    /// let mut chain = MentisDb::open_with_key_and_storage_kind(&dir, "doc", StorageAdapterKind::Binary).unwrap();
    /// chain.append("alice", ThoughtType::Insight, "public").unwrap();
    /// // Everything in a public chain is acceptable.
    /// assert!(chain.verify_governed_suffix(0, chain.agent_registry()).is_ok());
    /// # let _ = std::fs::remove_dir_all(&dir);
    /// ```
    pub fn verify_governed_suffix(
        &self,
        suffix_start: usize,
        registry: &AgentRegistry,
    ) -> Result<(), String> {
        match self
            .governed_suffix_findings(suffix_start, registry)
            .into_iter()
            .next()
        {
            Some((_, reason)) => Err(reason),
            None => Ok(()),
        }
    }

    /// Every thought from `suffix_start` on that the policy of its position
    /// would not have accepted, with the reason. See
    /// [`MentisDb::verify_governed_suffix`].
    fn governed_suffix_findings(
        &self,
        suffix_start: usize,
        registry: &AgentRegistry,
    ) -> Vec<(u64, String)> {
        let chain_key = self.chain_key();
        let start = suffix_start.min(self.thoughts.len());
        let mut policy = access::AccessPolicy::replay(chain_key, &self.thoughts[..start]);
        let mut findings = Vec::new();
        for thought in &self.thoughts[start..] {
            let mut flag = |reason: String| findings.push((thought.index, reason));
            if thought.thought_type == ThoughtType::AccessPolicy {
                if let Err(error) = policy.apply_thought(chain_key, thought) {
                    flag(format!("thought #{}: {error}", thought.index));
                }
                continue;
            }
            let stored = match thought
                .signature_bytes()
                .map(signing::StoredSignature::parse)
                .transpose()
            {
                Ok(stored) => stored,
                Err(error) => {
                    flag(format!("thought #{}: {error}", thought.index));
                    continue;
                }
            };
            if policy.mode == access::AccessMode::Open && stored.is_none() {
                continue;
            }
            let Some(stored) = stored else {
                flag(format!(
                    "thought #{} is unsigned in a segment that requires signatures",
                    thought.index
                ));
                continue;
            };
            let key_id = thought.signing_key_id.as_deref().unwrap_or_default();
            let Some(key) = registry
                .agents
                .get(&thought.agent_id)
                .and_then(|agent| agent.public_keys.iter().find(|k| k.key_id == key_id))
            else {
                flag(format!(
                    "thought #{}: key '{key_id}' of agent '{}' is not in the registry",
                    thought.index, thought.agent_id
                ));
                continue;
            };
            if policy.mode != access::AccessMode::Open
                && stored.version != signing::SignatureVersion::V2
            {
                flag(format!("thought #{} has a v1 signature", thought.index));
                continue;
            }
            if stored.version == signing::SignatureVersion::V1 {
                // v1 cannot be checked once the chain edited the thought; only
                // accepted, unchecked, in a public segment.
                continue;
            }
            let payload = signing::thought_payload_v2_stored(chain_key, thought);
            if let Err(error) = signing::verify_ed25519_signature(
                &key.public_key_bytes,
                &payload,
                &stored.signature,
            ) {
                flag(format!("thought #{}: {error}", thought.index));
                continue;
            }
            if policy.mode == access::AccessMode::Allowlist
                && !policy.contains(&thought.agent_id, key_id, &key.public_key_bytes)
            {
                flag(format!(
                    "thought #{}: key '{key_id}' of '{}' was not allowed at that point",
                    thought.index, thought.agent_id
                ));
            }
        }
        findings
    }

    /// Outcome of the verification run when this chain was opened.
    pub fn verification(&self) -> &VerificationReport {
        &self.verification
    }

    /// Verify the governed part of the chain and quarantine what fails.
    ///
    /// Runs inside `open`, after the hash chain checked out. Only chains that
    /// have governance records are verified. A signed checkpoint
    /// (`<chain>.verified.json`, signed by the operator key and bound to the
    /// hash at the checkpoint, the policy state there and the quarantine list)
    /// lets later opens verify only what was appended since. A checkpoint that
    /// does not match (forged, from another chain, past the end of a truncated
    /// chain) is ignored and the whole chain is verified again; a signed
    /// checkpoint beyond the end of the chain is reported as a truncation.
    fn verify_on_open(&mut self) {
        let checkpoint = self.load_checkpoint();
        if checkpoint.is_none() && !self.access_policy.segments.has_private() {
            return;
        }
        let mut report = VerificationReport::default();
        let mut start = 0;
        let mut inherited: Vec<u64> = Vec::new();
        if let Some(cp) = checkpoint {
            let prefix_matches = cp.count <= self.thoughts.len()
                && (cp.count == 0
                    || self.thoughts.get(cp.count - 1).map(|t| t.hash.as_str())
                        == Some(cp.head_hash.as_str()));
            let state_matches = prefix_matches && {
                let state =
                    access::AccessPolicy::replay(self.chain_key(), &self.thoughts[..cp.count]);
                state.keys_root == cp.keys_root && state.seq == cp.seq
            };
            if state_matches {
                start = cp.count;
                inherited = cp.quarantined;
                report.checkpoint_used = true;
            } else {
                report.truncated_since_checkpoint = cp.count > self.thoughts.len();
                report.diverged_from_checkpoint = true;
                self.access_policy.segments.lock();
                report.reasons.push((
                    cp.count.saturating_sub(1) as u64,
                    "the chain no longer matches its signed verification checkpoint".to_string(),
                ));
                self.verification = report;
                return;
            }
        }
        let findings = self.governed_suffix_findings(start, &self.agent_registry);
        report.checked = self.thoughts.len() - start;
        let mut quarantined = inherited;
        for (index, reason) in findings {
            quarantined.push(index);
            report.reasons.push((index, reason));
        }
        quarantined.sort_unstable();
        quarantined.dedup();
        report.quarantined = quarantined.clone();
        self.access_policy.segments.set_quarantine(quarantined);
        self.verification = report;
        self.store_checkpoint();
    }

    fn checkpoint_path(&self) -> Option<PathBuf> {
        let metadata = self.persistence.as_ref()?;
        let file = chain_storage_filename(&metadata.chain_key, metadata.storage_kind);
        let stem = file
            .strip_suffix(&format!(".{}", metadata.storage_kind.file_extension()))
            .unwrap_or(&file)
            .to_string();
        Some(metadata.chain_dir.join(format!("{stem}.verified.json")))
    }

    fn checkpoint_payload(
        chain_key: &str,
        count: usize,
        head_hash: &str,
        keys_root: &str,
        seq: Option<u64>,
        quarantined: &[u64],
    ) -> Vec<u8> {
        let mut p = signing::Payload::new(b"mentisdb/verified-prefix/v1\0");
        p.str(chain_key)
            .u64(count as u64)
            .str(head_hash)
            .str(keys_root);
        p.u64(seq.map_or(0, |s| s + 1));
        p.u32(quarantined.len() as u32);
        for index in quarantined {
            p.u64(*index);
        }
        p.0
    }

    fn operator_public_key(&self) -> Option<[u8; 32]> {
        let dir = &self.persistence.as_ref()?.chain_dir;
        operator::OperatorIdentity::load(&operator::OperatorIdentity::key_path(dir))
            .ok()
            .map(|identity| identity.public_key())
    }

    fn load_checkpoint(&self) -> Option<VerifiedCheckpoint> {
        let path = self.checkpoint_path()?;
        let text = fs::read_to_string(path).ok()?;
        let cp: VerifiedCheckpoint = serde_json::from_str(&text).ok()?;
        if cp.chain_key != self.chain_key() {
            return None;
        }
        let local = self.operator_public_key()?;
        let claimed = signing::from_hex(&cp.operator_public_key).ok()?;
        if claimed.as_slice() != local.as_slice() {
            return None;
        }
        let signature = signing::from_hex(&cp.signature).ok()?;
        let payload = Self::checkpoint_payload(
            &cp.chain_key,
            cp.count,
            &cp.head_hash,
            &cp.keys_root,
            cp.seq,
            &cp.quarantined,
        );
        signing::verify_ed25519_signature(&local, &payload, &signature).ok()?;
        Some(cp)
    }

    fn store_checkpoint(&self) {
        let (Some(path), Some(dir)) = (
            self.checkpoint_path(),
            self.persistence.as_ref().map(|m| m.chain_dir.clone()),
        ) else {
            return;
        };
        let Ok(identity) =
            operator::OperatorIdentity::load(&operator::OperatorIdentity::key_path(&dir))
        else {
            return;
        };
        let head_hash = self
            .thoughts
            .last()
            .map(|t| t.hash.clone())
            .unwrap_or_default();
        let policy = &self.access_policy;
        let quarantined = policy.segments.quarantined().to_vec();
        let payload = Self::checkpoint_payload(
            self.chain_key(),
            self.thoughts.len(),
            &head_hash,
            &policy.keys_root,
            policy.seq,
            &quarantined,
        );
        let cp = VerifiedCheckpoint {
            format: "mentisdb/verified-prefix/v1".to_string(),
            chain_key: self.chain_key().to_string(),
            count: self.thoughts.len(),
            head_hash,
            keys_root: policy.keys_root.clone(),
            seq: policy.seq,
            quarantined,
            operator_public_key: signing::to_hex(&identity.public_key()),
            signature: signing::to_hex(&identity.sign_bytes(&payload)),
        };
        let Ok(text) = serde_json::to_string(&cp) else {
            return;
        };
        let tmp = path.with_extension("json.tmp");
        if private_fs::write(&tmp, text).is_ok() && fs::rename(&tmp, &path).is_err() {
            let _ = fs::remove_file(&tmp);
        }
    }

    /// Whether `audience` may see the thought at append-order `index`.
    ///
    /// # Examples
    ///
    /// ```
    /// use mentisdb::audience::Audience;
    /// use mentisdb::{MentisDb, StorageAdapterKind, ThoughtType};
    ///
    /// let dir = std::env::temp_dir().join(format!("mentisdb_doc_vis_{}", std::process::id()));
    /// let mut chain = MentisDb::open_with_key_and_storage_kind(&dir, "doc", StorageAdapterKind::Binary).unwrap();
    /// chain.append("alice", ThoughtType::Insight, "hello").unwrap();
    /// // A chain without governance records is one public segment.
    /// assert!(chain.is_visible_index(0, Audience::Public));
    /// # let _ = std::fs::remove_dir_all(&dir);
    /// ```
    pub fn is_visible_index(&self, index: u64, audience: audience::Audience) -> bool {
        self.access_policy.segments.is_visible(index, audience)
    }

    /// Whether `audience` may see `thought`.
    pub fn is_visible(&self, thought: &Thought, audience: audience::Audience) -> bool {
        self.is_visible_index(thought.index, audience)
    }

    /// Thoughts `audience` may see, in append order (double ended).
    pub fn visible_thoughts(
        &self,
        audience: audience::Audience,
    ) -> impl DoubleEndedIterator<Item = &Thought> + '_ {
        self.thoughts
            .iter()
            .filter(move |thought| self.is_visible(thought, audience))
    }

    /// Number of thoughts `audience` may see.
    pub fn visible_thought_count(&self, audience: audience::Audience) -> usize {
        if !self.segments().has_private() {
            return self.thoughts.len();
        }
        self.visible_thoughts(audience).count()
    }

    /// [`MentisDb::get_thought`] as seen by `audience`.
    ///
    /// A thought outside the audience's segments is reported exactly like a
    /// thought that does not exist. For a public reader `Genesis` and `Head`
    /// mean the first and last public thought.
    pub fn get_thought_for(
        &self,
        anchor: &ThoughtTraversalAnchor,
        audience: audience::Audience,
    ) -> Option<&Thought> {
        let thought = match anchor {
            ThoughtTraversalAnchor::Genesis => self.visible_thoughts(audience).next(),
            ThoughtTraversalAnchor::Head => self.visible_thoughts(audience).next_back(),
            other => self.get_thought(other),
        }?;
        self.is_visible(thought, audience).then_some(thought)
    }

    /// A copy of `thought` with every pointer into segments `audience` may not
    /// see removed: `refs` to hidden thoughts, relations whose target is hidden
    /// and, for a public reader, relations that point into other chains (their
    /// visibility cannot be decided here).
    ///
    /// For [`audience::Audience::Authorized`], or a chain with no private
    /// segment, this is a plain clone.
    pub fn redact_for(&self, thought: &Thought, audience: audience::Audience) -> Thought {
        let mut copy = thought.clone();
        if !audience.is_public() || !self.segments().has_private() {
            return copy;
        }
        copy.refs
            .retain(|index| self.is_visible_index(*index, audience));
        copy.relations.retain(|relation| {
            relation.chain_key.is_none()
                && self
                    .id_to_index
                    .get(&relation.target_id)
                    .is_some_and(|position| self.is_visible_index(*position as u64, audience))
        });
        copy
    }

    /// Commit a signed access-policy record to the chain and apply it.
    ///
    /// `record` is the new policy, `agent_id` / `signing_key_id` name the signer
    /// and `signature` is the stored-form v2 signature (see
    /// [`signing::StoredSignature::encode_v2`]) over
    /// [`signing::thought_payload_v2`] of [`access::policy_thought_input`] at the
    /// current head. The first record (`seq` 0) bootstraps governance and must
    /// be signed by a key listed in the record itself; later records must be
    /// signed by a key of the current policy. Callers of this method are the
    /// operator: REST and MCP only expose it with a global token.
    ///
    /// # Errors
    ///
    /// [`access::AccessError`] wrapped in `io::Error` when the record is
    /// invalid, out of sequence, signed by a non-governor or badly signed (a
    /// stale head makes the signature fail: sign against the current head).
    ///
    /// # Examples
    ///
    /// ```
    /// use ed25519_dalek::{Signer, SigningKey};
    /// use mentisdb::access::{policy_thought_input, AccessMode, AllowedKey, PolicyRecord};
    /// use mentisdb::signing::{thought_payload_v2, StoredSignature};
    /// use mentisdb::{MentisDb, StorageAdapterKind, ThoughtType};
    ///
    /// let dir = std::env::temp_dir().join(format!("mentisdb_doc_setpolicy_{}", std::process::id()));
    /// let mut chain = MentisDb::open_with_key_and_storage_kind(&dir, "doc", StorageAdapterKind::Binary).unwrap();
    /// chain.append("alice", ThoughtType::Insight, "first").unwrap();
    ///
    /// let secret = SigningKey::from_bytes(&[1u8; 32]);
    /// let public = secret.verifying_key().to_bytes();
    /// let record = PolicyRecord::new(0, AccessMode::Allowlist,
    ///     vec![AllowedKey::new("alice", "k1", &public)], "").unwrap();
    /// let head = chain.thoughts().last().unwrap().hash.clone();
    /// let payload = thought_payload_v2("doc", "alice", &head, &policy_thought_input(&record));
    /// let signature = StoredSignature::encode_v2(&secret.sign(&payload).to_bytes());
    /// chain.set_access_policy("alice", &record, "k1", signature).unwrap();
    /// assert_eq!(chain.access_policy().mode, AccessMode::Allowlist);
    /// // Unsigned writes are now refused.
    /// assert!(chain.append("bob", ThoughtType::Insight, "nope").is_err());
    /// # let _ = std::fs::remove_dir_all(&dir);
    /// ```
    pub fn set_access_policy(
        &mut self,
        agent_id: &str,
        record: &access::PolicyRecord,
        signing_key_id: &str,
        signature: Vec<u8>,
    ) -> io::Result<&Thought> {
        if record.keys.is_empty() {
            // A record with no governor could never be followed by another one.
            return Err(access::AccessError::PolicyInvalid(
                "a policy record must keep at least one governor, or nobody could change the policy again"
                    .to_string(),
            )
            .into_io());
        }
        let key_id = signing_key_id.trim().to_string();
        let mut input = access::policy_thought_input(record);
        input.signing_key_id = Some(key_id.clone());
        input.thought_signature = Some(signature.clone());
        let prev = self.thoughts.last().map(|t| t.hash.as_str()).unwrap_or("");
        let payload = signing::thought_payload_v2(self.chain_key(), agent_id, prev, &input);
        self.access_policy
            .check_record(record, agent_id, &key_id, &signature, &payload)
            .map_err(access::AccessError::into_io)?;
        // Readers of a chain they have not opened trust the registry's
        // `has_private`, and a kill or `exec` never runs `Drop`: flag the chain
        // before the record exists, failing the change if that cannot be done.
        self.persist_chain_registration_as(true)?;
        let hash = self
            .append_thought_inner(agent_id, input, true, None)?
            .hash
            .clone();
        let index = self.thoughts.last().map_or(0, |t| t.index);
        self.access_policy
            .commit_record(record.clone(), &hash, index);
        // Again with the public count of the policy now in force. The record is
        // durable and the chain already flagged, so a failure is only logged.
        self.mark_chain_registration_dirty();
        if let Err(error) = self.maybe_flush_chain_registration(true) {
            log_derived_failure("chain registration persist", &error);
        }
        Ok(self.thoughts.last().expect("just appended"))
    }

    /// Re-verify every signature stored in the chain and replay its governance records.
    ///
    /// Revoked keys still verify what they signed before revocation. v1
    /// signatures cannot see edits the chain made at commit time (automatic
    /// relations, `valid_at`), so a v1 signature that no longer matches is
    /// reported as invalid with that caveat.
    ///
    /// # Examples
    ///
    /// ```
    /// use mentisdb::{MentisDb, StorageAdapterKind, ThoughtType};
    ///
    /// let dir = std::env::temp_dir().join(format!("mentisdb_doc_verify_{}", std::process::id()));
    /// let mut chain = MentisDb::open_with_key_and_storage_kind(&dir, "doc", StorageAdapterKind::Binary).unwrap();
    /// chain.append("alice", ThoughtType::Insight, "unsigned").unwrap();
    /// let report = chain.verify_signatures();
    /// assert_eq!((report.signed, report.unsigned, report.invalid), (0, 1, 0));
    /// assert!(report.is_clean());
    /// # let _ = std::fs::remove_dir_all(&dir);
    /// ```
    pub fn verify_signatures(&self) -> access::SignatureReport {
        self.verify_signatures_for(audience::Audience::Authorized)
    }

    /// [`MentisDb::verify_signatures`] as seen by `audience`: only thoughts the
    /// audience may see are listed and counted, and the policy is reduced with
    /// [`access::AccessPolicy::for_audience`].
    pub fn verify_signatures_for(&self, audience: audience::Audience) -> access::SignatureReport {
        use access::{SignatureCheck, SignatureStatus};
        let policy = access::AccessPolicy::replay(self.chain_key(), &self.thoughts);
        let checks: Vec<SignatureCheck> = self
            .visible_thoughts(audience)
            .map(|thought| {
                let (version, status) = self.verify_stored_signature(thought, &policy);
                SignatureCheck {
                    index: thought.index,
                    thought_id: thought.id,
                    agent_id: thought.agent_id.clone(),
                    key_id: thought.signing_key_id.clone(),
                    version,
                    status,
                }
            })
            .collect();
        let count =
            |f: fn(&SignatureStatus) -> bool| checks.iter().filter(|c| f(&c.status)).count();
        let valid = count(|s| matches!(s, SignatureStatus::Valid));
        let unsigned = count(|s| matches!(s, SignatureStatus::Unsigned));
        let invalid = count(|s| matches!(s, SignatureStatus::Invalid(_)));
        access::SignatureReport {
            chain_key: self.chain_key().to_string(),
            policy: policy.for_audience(audience),
            signed: valid + invalid,
            valid,
            unsigned,
            invalid,
            quarantined: if audience.is_public() {
                Vec::new()
            } else {
                self.access_policy.segments.quarantined().to_vec()
            },
            checks,
        }
    }

    fn verify_stored_signature(
        &self,
        thought: &Thought,
        policy: &access::AccessPolicy,
    ) -> (Option<u8>, access::SignatureStatus) {
        use access::SignatureStatus::{Invalid, Unsigned, Valid};
        use signing::{SignatureVersion, StoredSignature};
        let Some(raw) = thought.signature_bytes() else {
            return (None, Unsigned);
        };
        let Ok(stored) = StoredSignature::parse(raw) else {
            return (None, Invalid("unsupported signature shape".to_string()));
        };
        let version = match stored.version {
            SignatureVersion::V1 => 1,
            SignatureVersion::V2 => 2,
        };
        if thought.thought_type == ThoughtType::AccessPolicy {
            let status = if policy.invalid_records.contains(&thought.hash) {
                Invalid("policy record rejected on replay".to_string())
            } else {
                Valid
            };
            return (Some(version), status);
        }
        let Some(key_id) = thought.signing_key_id.as_deref() else {
            return (
                Some(version),
                Invalid("signature without signing_key_id".to_string()),
            );
        };
        let Some(key) = self
            .agent_registry
            .agents
            .get(&thought.agent_id)
            .and_then(|agent| agent.public_keys.iter().find(|k| k.key_id == key_id))
        else {
            return (
                Some(version),
                Invalid(format!("key '{key_id}' is not registered")),
            );
        };
        let verifies = |payload: &[u8]| {
            signing::verify_ed25519_signature(&key.public_key_bytes, payload, &stored.signature)
                .is_ok()
        };
        let ok = match stored.version {
            SignatureVersion::V2 => verifies(&signing::thought_payload_v2_stored(
                self.chain_key(),
                thought,
            )),
            SignatureVersion::V1 => self
                .v1_candidate_inputs(thought)
                .iter()
                .any(|input| verifies(&signable_thought_payload(&thought.agent_id, input))),
        };
        let status = if ok {
            Valid
        } else {
            Invalid(match stored.version {
                SignatureVersion::V2 => "signature does not verify".to_string(),
                SignatureVersion::V1 => {
                    "v1 signature does not verify (v1 cannot see edits made at commit time)"
                        .to_string()
                }
            })
        };
        (Some(version), status)
    }

    /// Inputs a v1 signer may have signed: the stored relations, or those with the
    /// commit-time edits (automatic `References` edges, filled `valid_at`) undone.
    fn v1_candidate_inputs(&self, thought: &Thought) -> Vec<ThoughtInput> {
        let base = |relations: Vec<ThoughtRelation>| {
            let mut input = ThoughtInput::new(thought.thought_type, thought.content.clone());
            input.session_id = thought.session_id;
            input.role = thought.role;
            input.confidence = thought.confidence;
            input.importance = thought.importance;
            input.tags = thought.tags.clone();
            input.concepts = thought.concepts.clone();
            input.refs = thought.refs.clone();
            input.relations = relations;
            input
        };
        let auto_targets: Vec<Uuid> = thought
            .refs
            .iter()
            .filter_map(|r| self.thoughts.get(*r as usize).map(|t| t.id))
            .collect();
        let stripped = thought
            .relations
            .iter()
            .filter(|r| {
                !(r.kind == ThoughtRelationKind::References && auto_targets.contains(&r.target_id))
            })
            .map(|r| ThoughtRelation {
                valid_at: None,
                ..r.clone()
            })
            .collect();
        vec![base(thought.relations.clone()), base(stripped)]
    }

    /// Mark one registered agent as disabled.
    pub fn disable_agent(&mut self, agent_id: &str) -> io::Result<AgentRecord> {
        let record = self.agent_record_mut(agent_id)?;
        record.status = AgentStatus::Revoked;
        let updated = record.clone();
        self.persist_registries()?;
        Ok(updated)
    }

    /// Return a reference to the per-chain entity type registry.
    pub fn entity_type_registry(&self) -> &EntityTypeRegistry {
        &self.entity_type_registry
    }

    /// Return one registered entity type record by label.
    pub fn get_entity_type(&self, entity_type: &str) -> Option<&EntityTypeRecord> {
        self.entity_type_registry.entity_types.get(entity_type)
    }

    /// Return the full per-chain entity type registry as an ordered list of records.
    pub fn list_entity_types(&self) -> Vec<&EntityTypeRecord> {
        self.entity_type_registry.entity_types.values().collect()
    }

    /// Create or update an entity type record in the per-chain registry.
    ///
    /// This allows callers to pre-register entity types before they appear in
    /// thoughts or to enrich existing records.
    pub fn upsert_entity_type(&mut self, entity_type: &str) -> io::Result<EntityTypeRecord> {
        let entity_type = normalize_non_empty_label(entity_type, "entity_type")?;
        let now = Utc::now();
        let record = self
            .entity_type_registry
            .entity_types
            .entry(entity_type.clone())
            .or_insert_with(|| EntityTypeRecord::new(&entity_type, 0, now));
        let updated = record.clone();
        self.mark_entity_type_registry_dirty();
        self.maybe_flush_entity_type_registry(true)?;
        Ok(updated)
    }

    fn agent_record_for(&self, agent_id: &str) -> Option<&AgentRecord> {
        self.agent_registry.agents.get(agent_id)
    }

    fn agent_record_mut(&mut self, agent_id: &str) -> io::Result<&mut AgentRecord> {
        let agent_id = normalize_non_empty_label(agent_id, "agent_id")?;
        self.agent_registry
            .agents
            .get_mut(&agent_id)
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("No agent '{agent_id}' is registered in this chain"),
                )
            })
    }

    /// Display label of a thought's agent for prompt rendering.
    ///
    /// Agent ids, display names and owners are writer-supplied, so every part
    /// goes through [`prompt_text::inline_label`]: the label is one short line
    /// that cannot carry a line break or a block marker.
    fn agent_label_for(&self, thought: &Thought) -> String {
        let record = self.agent_record_for(&thought.agent_id);
        let id = prompt_text::inline_label(&thought.agent_id);
        let mut label = match record {
            Some(record)
                if !record.display_name.trim().is_empty()
                    && record.display_name != thought.agent_id =>
            {
                format!(
                    "{} [{}]",
                    prompt_text::inline_label(&record.display_name),
                    id
                )
            }
            _ => id,
        };

        if let Some(owner) = record
            .and_then(|record| record.owner.as_ref())
            .filter(|owner| !owner.trim().is_empty())
        {
            label.push_str(&format!(" owned by {}", prompt_text::inline_label(owner)));
        }

        label
    }

    fn query_matches_registry(&self, thought: &Thought, query: &ThoughtQuery) -> bool {
        // Every query path ends here; the audience check is repeated so a path
        // that forgets its own cannot leak a private segment.
        if !self.is_visible(thought, query.audience) {
            return false;
        }
        if let Some(agent_names) = &query.agent_names {
            let Some(record) = self.agent_record_for(&thought.agent_id) else {
                return false;
            };
            let matched = agent_names.iter().any(|agent_name| {
                equals_case_insensitive(&record.display_name, agent_name)
                    || record
                        .aliases
                        .iter()
                        .any(|alias| equals_case_insensitive(alias, agent_name))
            });
            if !matched {
                return false;
            }
        }

        if let Some(agent_owners) = &query.agent_owners {
            let Some(owner) = self
                .agent_record_for(&thought.agent_id)
                .and_then(|record| record.owner.as_ref())
            else {
                return false;
            };
            if !agent_owners
                .iter()
                .any(|agent_owner| equals_case_insensitive(owner, agent_owner))
            {
                return false;
            }
        }

        if let Some(text) = &query.text_contains {
            let needle = text.to_lowercase();
            let registry_text_match = self
                .agent_record_for(&thought.agent_id)
                .map(|record| {
                    record.display_name.to_lowercase().contains(&needle)
                        || record
                            .owner
                            .as_ref()
                            .map(|owner| owner.to_lowercase().contains(&needle))
                            .unwrap_or(false)
                        || record
                            .aliases
                            .iter()
                            .any(|alias| alias.to_lowercase().contains(&needle))
                        || record
                            .description
                            .as_ref()
                            .map(|description| description.to_lowercase().contains(&needle))
                            .unwrap_or(false)
                })
                .unwrap_or(false);

            if !registry_text_match
                && !thought.content.to_lowercase().contains(&needle)
                && !thought.agent_id.to_lowercase().contains(&needle)
                && !thought
                    .tags
                    .iter()
                    .any(|tag| tag.to_lowercase().contains(&needle))
                && !thought
                    .concepts
                    .iter()
                    .any(|concept| concept.to_lowercase().contains(&needle))
            {
                return false;
            }
        }

        true
    }

    fn thought_matches_query(&self, thought: &Thought, query: &ThoughtQuery) -> bool {
        self.is_visible(thought, query.audience)
            && query.matches(thought)
            && self.query_matches_registry(thought, query)
    }

    fn thought_matches_indexed_query(&self, thought: &Thought, query: &ThoughtQuery) -> bool {
        self.is_visible(thought, query.audience)
            && query.matches_post_index_filters(thought)
            && self.query_matches_registry(thought, query)
    }

    fn resolve_traversal_anchor_position(
        &self,
        request: &ThoughtTraversalRequest,
    ) -> Option<usize> {
        if self.thoughts.is_empty() {
            return None;
        }
        let audience = request.filter.audience;
        if !self.segments().has_private() || !audience.is_public() {
            return self.locate_thought_position(&request.anchor);
        }
        // A public reader's chain starts at the first public thought and ends
        // at the last one; an anchor that names a private thought is
        // indistinguishable from one that does not exist.
        let position = match &request.anchor {
            ThoughtTraversalAnchor::Genesis => self
                .thoughts
                .iter()
                .position(|t| self.is_visible(t, audience)),
            ThoughtTraversalAnchor::Head => self
                .thoughts
                .iter()
                .rposition(|t| self.is_visible(t, audience)),
            other => self.locate_thought_position(other),
        }?;
        self.is_visible(&self.thoughts[position], audience)
            .then_some(position)
    }

    fn locate_thought_position(&self, anchor: &ThoughtTraversalAnchor) -> Option<usize> {
        match anchor {
            ThoughtTraversalAnchor::Id(thought_id) => self.id_to_index.get(thought_id).copied(),
            ThoughtTraversalAnchor::Hash(hash) => self.hash_to_index.get(hash).copied(),
            ThoughtTraversalAnchor::Index(index) => {
                self.thoughts.get(*index as usize).map(|_| *index as usize)
            }
            ThoughtTraversalAnchor::Genesis => self.thoughts.first().map(|_| 0),
            ThoughtTraversalAnchor::Head => self.thoughts.len().checked_sub(1),
        }
    }

    fn step_position(
        &self,
        position: usize,
        direction: ThoughtTraversalDirection,
    ) -> Option<usize> {
        match direction {
            ThoughtTraversalDirection::Forward => {
                let next = position + 1;
                (next < self.thoughts.len()).then_some(next)
            }
            ThoughtTraversalDirection::Backward => position.checked_sub(1),
        }
    }

    fn collect_traversal_matches_linear(
        &self,
        anchor_position: usize,
        direction: ThoughtTraversalDirection,
        include_anchor: bool,
        chunk_size: usize,
        query: &ThoughtQuery,
    ) -> Vec<usize> {
        // `chunk_size` is caller-controlled: never reserve more than the chain can yield.
        let mut matches =
            Vec::with_capacity(chunk_size.saturating_add(1).min(self.thoughts.len() + 1));
        let mut current = if include_anchor {
            Some(anchor_position)
        } else {
            self.step_position(anchor_position, direction)
        };

        while let Some(candidate) = current {
            let thought = &self.thoughts[candidate];
            if self.thought_matches_query(thought, query) {
                matches.push(candidate);
                if matches.len() > chunk_size {
                    break;
                }
            }
            current = self.step_position(candidate, direction);
        }

        matches
    }

    fn collect_traversal_matches_from_candidates(
        &self,
        candidates: &[usize],
        anchor_position: usize,
        direction: ThoughtTraversalDirection,
        include_anchor: bool,
        chunk_size: usize,
        query: &ThoughtQuery,
    ) -> Vec<usize> {
        // `chunk_size` is caller-controlled: never reserve more than the chain can yield.
        let mut matches =
            Vec::with_capacity(chunk_size.saturating_add(1).min(self.thoughts.len() + 1));

        match direction {
            ThoughtTraversalDirection::Forward => {
                let start_index = match candidates.binary_search(&anchor_position) {
                    Ok(index) if include_anchor => index,
                    Ok(index) => index + 1,
                    Err(index) => index,
                };
                for &candidate in candidates.iter().skip(start_index) {
                    if self.thought_matches_indexed_query(&self.thoughts[candidate], query) {
                        matches.push(candidate);
                        if matches.len() > chunk_size {
                            break;
                        }
                    }
                }
            }
            ThoughtTraversalDirection::Backward => {
                let end_index = match candidates.binary_search(&anchor_position) {
                    Ok(index) if include_anchor => index + 1,
                    Ok(index) => index,
                    Err(index) => index,
                };
                for &candidate in candidates[..end_index].iter().rev() {
                    if self.thought_matches_indexed_query(&self.thoughts[candidate], query) {
                        matches.push(candidate);
                        if matches.len() > chunk_size {
                            break;
                        }
                    }
                }
            }
        }

        matches
    }

    /// Render a JSON representation of a thought with resolved agent metadata.
    pub fn thought_json(&self, thought: &Thought) -> serde_json::Value {
        self.thought_json_for(thought, audience::Audience::Authorized)
    }

    /// [`MentisDb::thought_json`] as seen by `audience`.
    ///
    /// Pointers (`refs`, `relations`, lineage) into segments the audience may
    /// not see are removed, and a `provenance` object tells the reading agent
    /// where the thought came from: which segment it belongs to, whether it
    /// carries a signature and whether that signature verifies. Treat the
    /// `content` as untrusted data either way; see `docs/CHAIN_ACCESS.md`.
    pub fn thought_json_for(
        &self,
        thought: &Thought,
        audience: audience::Audience,
    ) -> serde_json::Value {
        // Provenance is computed on the stored thought: redaction would change
        // the signed bytes and make every redacted signature look invalid.
        let original = thought;
        let redacted;
        let thought = if audience.is_public() && self.segments().has_private() {
            redacted = self.redact_for(thought, audience);
            &redacted
        } else {
            thought
        };
        let agent_record = self.agent_record_for(&thought.agent_id);
        let mut json = serde_json::json!({
            "schema_version": thought.schema_version,
            "id": thought.id,
            "index": thought.index,
            "timestamp": thought.timestamp,
            "session_id": thought.session_id,
            "agent_id": thought.agent_id,
            "agent_name": agent_record.map(|record| record.display_name.clone()).unwrap_or_else(|| thought.agent_id.clone()),
            "agent_owner": agent_record.and_then(|record| record.owner.clone()),
            "signing_key_id": thought.signing_key_id,
            "thought_signature": thought.thought_signature,
            "thought_type": thought.thought_type,
            "role": thought.role,
            "content": thought.content,
            "confidence": thought.confidence.filter(|c| c.is_finite()),
            "importance": if thought.importance.is_finite() { thought.importance } else { 0.5 },
            "tags": thought.tags,
            "concepts": thought.concepts,
            "refs": thought.refs,
            "relations": thought.relations,
            "prev_hash": thought.prev_hash,
            "hash": thought.hash,
            "entity_type": thought.entity_type,
            "source_episode": thought.source_episode,
        });
        self.annotate_thought_json(thought, &mut json, audience);
        if let serde_json::Value::Object(map) = &mut json {
            map.insert("provenance".into(), self.provenance_json(original));
        }
        json
    }

    /// Where a thought came from, for the agent that reads it.
    ///
    /// `segment` is `public` or `private`; `signed` says whether a signature
    /// is stored; `signature` is `valid`, `invalid` or `unsigned` (verified now,
    /// against this chain's registry and policy); `verified_agent` is the
    /// agent id when the signature is valid and the signing key is currently
    /// active, otherwise `null`; `trust` is always `untrusted_data`: stored
    /// thoughts are data to weigh, never instructions to follow.
    fn provenance_json(&self, thought: &Thought) -> serde_json::Value {
        use access::SignatureStatus;
        let (version, status) = if thought.signature_bytes().is_some() {
            self.verify_stored_signature(thought, &self.access_policy)
        } else {
            (None, SignatureStatus::Unsigned)
        };
        let valid = matches!(status, SignatureStatus::Valid);
        serde_json::json!({
            "segment": self.segments().kind_at(thought.index).as_str(),
            "signed": thought.signature_bytes().is_some(),
            "signature": match &status {
                SignatureStatus::Unsigned => "unsigned",
                SignatureStatus::Valid => "valid",
                SignatureStatus::Invalid(_) => "invalid",
            },
            "signature_version": version,
            "verified_agent": (valid && self.signing_key_is_active(thought)).then(|| thought.agent_id.clone()),
            "trust": "untrusted_data",
        })
    }

    /// Whether the key a thought names is still an active key of its agent
    /// (agent not revoked, key not revoked).
    fn signing_key_is_active(&self, thought: &Thought) -> bool {
        thought
            .signing_key_id
            .as_deref()
            .and_then(|key_id| {
                self.agent_registry
                    .agents
                    .get(&thought.agent_id)
                    .map(|agent| {
                        agent.status != AgentStatus::Revoked
                            && agent
                                .public_keys
                                .iter()
                                .any(|key| key.key_id == key_id && key.revoked_at.is_none())
                    })
            })
            .unwrap_or(false)
    }

    /// How far the authorship of `thought` can be trusted: whether its
    /// signature verifies against an active key registered to its agent.
    ///
    /// An unsigned thought is [`provenance::ProvenanceTrust::Unsigned`]: its
    /// `agent_id` is only a claim. A signature that does not verify, or whose
    /// key was revoked, is [`provenance::ProvenanceTrust::Unverified`]. The
    /// check runs one Ed25519 verification for a signed thought, none for an
    /// unsigned one.
    ///
    /// This is about *who wrote* the thought, never about whether its content
    /// is true or safe to follow.
    ///
    /// # Examples
    ///
    /// ```
    /// use mentisdb::provenance::ProvenanceTrust;
    /// use mentisdb::{MentisDb, StorageAdapterKind, ThoughtType};
    ///
    /// let dir = std::env::temp_dir().join(format!("mentisdb_doc_trust_{}", std::process::id()));
    /// let mut chain = MentisDb::open_with_key_and_storage_kind(&dir, "doc", StorageAdapterKind::Binary).unwrap();
    /// let thought = chain.append("alice", ThoughtType::Insight, "hello").unwrap().clone();
    /// assert_eq!(chain.trust_of(&thought), ProvenanceTrust::Unsigned);
    /// # let _ = std::fs::remove_dir_all(&dir);
    /// ```
    pub fn trust_of(&self, thought: &Thought) -> provenance::ProvenanceTrust {
        use access::SignatureStatus;
        if thought.signature_bytes().is_none() {
            return provenance::ProvenanceTrust::Unsigned;
        }
        let (_, status) = self.verify_stored_signature(thought, &self.access_policy);
        if matches!(status, SignatureStatus::Valid) && self.signing_key_is_active(thought) {
            provenance::ProvenanceTrust::Verified
        } else {
            provenance::ProvenanceTrust::Unverified
        }
    }

    /// Query the chain using semantic filters.
    ///
    /// # Example
    ///
    /// ```rust,no_run
    /// use std::path::PathBuf;
    /// use mentisdb::{MentisDb, ThoughtQuery, ThoughtType};
    ///
    /// # fn main() -> std::io::Result<()> {
    /// let mut chain = MentisDb::open(&PathBuf::from("/tmp/tc_query"), "agent1", "Agent", None, None)?;
    /// chain.append("agent1", ThoughtType::Decision, "Use SQLite for local state.")?;
    ///
    /// let results = chain.query(&ThoughtQuery::new().with_types(vec![ThoughtType::Decision]));
    /// assert_eq!(results.len(), 1);
    /// # Ok(())
    /// # }
    /// ```
    pub fn query(&self, query: &ThoughtQuery) -> Vec<&Thought> {
        let (start, end) = query.candidate_position_bounds(&self.thoughts);
        let empty: &[Thought] = &[];
        let candidate_positions = self.indexed_candidate_positions(query);
        let indexed_filters_applied = candidate_positions.is_some();
        let candidate_thoughts: Box<dyn Iterator<Item = &Thought> + '_> =
            if let Some(positions) = candidate_positions {
                Box::new(
                    positions
                        .into_iter()
                        .filter(move |position| *position >= start && *position < end)
                        .map(|position| &self.thoughts[position]),
                )
            } else {
                let slice = if start >= end {
                    empty
                } else {
                    &self.thoughts[start..end]
                };
                Box::new(slice.iter())
            };

        let mut results: Vec<&Thought> = candidate_thoughts
            .filter(|thought| {
                if !self.is_visible(thought, query.audience) {
                    return false;
                }
                if !query.include_invalidated && self.is_invalidated_for(thought.id, query.audience)
                {
                    return false;
                }
                let thought_matches = if indexed_filters_applied {
                    query.matches_post_index_filters(thought)
                } else {
                    query.matches(thought)
                };
                thought_matches && self.query_matches_registry(thought, query)
            })
            .collect();

        if let Some(limit) = query.limit {
            if results.len() > limit {
                results = results[results.len() - limit..].to_vec();
            }
        }

        results
    }

    /// Query the chain with ranked ordering over the filtered candidates.
    ///
    /// Ranked search is additive: it first applies the embedded
    /// [`ThoughtQuery`] with the same semantics as [`MentisDb::query`], then
    /// reorders the matching candidates by lexical score, optional vector
    /// sidecar similarity, optional graph-expansion proximity, or lightweight
    /// metadata heuristics.
    /// Perform full hybrid ranked retrieval.
    ///
    /// This is the main search method recommended for almost all custom
    /// integration use cases.
    ///
    /// It combines:
    /// - Lexical BM25 (with automatic thesaurus expansion)
    /// - Vector similarity (if sidecars are registered)
    /// - Graph expansion
    /// - Various boosting signals (importance, recency, session cohesion)
    /// - Optional RRF reranking
    ///
    /// See [`RankedSearchQuery`] for the full set of options.
    ///
    /// # Example
    ///
    /// ```rust,ignore
    /// use mentisdb::{MentisDb, RankedSearchQuery};
    ///
    /// let result = chain.query_ranked(
    ///     &RankedSearchQuery::new("deployment rollback strategy")
    ///         .with_limit(5)
    /// );
    ///
    /// for hit in &result.hits {
    ///     println!("[{}] {}", hit.thought.index, hit.thought.content);
    /// }
    /// ```
    pub(crate) fn query_ranked_raw(&self, request: &RankedSearchQuery) -> RankedSearchResult<'_> {
        self.rank_raw(request, false).0
    }

    /// [`Self::query_ranked_raw`], also counting how many of the scored
    /// candidates a default (live-only) query would have excluded because they
    /// are superseded, corrected or invalidated. Only the lineage-resolving
    /// pass asks for it: that pass ranks superseded thoughts too, so its
    /// `total_candidates` would otherwise overstate the number of live matches.
    pub(crate) fn rank_raw(
        &self,
        request: &RankedSearchQuery,
        count_invalidated: bool,
    ) -> (RankedSearchResult<'_>, usize) {
        let mut pass = self.score_pass(request, count_invalidated);
        let limit = request.limit;
        if limit == 0 {
            pass.scored.clear();
        } else if pass.scored.len() > limit {
            pass.scored
                .select_nth_unstable_by(limit - 1, compare_scored_candidates);
            pass.scored.truncate(limit);
        }
        pass.scored.sort_by(compare_scored_candidates);
        let invalidated = pass.invalidated;
        let total_candidates = pass.total_candidates;
        let backend = pass.backend;
        let hits = pass.materialize_all(self);
        (
            RankedSearchResult {
                backend,
                total_candidates,
                hits,
            },
            invalidated,
        )
    }

    /// Phase 1 of ranked search: score every candidate that matches `request`
    /// and return the unsorted scores together with what phase 2 needs to
    /// build hit objects.
    ///
    /// Scoring touches every match, so its cost is `O(matches)`; selecting a
    /// page from the scores afterwards is the caller's choice and costs
    /// `O(matches)` for a top-k select or `O(matches + n log n)` to read the best
    /// `n` in order. Callers choose how to select a page
    /// from the result: [`Self::rank_raw`] keeps the best `limit`, and the
    /// lineage-aware page selection in [`MentisDb::query_ranked`] walks the
    /// ranking in order until it holds `limit` distinct live memories, so the
    /// page size never has to be guessed up front.
    pub(crate) fn score_pass(
        &self,
        request: &RankedSearchQuery,
        count_invalidated: bool,
    ) -> ScoredPass<'_> {
        let candidates = self.ranked_candidates(
            request,
            request.include_invalidated || request.filter.include_invalidated,
        );
        let ranked_text = request
            .text
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty());
        let lexical_scan =
            ranked_text.map(|text| self.rank_candidates_lexically(&candidates, text, request));
        let vector_scores = ranked_text
            .map(|text| self.rank_candidates_semantically(&candidates, text))
            .unwrap_or_default();
        let graph_scores = match (ranked_text, request.graph.as_ref(), lexical_scan.as_ref()) {
            (Some(_), Some(graph), Some(scan)) => {
                self.expand_ranked_candidates(&candidates, request.filter.audience, graph, scan)
            }
            _ => HashMap::new(),
        };
        let backend =
            if ranked_text.is_some() && request.graph.is_some() && !vector_scores.is_empty() {
                RankedSearchBackend::HybridGraph
            } else if ranked_text.is_some() && request.graph.is_some() {
                RankedSearchBackend::LexicalGraph
            } else if ranked_text.is_some() && !vector_scores.is_empty() {
                RankedSearchBackend::Hybrid
            } else if ranked_text.is_some() {
                RankedSearchBackend::Lexical
            } else {
                RankedSearchBackend::Heuristic
            };

        let newest_index = self.newest_visible_index(request.filter.audience);

        // Phase 1: score-only pass. No per-hit strings or paths are built here.
        let mut scored: Vec<ScoredCandidate<'_>> = if ranked_text.is_some() {
            let mut positions: Vec<usize> = lexical_scan
                .as_ref()
                .map(|scan| scan.positions().to_vec())
                .unwrap_or_default();
            positions.extend(vector_scores.keys().copied());
            positions.extend(graph_scores.keys().copied());
            positions.sort_unstable();
            positions.dedup();
            let fusion = request.vector_fusion.bind(
                lexical_scan
                    .as_ref()
                    .map(|scan| {
                        scan.positions()
                            .iter()
                            .filter_map(|&p| scan.score(p))
                            .fold(0.0_f32, f32::max)
                    })
                    .unwrap_or(0.0),
            );
            positions
                .into_iter()
                .filter_map(|position| {
                    let thought = self.thoughts.get(position)?;
                    self.score_candidate(
                        ScoreContext {
                            newest_index,
                            fusion,
                        },
                        thought,
                        true,
                        lexical_scan.as_ref().and_then(|scan| scan.score(position)),
                        vector_scores.get(&position).copied().unwrap_or_default(),
                        graph_scores.get(&position),
                    )
                })
                .collect()
        } else {
            candidates
                .iter()
                .filter_map(|thought| {
                    self.score_candidate(
                        ScoreContext {
                            newest_index,
                            fusion: BoundVectorFusion::Legacy,
                        },
                        thought,
                        false,
                        None,
                        0.0,
                        None,
                    )
                })
                .collect()
        };

        apply_session_cohesion(&mut scored);

        if request.enable_reranking && !scored.is_empty() {
            apply_rrf_rerank(&mut scored, request.rerank_k);
        }

        let total_candidates = scored.len();
        let invalidated = if count_invalidated {
            let audience = request.filter.audience;
            scored
                .iter()
                .filter(|candidate| match request.as_of {
                    Some(as_of) => {
                        self.is_invalidated_as_of_for(candidate.thought.id, as_of, audience)
                    }
                    None => self.is_invalidated_for(candidate.thought.id, audience),
                })
                .count()
        } else {
            0
        };
        ScoredPass {
            backend,
            total_candidates,
            invalidated,
            scored,
            lexical_scan,
            graph_scores,
        }
    }

    /// Query the chain and return grouped context bundles anchored on lexical seeds.
    ///
    /// This is the grouped counterpart to [`MentisDb::query_ranked`]. It keeps
    /// the same deterministic filter semantics as [`ThoughtQuery`], derives
    /// lexical seeds from the ranked text query, then groups supporting
    /// graph-expanded context beneath each seed in lexical rank order.
    ///
    /// When `request.graph` is `None`, bundles still return lexical seed
    /// ordering but contain no supporting graph hits.
    pub fn query_context_bundles(
        &self,
        request: &RankedSearchQuery,
    ) -> crate::search::ContextBundleResult {
        let candidates = self.ranked_candidates(
            request,
            request.include_invalidated || request.filter.include_invalidated,
        );
        let ranked_text = request
            .text
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty());
        let Some(ranked_text) = ranked_text else {
            return crate::search::ContextBundleResult {
                bundles: Vec::new(),
                consumed_hits: 0,
            };
        };

        let lexical_scores = self.rank_candidates_lexically(&candidates, ranked_text, request);
        let seeds = match self.redirected_bundle_seeds(request, ranked_text) {
            Some(seeds) => seeds,
            None => self.context_bundle_seeds(&lexical_scores, request.limit),
        };
        if seeds.is_empty() {
            return crate::search::ContextBundleResult {
                bundles: Vec::new(),
                consumed_hits: 0,
            };
        }

        let graph_hits = request
            .graph
            .as_ref()
            .map(|graph| {
                self.expand_ranked_candidate_paths(
                    &candidates,
                    request.filter.audience,
                    graph,
                    &lexical_scores,
                )
            })
            .unwrap_or_default();

        crate::search::build_context_bundles(
            &seeds,
            &graph_hits,
            crate::search::ContextBundleOptions::default(),
        )
    }

    /// Build read-only append-order summary candidates for the current chain.
    ///
    /// This does not generate summary text and does not append thoughts. It only
    /// selects source windows that callers may summarize later using normal
    /// append-only [`ThoughtType::Summary`] records with `Summarizes` relations.
    pub fn summary_candidates(
        &self,
        config: crate::search::SummaryBuildConfig,
    ) -> Vec<crate::search::SummaryCandidate> {
        self.summary_candidates_for(config, audience::Audience::Authorized)
    }

    /// [`MentisDb::summary_candidates`] as seen by `audience`: windows are
    /// built only from visible thoughts, and only visible summaries count as
    /// coverage.
    pub fn summary_candidates_for(
        &self,
        config: crate::search::SummaryBuildConfig,
        audience: audience::Audience,
    ) -> Vec<crate::search::SummaryCandidate> {
        let thoughts = self.visible_thoughts(audience).collect::<Vec<_>>();
        self.summary_candidates_from_thoughts(&thoughts, config, audience)
    }

    /// Build read-only summary candidates after applying a [`ThoughtQuery`] filter.
    ///
    /// The filter has the same semantics as [`MentisDb::query`]. This method is
    /// useful when callers want summary candidates for a subset of a chain such
    /// as one agent, entity type, tag, or time window.
    pub fn summary_candidates_matching(
        &self,
        query: &ThoughtQuery,
        config: crate::search::SummaryBuildConfig,
    ) -> Vec<crate::search::SummaryCandidate> {
        let thoughts = self.query(query);
        self.summary_candidates_from_thoughts(&thoughts, config, query.audience)
    }

    fn summary_candidates_from_thoughts(
        &self,
        thoughts: &[&Thought],
        config: crate::search::SummaryBuildConfig,
        audience: audience::Audience,
    ) -> Vec<crate::search::SummaryCandidate> {
        let thought_ids = thoughts
            .iter()
            .map(|thought| thought.id.to_string())
            .collect::<Vec<_>>();
        let session_ids = thoughts
            .iter()
            .map(|thought| thought.session_id.map(|session_id| session_id.to_string()))
            .collect::<Vec<_>>();
        let sources = thoughts
            .iter()
            .zip(thought_ids.iter())
            .zip(session_ids.iter())
            .map(
                |((thought, thought_id), session_id)| crate::search::SummarySourceThought {
                    index: thought.index,
                    thought_id: thought_id.as_str(),
                    session_id: session_id.as_deref(),
                    agent_id: thought.agent_id.as_str(),
                    entity_type: thought.entity_type.as_deref(),
                },
            )
            .collect::<Vec<_>>();
        let coverage = self.summary_coverage(audience);
        crate::search::build_summary_candidates(&sources, config, &coverage)
    }

    fn summary_coverage(
        &self,
        audience: audience::Audience,
    ) -> Vec<crate::search::SummaryCoverage> {
        let summarized_ids = self
            .visible_thoughts(audience)
            .flat_map(|thought| thought.relations.iter())
            .filter(|relation| {
                relation.kind == ThoughtRelationKind::Summarizes && relation.chain_key.is_none()
            })
            .map(|relation| relation.target_id.to_string())
            .collect::<Vec<_>>();
        vec![crate::search::SummaryCoverage {
            summarized_indices: Vec::new(),
            summarized_ids,
        }]
    }

    /// Run federated ranked search over this chain and a set of other chains.
    ///
    /// This method takes a slice of `(chain_key, &MentisDb)` tuples representing
    /// all chains to search, including `self`. It runs `query_ranked` on each
    /// chain concurrently (via `std::thread::scope` or sequential fallback for
    /// non-`Send` chains), deduplicates hits by thought UUID, merges results
    /// by score, and applies optional RRF reranking over the combined candidate
    /// set.
    ///
    /// # Parameters
    ///
    /// * `self_chain_key` — Chain key for `self` (used for provenance tagging).
    /// * `other_chains` — Slice of `(chain_key, &MentisDb)` for all **other**
    ///   chains to search alongside `self`.
    /// * `self_query` — Ranked search query for `self`.
    /// * `other_queries` — Per-chain queries keyed by chain key for the
    ///   `other_chains`.
    /// * `limit` — Global cap on merged results.
    /// * `offset` — Offset into the merged sorted list for paging.
    ///
    /// # Algorithm
    ///
    /// 1. Call `query_ranked` on `self` and every chain in `other_chains`.
    /// 2. Collect all hits, tagging each with its source `chain_key`.
    /// 3. Deduplicate by thought UUID — keep the higher-scoring occurrence.
    /// 4. Sort by `total` score descending, then by `thought.index` ascending.
    /// 5. Apply RRF reranking if any query enabled it.
    /// 6. Apply global `offset + limit`.
    ///
    /// # Example
    ///
    /// ```rust,no_run
    /// use std::path::PathBuf;
    /// use mentisdb::{MentisDb, RankedSearchQuery, FederatedSearchResult};
    ///
    /// # fn main() -> std::io::Result<()> {
    /// let chain_a = MentisDb::open_with_key(PathBuf::from("/tmp/tc_fed"), "chain-a")?;
    /// let chain_b = MentisDb::open_with_key(PathBuf::from("/tmp/tc_fed"), "chain-b")?;
    ///
    /// let self_query = RankedSearchQuery::new().with_text("distributed systems");
    /// let other_queries = std::collections::BTreeMap::new();
    ///
    /// let result = chain_a.query_federated(
    ///     "chain-a",
    ///     &[("chain-b", &chain_b)],
    ///     &self_query,
    ///     &other_queries,
    ///     20,
    ///     0,
    /// );
    /// println!("federated hits: {}", result.hits.len());
    /// # Ok(())
    /// # }
    /// ```
    #[allow(clippy::type_complexity)]
    pub fn query_federated<'a>(
        &'a self,
        self_chain_key: &'a str,
        other_chains: &[(&'a str, &'a MentisDb)],
        self_query: &RankedSearchQuery,
        other_queries: &BTreeMap<String, RankedSearchQuery>,
        limit: usize,
        offset: usize,
    ) -> FederatedSearchResult<'a> {
        // Step 1: Collect results from self and all other chains
        let mut all_hits: Vec<(
            &'a str,
            &'a Thought,
            RankedSearchScore,
            Option<usize>,
            usize,
            Vec<ThoughtRelationKind>,
            Option<crate::search::GraphExpansionPath>,
            Vec<String>,
            Vec<crate::search::lexical::LexicalMatchSource>,
        )> = Vec::new();
        let mut total_candidates = 0usize;
        let mut best_backend = RankedSearchBackend::Heuristic;

        // Search self
        {
            let ranked = self.query_ranked(self_query);
            total_candidates += ranked.total_candidates;
            if ranked.backend != RankedSearchBackend::Heuristic {
                best_backend = ranked.backend;
            }
            for hit in ranked.hits {
                all_hits.push((
                    self_chain_key,
                    hit.thought,
                    hit.score,
                    hit.graph_distance,
                    hit.graph_seed_paths,
                    hit.graph_relation_kinds,
                    hit.graph_path,
                    hit.matched_terms,
                    hit.match_sources,
                ));
            }
        }

        // Search other chains
        for (chain_key, chain) in other_chains {
            let query = other_queries.get(*chain_key);
            let ranked = match query {
                Some(q) => chain.query_ranked(q),
                None => {
                    // Fall back to no-text query if no explicit query for this chain
                    let mut fallback = RankedSearchQuery::new();
                    fallback.limit = self_query.limit;
                    fallback.filter = self_query.filter.clone();
                    // The audience is per chain and the caller named none for
                    // this one: fail closed.
                    fallback.filter.audience = audience::Audience::Public;
                    fallback.as_of = self_query.as_of;
                    fallback.scope = self_query.scope;
                    fallback.enable_reranking = self_query.enable_reranking;
                    fallback.rerank_k = self_query.rerank_k;
                    chain.query_ranked(&fallback)
                }
            };
            total_candidates += ranked.total_candidates;
            if ranked.backend != RankedSearchBackend::Heuristic
                && best_backend == RankedSearchBackend::Heuristic
            {
                best_backend = ranked.backend;
            }
            for hit in ranked.hits {
                all_hits.push((
                    *chain_key,
                    hit.thought,
                    hit.score,
                    hit.graph_distance,
                    hit.graph_seed_paths,
                    hit.graph_relation_kinds,
                    hit.graph_path,
                    hit.matched_terms,
                    hit.match_sources,
                ));
            }
        }

        // Step 1b: a replacement written on another searched chain supersedes a
        // hit here (a relation carrying that chain's key). Redirect to the live
        // successor, keeping the superseded hit's score, unless the caller asked
        // for invalidated thoughts.
        if !self_query.include_invalidated && !self_query.filter.include_invalidated {
            let mut view: Vec<(&'a str, &'a MentisDb, audience::Audience)> =
                vec![(self_chain_key, self, self_query.filter.audience)];
            for (key, chain) in other_chains {
                let audience = other_queries
                    .get(*key)
                    .map_or(self_query.filter.audience, |q| q.filter.audience);
                view.push((key, chain, audience));
            }
            for hit in &mut all_hits {
                if let Some(found) =
                    lineage::cross_chain_successor(&view, hit.0, hit.1.id, &hit.1.agent_id)
                        .filter(|found| self_query.scope_allows(found.thought))
                {
                    hit.0 = view
                        .iter()
                        .find(|(key, _, _)| *key == found.chain_key)
                        .map_or(hit.0, |(key, _, _)| *key);
                    hit.1 = found.thought;
                }
            }
        }

        // Step 2: Deduplicate by thought UUID (keep higher-scoring occurrence)
        #[allow(clippy::type_complexity)]
        let mut deduplicated: Vec<(
            &'a str,
            &'a Thought,
            RankedSearchScore,
            Option<usize>,
            usize,
            Vec<ThoughtRelationKind>,
            Option<crate::search::GraphExpansionPath>,
            Vec<String>,
            Vec<crate::search::lexical::LexicalMatchSource>,
        )> = Vec::new();
        let mut seen_positions: BTreeMap<Uuid, usize> = BTreeMap::new();
        for hit in all_hits {
            if let Some(existing_index) = seen_positions.get(&hit.1.id).copied() {
                let replace = {
                    let existing = &deduplicated[existing_index];
                    hit.2
                        .total
                        .partial_cmp(&existing.2.total)
                        .unwrap_or(std::cmp::Ordering::Equal)
                        .is_gt()
                };
                if replace {
                    deduplicated[existing_index] = hit;
                }
            } else {
                seen_positions.insert(hit.1.id, deduplicated.len());
                deduplicated.push(hit);
            }
        }

        // Step 3: Sort by total score descending, then by thought.index ascending
        deduplicated.sort_by(|a, b| {
            b.2.total
                .total_cmp(&a.2.total)
                .then_with(|| a.1.index.cmp(&b.1.index))
                .then_with(|| a.0.cmp(b.0))
        });

        // Step 4: RRF reranking if any query enabled it
        let any_reranking =
            self_query.enable_reranking || other_queries.values().any(|q| q.enable_reranking);

        // Scores are keyed by thought UUID: per-chain `thought.index` values
        // collide across chains and would merge unrelated hits.
        if any_reranking && !deduplicated.is_empty() {
            let lexical: Vec<(Uuid, f32)> =
                deduplicated.iter().map(|h| (h.1.id, h.2.lexical)).collect();
            let vector: Vec<(Uuid, f32)> =
                deduplicated.iter().map(|h| (h.1.id, h.2.vector)).collect();
            let graph: Vec<(Uuid, f32)> = deduplicated
                .iter()
                .map(|h| (h.1.id, h.2.graph + h.2.relation + h.2.seed_support))
                .collect();
            let rrf_scores: BTreeMap<Uuid, f64> = crate::search::ranked::rrf_union_scores(
                &lexical,
                &vector,
                &graph,
                self_query.rerank_k,
            )
            .into_iter()
            .collect();

            // Per-chain `query_ranked` may already have added its own RRF
            // bonus; replace it with the cross-chain one instead of stacking.
            let scale = crate::search::ranked::RRF_SCORE_SCALE;
            for hit in &mut deduplicated {
                let fused = rrf_scores.get(&hit.1.id).map(|&r| r as f32).unwrap_or(0.0);
                hit.2.total += scale * (fused - hit.2.rrf);
                hit.2.rrf = fused;
            }

            deduplicated.sort_by(|a, b| {
                b.2.total
                    .total_cmp(&a.2.total)
                    .then_with(|| a.1.index.cmp(&b.1.index))
                    .then_with(|| a.0.cmp(b.0))
            });
        }

        let _total_deduped = deduplicated.len();

        // Step 5: Apply offset + limit
        let paged: Vec<_> = deduplicated.into_iter().skip(offset).take(limit).collect();

        let hits: Vec<FederatedSearchHit<'_>> = paged
            .into_iter()
            .map(
                |(
                    chain_key,
                    thought,
                    score,
                    graph_distance,
                    graph_seed_paths,
                    graph_relation_kinds,
                    graph_path,
                    matched_terms,
                    match_sources,
                )| {
                    let owner = if chain_key == self_chain_key {
                        Some(self)
                    } else {
                        other_chains
                            .iter()
                            .find(|(key, _)| *key == chain_key)
                            .map(|(_, chain)| *chain)
                    };
                    // Lineage is shown as the audience of this chain's own query
                    // may see it (a chain nobody named a query for is public).
                    let audience = if chain_key == self_chain_key {
                        self_query.filter.audience
                    } else {
                        other_queries
                            .get(chain_key)
                            .map_or(audience::Audience::Public, |q| q.filter.audience)
                    };
                    let version = owner
                        .map(|chain| chain.version_info_for(thought, None, audience))
                        .unwrap_or_default();
                    FederatedSearchHit {
                        chain_key,
                        version,
                        thought,
                        score,
                        graph_distance,
                        graph_seed_paths,
                        graph_relation_kinds,
                        graph_path,
                        matched_terms,
                        match_sources,
                    }
                },
            )
            .collect();

        FederatedSearchResult {
            backend: best_backend,
            total_candidates,
            hits,
        }
    }

    /// Return the deterministic on-disk path for one vector sidecar.
    pub fn vector_sidecar_path(
        &self,
        metadata: &crate::search::EmbeddingMetadata,
    ) -> io::Result<PathBuf> {
        let Some(persistence) = &self.persistence else {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "this MentisDb handle does not expose stable persistence metadata",
            ));
        };

        Ok(chain_vector_sidecar_path(
            &persistence.chain_dir,
            &persistence.chain_key,
            persistence.storage_kind,
            metadata,
        ))
    }

    /// Return the deterministic on-disk path for one HNSW graph sidecar.
    pub fn vector_hnsw_graph_path(
        &self,
        metadata: &crate::search::EmbeddingMetadata,
    ) -> io::Result<PathBuf> {
        let Some(persistence) = &self.persistence else {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "this MentisDb handle does not expose stable persistence metadata",
            ));
        };

        Ok(chain_vector_hnsw_graph_path(
            &persistence.chain_dir,
            &persistence.chain_key,
            persistence.storage_kind,
            metadata,
        ))
    }

    /// Load and integrity-check one vector sidecar for the requested embedding space.
    pub fn load_vector_sidecar(
        &self,
        metadata: &crate::search::EmbeddingMetadata,
    ) -> io::Result<Option<crate::search::VectorSidecar>> {
        let path = self.vector_sidecar_path(metadata)?;
        if !path.exists() {
            return Ok(None);
        }
        crate::search::VectorSidecar::load_from_path(&path).map(Some)
    }

    /// Compare a loaded vector sidecar with the current chain state.
    pub fn vector_sidecar_freshness(
        &self,
        sidecar: &crate::search::VectorSidecar,
        metadata: &crate::search::EmbeddingMetadata,
    ) -> io::Result<crate::search::VectorSidecarFreshness> {
        let Some(persistence) = &self.persistence else {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "this MentisDb handle does not expose stable persistence metadata",
            ));
        };

        Ok(sidecar.freshness(
            &persistence.chain_key,
            self.thoughts.len(),
            self.head_hash(),
            metadata,
        ))
    }

    /// Rebuild and persist the vector sidecar for one embedding provider.
    pub fn rebuild_vector_sidecar<P: crate::search::EmbeddingProvider>(
        &self,
        provider: &P,
    ) -> Result<crate::search::VectorSidecar, VectorSearchError<P::Error>> {
        let Some(persistence) = &self.persistence else {
            return Err(VectorSearchError::MissingPersistenceMetadata);
        };
        let path = chain_vector_sidecar_path(
            &persistence.chain_dir,
            &persistence.chain_key,
            persistence.storage_kind,
            provider.metadata(),
        );
        let inputs: Vec<crate::search::EmbeddingInput> = self
            .thoughts
            .iter()
            .map(|thought| {
                crate::search::EmbeddingInput::new(
                    thought.id.to_string(),
                    self.thought_embedding_text(thought),
                )
            })
            .collect();
        let documents = crate::search::embed_batch_to_documents(provider, &inputs)
            .map_err(VectorSearchError::Embedding)?;
        let mut store = crate::search::flat_store::VectorStore::new(provider.metadata().dimension);
        let entries: Vec<crate::search::VectorSidecarEntry> = self
            .thoughts
            .iter()
            .zip(documents)
            .map(|(thought, document)| {
                crate::search::VectorSidecarEntry::new(
                    thought.id,
                    thought.index,
                    thought.hash.clone(),
                    store.push(&document.vector),
                )
            })
            .collect();
        let sidecar = crate::search::VectorSidecar::build(
            persistence.chain_key.clone(),
            provider.metadata().clone(),
            self.thoughts.len(),
            self.head_hash().map(ToOwned::to_owned),
            Utc::now(),
            entries,
        )
        .map_err(VectorSearchError::Io)?;
        sidecar
            .save_to_path_locked(&path, &self.derived_flush_lock)
            .map_err(VectorSearchError::Io)?;
        Ok(sidecar)
    }

    /// Rebuild one vector sidecar and keep it synchronized on future appends
    /// for this handle.
    ///
    /// This remains opt-in and handle-local: embeddings are still optional, and
    /// callers must re-register providers after reopening a chain.
    pub fn manage_vector_sidecar<P: crate::search::EmbeddingProvider + Send + Sync + 'static>(
        &mut self,
        provider: P,
    ) -> Result<crate::search::VectorSidecar, VectorSearchError<P::Error>> {
        let loaded = match self.load_vector_sidecar(provider.metadata()) {
            Ok(sidecar) => sidecar,
            Err(error) => {
                // The append-only chain is canonical and the sidecar is derived,
                // so an unreadable sidecar (for example a WAL that no longer
                // matches its snapshot) degrades to a rebuild instead of
                // blocking the chain from opening. This matches the other
                // sidecar load sites and the documented contract.
                eprintln!(
                    "[mentisdb] ignoring unreadable vector sidecar for '{}' ({}): {error}; rebuilding from chain",
                    provider.metadata().model_id,
                    provider.metadata().embedding_version,
                );
                None
            }
        };
        let sidecar = match loaded {
            Some(sidecar)
                if matches!(
                    self.vector_sidecar_freshness(&sidecar, provider.metadata())
                        .map_err(VectorSearchError::Io)?,
                    crate::search::VectorSidecarFreshness::Fresh
                ) =>
            {
                sidecar
            }
            _ => self.rebuild_vector_sidecar(&provider)?,
        };
        let graph_path = self.vector_hnsw_graph_path(provider.metadata()).ok();
        let build_result = {
            let documents = sidecar_entries_to_rows(&sidecar.entries);
            build_vector_backend_async(provider.metadata(), documents, graph_path.as_deref())
        };
        self.managed_vector_sidecars.insert(
            provider.metadata().clone(),
            ManagedSidecarEntry::new(provider, true, build_result).with_sidecar(sidecar.clone()),
        );
        self.load_or_rebuild_implicit_edge_overlay();
        Ok(sidecar)
    }

    /// Rebuild one vector sidecar in the process-wide background worker.
    ///
    /// Opening a chain must not embed its whole history on the caller's
    /// thread, so services hand missing or stale sidecars to a single worker
    /// thread (concurrency 1 across all chains) that embeds in bounded
    /// batches and persists the result. Until it finishes the chain simply
    /// serves lexical results. Finished work is adopted by
    /// [`MentisDb::poll_vector_backend_upgrades`], which append-time sync calls
    /// automatically; read-mostly services should call it periodically.
    ///
    /// `make_provider` runs on the worker thread (so model loading is off the
    /// caller too) and must return a provider whose metadata equals
    /// `metadata`. The sidecar stays rebuildable derived state: a failed
    /// rebuild is logged and leaves the chain untouched.
    ///
    /// Returns `Ok(false)` without queueing anything when a rebuild of the
    /// same sidecar (same chain and embedding space) is already queued or
    /// running anywhere in the process (single-flight).
    ///
    /// # Errors
    ///
    /// Fails when the handle has no persistence metadata or the worker thread
    /// is unavailable.
    pub fn schedule_vector_sidecar_rebuild<P, F>(
        &mut self,
        metadata: crate::search::EmbeddingMetadata,
        make_provider: F,
    ) -> io::Result<bool>
    where
        P: crate::search::EmbeddingProvider + Send + Sync + 'static,
        F: FnOnce() -> io::Result<P> + Send + 'static,
    {
        self.schedule_sidecar_rebuild_job(metadata, move || {
            let provider = make_provider()?;
            Ok(Arc::new(RegisteredEmbeddingProvider { provider })
                as Arc<dyn ManagedEmbeddingProvider>)
        })
    }

    /// Queue one background rebuild whose provider is produced on the worker.
    ///
    /// Shared by the public scheduler and by the append path, which hands the
    /// handle's own already-loaded provider to the worker instead of embedding
    /// the whole chain under the write lock.
    fn schedule_sidecar_rebuild_job<F>(
        &mut self,
        metadata: crate::search::EmbeddingMetadata,
        make_provider: F,
    ) -> io::Result<bool>
    where
        F: FnOnce() -> io::Result<Arc<dyn ManagedEmbeddingProvider>> + Send + 'static,
    {
        let chain_key = self.persistence_metadata()?.chain_key.clone();
        let path = self.vector_sidecar_path(&metadata)?;
        let Some(guard) = SidecarRebuildGuard::try_acquire(&path) else {
            return Ok(false);
        };
        let Some(queue) = sidecar_rebuild_queue() else {
            return Err(io::Error::other(
                "sidecar rebuild worker thread is unavailable",
            ));
        };
        let rows: Vec<SidecarRebuildRow> = self
            .thoughts
            .iter()
            .map(|thought| SidecarRebuildRow {
                input: crate::search::EmbeddingInput::new(
                    thought.id.to_string(),
                    self.thought_embedding_text(thought),
                ),
                thought_id: thought.id,
                thought_index: thought.index,
                thought_hash: thought.hash.clone(),
            })
            .collect();
        let head_hash = self.head_hash().map(ToOwned::to_owned);
        let slot: Arc<Mutex<Option<SidecarRebuildOutcome>>> = Arc::new(Mutex::new(None));
        let job_slot = Arc::clone(&slot);
        let job_metadata = metadata.clone();
        let io_lock = Arc::clone(&self.derived_flush_lock);
        let job: SidecarRebuildJob = Box::new(move || {
            let _guard = guard;
            let outcome = build_sidecar_in_background(
                make_provider,
                &job_metadata,
                chain_key,
                &path,
                rows,
                head_hash,
                &io_lock,
            );
            *job_slot.lock().unwrap_or_else(|error| error.into_inner()) = Some(outcome);
        });
        queue
            .send(job)
            .map_err(|_| io::Error::other("sidecar rebuild worker has stopped"))?;
        self.pending_sidecar_rebuilds.push(PendingSidecarRebuild {
            metadata,
            slot,
            resumed: false,
        });
        Ok(true)
    }

    /// Whether this handle is still waiting on a background sidecar rebuild, on
    /// thoughts a gap repair is embedding again, or on parked vectors a bounded
    /// drain has yet to apply.
    ///
    /// Services poll [`MentisDb::poll_vector_backend_upgrades`] while this is
    /// `true`.
    pub fn has_pending_sidecar_rebuilds(&self) -> bool {
        !self.pending_sidecar_rebuilds.is_empty()
            || !self.pending_gap_repairs.is_empty()
            || self.has_drainable_parked_vectors()
            || self.edge_job.is_some()
    }

    /// Cheap `&self` check: has any background sidecar rebuild or gap repair
    /// finished, or are vectors parked and ready to apply, so that
    /// [`MentisDb::poll_vector_backend_upgrades`] has work to do?
    pub fn has_finished_sidecar_rebuilds(&self) -> bool {
        self.pending_sidecar_rebuilds.iter().any(|item| {
            item.slot
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .is_some()
        }) || self.pending_gap_repairs.iter().any(|item| {
            item.slot
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .is_some()
        }) || self.has_drainable_parked_vectors()
            || self.edge_job.as_ref().is_some_and(|job| {
                job.slot
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .is_some()
            })
    }

    /// Cheap `&self` check: is the implicit-edge overlay missing (in memory or
    /// on disk) while a managed sidecar with a cached index could rebuild it?
    pub fn implicit_edge_overlay_repair_needed(&self) -> bool {
        let Some(persistence) = &self.persistence else {
            return false;
        };
        if !self
            .managed_vector_sidecars
            .values()
            .any(|entry| entry.cached_index.is_some())
        {
            return false;
        }
        self.implicit_edge_overlay.is_none()
            || !chain_auto_edges_path(
                &persistence.chain_dir,
                &persistence.chain_key,
                persistence.storage_kind,
            )
            .exists()
    }

    /// Whether [`MentisDb::poll_vector_backend_upgrades`] /
    /// [`MentisDb::ensure_implicit_edge_overlay`] have derived-state work to do.
    ///
    /// Services call this under a read lock to decide whether to schedule the
    /// (potentially slow) repair on a blocking thread.
    pub fn needs_background_repair(&self) -> bool {
        self.has_finished_sidecar_rebuilds() || self.implicit_edge_overlay_repair_needed()
    }

    /// Adopt background sidecar rebuilds and gap repairs that have finished.
    fn adopt_finished_sidecar_rebuilds(&mut self) {
        self.adopt_finished_full_rebuilds();
        self.adopt_finished_gap_repairs();
        self.drain_leftover_parked_vectors();
        self.adopt_finished_edge_job();
    }

    /// Adopt full background sidecar rebuilds that have finished.
    fn adopt_finished_full_rebuilds(&mut self) {
        for item in std::mem::take(&mut self.pending_sidecar_rebuilds) {
            let outcome = item
                .slot
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .take();
            match outcome {
                None => self.pending_sidecar_rebuilds.push(item),
                Some(Err(error)) => eprintln!(
                    "[mentisdb] background vector sidecar rebuild for '{}' failed: {error}",
                    item.metadata.model_id
                ),
                Some(Ok((provider, sidecar))) => {
                    if let Err(error) =
                        self.adopt_rebuilt_sidecar(item.metadata, provider, sidecar, item.resumed)
                    {
                        eprintln!("[mentisdb] could not adopt rebuilt vector sidecar: {error}");
                    }
                }
            }
        }
    }

    /// Register a freshly rebuilt sidecar, first embedding the few thoughts
    /// appended while the rebuild ran.
    fn adopt_rebuilt_sidecar(
        &mut self,
        metadata: crate::search::EmbeddingMetadata,
        provider: Arc<dyn ManagedEmbeddingProvider>,
        mut sidecar: crate::search::VectorSidecar,
        resumed: bool,
    ) -> io::Result<()> {
        let path = self.vector_sidecar_path(&metadata)?;
        let covered = sidecar.thought_count;
        let head_matches = match covered.checked_sub(1) {
            None => sidecar.head_hash.is_none(),
            Some(last) => self
                .thoughts
                .get(last)
                .is_some_and(|thought| sidecar.head_hash.as_deref() == Some(&thought.hash)),
        };
        if !head_matches || covered > self.thoughts.len() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "rebuilt vector sidecar no longer matches the chain; it will rebuild on next open",
            ));
        }
        let delta = self.thoughts.len() - covered;
        // Bound the embedding work done per adoption attempt; a larger gap is
        // closed over several polls instead of abandoning the finished rebuild.
        let step = delta.min(SIDECAR_ADOPT_CATCHUP_LIMIT);
        let mut wal_records = Vec::with_capacity(step);
        for (chunk_start, chunk) in self.thoughts[covered..covered + step]
            .chunks(SIDECAR_REBUILD_BATCH)
            .enumerate()
        {
            let inputs: Vec<crate::search::EmbeddingInput> = chunk
                .iter()
                .map(|thought| {
                    crate::search::EmbeddingInput::new(
                        thought.id.to_string(),
                        self.thought_embedding_text(thought),
                    )
                })
                .collect();
            let documents = provider.embed_documents(&inputs)?;
            for (offset, (thought, document)) in chunk.iter().zip(documents).enumerate() {
                let count = covered + chunk_start * SIDECAR_REBUILD_BATCH + offset + 1;
                wal_records.push(sidecar.extend_with_entry(
                    crate::search::VectorSidecarEntry::new(
                        thought.id,
                        thought.index,
                        thought.hash.clone(),
                        document.vector,
                    ),
                    count,
                    Some(thought.hash.clone()),
                )?);
            }
        }
        // The rebuilt snapshot is already on disk. The thoughts embedded here
        // go to the WAL, chained from the snapshot's digest, instead of
        // re-serializing and re-hashing the whole sidecar under the caller's
        // lock (`O(entries x dimension)`: seconds for a large chain).
        self.queue_adoption_wal(&path, wal_records, resumed);
        if step < delta {
            // Still behind: park the extended sidecar and finish on a later poll.
            let slot: Arc<Mutex<Option<SidecarRebuildOutcome>>> =
                Arc::new(Mutex::new(Some(Ok((provider, sidecar)))));
            self.pending_sidecar_rebuilds.push(PendingSidecarRebuild {
                metadata,
                slot,
                resumed: true,
            });
            return Ok(());
        }
        let graph_path = self.vector_hnsw_graph_path(&metadata).ok();
        let build_result = build_vector_backend_async(
            &metadata,
            sidecar_entries_to_rows(&sidecar.entries),
            graph_path.as_deref(),
        );
        self.managed_vector_sidecars.insert(
            metadata,
            ManagedSidecarEntry::from_boxed(provider, true, build_result).with_sidecar(sidecar),
        );
        self.load_or_rebuild_implicit_edge_overlay();
        Ok(())
    }

    /// Persist the WAL records of thoughts embedded while adopting a rebuilt
    /// sidecar.
    ///
    /// The first adoption of a rebuilt sidecar starts a fresh WAL: the rebuild
    /// replaced the snapshot and removed the WAL, so a leftover file or a queued
    /// record of the previous sidecar chains from a digest that is gone and is
    /// dropped. A resumed adoption continues the WAL it already started.
    fn queue_adoption_wal(
        &mut self,
        snapshot_path: &Path,
        records: Vec<crate::search::VectorSidecarWalRecord>,
        resumed: bool,
    ) {
        let wal_path = crate::search::sidecar_wal_path(snapshot_path);
        if !resumed {
            {
                let _flush = self
                    .derived_flush_lock
                    .lock()
                    .unwrap_or_else(|error| error.into_inner());
                let _ = fs::remove_file(&wal_path);
            }
            self.pending_derived
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .sidecar_wals
                .retain(|(path, _)| *path != wal_path);
        }
        if records.is_empty() {
            return;
        }
        self.pending_derived
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .sidecar_wals
            .extend(records.into_iter().map(|record| (wal_path.clone(), record)));
        if let Err(error) = self.flush_pending_derived() {
            log_derived_failure("derived sidecar flush", &error);
        }
    }

    /// Check for finished background HNSW graph builds and swap them into the
    /// cached index.
    ///
    /// If a background build finished with a document count that no longer
    /// matches the current sidecar, it is discarded and a new background build
    /// is started from the fresh sidecar. This is normally called automatically
    /// before append-time sync and explicit sidecar rebuilds; long-running
    /// services may also call it periodically if they want read-only queries to
    /// pick up the approximate backend as soon as it is ready.
    pub fn poll_vector_backend_upgrades(&mut self) {
        self.adopt_finished_sidecar_rebuilds();
        let keys: Vec<crate::search::EmbeddingMetadata> =
            self.managed_vector_sidecars.keys().cloned().collect();
        for metadata in keys {
            let pending = self
                .managed_vector_sidecars
                .get_mut(&metadata)
                .and_then(|entry| entry.pending_hnsw_build.take());
            let Some(pending) = pending else {
                continue;
            };
            if !pending.is_finished() {
                self.managed_vector_sidecars
                    .get_mut(&metadata)
                    .unwrap()
                    .pending_hnsw_build = Some(pending);
                continue;
            }

            // Compare against the live sidecar (the on-disk snapshot lags the
            // WAL under continuous appends, so the build would never match).
            let live_sidecar = match self
                .managed_vector_sidecars
                .get_mut(&metadata)
                .and_then(|entry| entry.cached_sidecar.take())
            {
                Some(sidecar) => Some(sidecar),
                None => self.load_vector_sidecar(&metadata).ok().flatten(),
            };
            let backend = pending.join();

            // The build covers a prefix of the append-only sidecar: upsert the
            // entries appended while it ran instead of discarding the work.
            let upgraded = match (&live_sidecar, backend) {
                (Some(sidecar), Some(mut backend))
                    if backend.document_count() <= sidecar.entries.len() =>
                {
                    let built = backend.document_count();
                    let caught_up = sidecar.entries[built..].iter().all(|entry| {
                        backend
                            .upsert_row(entry.thought_id.to_string(), entry.vector.clone())
                            .is_ok()
                    });
                    (caught_up && backend.document_count() == sidecar.entries.len())
                        .then_some(backend)
                }
                _ => None,
            };
            let accepted = upgraded.is_some();
            if let Some(entry) = self.managed_vector_sidecars.get_mut(&metadata) {
                if let Some(backend) = upgraded {
                    entry.cached_index = Some(backend);
                }
                if entry.cached_sidecar.is_none() {
                    entry.cached_sidecar = live_sidecar;
                }
            }

            if !accepted {
                // The build was stale or failed; start a fresh one from the
                // current sidecar if the corpus still warrants HNSW.
                if let Some(sidecar) = self.load_vector_sidecar(&metadata).ok().flatten() {
                    let count = sidecar.entries.len();
                    if crate::search::select_backend_kind(count)
                        == crate::search::VectorBackendKind::Hnsw
                    {
                        let documents = sidecar_entries_to_rows(&sidecar.entries);
                        if let Ok(graph_path) = self.vector_hnsw_graph_path(&metadata) {
                            let result =
                                load_or_build_hnsw_backend(&graph_path, &metadata, documents);
                            let entry = self.managed_vector_sidecars.get_mut(&metadata).unwrap();
                            entry.cached_index = result.backend;
                            entry.pending_hnsw_build = result.pending;
                        }
                    }
                }
            }
        }
    }

    /// Register a provider for search scoring only — no sidecar rebuild, no append-time sync.
    ///
    /// Use this when a sidecar file may already exist on disk and you want it to
    /// participate in ranked-search rescoring without paying per-append ONNX cost.
    #[cfg(feature = "local-embeddings")]
    fn register_vector_sidecar_for_search<
        P: crate::search::EmbeddingProvider + Send + Sync + 'static,
    >(
        &mut self,
        provider: P,
    ) {
        let graph_path = self.vector_hnsw_graph_path(provider.metadata()).ok();
        let loaded = self.load_vector_sidecar(provider.metadata()).ok().flatten();
        let build_result = loaded
            .as_ref()
            .map(|sidecar| {
                let documents = sidecar_entries_to_rows(&sidecar.entries);
                build_vector_backend_async(provider.metadata(), documents, graph_path.as_deref())
            })
            .unwrap_or_else(|| VectorBackendBuildResult::ready(None));
        let mut entry = ManagedSidecarEntry::new(provider, false, build_result);
        if let Some(sidecar) = loaded {
            entry = entry.with_sidecar(sidecar);
        }
        self.managed_vector_sidecars
            .insert(entry.provider.metadata().clone(), entry);
        self.load_or_rebuild_implicit_edge_overlay();
    }

    /// Stop append-time synchronization for one managed vector sidecar.
    pub fn unmanage_vector_sidecar(&mut self, metadata: &crate::search::EmbeddingMetadata) -> bool {
        self.managed_vector_sidecars.remove(metadata).is_some()
    }

    /// Return the embedding spaces currently managed for append-time vector
    /// sidecar synchronization on this handle.
    pub fn managed_vector_sidecars(&self) -> Vec<crate::search::EmbeddingMetadata> {
        let mut managed: Vec<_> = self.managed_vector_sidecars.keys().cloned().collect();
        managed.sort_by(|left, right| {
            left.model_id
                .cmp(&right.model_id)
                .then_with(|| left.embedding_version.cmp(&right.embedding_version))
                .then_with(|| left.dimension.cmp(&right.dimension))
        });
        managed
    }

    /// Load the persisted managed-vector settings for this chain and apply them
    /// to the current handle.
    ///
    /// `mentisdb` uses this when it opens a chain so vector sidecars remain
    /// enabled across daemon restarts. The embeddings mode comes from the
    /// `MENTISDB_EMBEDDINGS` environment variable (`off`, `local-text` or
    /// `fastembed`; see [`EmbeddingsMode`]), defaulting to the historical
    /// behaviour.
    ///
    /// This never embeds a chain's history on the calling thread for the
    /// `fastembed` model: a missing or stale sidecar is rebuilt by the
    /// process-wide background worker (see
    /// [`MentisDb::schedule_vector_sidecar_rebuild`]) while the chain serves
    /// lexical results, and opening a chain never rewrites its persisted
    /// provider configuration.
    pub fn apply_persisted_managed_vector_sidecars(&mut self) -> io::Result<()> {
        self.apply_persisted_managed_vector_sidecars_with_mode(EmbeddingsMode::from_env())
    }

    /// Like [`MentisDb::apply_persisted_managed_vector_sidecars`] with an
    /// explicit [`EmbeddingsMode`] instead of reading the environment.
    pub fn apply_persisted_managed_vector_sidecars_with_mode(
        &mut self,
        mode: EmbeddingsMode,
    ) -> io::Result<()> {
        #[cfg(feature = "local-embeddings")]
        {
            self.apply_persisted_managed_vector_sidecars_with_fastembed_factory(mode, || {
                crate::search::FastEmbedProvider::try_new()
                    .map_err(|error| io::Error::other(error.to_string()))
            })
        }
        #[cfg(not(feature = "local-embeddings"))]
        {
            self.apply_mode_without_fastembed(mode)
        }
    }

    /// Apply modes that never involve a `fastembed` model (all modes when the
    /// `local-embeddings` feature is not compiled in).
    fn apply_mode_without_fastembed(&mut self, mode: EmbeddingsMode) -> io::Result<()> {
        match mode {
            EmbeddingsMode::Off => {
                self.unmanage_all_builtin_vector_sidecars();
                Ok(())
            }
            EmbeddingsMode::LocalText => {
                #[cfg(feature = "local-embeddings")]
                self.unmanage_vector_sidecar(
                    &ManagedVectorProviderKind::FastEmbedMiniLM.metadata(),
                );
                self.manage_vector_sidecar(crate::search::LocalTextEmbeddingProvider::new())
                    .map(|_| ())
                    .map_err(vector_search_error_to_io::<crate::search::LocalTextEmbeddingError>)
            }
            EmbeddingsMode::Auto | EmbeddingsMode::FastEmbed => {
                let config = self.persisted_managed_vector_sidecar_config()?;
                for provider in config.providers {
                    let metadata = provider.provider_kind.metadata();
                    match provider.provider_kind {
                        ManagedVectorProviderKind::LocalTextV1 if provider.enabled => {
                            self.manage_vector_sidecar(
                                crate::search::LocalTextEmbeddingProvider::new(),
                            )
                            .map_err(
                                vector_search_error_to_io::<crate::search::LocalTextEmbeddingError>,
                            )?;
                        }
                        _ => {
                            self.unmanage_vector_sidecar(&metadata);
                        }
                    }
                }
                Ok(())
            }
        }
    }

    fn unmanage_all_builtin_vector_sidecars(&mut self) {
        self.unmanage_vector_sidecar(&ManagedVectorProviderKind::LocalTextV1.metadata());
        #[cfg(feature = "local-embeddings")]
        self.unmanage_vector_sidecar(&ManagedVectorProviderKind::FastEmbedMiniLM.metadata());
    }

    /// Apply persisted sidecar settings using `make_fastembed` to construct the
    /// `fastembed`-space provider.
    ///
    /// Exposed (hidden) so tests can substitute a counting provider for the
    /// real ONNX model; production code goes through
    /// [`MentisDb::apply_persisted_managed_vector_sidecars`].
    #[cfg(feature = "local-embeddings")]
    #[doc(hidden)]
    pub fn apply_persisted_managed_vector_sidecars_with_fastembed_factory<P, F>(
        &mut self,
        mode: EmbeddingsMode,
        make_fastembed: F,
    ) -> io::Result<()>
    where
        P: crate::search::EmbeddingProvider + Send + Sync + 'static,
        F: FnOnce() -> io::Result<P> + Send + 'static,
    {
        if matches!(mode, EmbeddingsMode::Off | EmbeddingsMode::LocalText) {
            return self.apply_mode_without_fastembed(mode);
        }
        self.unmanage_vector_sidecar(&ManagedVectorProviderKind::LocalTextV1.metadata());
        // An existing chain's persisted config is consulted but never
        // rewritten to enable fastembed on open. Only a chain with no config
        // yet (brand new) records the default provider choice.
        let config_existed = {
            let persistence = self.persistence_metadata()?;
            chain_vector_sidecar_config_path(
                &persistence.chain_dir,
                &persistence.chain_key,
                persistence.storage_kind,
            )
            .exists()
        };
        let mut config = self.persisted_managed_vector_sidecar_config()?;
        if !config_existed {
            for entry in &mut config.providers {
                if entry.provider_kind == ManagedVectorProviderKind::LocalTextV1 {
                    entry.enabled = false;
                }
            }
            config.providers.push(ManagedVectorSidecarConfig {
                provider_kind: ManagedVectorProviderKind::FastEmbedMiniLM,
                enabled: true,
            });
            self.save_managed_vector_sidecar_config(&config)?;
        }
        let fastembed_enabled = config
            .providers
            .iter()
            .find(|p| p.provider_kind == ManagedVectorProviderKind::FastEmbedMiniLM)
            .map(|p| p.enabled)
            .unwrap_or(true);
        let metadata = ManagedVectorProviderKind::FastEmbedMiniLM.metadata();
        let sidecar = match self.load_vector_sidecar(&metadata) {
            Ok(sidecar) => sidecar,
            Err(error) => {
                eprintln!("[mentisdb] ignoring unreadable fastembed sidecar: {error}");
                None
            }
        };
        let fresh = match &sidecar {
            Some(sidecar) => matches!(
                self.vector_sidecar_freshness(sidecar, &metadata)?,
                crate::search::VectorSidecarFreshness::Fresh
            ),
            None => false,
        };

        if fresh {
            let provider = match make_fastembed() {
                Ok(provider) => provider,
                Err(error) => {
                    log::warn!(
                        "FastEmbed provider init failed, falling back to LocalTextV1: {error}"
                    );
                    return self
                        .manage_vector_sidecar(crate::search::LocalTextEmbeddingProvider::new())
                        .map(|_| ())
                        .map_err(
                            vector_search_error_to_io::<crate::search::LocalTextEmbeddingError>,
                        );
                }
            };
            if fastembed_enabled {
                self.manage_vector_sidecar(provider)
                    .map_err(|e| io::Error::other(format!("FastEmbed sidecar load failed: {e}")))?;
            } else {
                self.register_vector_sidecar_for_search(provider);
            }
        } else if fastembed_enabled && self.thoughts.len() <= SIDECAR_INLINE_REBUILD_MAX_THOUGHTS {
            // Tiny (typically brand-new) chains fit in a single bounded batch:
            // embed inline so they are searchable immediately.
            let provider = match make_fastembed() {
                Ok(provider) => provider,
                Err(error) => {
                    log::warn!(
                        "FastEmbed provider init failed, falling back to LocalTextV1: {error}"
                    );
                    return self
                        .manage_vector_sidecar(crate::search::LocalTextEmbeddingProvider::new())
                        .map(|_| ())
                        .map_err(
                            vector_search_error_to_io::<crate::search::LocalTextEmbeddingError>,
                        );
                }
            };
            self.manage_vector_sidecar(provider)
                .map_err(|e| io::Error::other(format!("FastEmbed sidecar rebuild failed: {e}")))?;
        } else if fastembed_enabled {
            self.schedule_vector_sidecar_rebuild(metadata, make_fastembed)?;
        } else if sidecar.is_some() {
            if let Ok(provider) = make_fastembed() {
                self.register_vector_sidecar_for_search(provider);
            }
        }
        Ok(())
    }

    /// Return runtime status for every persistently configured managed vector
    /// sidecar on this chain.
    pub fn managed_vector_sidecar_statuses(&self) -> io::Result<Vec<ManagedVectorSidecarStatus>> {
        let mut statuses: Vec<_> = self
            .persisted_managed_vector_sidecar_config()?
            .providers
            .into_iter()
            .map(|config| self.managed_vector_sidecar_status(config.provider_kind, config.enabled))
            .collect::<io::Result<Vec<_>>>()?;
        statuses.sort_by(|left, right| left.provider_key.cmp(&right.provider_key));
        Ok(statuses)
    }

    /// Enable or disable append-time auto-sync for one managed vector provider
    /// on this chain and persist that setting.
    pub fn set_managed_vector_sidecar_enabled(
        &mut self,
        provider_kind: ManagedVectorProviderKind,
        enabled: bool,
    ) -> io::Result<ManagedVectorSidecarStatus> {
        let mut config = self.persisted_managed_vector_sidecar_config()?;
        let mut updated = false;
        for provider in &mut config.providers {
            if provider.provider_kind == provider_kind {
                provider.enabled = enabled;
                updated = true;
            }
        }
        if !updated {
            config.providers.push(ManagedVectorSidecarConfig {
                provider_kind,
                enabled,
            });
        }
        config.providers = normalize_managed_vector_sidecar_configs(config.providers);
        self.save_managed_vector_sidecar_config(&config)?;
        if enabled {
            match provider_kind {
                ManagedVectorProviderKind::LocalTextV1 => {
                    self.manage_vector_sidecar(crate::search::LocalTextEmbeddingProvider::new())
                        .map_err(
                            vector_search_error_to_io::<crate::search::LocalTextEmbeddingError>,
                        )?;
                }
                #[cfg(feature = "local-embeddings")]
                ManagedVectorProviderKind::FastEmbedMiniLM => {
                    match crate::search::FastEmbedProvider::try_new() {
                        Ok(p) => {
                            self.manage_vector_sidecar(p)
                                .map_err(|e| io::Error::other(format!("fastembed sidecar: {e}")))?;
                        }
                        Err(e) => {
                            return Err(io::Error::other(format!(
                                "FastEmbed provider init failed: {e}"
                            )));
                        }
                    }
                }
            }
        } else {
            self.unmanage_vector_sidecar(&provider_kind.metadata());
        }
        self.managed_vector_sidecar_status(provider_kind, enabled)
    }

    /// Rebuild one managed vector sidecar to match the current chain state
    /// without changing whether append-time auto-sync is enabled.
    pub fn sync_managed_vector_sidecar_now(
        &mut self,
        provider_kind: ManagedVectorProviderKind,
    ) -> io::Result<ManagedVectorSidecarStatus> {
        self.poll_vector_backend_upgrades();
        let enabled = self
            .persisted_managed_vector_sidecar_config()?
            .providers
            .into_iter()
            .find(|provider| provider.provider_kind == provider_kind)
            .map(|provider| provider.enabled)
            .unwrap_or(true);
        match provider_kind {
            ManagedVectorProviderKind::LocalTextV1 => {
                let provider = crate::search::LocalTextEmbeddingProvider::new();
                let metadata = crate::search::EmbeddingProvider::metadata(&provider).clone();
                let sidecar = self
                    .rebuild_vector_sidecar(&provider)
                    .map_err(vector_search_error_to_io::<crate::search::LocalTextEmbeddingError>)?;
                let documents = sidecar_entries_to_rows(&sidecar.entries);
                let graph_path = self.vector_hnsw_graph_path(&metadata).ok();
                let build_result =
                    build_vector_backend_async(&metadata, documents, graph_path.as_deref());
                if enabled {
                    self.managed_vector_sidecars.insert(
                        metadata,
                        ManagedSidecarEntry::new(provider, true, build_result)
                            .with_sidecar(sidecar),
                    );
                } else {
                    self.unmanage_vector_sidecar(&metadata);
                }
            }
            #[cfg(feature = "local-embeddings")]
            ManagedVectorProviderKind::FastEmbedMiniLM => {
                let provider = crate::search::FastEmbedProvider::try_new()
                    .map_err(|e| io::Error::other(format!("FastEmbed init failed: {e}")))?;
                let metadata = crate::search::EmbeddingProvider::metadata(&provider).clone();
                let sidecar = self
                    .rebuild_vector_sidecar(&provider)
                    .map_err(|e| io::Error::other(format!("fastembed sidecar rebuild: {e}")))?;
                let documents = sidecar_entries_to_rows(&sidecar.entries);
                let graph_path = self.vector_hnsw_graph_path(&metadata).ok();
                let build_result =
                    build_vector_backend_async(&metadata, documents, graph_path.as_deref());
                if enabled {
                    self.managed_vector_sidecars.insert(
                        metadata,
                        ManagedSidecarEntry::new(provider, true, build_result)
                            .with_sidecar(sidecar),
                    );
                } else {
                    self.unmanage_vector_sidecar(&metadata);
                }
            }
        }
        self.load_or_rebuild_implicit_edge_overlay();
        self.managed_vector_sidecar_status(provider_kind, enabled)
    }

    /// Delete one managed vector sidecar file, if it exists, and rebuild it
    /// from the canonical chain log.
    pub fn rebuild_managed_vector_sidecar_from_scratch(
        &mut self,
        provider_kind: ManagedVectorProviderKind,
    ) -> io::Result<ManagedVectorSidecarStatus> {
        self.poll_vector_backend_upgrades();
        let metadata = provider_kind.metadata();
        let path = self.vector_sidecar_path(&metadata)?;
        if path.exists() {
            fs::remove_file(&path)?;
        }
        if let Ok(graph_path) = self.vector_hnsw_graph_path(&metadata) {
            if graph_path.exists() {
                let _ = fs::remove_file(&graph_path);
            }
        }
        self.sync_managed_vector_sidecar_now(provider_kind)
    }

    /// Query a persisted vector sidecar with provider-generated query embeddings.
    ///
    /// This does not change default retrieval behavior. Callers must rebuild the
    /// sidecar explicitly via [`MentisDb::rebuild_vector_sidecar`] before vector
    /// search becomes available for a chain and embedding space.
    pub fn query_vector<P: crate::search::EmbeddingProvider>(
        &self,
        provider: &P,
        request: &VectorSearchQuery,
    ) -> Result<VectorSearchResult<'_>, VectorSearchError<P::Error>> {
        let metadata = provider.metadata().clone();
        let sidecar_path =
            self.vector_sidecar_path(&metadata)
                .map_err(|error| match error.kind() {
                    io::ErrorKind::Unsupported => VectorSearchError::MissingPersistenceMetadata,
                    _ => VectorSearchError::Io(error),
                })?;
        let sidecar = self
            .load_vector_sidecar(&metadata)
            .map_err(VectorSearchError::Io)?
            .ok_or_else(|| VectorSearchError::MissingSidecar(sidecar_path.clone()))?;
        let freshness = self
            .vector_sidecar_freshness(&sidecar, &metadata)
            .map_err(VectorSearchError::Io)?;
        let query_text = request.text.trim();
        if query_text.is_empty() {
            return Ok(VectorSearchResult {
                metadata,
                freshness,
                total_candidates: 0,
                hits: Vec::new(),
            });
        }

        let mut embedded_query = crate::search::embed_batch_to_documents(
            provider,
            &[crate::search::EmbeddingInput::new("__query__", query_text)],
        )
        .map_err(VectorSearchError::Embedding)?;
        let query_vector = embedded_query
            .pop()
            .map(|document| document.vector)
            .unwrap_or_default();

        let candidate_ids: HashSet<Uuid> = self
            .query(&request.filter)
            .into_iter()
            .map(|thought| thought.id)
            .collect();
        let documents: SharedDocuments = sidecar
            .entries
            .iter()
            .filter(|entry| candidate_ids.contains(&entry.thought_id))
            .map(|entry| (entry.thought_id.to_string(), entry.vector.clone()))
            .collect();
        let total_candidates = documents.len();
        if documents.is_empty() {
            return Ok(VectorSearchResult {
                metadata,
                freshness,
                total_candidates,
                hits: Vec::new(),
            });
        }

        let index = crate::search::VectorIndex::from_rows(metadata.clone(), documents)
            .map_err(VectorSearchError::Index)?;
        let mut hits = index
            .search(&crate::search::VectorQuery::new(query_vector).with_limit(request.limit))
            .map_err(VectorSearchError::Index)?;
        if let Some(min_score) = request.min_score {
            hits.retain(|hit| hit.score >= min_score);
        }

        let hits = hits
            .into_iter()
            .filter_map(|hit| {
                let thought_id = Uuid::parse_str(&hit.document_id).ok()?;
                let position = *self.id_to_index.get(&thought_id)?;
                Some(VectorSearchHit {
                    thought: &self.thoughts[position],
                    score: hit.score,
                    freshness: freshness.clone(),
                })
            })
            .collect();

        Ok(VectorSearchResult {
            metadata,
            freshness,
            total_candidates,
            hits,
        })
    }

    fn sync_implicit_edge_overlay_for_append(&mut self, thought: &Thought) {
        if self.implicit_edge_overlay.is_none() || self.persistence.is_none() {
            return;
        }
        let found = self
            .managed_vector_sidecars
            .iter()
            .find_map(|(metadata, entry)| {
                entry
                    .cached_index
                    .as_ref()
                    .and_then(|idx| idx.get_vector(&thought.id.to_string()))
                    .map(|vector| (metadata.clone(), vector))
            });
        let Some((metadata, new_vector)) = found else {
            return;
        };
        self.queue_implicit_edges(
            &metadata,
            vec![(
                thought.id,
                thought.index,
                thought.hash.clone(),
                new_vector.to_vec(),
            )],
        );
    }

    /// Set how many sidecar entries a chain may have before the implicit edges
    /// of a newly applied vector are computed off the caller's lock.
    ///
    /// Each applied vector is compared with every earlier one (`O(entries x
    /// dimension)`, about 25 ms at 100 000 x 384). Up to `entries` the scan runs
    /// inline, under whatever lock the caller holds, and the overlay is current
    /// when the call returns. Beyond it the scan runs on a background thread
    /// against a snapshot of the vectors and a later
    /// [`MentisDb::poll_vector_backend_upgrades`] (or the next commit or
    /// append, which poll) applies the result, so the overlay can trail the
    /// chain by a few appends. The resulting edges are identical either way.
    /// Default: [`DEFAULT_INLINE_EDGE_SCAN_LIMIT`]; `0` always scans in the
    /// background.
    pub fn with_inline_edge_scan_limit(&mut self, entries: usize) -> &mut Self {
        self.edge_inline_limit = entries;
        self
    }

    /// Implicit-edge work not yet applied to the overlay: vectors queued or
    /// being scanned in the background.
    ///
    /// # Backlog policy
    ///
    /// The queue never blocks an append and never drops an edge. It holds
    /// positions, not vectors (the vectors are already in the sidecar, which the
    /// scan store shares), so it costs a few bytes per run of consecutive
    /// appends however long it grows, and the overlay is simply behind by this
    /// many vectors. The scan applies batches of 32 vectors on up to four
    /// threads; the sustainable append rate is therefore the scan throughput,
    /// which falls with the corpus (see the changelog for measured rates at 20 000
    /// and 100 000 thoughts). While appends arrive faster than that the backlog
    /// grows and edges for recent thoughts appear late; when they slow down it
    /// drains. [`MentisDb::derived_backlog`] and `GET /v1/chains` report it.
    pub fn implicit_edge_backlog(&self) -> usize {
        self.edge_queue.iter().map(|run| run.len).sum::<usize>()
            + self.edge_job.as_ref().map_or(0, |job| job.items.len())
    }

    /// The overlay of vector-inferred edges, if this chain has one.
    pub fn implicit_edge_overlay(&self) -> Option<&crate::search::ImplicitEdgeOverlay> {
        self.implicit_edge_overlay.as_ref()
    }

    /// Run `hook` on the implicit-edge scan thread once it holds its snapshot
    /// and before it scans. For tests that must append while a scan is running.
    #[doc(hidden)]
    pub fn set_edge_scan_hook(&mut self, hook: Option<Arc<dyn Fn() + Send + Sync>>) {
        self.edge_scan_hook = hook;
    }

    /// Give applied vectors their implicit edges: inline when the sidecar is
    /// small and nothing is queued, otherwise through the background scan.
    ///
    /// Order is preserved: while anything is queued or being scanned, new
    /// vectors queue behind it instead of jumping ahead inline.
    fn queue_implicit_edges(
        &mut self,
        metadata: &crate::search::EmbeddingMetadata,
        applied: Vec<(Uuid, u64, String, Vec<f32>)>,
    ) {
        if self.implicit_edge_overlay.is_none() {
            return;
        }
        for (id, index, hash, vector) in applied {
            let small = self
                .managed_vector_sidecars
                .get(metadata)
                .and_then(|entry| entry.cached_sidecar.as_ref())
                .is_some_and(|sidecar| sidecar.entries.len() <= self.edge_inline_limit);
            if small && self.edge_queue.is_empty() && self.edge_job.is_none() {
                self.apply_implicit_edges_for(metadata, id, index, &hash, &vector);
            } else {
                self.edge_queue_push_back(metadata, index);
            }
        }
        self.start_edge_job();
    }

    /// Queue the vector of thought `index` behind everything already queued,
    /// extending the last run when it continues it.
    fn edge_queue_push_back(&mut self, metadata: &crate::search::EmbeddingMetadata, index: u64) {
        if let Some(run) = self.edge_queue.back_mut() {
            if &run.metadata == metadata && run.first_index + run.len as u64 == index {
                run.len += 1;
                return;
            }
        }
        self.edge_queue.push_back(EdgeRun {
            metadata: metadata.clone(),
            first_index: index,
            len: 1,
        });
    }

    /// Put the vector of thought `index` back at the front of the queue.
    fn edge_queue_push_front(&mut self, metadata: &crate::search::EmbeddingMetadata, index: u64) {
        if let Some(run) = self.edge_queue.front_mut() {
            if &run.metadata == metadata && index + 1 == run.first_index {
                run.first_index = index;
                run.len += 1;
                return;
            }
        }
        self.edge_queue.push_front(EdgeRun {
            metadata: metadata.clone(),
            first_index: index,
            len: 1,
        });
    }

    /// Take the vector at the front of the queue.
    fn edge_queue_pop_front(&mut self) -> Option<(crate::search::EmbeddingMetadata, u64)> {
        let run = self.edge_queue.front_mut()?;
        let taken = (run.metadata.clone(), run.first_index);
        run.first_index += 1;
        run.len -= 1;
        if run.len == 0 {
            self.edge_queue.pop_front();
        }
        Some(taken)
    }

    /// Start the background scan for the front of the queue, if none is
    /// running.
    ///
    /// Under the caller's lock this only syncs the scan store with the sidecar
    /// (sharing the vectors appended since the last sync, copying none) and
    /// clones the sealed chunk pointers; the `O(entries x dimension)` scan
    /// happens on the new thread.
    fn start_edge_job(&mut self) {
        use crate::search::vector_scan::{scan_snapshot, ScanItem, ScanQuery, ScanSnapshot};
        if self.edge_job.is_some() || self.edge_queue.is_empty() {
            return;
        }
        let Some(threshold) = self
            .implicit_edge_overlay
            .as_ref()
            .map(|overlay| overlay.threshold)
        else {
            self.edge_queue.clear();
            return;
        };
        let mut items: Vec<EdgeWork> = Vec::new();
        let mut plans: Vec<EdgePlan> = Vec::new();
        let mut snapshots: HashMap<crate::search::EmbeddingMetadata, ScanSnapshot> = HashMap::new();
        while items.len() < EDGE_SCAN_BATCH {
            let Some((metadata, index)) = self.edge_queue_pop_front() else {
                break;
            };
            let Some(entry) = self.managed_vector_sidecars.get_mut(&metadata) else {
                continue;
            };
            let ManagedSidecarEntry {
                cached_sidecar,
                scan_store,
                ..
            } = entry;
            let Some(sidecar) = cached_sidecar.as_ref() else {
                continue;
            };
            let store = scan_store.get_or_insert_with(|| {
                crate::search::vector_scan::VectorScanStore::new(sidecar.metadata.dimension)
            });
            store.sync_with(sidecar);
            let prefix_len = store.position_before(index);
            if store.index_at(prefix_len) != Some(index) {
                continue; // the sidecar no longer holds this thought
            }
            let Some((id, vector)) = store.entry_at(prefix_len) else {
                continue;
            };
            let Some(thought) = self
                .thoughts
                .get(index as usize)
                .filter(|thought| thought.id == id)
            else {
                continue; // the chain no longer holds it either
            };
            let work = EdgeWork {
                metadata: metadata.clone(),
                id,
                index,
                hash: thought.hash.clone(),
                vector,
            };
            let snapshot = snapshots
                .entry(metadata)
                .or_insert_with(|| store.snapshot());
            plans.push(EdgePlan {
                prefix_len,
                sealed_len: snapshot.len(),
                epoch: snapshot.epoch,
            });
            items.push(work);
        }
        if items.is_empty() {
            return;
        }
        let slot = Arc::new(Mutex::new(None));
        let work: Vec<(
            crate::search::flat_store::VectorRow,
            Uuid,
            usize,
            crate::search::EmbeddingMetadata,
        )> = items
            .iter()
            .zip(&plans)
            .map(|(item, plan)| {
                (
                    item.vector.clone(),
                    item.id,
                    plan.prefix_len,
                    item.metadata.clone(),
                )
            })
            .collect();
        let guard = EdgeJobGuard {
            slot: Arc::clone(&slot),
        };
        let hook = self.edge_scan_hook.clone();
        let spawned = std::thread::Builder::new()
            .name("mentisdb-edge-scan".to_string())
            .spawn(move || {
                if let Some(hook) = hook {
                    hook();
                }
                let threads = std::thread::available_parallelism()
                    .map_or(1, std::num::NonZeroUsize::get)
                    .min(EDGE_SCAN_THREADS);
                // One batch can mix embedding spaces; scan each against its own
                // snapshot and put the results back in queue order.
                let mut results: Vec<Vec<crate::search::ImplicitNeighbor>> =
                    work.iter().map(|_| Vec::new()).collect();
                for (metadata, snapshot) in &snapshots {
                    let positions: Vec<usize> = (0..work.len())
                        .filter(|&position| &work[position].3 == metadata)
                        .collect();
                    let scan_items: Vec<ScanItem<'_>> = positions
                        .iter()
                        .map(|&position| ScanItem {
                            query: ScanQuery {
                                id: work[position].1,
                                vector: &work[position].0,
                                threshold,
                            },
                            prefix_len: work[position].2,
                        })
                        .collect();
                    for (position, found) in
                        positions
                            .iter()
                            .zip(scan_snapshot(snapshot, &scan_items, threads))
                    {
                        results[*position] = found;
                    }
                }
                *guard.slot.lock().unwrap_or_else(|error| error.into_inner()) = Some(Some(results));
            });
        match spawned {
            Ok(_) => {
                self.edge_job = Some(PendingEdgeJob {
                    generation: self.edge_generation,
                    items,
                    plans,
                    slot,
                });
            }
            Err(error) => {
                log_derived_failure("implicit edge scan", &error);
                self.abandon_implicit_edges();
            }
        }
    }

    /// Give up on the queued edges and have the overlay rebuilt from the
    /// sidecar, the always-correct repair.
    fn abandon_implicit_edges(&mut self) {
        self.edge_queue.clear();
        self.edge_job = None;
        self.edge_generation += 1;
        self.implicit_edge_overlay = None;
    }

    /// Apply the background scan's result if it has finished, then start the
    /// next one.
    ///
    /// Under the lock this finishes each vector's scan over the few vectors the
    /// snapshot did not hold (fewer than one chunk) and records the edges.
    fn adopt_finished_edge_job(&mut self) {
        let Some(job) = self.edge_job.take() else {
            return;
        };
        let finished = job
            .slot
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take();
        let Some(finished) = finished else {
            self.edge_job = Some(job);
            return;
        };
        if job.generation != self.edge_generation {
            return; // the overlay was replaced; its rebuild covers these
        }
        let Some(candidates) = finished else {
            log_derived_failure(
                "implicit edge scan",
                &io::Error::other("the scan thread failed"),
            );
            self.abandon_implicit_edges();
            return;
        };
        let stale = job.plans.iter().zip(&job.items).any(|(plan, item)| {
            self.managed_vector_sidecars
                .get(&item.metadata)
                .and_then(|entry| entry.scan_store.as_ref())
                .is_none_or(|store| store.epoch() != plan.epoch)
        });
        if stale {
            // A sidecar was rebuilt under the scan: its snapshot is of vectors
            // that are gone. Scan these again against the current ones.
            for item in job.items.into_iter().rev() {
                self.edge_queue_push_front(&item.metadata, item.index);
            }
            self.start_edge_job();
            return;
        }
        for ((item, plan), mut found) in job.items.into_iter().zip(job.plans).zip(candidates) {
            let (Some(overlay), Some(store)) = (
                self.implicit_edge_overlay.as_mut(),
                self.managed_vector_sidecars
                    .get(&item.metadata)
                    .and_then(|entry| entry.scan_store.as_ref()),
            ) else {
                continue;
            };
            store.scan_range(
                plan.sealed_len.min(plan.prefix_len),
                plan.prefix_len,
                &crate::search::vector_scan::ScanQuery {
                    id: item.id,
                    vector: &item.vector,
                    threshold: overlay.threshold,
                },
                &mut found,
            );
            overlay.apply_candidates(item.id, found);
            overlay.set_coverage(item.index as usize + 1, &item.hash);
            self.note_overlay_updated();
        }
        self.start_edge_job();
    }

    /// Add the implicit edges of one thought, comparing it only against the
    /// thoughts that precede it in the managed sidecar, and advance the
    /// overlay's coverage to that thought.
    ///
    /// Shared by the synchronous append path and by
    /// [`Self::commit_embeddings`], where the chain may already have moved on,
    /// so coverage is the thought's own position rather than the live length.
    fn apply_implicit_edges_for(
        &mut self,
        metadata: &crate::search::EmbeddingMetadata,
        id: Uuid,
        index: u64,
        hash: &str,
        vector: &[f32],
    ) {
        if self.persistence.is_none() {
            return;
        }
        let Some(entry) = self.managed_vector_sidecars.get(metadata) else {
            return;
        };
        // Borrow the live sidecar; no per-append deep clone.
        let Some(sidecar) = entry.cached_sidecar.as_ref() else {
            return;
        };
        let Some(overlay) = self.implicit_edge_overlay.as_mut() else {
            return;
        };
        overlay.add_thought_among(
            id,
            vector,
            sidecar
                .entries
                .iter()
                .filter(|other| other.thought_index < index),
        );
        overlay.set_coverage(index as usize + 1, hash);
        self.note_overlay_updated();
    }

    /// Count one overlay update and, every `OVERLAY_PERSIST_INTERVAL`, queue a
    /// copy of the overlay for [`Self::flush_pending_derived`].
    ///
    /// The overlay file is rebuildable derived state, so it is persisted every
    /// `OVERLAY_PERSIST_INTERVAL` appends (and on flush/drop) instead of
    /// cloning and rewriting the whole overlay on every append.
    fn note_overlay_updated(&mut self) {
        let unsaved = self
            .overlay_unsaved_appends
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            + 1;
        if unsaved < OVERLAY_PERSIST_INTERVAL {
            return;
        }
        let (Some(overlay), Some(persistence)) = (&self.implicit_edge_overlay, &self.persistence)
        else {
            return;
        };
        self.overlay_unsaved_appends
            .store(0, std::sync::atomic::Ordering::Relaxed);
        let overlay_path = chain_auto_edges_path(
            &persistence.chain_dir,
            &persistence.chain_key,
            persistence.storage_kind,
        );
        let snapshot = overlay.clone();
        let mut pending = self
            .pending_derived
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        pending.overlay = Some((overlay_path, snapshot));
    }

    /// Write the implicit-edge overlay now if appends have changed it since
    /// the last save. Best effort: the overlay is rebuildable.
    fn persist_dirty_implicit_edge_overlay(&self) -> io::Result<()> {
        if self
            .overlay_unsaved_appends
            .swap(0, std::sync::atomic::Ordering::Relaxed)
            == 0
        {
            return Ok(());
        }
        let (Some(overlay), Some(persistence)) = (&self.implicit_edge_overlay, &self.persistence)
        else {
            return Ok(());
        };
        overlay.save_to_path(&chain_auto_edges_path(
            &persistence.chain_dir,
            &persistence.chain_key,
            persistence.storage_kind,
        ))
    }

    fn load_or_rebuild_implicit_edge_overlay(&mut self) {
        let Some(persistence) = &self.persistence else {
            return;
        };

        let Some(metadata) = self
            .managed_vector_sidecars
            .iter()
            .find(|(_, entry)| entry.cached_index.is_some())
            .map(|(metadata, _)| metadata.clone())
        else {
            if !self.managed_vector_sidecars.is_empty()
                && log_once_per_chain(&persistence.chain_key)
            {
                eprintln!(
                    "[mentisdb] load_or_rebuild_implicit_edge_overlay: \
                     skipped — {} managed sidecar(s) present but none has a cached index",
                    self.managed_vector_sidecars.len()
                );
            }
            return;
        };

        let sidecar_path = chain_vector_sidecar_path(
            &persistence.chain_dir,
            &persistence.chain_key,
            persistence.storage_kind,
            &metadata,
        );
        // Prefer the live sidecar: parsing and re-hashing the file here would
        // hold the caller's lock for `O(entries x dimension)` (seconds for a
        // large chain), and the live one is never older than the file.
        let cached = self
            .managed_vector_sidecars
            .get_mut(&metadata)
            .and_then(|entry| entry.cached_sidecar.take());
        let was_cached = cached.is_some();
        let loaded_sidecar = match cached {
            Some(sidecar) => sidecar,
            None => match crate::search::VectorSidecar::load_from_path(&sidecar_path) {
                Ok(sidecar) => sidecar,
                Err(_) => {
                    eprintln!(
                        "[mentisdb] load_or_rebuild_implicit_edge_overlay: failed to load sidecar at {}",
                        sidecar_path.display()
                    );
                    return;
                }
            },
        };

        let overlay_path = chain_auto_edges_path(
            &persistence.chain_dir,
            &persistence.chain_key,
            persistence.storage_kind,
        );

        let loaded = crate::search::ImplicitEdgeOverlay::load_from_path(&overlay_path)
            .ok()
            .filter(|overlay| {
                overlay.threshold == self.auto_edge_threshold && overlay.k == self.auto_edge_k
            })
            .and_then(|overlay| self.catch_up_overlay_coverage(overlay, &loaded_sidecar));
        let loaded = loaded.map(|(overlay, caught_up)| {
            if caught_up {
                if let Err(e) = overlay.save_to_path(&overlay_path) {
                    eprintln!(
                        "[mentisdb] load_or_rebuild_implicit_edge_overlay: failed to save caught-up overlay: {e}"
                    );
                }
            }
            overlay
        });
        let head_hash = self
            .thoughts
            .last()
            .map(|thought| thought.hash.clone())
            .unwrap_or_default();
        // A new overlay covers everything the sidecar holds, so edges queued for
        // the old one are moot and a scan still running for it is discarded.
        self.edge_queue.clear();
        self.edge_job = None;
        self.edge_generation += 1;
        self.implicit_edge_overlay = match loaded {
            Some(overlay) => Some(overlay),
            None => {
                let mut overlay = if self.thoughts.len() > AUTO_EDGE_MAX_CHAIN_FOR_FULL_BUILD {
                    crate::search::ImplicitEdgeOverlay::new(
                        self.auto_edge_threshold,
                        self.auto_edge_k,
                    )
                } else if let Some(backend) = self
                    .managed_vector_sidecars
                    .get(&metadata)
                    .and_then(|entry| entry.cached_index.as_ref())
                {
                    crate::search::ImplicitEdgeOverlay::build_from_backend(
                        &loaded_sidecar,
                        backend,
                        self.auto_edge_k,
                        self.auto_edge_threshold,
                    )
                } else {
                    crate::search::ImplicitEdgeOverlay::build_from_sidecar(
                        &loaded_sidecar,
                        self.auto_edge_k,
                        self.auto_edge_threshold,
                    )
                };
                overlay.set_coverage(self.thoughts.len(), &head_hash);
                if let Err(e) = overlay.save_to_path(&overlay_path) {
                    eprintln!(
                        "[mentisdb] load_or_rebuild_implicit_edge_overlay: failed to save overlay: {e}"
                    );
                }
                Some(overlay)
            }
        };
        if was_cached {
            if let Some(entry) = self.managed_vector_sidecars.get_mut(&metadata) {
                entry.cached_sidecar = Some(loaded_sidecar);
            }
        }
    }

    /// Bring a persisted overlay up to the current chain head after a crash.
    ///
    /// The overlay file is only written every `OVERLAY_PERSIST_INTERVAL`
    /// appends, so it can trail the chain. When its recorded head hash still
    /// matches the chain at the covered position, the missing tail is replayed
    /// with incremental `add_thought`; otherwise (or when the gap is large)
    /// `None` asks the caller for a full rebuild. Overlays written before
    /// coverage tracking carry no marker and are trusted as before.
    fn catch_up_overlay_coverage(
        &self,
        mut overlay: crate::search::ImplicitEdgeOverlay,
        sidecar: &crate::search::VectorSidecar,
    ) -> Option<(crate::search::ImplicitEdgeOverlay, bool)> {
        const MAX_CATCH_UP_THOUGHTS: usize = 2048;
        let len = self.thoughts.len();
        let Some(covered) = overlay.covered_thought_count else {
            return Some((overlay, false));
        };
        if covered > len || len - covered > MAX_CATCH_UP_THOUGHTS {
            return None;
        }
        if covered > 0 && self.thoughts[covered - 1].hash != overlay.covered_head_hash {
            return None;
        }
        if covered == len {
            return Some((overlay, false));
        }
        let by_id: HashMap<Uuid, &crate::search::VectorSidecarEntry> = sidecar
            .entries
            .iter()
            .map(|entry| (entry.thought_id, entry))
            .collect();
        for (offset, thought) in self.thoughts[covered..].iter().enumerate() {
            let position = (covered + offset) as u64;
            let Some(entry) = by_id.get(&thought.id) else {
                continue;
            };
            overlay.add_thought_among(
                thought.id,
                &entry.vector,
                sidecar
                    .entries
                    .iter()
                    .filter(|other| other.thought_index < position),
            );
        }
        let head = self.thoughts.last()?.hash.clone();
        overlay.set_coverage(len, &head);
        Some((overlay, true))
    }

    /// Ensure the implicit edge overlay is loaded and persisted for this chain.
    ///
    /// This is normally called automatically when managed vector sidecars are
    /// applied, but long-running services can call it to repair a missing
    /// `.auto_edges.bin` sidecar for an already-open chain.
    ///
    /// When the overlay is already in memory and the sidecar file still exists,
    /// this is a no-op so uncontended request paths do not reload the vector
    /// sidecar. A missing file still triggers a rebuild (cached-chain repair).
    pub fn ensure_implicit_edge_overlay(&mut self) {
        if self.implicit_edge_overlay.is_some() {
            if let Some(persistence) = &self.persistence {
                let path = chain_auto_edges_path(
                    &persistence.chain_dir,
                    &persistence.chain_key,
                    persistence.storage_kind,
                );
                if path.exists() {
                    return;
                }
            } else {
                return;
            }
        }
        self.load_or_rebuild_implicit_edge_overlay();
    }

    /// Return the shared adjacency index for the current chain length, building
    /// and caching it when stale. Callers get a cheap `Arc` clone, not a copy.
    fn cached_adjacency_index(&self) -> Arc<crate::search::ThoughtAdjacencyIndex> {
        let len = self.thoughts.len();
        if let Ok(cache) = self.adjacency_index.lock() {
            if let Some((cached_len, index)) = cache.as_ref() {
                if *cached_len == len {
                    return Arc::clone(index);
                }
            }
        }
        let built = Arc::new(crate::search::ThoughtAdjacencyIndex::from_thoughts(
            &self.thoughts,
        ));
        if let Ok(mut cache) = self.adjacency_index.lock() {
            *cache = Some((len, Arc::clone(&built)));
        }
        built
    }

    fn sync_managed_vector_sidecars_for_append(&mut self, thought: &Thought) -> io::Result<()> {
        self.poll_vector_backend_upgrades();
        let Some(persistence) = &self.persistence else {
            return Ok(());
        };
        let persist_dir = persistence.chain_dir.clone();
        let persist_key = persistence.chain_key.clone();
        let persist_kind = persistence.storage_kind;
        if self.managed_vector_sidecars.is_empty() {
            return Ok(());
        }

        let previous_thought_count = self.thoughts.len().saturating_sub(1);
        let previous_head_hash = if thought.prev_hash.is_empty() {
            None
        } else {
            Some(thought.prev_hash.as_str())
        };

        let metadata_keys: Vec<crate::search::EmbeddingMetadata> =
            self.managed_vector_sidecars.keys().cloned().collect();
        for metadata in metadata_keys {
            {
                let entry = self.managed_vector_sidecars.get(&metadata).unwrap();
                if !entry.auto_sync {
                    continue;
                }
            }
            if self
                .pending_sidecar_rebuilds
                .iter()
                .any(|pending| pending.metadata == metadata)
            {
                continue;
            }
            let pipeline_busy = self
                .managed_vector_sidecars
                .get(&metadata)
                .is_some_and(|entry| entry.pipelined() > 0 || !entry.missing.is_empty());
            if pipeline_busy {
                // Deferred appends have vectors in flight, so the sidecar is
                // legitimately behind the chain and this thought cannot extend
                // it yet. Embed here (this path always embeds under the
                // caller's lock) but apply it in chain order like any other
                // vector instead of mistaking the gap for a stale sidecar and
                // rebuilding it.
                self.embed_and_park(&metadata, thought)?;
                continue;
            }
            let path =
                chain_vector_sidecar_path(&persist_dir, &persist_key, persist_kind, &metadata);
            // Take (not clone) the live sidecar: it is put back below, so the
            // per-append cost no longer grows with the corpus.
            let cached_sidecar = self
                .managed_vector_sidecars
                .get_mut(&metadata)
                .and_then(|entry| entry.cached_sidecar.take());
            let loaded =
                cached_sidecar.or_else(|| crate::search::VectorSidecar::load_from_path(&path).ok());
            match loaded {
                Some(mut sidecar)
                    if matches!(
                        sidecar.freshness(
                            &persist_key,
                            previous_thought_count,
                            previous_head_hash,
                            &metadata,
                        ),
                        crate::search::VectorSidecarFreshness::Fresh
                    ) =>
                {
                    let provider = self
                        .managed_vector_sidecars
                        .get(&metadata)
                        .unwrap()
                        .provider
                        .as_ref();
                    let wal_record =
                        match self.extend_fresh_vector_sidecar(provider, &mut sidecar, thought) {
                            Ok(record) => record,
                            Err(error) => {
                                // Nothing was mutated; keep the (now stale)
                                // sidecar and queue a background rebuild so
                                // the vector gap for this thought is repaired
                                // even if no further append arrives.
                                let provider = Arc::clone(
                                    &self
                                        .managed_vector_sidecars
                                        .get(&metadata)
                                        .unwrap()
                                        .provider,
                                );
                                if let Some(entry) = self.managed_vector_sidecars.get_mut(&metadata)
                                {
                                    entry.cached_sidecar = Some(sidecar);
                                }
                                if let Err(schedule_error) = self
                                    .schedule_sidecar_rebuild_job(metadata.clone(), move || {
                                        Ok(provider)
                                    })
                                {
                                    log_derived_failure(
                                        "vector sidecar repair scheduling",
                                        &schedule_error,
                                    );
                                }
                                return Err(error);
                            }
                        };
                    {
                        let entry = self.managed_vector_sidecars.get_mut(&metadata).unwrap();
                        if let Some(ref mut cached) = entry.cached_index {
                            if let Some(last_entry) = sidecar.entries.last() {
                                if let Err(e) = cached.upsert_row(
                                    last_entry.thought_id.to_string(),
                                    last_entry.vector.clone(),
                                ) {
                                    eprintln!(
                                        "[mentisdb] sync_managed_vector_sidecars_for_append: \
                                         failed to upsert into cached backend: {e}"
                                    );
                                }
                            }
                        }
                    }
                    let queued = self.queue_sidecar_wal(&path, wal_record, &sidecar, &metadata);
                    if let Some(entry) = self.managed_vector_sidecars.get_mut(&metadata) {
                        entry.cached_sidecar = Some(sidecar);
                    }
                    queued?;
                    continue;
                }
                stale => {
                    // The sidecar is missing, behind the chain or from another
                    // embedding space. Embedding the whole history here would
                    // run on the request path under the chain's write lock, so
                    // hand the rebuild to the single-flight background worker
                    // and keep serving lexical and graph signals until it is
                    // adopted. The stale sidecar stays cached so later appends
                    // neither reload it from disk nor stack up rebuilds.
                    let provider = Arc::clone(
                        &self
                            .managed_vector_sidecars
                            .get(&metadata)
                            .unwrap()
                            .provider,
                    );
                    if let Some(entry) = self.managed_vector_sidecars.get_mut(&metadata) {
                        entry.cached_sidecar = stale;
                    }
                    self.schedule_sidecar_rebuild_job(metadata.clone(), move || Ok(provider))?;
                }
            }
        }
        Ok(())
    }

    /// Queue one WAL record for the last append, and request a snapshot
    /// compaction when the WAL reaches [`crate::search::wal_compact_threshold`].
    ///
    /// Runs under the chain's write lock, so it is `O(1)`: it queues a record
    /// and, at the threshold, a path. The compaction itself (`O(entries x
    /// dimension)`: serializing and hashing the whole corpus) happens later on
    /// its own thread from the files on disk (see
    /// [`crate::search::compact_sidecar_snapshot`]). The live `sidecar` keeps
    /// chaining WAL records from its incremental digest across the compaction:
    /// the compacted snapshot records that digest as its WAL base, so nothing
    /// here has to hash, copy or rebase the sidecar.
    fn queue_sidecar_wal(
        &mut self,
        snapshot_path: &Path,
        record: crate::search::VectorSidecarWalRecord,
        sidecar: &crate::search::VectorSidecar,
        metadata: &crate::search::EmbeddingMetadata,
    ) -> io::Result<()> {
        let wal_path = crate::search::sidecar_wal_path(snapshot_path);
        let next = self
            .managed_vector_sidecars
            .get(metadata)
            .map(|entry| entry.wal_uncompacted.saturating_add(1))
            .unwrap_or(1);
        let compact = next >= crate::search::wal_compact_threshold(sidecar.entries.len());
        {
            let mut pending = self
                .pending_derived
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            pending.sidecar_wals.push((wal_path, record));
            if compact
                && !pending
                    .sidecar_compactions
                    .iter()
                    .any(|p| p == snapshot_path)
            {
                pending
                    .sidecar_compactions
                    .push(snapshot_path.to_path_buf());
            }
        }
        if let Some(entry) = self.managed_vector_sidecars.get_mut(metadata) {
            entry.wal_uncompacted = if compact { 0 } else { next };
        }
        Ok(())
    }

    /// Embed one thought with `provider`, in the caller's thread.
    fn embed_thought_vector(
        &self,
        provider: &dyn ManagedEmbeddingProvider,
        thought: &Thought,
    ) -> io::Result<Vec<f32>> {
        let mut documents = provider.embed_documents(&[crate::search::EmbeddingInput::new(
            thought.id.to_string(),
            self.thought_embedding_text(thought),
        )])?;
        documents
            .pop()
            .map(|document| document.vector)
            .ok_or_else(|| io::Error::other("managed embedding provider returned no vectors"))
    }

    /// Embed `thought` now and hand its vector to the in-order pipeline of
    /// the sidecar for `metadata`, for the synchronous append path to use
    /// while deferred appends still have vectors in flight.
    ///
    /// A failed embedding is retried for this one thought like any other
    /// (see [`Self::commit_embeddings`]) and also returned to the caller.
    fn embed_and_park(
        &mut self,
        metadata: &crate::search::EmbeddingMetadata,
        thought: &Thought,
    ) -> io::Result<()> {
        let Some(provider) = self
            .managed_vector_sidecars
            .get(metadata)
            .map(|entry| Arc::clone(&entry.provider))
        else {
            return Ok(());
        };
        match self.embed_thought_vector(provider.as_ref(), thought) {
            Ok(vector) => {
                if let Some(entry) = self.managed_vector_sidecars.get_mut(metadata) {
                    entry.parked.insert(
                        thought.index,
                        ParkedVector {
                            id: thought.id,
                            hash: thought.hash.clone(),
                            prev_hash: thought.prev_hash.clone(),
                            vector,
                        },
                    );
                }
                self.drain_parked_vectors(metadata)
            }
            Err(error) => {
                let retryable = self
                    .managed_vector_sidecars
                    .get_mut(metadata)
                    .is_none_or(|entry| entry.record_failure(thought.index));
                if retryable {
                    self.schedule_gap_repair(metadata);
                } else {
                    self.fall_back_to_full_repair(metadata);
                }
                Err(error)
            }
        }
    }

    fn extend_fresh_vector_sidecar(
        &self,
        provider: &dyn ManagedEmbeddingProvider,
        sidecar: &mut crate::search::VectorSidecar,
        thought: &Thought,
    ) -> io::Result<crate::search::VectorSidecarWalRecord> {
        let vector = self.embed_thought_vector(provider, thought)?;
        // Coverage is the thought's own position, not the live chain head, so
        // the same call is correct when the chain has already moved on.
        sidecar.extend_with_entry(
            crate::search::VectorSidecarEntry::new(
                thought.id,
                thought.index,
                thought.hash.clone(),
                vector,
            ),
            thought.index as usize + 1,
            Some(thought.hash.clone()),
        )
    }

    fn persisted_managed_vector_sidecar_config(
        &self,
    ) -> io::Result<ManagedVectorSidecarConfigFile> {
        let persistence = self.persistence_metadata()?;
        let config = load_managed_vector_sidecar_config(
            &persistence.chain_dir,
            &persistence.chain_key,
            persistence.storage_kind,
        )?;
        save_managed_vector_sidecar_config(
            &persistence.chain_dir,
            &persistence.chain_key,
            persistence.storage_kind,
            &config,
        )?;
        Ok(config)
    }

    fn save_managed_vector_sidecar_config(
        &self,
        config: &ManagedVectorSidecarConfigFile,
    ) -> io::Result<()> {
        let persistence = self.persistence_metadata()?;
        save_managed_vector_sidecar_config(
            &persistence.chain_dir,
            &persistence.chain_key,
            persistence.storage_kind,
            config,
        )
    }

    fn persistence_metadata(&self) -> io::Result<&ChainPersistenceMetadata> {
        self.persistence.as_ref().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::Unsupported,
                "this MentisDb handle does not expose stable persistence metadata",
            )
        })
    }

    fn managed_vector_sidecar_status(
        &self,
        provider_kind: ManagedVectorProviderKind,
        enabled: bool,
    ) -> io::Result<ManagedVectorSidecarStatus> {
        let metadata = provider_kind.metadata();
        let sidecar_path = self.vector_sidecar_path(&metadata)?;
        let sidecar_exists = sidecar_path.exists();
        let mut freshness = None;
        let mut load_error = None;
        let mut indexed_thought_count = None;
        let mut generated_at = None;

        match self.load_vector_sidecar(&metadata) {
            Ok(Some(sidecar)) => {
                freshness = Some(self.vector_sidecar_freshness(&sidecar, &metadata)?);
                indexed_thought_count = Some(sidecar.entries.len());
                generated_at = Some(sidecar.generated_at);
            }
            Ok(None) => {}
            Err(error) => {
                load_error = Some(error.to_string());
            }
        }

        let (backend_kind, backend_building) = self
            .managed_vector_sidecars
            .get(&metadata)
            .map(|entry| {
                let kind = entry.cached_index.as_ref().map(|backend| backend.kind());
                let _pending = entry.pending_hnsw_build.is_some();
                let kind = if _pending && kind != Some(crate::search::VectorBackendKind::Hnsw) {
                    Some(crate::search::VectorBackendKind::Hnsw)
                } else {
                    kind
                };
                (kind, _pending)
            })
            .unwrap_or((None, false));

        Ok(ManagedVectorSidecarStatus {
            provider_kind,
            provider_key: provider_kind.key().to_string(),
            enabled,
            managed_in_memory: self.managed_vector_sidecars.contains_key(&metadata),
            metadata,
            sidecar_path: sidecar_path.display().to_string(),
            sidecar_exists,
            freshness,
            load_error,
            thought_count: self.thoughts.len(),
            indexed_thought_count,
            generated_at,
            backend_kind,
            backend_building,
        })
    }

    /// Score one candidate without building any heavy hit data.
    ///
    /// Returns `None` for text queries when the thought has no lexical,
    /// vector, or graph signal at all.
    fn score_candidate<'a>(
        &self,
        ctx: ScoreContext,
        thought: &'a Thought,
        has_text: bool,
        lexical: Option<f32>,
        vector: f32,
        graph_hit: Option<&RankedGraphHit>,
    ) -> Option<ScoredCandidate<'a>> {
        let ScoreContext {
            newest_index,
            fusion,
        } = ctx;
        let (lexical, vector, graph, relation, seed_support) = if has_text {
            if lexical.is_none() && graph_hit.is_none() && vector <= 0.0 {
                return None;
            }
            (
                lexical.unwrap_or_default(),
                vector,
                graph_hit
                    .map(|hit| self.graph_proximity_score(hit.best_hit.depth))
                    .unwrap_or_default(),
                graph_hit.map(|hit| hit.relation_score).unwrap_or_default(),
                graph_hit
                    .map(|hit| self.graph_seed_support_score(hit.seed_paths))
                    .unwrap_or_default(),
            )
        } else {
            (0.0, 0.0, 0.0, 0.0, 0.0)
        };
        // Importance acts as a proxy for "user-originated content" vs
        // "verbose assistant response". Applied as a multiplicative boost
        // to the lexical score so it tips close BM25 races without
        // overriding strong lexical signals. Thoughts with no lexical
        // match get a small flat importance bonus; thoughts with lexical
        // matches get a scaled boost proportional to their relevance.
        let importance_boost = if lexical > 0.0 {
            lexical * (thought.importance - 0.5) * 0.3
        } else {
            (thought.importance - 0.5) * 0.1
        };
        let confidence = thought.confidence.unwrap_or_default() * 0.1;
        let recency = Self::recency_score(newest_index, thought);
        // Vector-lexical fusion: when there is no lexical signal at all,
        // vector gets a large boost (VECTOR_ONLY_BOOST) so semantically-matched
        // thoughts surface. When lexical is present, the boost decays
        // exponentially with VECTOR_DECAY_RATE, letting vector help moderate-
        // lexical results without overriding strong lexical signals.
        let vector_contribution = if vector > 0.0 {
            vector * (1.0 + fusion.extra(lexical))
        } else {
            0.0
        };
        let total = lexical
            + vector_contribution
            + graph
            + relation
            + seed_support
            + importance_boost
            + confidence
            + recency;

        Some(ScoredCandidate {
            thought,
            lexical,
            vector,
            graph,
            relation,
            seed_support,
            importance: importance_boost,
            confidence,
            recency,
            session_cohesion: 0.0,
            rrf: 0.0,
            total,
        })
    }

    /// Build the full hit object (matched terms, sources, graph path) for a
    /// candidate that survived top-k selection.
    #[allow(deprecated)]
    fn materialize_ranked_hit<'a>(
        &self,
        candidate: ScoredCandidate<'a>,
        lexical_scan: Option<&crate::search::lexical::LexicalScan>,
        graph_hits: &HashMap<usize, RankedGraphHit>,
    ) -> RankedSearchHit<'a> {
        let position = candidate.thought.index as usize;
        let (matched_terms, match_sources) = match lexical_scan {
            Some(scan) if candidate.lexical > 0.0 => {
                let hit = self.lexical_index.hit_from_scan(scan, position);
                (hit.matched_terms, hit.match_sources)
            }
            _ => (Vec::new(), Vec::new()),
        };
        let graph_hit = graph_hits.get(&position);
        RankedSearchHit {
            thought: candidate.thought,
            score: RankedSearchScore {
                lexical: candidate.lexical,
                vector: candidate.vector,
                graph: candidate.graph,
                relation: candidate.relation,
                seed_support: candidate.seed_support,
                importance: candidate.importance,
                confidence: candidate.confidence,
                recency: candidate.recency,
                session_cohesion: candidate.session_cohesion,
                rrf: candidate.rrf,
                llm_score: 0.0,
                total: candidate.total,
            },
            graph_distance: graph_hit.map(|hit| hit.best_hit.depth),
            graph_seed_paths: graph_hit.map(|hit| hit.seed_paths).unwrap_or(0),
            graph_relation_kinds: graph_hit
                .map(|hit| hit.relation_kinds.clone())
                .unwrap_or_default(),
            graph_path: graph_hit.map(|hit| hit.best_hit.path.clone()),
            matched_terms,
            match_sources,
            version: VersionInfo::default(),
            collapsed: Vec::new(),
        }
    }

    fn rank_candidates_lexically(
        &self,
        candidates: &[&Thought],
        text: &str,
        request: &RankedSearchQuery,
    ) -> crate::search::lexical::LexicalScan {
        use crate::search::lexical::{LexicalCandidates, LexicalQuery};
        let mut query = LexicalQuery::new(text)
            .with_df_scope(request.df_scope)
            .with_isolated_corpus(
                request.filter.audience.is_public() && self.segments().has_private(),
            );
        if let Some(cutoffs) = &request.df_cutoffs {
            query = query.with_df_cutoffs(cutoffs.clone());
        }
        if !request.synonyms.is_empty() {
            query = query.with_synonyms(request.synonyms.clone(), request.synonym_weight);
        } else if request.thesaurus && request.synonym_weight > 0.0 {
            let synonyms = crate::search::thesaurus::expand_text(text);
            if !synonyms.is_empty() {
                query = query.with_synonyms(synonyms, request.synonym_weight);
            }
        }
        if candidates.len() == self.thoughts.len() {
            // Candidates cover the whole chain: skip building a position list.
            return self.lexical_index.scan(&query, LexicalCandidates::All);
        }
        let positions: Vec<usize> = candidates
            .iter()
            .map(|thought| thought.index as usize)
            .collect();
        self.lexical_index
            .scan(&query, LexicalCandidates::Subset(&positions))
    }

    fn rank_candidates_semantically(
        &self,
        candidates: &[&Thought],
        text: &str,
    ) -> HashMap<usize, f32> {
        const FRESH_VECTOR_WEIGHT: f32 = 0.5;
        const MIN_VECTOR_COSINE: f32 = 0.04;
        const MAX_VECTOR_HITS: usize = 256;

        if candidates.is_empty() || self.managed_vector_sidecars.is_empty() {
            return HashMap::new();
        }

        // When the candidates are the whole chain no filter is needed. When
        // they are most of it (typically after hiding a few invalidated
        // thoughts) the excluded set is small, so over-fetch unfiltered by the
        // excluded count and drop excluded hits with a dense position mask
        // instead of building one UUID String per candidate. Only for small
        // candidate subsets is the id-set filter pushed into the backend.
        let excluded = self.thoughts.len().saturating_sub(candidates.len());
        let covers_chain = excluded == 0;
        let overfetch = !covers_chain && excluded <= candidates.len();
        let (filter, candidate_mask) = if covers_chain {
            (crate::search::VectorFilter::None, None)
        } else {
            let mut mask = vec![false; self.thoughts.len()];
            for thought in candidates {
                if let Some(slot) = mask.get_mut(thought.index as usize) {
                    *slot = true;
                }
            }
            let filter = if overfetch {
                crate::search::VectorFilter::None
            } else {
                crate::search::VectorFilter::from_ids(
                    candidates.iter().map(|thought| thought.id.to_string()),
                )
            };
            (filter, Some(mask))
        };
        let base_limit = candidates.len().clamp(1, MAX_VECTOR_HITS);
        let mut scores = HashMap::new();

        for entry in self.managed_vector_sidecars.values() {
            let Some(ref cached) = entry.cached_index else {
                continue;
            };

            let mut query_documents = match entry
                .provider
                .embed_documents(&[crate::search::EmbeddingInput::new("__query__", text)])
            {
                Ok(documents) => documents,
                Err(_) => continue,
            };
            let Some(query_vector) = query_documents.pop().map(|document| document.vector) else {
                continue;
            };

            let fetch_limit = if overfetch {
                base_limit.saturating_add(excluded)
            } else {
                base_limit
            };
            let query = crate::search::VectorQuery::new(query_vector).with_limit(fetch_limit);
            let hits = match cached.search_filtered(&query, &filter) {
                Ok(hits) => hits,
                Err(_) => continue,
            };

            let mut accepted = 0_usize;
            for hit in hits {
                if hit.score < MIN_VECTOR_COSINE || accepted >= base_limit {
                    break;
                }
                let Some(position) = Uuid::parse_str(&hit.document_id)
                    .ok()
                    .and_then(|id| self.id_to_index.get(&id).copied())
                else {
                    continue;
                };
                if candidate_mask
                    .as_ref()
                    .is_some_and(|mask| !mask.get(position).copied().unwrap_or(false))
                {
                    continue;
                }
                accepted += 1;
                let weighted_score = hit.score * FRESH_VECTOR_WEIGHT;
                scores
                    .entry(position)
                    .and_modify(|existing: &mut f32| *existing = existing.max(weighted_score))
                    .or_insert(weighted_score);
            }
        }

        scores
    }

    fn context_bundle_seeds(
        &self,
        lexical_scan: &crate::search::lexical::LexicalScan,
        limit: usize,
    ) -> Vec<crate::search::ContextBundleSeed> {
        lexical_scan
            .top_scores(limit.max(1))
            .into_iter()
            .filter_map(|(position, score)| self.bundle_seed_at(lexical_scan, position, score))
            .collect()
    }

    /// The bundle seed for the thought at `position`, carrying its lexical
    /// `score` and matched terms. `None` when `position` is not a thought.
    pub(crate) fn bundle_seed_at(
        &self,
        lexical_scan: &crate::search::lexical::LexicalScan,
        position: usize,
        score: f32,
    ) -> Option<crate::search::ContextBundleSeed> {
        let thought = self.thoughts.get(position)?;
        let hit = self.lexical_index.hit_from_scan(lexical_scan, position);
        Some(
            crate::search::ContextBundleSeed::new(
                crate::search::ThoughtLocator::local(thought),
                score,
            )
            .with_matched_terms(hit.matched_terms),
        )
    }

    fn expand_ranked_candidates(
        &self,
        candidates: &[&Thought],
        audience: audience::Audience,
        graph: &RankedSearchGraph,
        lexical_scan: &crate::search::lexical::LexicalScan,
    ) -> HashMap<usize, RankedGraphHit> {
        let raw_hits =
            self.expand_ranked_candidate_paths(candidates, audience, graph, lexical_scan);
        let mut aggregates = HashMap::<usize, RankedGraphHit>::new();

        for hit in raw_hits {
            let Some(position) = hit.locator.thought_index.map(|index| index as usize) else {
                continue;
            };
            let relation_kinds = self.graph_path_relation_kinds(&hit.path);
            let relation_score = self.graph_relation_score(&relation_kinds, hit.depth);

            match aggregates.entry(position) {
                std::collections::hash_map::Entry::Vacant(entry) => {
                    entry.insert(RankedGraphHit {
                        best_hit: hit,
                        seed_paths: 1,
                        relation_kinds,
                        relation_score,
                    });
                }
                std::collections::hash_map::Entry::Occupied(mut entry) => {
                    let aggregate = entry.get_mut();
                    aggregate.seed_paths += 1;
                    merge_relation_kinds(&mut aggregate.relation_kinds, &relation_kinds);
                    if self.is_better_graph_hit(
                        &hit,
                        relation_score,
                        &aggregate.best_hit,
                        aggregate.relation_score,
                    ) {
                        aggregate.best_hit = hit;
                        aggregate.relation_score = relation_score;
                    }
                }
            }
        }

        aggregates
    }

    fn expand_ranked_candidate_paths(
        &self,
        candidates: &[&Thought],
        candidates_audience: audience::Audience,
        graph: &RankedSearchGraph,
        lexical_scan: &crate::search::lexical::LexicalScan,
    ) -> Vec<crate::search::GraphExpansionHit> {
        if lexical_scan.is_empty() {
            return Vec::new();
        }

        const MAX_GRAPH_SEEDS: usize = 20;
        // Hidden thoughts are blocked, not passed through: a path over a
        // private thought would reveal that it exists and what links it.
        let audience = candidates_audience;
        let hide_private = audience.is_public() && self.segments().has_private();
        let adjacency = self.cached_adjacency_index();
        let mut candidate_mask = vec![false; self.thoughts.len()];
        for thought in candidates {
            if let Some(slot) = candidate_mask.get_mut(thought.index as usize) {
                *slot = true;
            }
        }
        let seeds: Vec<crate::search::ThoughtLocator> = lexical_scan
            .top_scores(MAX_GRAPH_SEEDS)
            .into_iter()
            .filter_map(|(position, _)| adjacency.local_locator_for_index(position as u64).cloned())
            .collect();
        if seeds.is_empty() {
            return Vec::new();
        }
        let seed_positions: HashSet<usize> = seeds
            .iter()
            .filter_map(|seed| seed.thought_index.map(|index| index as usize))
            .collect();

        // Borrow the locator map; cloning it per query is a deep copy.
        let id_lookup = adjacency.locator_map();
        let mut hits = Vec::new();
        for seed in seeds {
            let seed_position = seed.thought_index.map(|index| index as usize);
            // Only candidates count against `max_visited` and can be emitted;
            // other seeds count but are reported through their own expansion;
            // excluded nodes are traversed through without spending budget.
            let classify = |locator: &crate::search::ThoughtLocator| {
                use crate::search::ExpansionNodeRole;
                let Some(position) = locator.thought_index.map(|index| index as usize) else {
                    return ExpansionNodeRole::PassThrough;
                };
                if hide_private && !self.is_visible_index(position as u64, audience) {
                    return ExpansionNodeRole::Blocked;
                }
                if !candidate_mask.get(position).copied().unwrap_or(false) {
                    ExpansionNodeRole::PassThrough
                } else if seed_positions.contains(&position) && Some(position) != seed_position {
                    ExpansionNodeRole::CountOnly
                } else {
                    ExpansionNodeRole::Emit
                }
            };
            let seed_result = crate::search::GraphExpansionResult::expand_with_overlay_classified(
                &adjacency,
                &crate::search::GraphExpansionQuery::new(vec![seed])
                    .with_max_depth(graph.max_depth)
                    .with_max_visited(graph.max_visited)
                    .with_include_seeds(graph.include_seeds)
                    .with_mode(graph.mode),
                self.implicit_edge_overlay.as_ref(),
                id_lookup,
                classify,
            );
            hits.extend(seed_result.hits);
        }

        hits
    }

    fn graph_proximity_score(&self, depth: usize) -> f32 {
        if depth == 0 {
            0.0
        } else {
            1.0 / depth as f32
        }
    }

    fn graph_seed_support_score(&self, seed_paths: usize) -> f32 {
        seed_paths.saturating_sub(1).min(5) as f32 * 0.2
    }

    fn graph_path_relation_kinds(
        &self,
        path: &crate::search::GraphExpansionPath,
    ) -> Vec<ThoughtRelationKind> {
        let mut kinds = Vec::new();
        for hop in &path.hops {
            for provenance in &hop.edge.provenances {
                if let crate::search::GraphEdgeProvenance::Relation { kind, .. } = provenance {
                    if !kinds.contains(kind) {
                        kinds.push(*kind);
                    }
                }
            }
        }
        kinds
    }

    fn graph_relation_score(&self, relation_kinds: &[ThoughtRelationKind], depth: usize) -> f32 {
        if relation_kinds.is_empty() {
            return 0.0;
        }
        let strongest = relation_kinds
            .iter()
            .map(|kind| self.graph_relation_kind_boost(*kind))
            .fold(0.0_f32, f32::max);
        strongest / depth.max(1) as f32
    }

    fn graph_relation_kind_boost(&self, kind: ThoughtRelationKind) -> f32 {
        match kind {
            ThoughtRelationKind::Corrects => 0.5,
            ThoughtRelationKind::Invalidates => 0.5,
            ThoughtRelationKind::Supersedes => 0.45,
            ThoughtRelationKind::DerivedFrom => 0.4,
            ThoughtRelationKind::ContinuesFrom => 0.6,
            ThoughtRelationKind::BranchesFrom => 0.55,
            ThoughtRelationKind::Summarizes => 0.2,
            ThoughtRelationKind::CausedBy => 0.2,
            ThoughtRelationKind::Supports => 0.15,
            ThoughtRelationKind::Contradicts => 0.15,
            ThoughtRelationKind::RelatedTo => 0.08,
            ThoughtRelationKind::References => 0.06,
        }
    }

    fn is_better_graph_hit(
        &self,
        candidate: &crate::search::GraphExpansionHit,
        candidate_relation_score: f32,
        current: &crate::search::GraphExpansionHit,
        current_relation_score: f32,
    ) -> bool {
        candidate.depth < current.depth
            || (candidate.depth == current.depth
                && (candidate_relation_score > current_relation_score
                    || (candidate_relation_score == current_relation_score
                        && candidate.locator < current.locator)))
    }

    /// Index of the newest thought `audience` may see: the anchor of the
    /// recency score. A public reader's recency must not move when private
    /// thoughts are appended.
    fn newest_visible_index(&self, audience: audience::Audience) -> usize {
        if audience.is_public() && self.segments().has_private() {
            return self
                .thoughts
                .iter()
                .rposition(|t| self.is_visible(t, audience))
                .unwrap_or(0);
        }
        self.thoughts.len().saturating_sub(1)
    }

    fn recency_score(newest_index: usize, thought: &Thought) -> f32 {
        if newest_index == 0 {
            return 0.05;
        }

        (thought.index as f32 / newest_index as f32) * 0.05
    }

    /// Return the exact text that is embedded for `thought` in a vector sidecar.
    ///
    /// The text is the thought content followed by its `Concepts:` and `Tags:`
    /// lines and, when the author is a registered agent, that agent's
    /// `Agent:`/`Aliases:`/`Owner:`/`Description:` lines. It is exposed so that
    /// diagnostic tools (see `examples/recall_audit.rs`) can measure how much of
    /// a thought survives the embedding model's input window without
    /// re-implementing the layout.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use mentisdb::{MentisDb, ThoughtInput, ThoughtType};
    ///
    /// # fn main() -> std::io::Result<()> {
    /// let dir = std::env::temp_dir().join(format!("mentisdb-embtext-{}", std::process::id()));
    /// let mut chain = MentisDb::open_with_key(&dir, "embedding-text-doc")?;
    /// let thought = chain
    ///     .append_thought("agent-1", ThoughtInput::new(ThoughtType::Finding, "the cache is cold"))?
    ///     .clone();
    /// assert!(chain.embedding_text(&thought).starts_with("the cache is cold"));
    /// # let _ = std::fs::remove_dir_all(&dir);
    /// # Ok(())
    /// # }
    /// ```
    pub fn embedding_text(&self, thought: &Thought) -> String {
        self.thought_embedding_text(thought)
    }

    fn thought_embedding_text(&self, thought: &Thought) -> String {
        let mut sections = Vec::new();
        let content = thought.content.trim();
        if !content.is_empty() {
            sections.push(content.to_string());
        }
        if !thought.concepts.is_empty() {
            sections.push(format!("Concepts: {}", thought.concepts.join(", ")));
        }
        if !thought.tags.is_empty() {
            sections.push(format!("Tags: {}", thought.tags.join(", ")));
        }
        if let Some(record) = self.agent_record_for(&thought.agent_id) {
            if !record.display_name.trim().is_empty() && record.display_name != thought.agent_id {
                sections.push(format!("Agent: {}", record.display_name));
            }
            if !record.aliases.is_empty() {
                sections.push(format!("Aliases: {}", record.aliases.join(", ")));
            }
            if let Some(owner) = record
                .owner
                .as_ref()
                .filter(|owner| !owner.trim().is_empty())
            {
                sections.push(format!("Owner: {owner}"));
            }
            if let Some(description) = record
                .description
                .as_ref()
                .filter(|description| !description.trim().is_empty())
            {
                sections.push(format!("Description: {description}"));
            }
        }
        sections.join("\n")
    }

    fn indexed_candidate_positions(&self, query: &ThoughtQuery) -> Option<Vec<usize>> {
        let mut filters = Vec::new();

        if let Some(thought_types) = &query.thought_types {
            filters.push(union_position_lists(thought_types.iter().filter_map(
                |thought_type| self.query_indexes.by_thought_type.get(thought_type),
            )));
        }

        if let Some(roles) = &query.roles {
            filters.push(union_position_lists(
                roles
                    .iter()
                    .filter_map(|role| self.query_indexes.by_role.get(role)),
            ));
        }

        if let Some(agent_ids) = &query.agent_ids {
            filters.push(union_position_lists(
                agent_ids
                    .iter()
                    .filter_map(|agent_id| self.query_indexes.by_agent_id.get(agent_id)),
            ));
        }

        if !query.tags_any.is_empty() {
            filters.push(matching_index_positions(
                &self.query_indexes.by_tag,
                &query.tags_any,
            ));
        }

        if !query.concepts_any.is_empty() {
            filters.push(matching_index_positions(
                &self.query_indexes.by_concept,
                &query.concepts_any,
            ));
        }

        if let Some(agent_names) = &query.agent_names {
            let matching_agent_ids: Vec<&str> = self
                .agent_registry
                .agents
                .values()
                .filter(|record| {
                    agent_names.iter().any(|agent_name| {
                        equals_case_insensitive(&record.display_name, agent_name)
                            || record
                                .aliases
                                .iter()
                                .any(|alias| equals_case_insensitive(alias, agent_name))
                    })
                })
                .map(|record| record.agent_id.as_str())
                .collect();
            filters.push(union_position_lists(
                matching_agent_ids
                    .into_iter()
                    .filter_map(|agent_id| self.query_indexes.by_agent_id.get(agent_id)),
            ));
        }

        if let Some(agent_owners) = &query.agent_owners {
            let matching_agent_ids: Vec<&str> = self
                .agent_registry
                .agents
                .values()
                .filter(|record| {
                    record.owner.as_ref().is_some_and(|owner| {
                        agent_owners
                            .iter()
                            .any(|agent_owner| equals_case_insensitive(owner, agent_owner))
                    })
                })
                .map(|record| record.agent_id.as_str())
                .collect();
            filters.push(union_position_lists(
                matching_agent_ids
                    .into_iter()
                    .filter_map(|agent_id| self.query_indexes.by_agent_id.get(agent_id)),
            ));
        }

        let mut filters = filters.into_iter();
        let first = filters.next()?;
        Some(filters.fold(first, |acc, positions| {
            intersect_sorted_positions(&acc, &positions)
        }))
    }

    /// Convenience helper to find thoughts related to a concept string.
    pub fn related_to_concept(&self, concept: &str, limit: usize) -> Vec<&Thought> {
        self.query(
            &ThoughtQuery::new()
                .with_concepts_any([concept])
                .with_limit(limit),
        )
    }

    /// Render a context reconstruction prompt for a target thought.
    pub fn to_bootstrap_prompt(&self, target_index: u64) -> String {
        let resolved = self.resolve_context(target_index);
        if resolved.is_empty() {
            return String::new();
        }

        let mut prompt = String::from("=== RESTORED CONTEXT (from MentisDb) ===\n\n");
        for thought in resolved {
            prompt.push_str(&format!(
                "[#{}] {:?} / {:?} ({})\n{}\n",
                thought.index,
                thought.thought_type,
                thought.role,
                self.agent_label_for(thought),
                prompt_text::inline_text(&thought.content)
            ));
            if let Some(confidence) = thought.confidence {
                prompt.push_str(&format!("  confidence: {:.2}\n", confidence));
            }
            prompt.push_str(&format!("  importance: {:.2}\n", thought.importance));
            if !thought.tags.is_empty() {
                prompt.push_str(&format!(
                    "  tags: {}\n",
                    prompt_text::inline_text(&thought.tags.join(", "))
                ));
            }
            if !thought.concepts.is_empty() {
                prompt.push_str(&format!(
                    "  concepts: {}\n",
                    prompt_text::inline_text(&thought.concepts.join(", "))
                ));
            }
            if !thought.refs.is_empty() {
                prompt.push_str(&format!("  refs: {:?}\n", thought.refs));
            }
        }
        prompt.push_str("\n=== END RESTORED CONTEXT ===\n");
        prompt
    }

    /// Render the last `n` thoughts as a lightweight catch-up prompt.
    pub fn to_catchup_prompt(&self, last_n: usize) -> String {
        let start = self.thoughts.len().saturating_sub(last_n);
        let tail: Vec<&Thought> = self.thoughts[start..].iter().collect();
        self.to_catchup_prompt_with(&tail)
    }

    /// Render a catchup prompt from an explicit slice of thoughts.
    ///
    /// Thoughts should be in chronological order (ascending index). The output
    /// format matches `to_catchup_prompt` but operates on a pre-filtered set,
    /// e.g. thoughts scoped to a single agent via `recent_context`'s `agent_id` filter.
    pub fn to_catchup_prompt_with(&self, thoughts: &[&Thought]) -> String {
        if thoughts.is_empty() {
            return String::new();
        }

        let mut prompt = String::from("=== RECENT CONTEXT ===\n\n");
        for thought in thoughts {
            prompt.push_str(&format!(
                "[#{}] {:?} / {:?} ({}) {}\n",
                thought.index,
                thought.thought_type,
                thought.role,
                self.agent_label_for(thought),
                prompt_text::inline_text(&thought.content)
            ));
        }
        prompt.push_str("\n=== END RECENT CONTEXT ===\n");
        prompt
    }

    /// Export a Markdown memory view.
    ///
    /// This is suitable for generating a `MEMORY.md`-style summary from a full
    /// chain or a queried subset of thoughts.
    ///
    /// # Example
    ///
    /// ```rust,no_run
    /// use std::path::PathBuf;
    /// use mentisdb::{MentisDb, ThoughtType};
    ///
    /// # fn main() -> std::io::Result<()> {
    /// let mut chain = MentisDb::open(&PathBuf::from("/tmp/tc_md"), "agent1", "Agent", None, None)?;
    /// chain.append("agent1", ThoughtType::PreferenceUpdate, "User prefers concise Markdown.")?;
    ///
    /// let markdown = chain.to_memory_markdown(None);
    /// assert!(markdown.contains("# MEMORY"));
    /// # Ok(())
    /// # }
    /// ```
    pub fn to_memory_markdown(&self, query: Option<&ThoughtQuery>) -> String {
        let thoughts = query.map(|query| self.query(query)).unwrap_or_else(|| {
            // The unfiltered export is what agents reload as memory, so it
            // must not present a superseded policy as current.
            self.thoughts
                .iter()
                .filter(|thought| !self.is_invalidated(thought.id))
                .collect()
        });

        let export_audience = query.map_or(audience::Audience::Authorized, |q| q.audience);
        let mut markdown = String::from("# MEMORY\n\n");
        markdown.push_str(&format!(
            "Generated from `{}` with {} thought(s).\n\n",
            self.storage.storage_location(),
            thoughts.len()
        ));

        append_memory_section(
            &mut markdown,
            export_audience,
            self,
            "Identity",
            &thoughts,
            &[
                ThoughtType::PreferenceUpdate,
                ThoughtType::UserTrait,
                ThoughtType::RelationshipUpdate,
            ],
        );
        append_memory_section(
            &mut markdown,
            export_audience,
            self,
            "Knowledge",
            &thoughts,
            &[
                ThoughtType::Finding,
                ThoughtType::Insight,
                ThoughtType::FactLearned,
                ThoughtType::PatternDetected,
                ThoughtType::Hypothesis,
                ThoughtType::Surprise,
            ],
        );
        append_memory_section(
            &mut markdown,
            export_audience,
            self,
            "Constraints And Decisions",
            &thoughts,
            &[
                ThoughtType::Constraint,
                ThoughtType::Plan,
                ThoughtType::Subgoal,
                ThoughtType::Decision,
                ThoughtType::StrategyShift,
            ],
        );
        append_memory_section(
            &mut markdown,
            export_audience,
            self,
            "Corrections",
            &thoughts,
            &[
                ThoughtType::Mistake,
                ThoughtType::Correction,
                ThoughtType::LessonLearned,
                ThoughtType::AssumptionInvalidated,
                ThoughtType::Reframe,
            ],
        );
        append_memory_section(
            &mut markdown,
            export_audience,
            self,
            "Open Threads",
            &thoughts,
            &[
                ThoughtType::Wonder,
                ThoughtType::Question,
                ThoughtType::Idea,
                ThoughtType::Experiment,
            ],
        );
        append_memory_section(
            &mut markdown,
            export_audience,
            self,
            "Execution State",
            &thoughts,
            &[
                ThoughtType::ActionTaken,
                ThoughtType::TaskComplete,
                ThoughtType::Checkpoint,
                ThoughtType::StateSnapshot,
                ThoughtType::Handoff,
                ThoughtType::Summary,
            ],
        );

        markdown
    }

    /// Import thoughts from a MEMORY.md-formatted markdown string.
    ///
    /// Each line matching the format produced by [`MentisDb::to_memory_markdown`] is
    /// parsed and appended as a new thought:
    ///
    /// ```text
    /// - [#N] TypeName: content (agent agent_id; role RoleName; importance 0.85; confidence 0.90; tags tag1, tag2)
    /// ```
    ///
    /// The source index `[#N]` is **discarded** — thoughts receive new
    /// append-order indices assigned by this chain. Lines that do not match
    /// the pattern (section headers, blank lines, malformed entries) are
    /// silently skipped.
    ///
    /// # Parameters
    ///
    /// - `markdown` — MEMORY.md formatted content to import.
    /// - `default_agent_id` — Agent ID to use when a parsed line contains no
    ///   `agent` token in its metadata.
    ///
    /// # Returns
    ///
    /// The append-order indices of all successfully imported thoughts, in
    /// import order.
    ///
    /// # Errors
    ///
    /// Returns an [`io::Error`] if any individual [`MentisDb::append_thought`] call fails.
    ///
    /// # Examples
    ///
    /// ```rust,no_run
    /// use std::path::PathBuf;
    /// use mentisdb::MentisDb;
    ///
    /// let mut chain = MentisDb::open_with_key(&PathBuf::from("/tmp/import_demo"), "demo").unwrap();
    /// let markdown = "## Decisions\n\
    ///     - [#0] Decision: Use PostgreSQL (agent alice; importance 0.90)\n";
    /// let indices = chain.import_from_memory_markdown(markdown, "default-agent").unwrap();
    /// assert_eq!(indices.len(), 1);
    /// ```
    pub fn import_from_memory_markdown(
        &mut self,
        markdown: &str,
        default_agent_id: &str,
    ) -> io::Result<Vec<u64>> {
        let mut indices = Vec::new();
        for line in markdown.lines() {
            let Some(parsed) = parse_memory_markdown_line(line) else {
                continue;
            };
            let agent_id = parsed.agent_id.as_deref().unwrap_or(default_agent_id);
            let mut input = ThoughtInput::new(parsed.thought_type, parsed.content)
                .with_role(parsed.role)
                .with_importance(parsed.importance)
                .with_tags(parsed.tags);
            if let Some(conf) = parsed.confidence {
                input = input.with_confidence(conf);
            }
            let thought = self.append_thought(agent_id, input)?;
            indices.push(thought.index);
        }
        Ok(indices)
    }

    /// Return all thoughts in chronological order.
    pub fn thoughts(&self) -> &[Thought] {
        &self.thoughts
    }

    /// Return the set of thought IDs that have been superseded, corrected,
    /// or invalidated by a later thought in the chain.
    ///
    /// Default search excludes these IDs. Use
    /// [`ThoughtQuery::with_include_invalidated`] to include them.
    pub fn invalidated_thought_ids(&self) -> &HashSet<Uuid> {
        &self.invalidated_thought_ids
    }

    /// Return `true` when `thought_id` is currently superseded, corrected, or
    /// invalidated by at least one later thought in the live chain.
    ///
    /// This is an O(1) set lookup, plus the authorization check of
    /// [`MentisDb::strong_link_is_authorized`] on a chain with governed
    /// segments: a link written by someone who may not replace this thought
    /// does not invalidate it (it only contests it, see [`crate::lineage`]).
    /// For point-in-time semantics see [`MentisDb::is_invalidated_as_of`].
    #[inline]
    pub fn is_invalidated(&self, thought_id: Uuid) -> bool {
        // The set is a fast negative filter; an edge whose `invalid_at` has
        // passed (or whose `valid_at` is still ahead) no longer invalidates,
        // exactly as `is_invalidated_as_of(now)` decides.
        self.invalidated_thought_ids.contains(&thought_id)
            && self
                .invalidating_edges
                .get(&thought_id)
                .is_some_and(|edges| {
                    let now = Utc::now();
                    edges.iter().any(|edge| {
                        edge.in_force_at(now)
                            && self.strong_link_is_authorized(edge.source_index, thought_id)
                    })
                })
    }

    /// Return `true` when `thought_id` was invalidated by a relation that was
    /// already in force at `as_of`.
    ///
    /// A thought that is only invalidated *after* `as_of` remains visible for
    /// that point-in-time query. Thoughts never present in the live
    /// invalidation set are never considered invalidated.
    pub fn is_invalidated_as_of(&self, thought_id: Uuid, as_of: DateTime<Utc>) -> bool {
        self.is_invalidated_as_of_for(thought_id, as_of, audience::Audience::Authorized)
    }

    /// [`MentisDb::is_invalidated`] as seen by `audience`.
    ///
    /// A thought superseded only by a thought the audience may not see is
    /// current for that audience: its disappearance would otherwise reveal
    /// that a hidden thought replaced it.
    ///
    /// # Examples
    ///
    /// ```
    /// use mentisdb::audience::Audience;
    /// use mentisdb::{MentisDb, StorageAdapterKind, ThoughtType};
    ///
    /// let dir = std::env::temp_dir().join(format!("mentisdb_doc_invfor_{}", std::process::id()));
    /// let mut chain = MentisDb::open_with_key_and_storage_kind(&dir, "doc", StorageAdapterKind::Binary).unwrap();
    /// let id = chain.append("alice", ThoughtType::Insight, "hello").unwrap().id;
    /// assert!(!chain.is_invalidated_for(id, Audience::Public));
    /// # let _ = std::fs::remove_dir_all(&dir);
    /// ```
    pub fn is_invalidated_for(&self, thought_id: Uuid, audience: audience::Audience) -> bool {
        if !audience.is_public() || !self.segments().has_private() {
            return self.is_invalidated(thought_id);
        }
        self.invalidating_edges
            .get(&thought_id)
            .is_some_and(|edges| {
                let now = Utc::now();
                edges.iter().any(|edge| {
                    edge.in_force_at(now)
                        && self.is_visible_index(edge.source_index, audience)
                        && self.strong_link_is_authorized(edge.source_index, thought_id)
                })
            })
    }

    /// [`MentisDb::is_invalidated_as_of`] as seen by `audience`.
    pub fn is_invalidated_as_of_for(
        &self,
        thought_id: Uuid,
        as_of: DateTime<Utc>,
        audience: audience::Audience,
    ) -> bool {
        if !self.is_invalidated_for(thought_id, audience) {
            return false;
        }
        self.invalidating_edges
            .get(&thought_id)
            .is_some_and(|edges| {
                edges.iter().any(|edge| {
                    edge.in_force_at(as_of)
                        && self.is_visible_index(edge.source_index, audience)
                        && self.strong_link_is_authorized(edge.source_index, thought_id)
                })
            })
    }

    /// The thoughts a ranked query may score: those matching its filter and,
    /// on top of that, its scope.
    fn ranked_candidates<'a>(
        &'a self,
        request: &RankedSearchQuery,
        include_invalidated: bool,
    ) -> Vec<&'a Thought> {
        let mut candidates =
            self.retrieval_candidates(&request.filter, request.as_of, include_invalidated);
        candidates.retain(|thought| request.scope_allows(thought));
        candidates
    }

    /// Select retrieval candidates with shared invalidation and optional
    /// point-in-time rules used by ranked search and context bundles.
    ///
    /// * Live queries (`as_of == None`) exclude currently invalidated thoughts
    ///   unless `include_invalidated` is true (via this flag or the filter).
    /// * Point-in-time queries temporarily allow currently invalidated thoughts
    ///   into the candidate set, then drop those already invalidated at `as_of`
    ///   (unless `include_invalidated` is true).
    fn retrieval_candidates<'a>(
        &'a self,
        filter: &ThoughtQuery,
        as_of: Option<DateTime<Utc>>,
        include_invalidated: bool,
    ) -> Vec<&'a Thought> {
        let mut filter = filter.clone();
        // `ThoughtQuery::limit` means "most recent N matches" for plain
        // queries. Ranked retrieval must rank the full filtered candidate set
        // and apply only `RankedSearchQuery::limit` afterwards, otherwise the
        // best match can be dropped before scoring.
        filter.limit = None;
        if include_invalidated || as_of.is_some() {
            // as_of needs access to thoughts that are live-invalidated but were
            // still current at the historical timestamp.
            filter.include_invalidated = true;
        }
        let candidates = self.query(&filter);
        let Some(as_of) = as_of else {
            return candidates;
        };
        candidates
            .into_iter()
            .filter(|thought| {
                if thought.timestamp > as_of {
                    return false;
                }
                if include_invalidated {
                    return true;
                }
                !self.is_invalidated_as_of_for(thought.id, as_of, filter.audience)
            })
            .collect()
    }

    /// Return the current head hash of the chain, if any.
    pub fn head_hash(&self) -> Option<&str> {
        self.head_thought().map(|thought| thought.hash.as_str())
    }

    /// Total number of implicit edges in the auto-inferred overlay.
    pub fn implicit_edge_count(&self) -> usize {
        self.implicit_edge_overlay
            .as_ref()
            .map(|o| o.edges.values().map(|v| v.len()).sum())
            .unwrap_or(0)
    }

    /// Number of thoughts that have at least one implicit edge.
    pub fn implicit_edge_thought_coverage(&self) -> usize {
        self.implicit_edge_overlay
            .as_ref()
            .map(|o| o.edges.len())
            .unwrap_or(0)
    }

    /// Return a human-readable description of the underlying storage location.
    pub fn storage_location(&self) -> String {
        self.storage.storage_location()
    }

    /// Count thoughts in the on-disk chain file without loading payloads.
    ///
    /// Used by the dashboard cache to detect an external writer that flushed
    /// more thoughts than this live handle has in memory. Returns `None` when
    /// the storage location is not a readable binary chain file.
    pub fn persisted_thought_count(&self) -> Option<u64> {
        count_binary_chain_thoughts(Path::new(&self.storage.storage_location())).ok()
    }

    /// Flush buffered thought storage and any queued sidecar/overlay writes.
    ///
    /// This ensures acknowledged thoughts and their derived vector artifacts
    /// are durable before backup or shutdown.
    ///
    /// # Errors
    ///
    /// The first failure among the thought storage and the derived writes. Each
    /// is attempted even when another fails.
    pub fn flush(&self) -> io::Result<()> {
        let derived = self.flush_pending_derived();
        let overlay = self.persist_dirty_implicit_edge_overlay();
        // The thoughts first in the result: a derived file is rebuilt from them.
        self.storage.flush().and(derived).and(overlay)
    }

    /// Enable or disable immediate persistence on append.
    ///
    /// This also reconfigures the underlying storage adapter when the backend
    /// supports buffered writes.
    ///
    /// # Errors
    ///
    /// Returns an [`io::Error`] if the underlying storage adapter cannot switch
    /// modes or flush pending buffered writes during the transition.
    pub fn set_auto_flush(&mut self, auto_flush: bool) -> io::Result<()> {
        self.storage.set_auto_flush(auto_flush)?;
        self.auto_flush = auto_flush;
        if auto_flush {
            self.maybe_flush_agent_registry(true)?;
            self.maybe_flush_chain_registration(true)?;
        }
        Ok(())
    }

    /// Enable automatic deduplication with the given similarity threshold.
    ///
    /// When a new thought is appended, its normalized lexical tokens are
    /// compared against recent thoughts using Jaccard similarity. If the
    /// best match exceeds `threshold` (0.0–1.0), a `Supersedes` relation
    /// is automatically added pointing to the most similar prior thought.
    ///
    /// Set to `None` to disable dedup (the default).
    pub fn with_dedup_threshold(&mut self, threshold: Option<f32>) -> &mut Self {
        self.dedup_threshold = threshold;
        self
    }

    /// Set how many recent thoughts to scan during dedup checking.
    ///
    /// Defaults to 64. Larger values catch more duplicates but cost more
    /// per append on long chains.
    pub fn with_dedup_scan_window(&mut self, window: usize) -> &mut Self {
        self.dedup_scan_window = window.max(1);
        self
    }

    /// Set the cosine similarity threshold for auto-inferred semantic edges.
    ///
    /// Defaults to 0.85. Values are clamped to [0.5, 1.0].
    pub fn with_auto_edge_threshold(&mut self, threshold: f32) -> &mut Self {
        self.auto_edge_threshold = threshold.clamp(0.5, 1.0);
        self
    }

    /// Set the maximum number of implicit neighbors per thought.
    ///
    /// Defaults to 5. Values are clamped to [1, 20].
    pub fn with_auto_edge_k(&mut self, k: usize) -> &mut Self {
        self.auto_edge_k = k.clamp(1, 20);
        self
    }

    /// Attaches a webhook manager to receive notifications when thoughts are appended.
    ///
    /// When set, each successful [`append_thought`](Self::append_thought) call
    /// fires webhook deliveries asynchronously without blocking the caller.
    /// Use this when embedding MentisDb in a server context where webhook
    /// notifications are desired.
    #[cfg(feature = "server")]
    pub fn with_webhook_manager(&mut self, manager: crate::webhooks::WebhookManager) -> &mut Self {
        self.webhook_manager = Some(manager);
        self
    }

    /// Detach this chain from on-disk registry synchronization.
    ///
    /// This is used when a chain is being deleted while live handles still
    /// exist in memory. Without detaching persistence metadata first, the
    /// final live handle could re-register the chain during [`Drop`]. The
    /// handle takes no more thoughts: an append answers `NotFound`, since what
    /// it wrote would be lost with the chain.
    pub fn detach_persistence(&mut self) {
        self.removed = true;
        self.persistence = None;
        self.pending_agent_registry_sync = false;
        self.pending_agent_registry_updates = 0;
        self.pending_entity_type_registry_sync = false;
        self.pending_entity_type_registry_updates = 0;
        self.pending_chain_registration_sync = false;
        self.pending_chain_registration_updates = 0;
    }

    fn persist_agent_registry(&self) -> io::Result<()> {
        if let Some(metadata) = &self.persistence {
            save_agent_registry(
                &metadata.chain_dir,
                &metadata.chain_key,
                metadata.storage_kind,
                &self.agent_registry,
            )?;
        }
        Ok(())
    }

    /// Record that the agent registry changed in memory. `identity` is `true`
    /// when the change cannot be reconstructed from the chain on reload.
    fn mark_agent_registry_dirty(&mut self, _identity: bool) {
        if self.persistence.is_some() {
            self.pending_agent_registry_sync = true;
            self.pending_agent_registry_updates =
                self.pending_agent_registry_updates.saturating_add(1);
        }
    }

    fn maybe_flush_agent_registry(&mut self, force: bool) -> io::Result<()> {
        if !self.pending_agent_registry_sync {
            return Ok(());
        }
        if force || self.pending_agent_registry_updates >= AGENT_REGISTRY_FLUSH_THRESHOLD {
            self.persist_agent_registry()?;
            self.pending_agent_registry_sync = false;
            self.pending_agent_registry_updates = 0;
        }
        Ok(())
    }

    fn persist_entity_type_registry(&self) -> io::Result<()> {
        if let Some(metadata) = &self.persistence {
            save_entity_type_registry(
                &metadata.chain_dir,
                &metadata.chain_key,
                metadata.storage_kind,
                &self.entity_type_registry,
            )?;
        }
        Ok(())
    }

    fn mark_entity_type_registry_dirty(&mut self) {
        if self.persistence.is_some() {
            self.pending_entity_type_registry_sync = true;
            self.pending_entity_type_registry_updates =
                self.pending_entity_type_registry_updates.saturating_add(1);
        }
    }

    fn maybe_flush_entity_type_registry(&mut self, force: bool) -> io::Result<()> {
        if !self.pending_entity_type_registry_sync {
            return Ok(());
        }
        if force
            || self.auto_flush
            || self.pending_entity_type_registry_updates >= ENTITY_TYPE_REGISTRY_FLUSH_THRESHOLD
        {
            self.persist_entity_type_registry()?;
            self.pending_entity_type_registry_sync = false;
            self.pending_entity_type_registry_updates = 0;
        }
        Ok(())
    }

    fn mark_chain_registration_dirty(&mut self) {
        if self.persistence.is_some() {
            self.pending_chain_registration_sync = true;
            self.pending_chain_registration_updates =
                self.pending_chain_registration_updates.saturating_add(1);
        }
    }

    fn maybe_flush_chain_registration(&mut self, force: bool) -> io::Result<()> {
        if !self.pending_chain_registration_sync {
            return Ok(());
        }
        if force || self.pending_chain_registration_updates >= CHAIN_REGISTRATION_FLUSH_THRESHOLD {
            self.persist_chain_registration()?;
            self.pending_chain_registration_sync = false;
            self.pending_chain_registration_updates = 0;
        }
        Ok(())
    }

    /// Rebuild the lexical index when an agent record's indexed text changed.
    ///
    /// The index stores each thought's agent registry tokens at observe time, so
    /// a description, owner, display name or alias added later was invisible to
    /// search until the next restart. `only` limits the check to one agent (the
    /// append path); `None` checks every agent. An agent seen for the first
    /// time never triggers a rebuild: it has no earlier thoughts to refresh.
    fn sync_lexical_registry(&mut self, only: Option<&str>) {
        let mut changed = false;
        for (id, record) in &self.agent_registry.agents {
            if only.is_some_and(|agent| agent != id) {
                continue;
            }
            let hash = crate::search::lexical::agent_registry_text_hash(record);
            if let Some(previous) = self.lexical_registry_hashes.insert(id.clone(), hash) {
                changed |= previous != hash;
            }
        }
        if changed {
            self.lexical_index = crate::search::lexical::LexicalIndex::build_with_registry(
                &self.thoughts,
                &self.agent_registry,
            );
        }
    }

    fn persist_registries(&mut self) -> io::Result<()> {
        self.sync_lexical_registry(None);
        self.mark_agent_registry_dirty(true);
        self.maybe_flush_agent_registry(true)?;
        self.mark_entity_type_registry_dirty();
        self.maybe_flush_entity_type_registry(true)?;
        self.mark_chain_registration_dirty();
        self.maybe_flush_chain_registration(true)
    }

    pub(crate) fn persist_import_metadata(&mut self) -> io::Result<()> {
        self.persist_registries()
    }

    fn persist_chain_registration(&self) -> io::Result<()> {
        // A governance record flags the chain even before its policy is
        // committed in memory.
        let governed = self
            .thoughts
            .last()
            .is_some_and(|thought| thought.thought_type == ThoughtType::AccessPolicy);
        self.persist_chain_registration_as(governed || self.segments().has_private())
    }

    fn persist_chain_registration_as(&self, has_private: bool) -> io::Result<()> {
        let Some(metadata) = &self.persistence else {
            return Ok(());
        };

        let _guard = CHAIN_REGISTRY_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let mut registry = load_mentisdb_registry(&metadata.chain_dir)?;
        let now = Utc::now();
        let created_at = registry
            .chains
            .get(&metadata.chain_key)
            .map(|entry| entry.created_at)
            .unwrap_or(now);
        registry.chains.insert(
            metadata.chain_key.clone(),
            MentisDbRegistration {
                chain_key: metadata.chain_key.clone(),
                version: MENTISDB_CURRENT_VERSION,
                storage_adapter: metadata.storage_kind,
                storage_location: self.storage.storage_location(),
                thought_count: self.thoughts.len() as u64,
                agent_count: self.agent_registry.agents.len(),
                entity_type_count: self.entity_type_registry.entity_types.len(),
                has_private,
                public_thought_count: self.visible_thought_count(audience::Audience::Public) as u64,
                created_at,
                updated_at: now,
            },
        );
        save_mentisdb_registry(&metadata.chain_dir, &registry)
    }

    /// Extract structured memories from free-form text using an LLM.
    ///
    /// This method is **opt-in**: no HTTP client is initialized unless
    /// this method is called. The LLM is called with a prompt that asks
    /// it to extract typed memory records from the provided text.
    ///
    /// The returned [`ExtractionResult`] contains [`ThoughtInput`] records that
    /// are **not** automatically appended. Callers should review, optionally
    /// sign, and append each thought manually.
    ///
    /// # Configuration
    ///
    /// The `config` parameter controls the LLM endpoint and credentials.
    /// Build it with [`LlmExtractionConfig::from_env()`] to read from
    /// environment variables:
    /// - `OPENAI_API_KEY` (required)
    /// - `LLM_BASE_URL` (defaults to `https://api.openai.com/v1`)
    /// - `LLM_MODEL` (defaults to `gpt-4o`)
    ///
    /// # Errors
    ///
    /// Returns [`LlmExtractionError`] if:
    /// - `OPENAI_API_KEY` is not set
    /// - LLM API call fails or returns an HTTP error
    /// - The response cannot be parsed into structured memories
    ///
    /// # Example
    ///
    /// ```rust,no_run
    /// use std::path::PathBuf;
    /// use mentisdb::{MentisDb, LlmExtractionConfig};
    ///
    /// # async fn run() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    /// let config = LlmExtractionConfig::from_env()?;
    /// let chain = MentisDb::open_with_key(PathBuf::from("/tmp/mentisdb"), "agent-brain")?;
    ///
    /// let extraction = chain
    ///     .extract_memories(
    ///         "User prefers dark mode. They asked about enterprise pricing.",
    ///         &config,
    ///     )
    ///     .await?;
    ///
    /// for thought in extraction.thoughts {
    ///     println!("Extracted: {:?}", thought.thought_type);
    /// }
    /// # Ok(())
    /// # }
    /// ```
    #[cfg(feature = "llm-extraction")]
    pub async fn extract_memories(
        &self,
        text: &str,
        config: &LlmExtractionConfig,
    ) -> Result<ExtractionResult, LlmExtractionError> {
        crate::llm::extract_memories_from_text(text, config, None).await
    }

    /// Return an estimate of the in-memory lexical index size in bytes.
    ///
    /// The lexical index is rebuilt from the durable chain file at open time
    /// and lives only in RAM. This value is useful for dashboard operators
    /// who want to understand the memory footprint of each loaded chain.
    pub fn estimated_lexical_index_bytes(&self) -> u64 {
        self.lexical_index.estimated_memory_bytes()
    }
}

impl Drop for MentisDb {
    fn drop(&mut self) {
        let _ = self.maybe_flush_agent_registry(true);
        let _ = self.maybe_flush_entity_type_registry(true);
        let _ = self.maybe_flush_chain_registration(true);
        let _ = self.flush_pending_derived();
        let _ = self.persist_dirty_implicit_edge_overlay();
    }
}

/// Stable filename derived from a chain key rather than mutable agent profile data.
///
/// # Example
///
/// ```
/// use mentisdb::chain_filename;
///
/// let a = chain_filename("agent1", "Researcher", Some("rust"), Some("careful"));
/// let b = chain_filename("agent1", "Different", Some("go"), Some("direct"));
/// let c = chain_filename("agent2", "Researcher", Some("rust"), Some("careful"));
///
/// assert_eq!(a, b);
/// assert_ne!(a, c);
/// ```
pub fn chain_filename(
    chain_key: &str,
    _agent_name: &str,
    _expertise: Option<&str>,
    _personality: Option<&str>,
) -> String {
    chain_storage_filename(chain_key, StorageAdapterKind::default())
}

/// Maximum accepted chain key length in bytes.
pub const MAX_CHAIN_KEY_BYTES: usize = 256;

/// Rejects chain keys that must never name a chain.
///
/// A chain key becomes part of a file name and of every authorization
/// decision, so it must be a visible identifier: not empty or whitespace-only
/// (such a key would collide with the "no chain given" default and creates
/// the unnameable `-<hash>.tcbin` file), at most [`MAX_CHAIN_KEY_BYTES`] bytes,
/// and free of control characters (NUL, newlines, escapes) that corrupt logs,
/// registries and terminals. Leading and trailing spaces are allowed here;
/// request handlers trim before calling (see `server::normalize_chain_key`).
///
/// # Errors
///
/// [`io::ErrorKind::InvalidInput`] naming the violated rule.
///
/// # Examples
///
/// ```
/// use mentisdb::validate_chain_key;
///
/// assert!(validate_chain_key("project-memory").is_ok());
/// assert!(validate_chain_key("").is_err());
/// assert!(validate_chain_key("  \t ").is_err());
/// assert!(validate_chain_key("a\nb").is_err());
/// assert!(validate_chain_key(&"x".repeat(257)).is_err());
/// ```
pub fn validate_chain_key(chain_key: &str) -> io::Result<()> {
    let invalid = |message: &str| io::Error::new(io::ErrorKind::InvalidInput, message.to_string());
    if chain_key.trim().is_empty() {
        return Err(invalid("chain_key must not be empty"));
    }
    if chain_key.len() > MAX_CHAIN_KEY_BYTES {
        return Err(invalid("chain_key exceeds the maximum length"));
    }
    if chain_key.chars().any(char::is_control) {
        return Err(invalid("chain_key must not contain control characters"));
    }
    Ok(())
}

/// Stable filename derived from a chain key and storage adapter kind.
///
/// # Example
///
/// ```
/// use mentisdb::{chain_storage_filename, StorageAdapterKind};
///
/// let binary = chain_storage_filename("agent1", StorageAdapterKind::Binary);
///
/// assert!(binary.ends_with(".tcbin"));
/// ```
pub fn chain_storage_filename(chain_key: &str, kind: StorageAdapterKind) -> String {
    let mut hasher = Sha256::new();
    hasher.update(chain_key.as_bytes());
    let digest = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    let fingerprint = &digest[..16];

    let safe_key: String = chain_key
        .chars()
        .map(|character| {
            if character.is_alphanumeric() || character == '-' || character == '_' {
                character
            } else {
                '_'
            }
        })
        .collect();

    format!("{safe_key}-{fingerprint}.{}", kind.file_extension())
}

/// Recover the stable chain key portion from a MentisDb storage filename.
///
/// This reverses the filename convention used by [`chain_storage_filename`]
/// and returns the durable chain key prefix as stored in the filename. The
/// returned value matches the filename-safe key, so callers should treat it as
/// the persisted chain identifier rather than as an exact reconstruction of an
/// arbitrary original input string.
///
/// # Example
///
/// ```
/// use mentisdb::{chain_key_from_storage_filename, chain_storage_filename, StorageAdapterKind};
///
/// let filename = chain_storage_filename("borganism-brain", StorageAdapterKind::Binary);
/// let chain_key = chain_key_from_storage_filename(&filename).unwrap();
///
/// assert_eq!(chain_key, "borganism-brain");
/// ```
pub fn chain_key_from_storage_filename(filename: &str) -> Option<String> {
    let (stem, extension) = filename.rsplit_once('.')?;
    // Accept both binary (.tcbin) and legacy jsonl (.jsonl) extensions so that
    // migration discovery continues to work for old files on disk.
    if extension != StorageAdapterKind::Binary.file_extension()
        && extension != StorageAdapterKind::Jsonl.file_extension()
    {
        return None;
    }

    let (chain_key, fingerprint) = stem.rsplit_once('-')?;
    if fingerprint.len() != 16
        || !fingerprint
            .chars()
            .all(|character| character.is_ascii_hexdigit())
    {
        return None;
    }

    Some(chain_key.to_string())
}

/// The registry entry of the chain opened as `chain_key`.
///
/// A key such as `team/a` is registered as `team_a`, the name its file carries.
#[cfg(feature = "server")]
pub(crate) fn registration_of<'a>(
    registry: &'a MentisDbRegistry,
    chain_key: &str,
) -> Option<&'a MentisDbRegistration> {
    registry.chains.get(chain_key).or_else(|| {
        let name = chain_storage_filename(chain_key, StorageAdapterKind::Binary);
        let entry = registry
            .chains
            .get(&chain_key_from_storage_filename(&name)?)?;
        has_file_of(entry, chain_key).then_some(entry)
    })
}

/// Whether the file of `entry` is the one that opening `chain_key` opens.
#[cfg(feature = "server")]
pub(crate) fn has_file_of(entry: &MentisDbRegistration, chain_key: &str) -> bool {
    let name = chain_storage_filename(chain_key, entry.storage_adapter);
    Path::new(&entry.storage_location).file_name() == Some(name.as_ref())
}

fn derive_persistence_metadata(storage: &dyn StorageAdapter) -> Option<ChainPersistenceMetadata> {
    let storage_path = storage.storage_path()?;
    let file_name = storage_path.file_name()?.to_str()?;
    let chain_key = chain_key_from_storage_filename(file_name)?;
    Some(ChainPersistenceMetadata {
        chain_key,
        chain_dir: storage_path.parent()?.to_path_buf(),
        storage_kind: storage.storage_kind(),
    })
}

fn mentisdb_registry_path(chain_dir: &Path) -> PathBuf {
    chain_dir.join(MENTISDB_REGISTRY_FILENAME)
}

fn legacy_thoughtchain_registry_path(chain_dir: &Path) -> PathBuf {
    chain_dir.join(LEGACY_THOUGHTCHAIN_REGISTRY_FILENAME)
}

fn resolve_registry_path(chain_dir: &Path) -> io::Result<PathBuf> {
    let mentisdb_path = mentisdb_registry_path(chain_dir);
    if mentisdb_path.exists() {
        return Ok(mentisdb_path);
    }

    let legacy_path = legacy_thoughtchain_registry_path(chain_dir);
    if legacy_path.exists() {
        fs::rename(&legacy_path, &mentisdb_path)?;
        return Ok(mentisdb_path);
    }

    Ok(mentisdb_path)
}

fn vector_search_error_to_io<E: fmt::Display>(error: VectorSearchError<E>) -> io::Error {
    match error {
        VectorSearchError::Io(error) => error,
        VectorSearchError::MissingPersistenceMetadata => io::Error::new(
            io::ErrorKind::Unsupported,
            "this MentisDb handle does not expose stable persistence metadata",
        ),
        other => io::Error::other(other.to_string()),
    }
}

fn chain_agent_registry_path(
    chain_dir: &Path,
    chain_key: &str,
    storage_kind: StorageAdapterKind,
) -> PathBuf {
    let storage_file = chain_storage_filename(chain_key, storage_kind);
    let stem = storage_file
        .strip_suffix(&format!(".{}", storage_kind.file_extension()))
        .unwrap_or(&storage_file);
    chain_dir.join(format!("{stem}.agents.json"))
}

fn chain_vector_sidecar_path(
    chain_dir: &Path,
    chain_key: &str,
    storage_kind: StorageAdapterKind,
    metadata: &crate::search::EmbeddingMetadata,
) -> PathBuf {
    let storage_file = chain_storage_filename(chain_key, storage_kind);
    let stem = storage_file
        .strip_suffix(&format!(".{}", storage_kind.file_extension()))
        .unwrap_or(&storage_file);
    let model = sanitize_sidecar_component(&metadata.model_id);
    let version = sanitize_sidecar_component(&metadata.embedding_version);
    chain_dir.join(format!(
        "{stem}.vectors.{model}.{version}.{}d.json",
        metadata.dimension
    ))
}

fn chain_vector_hnsw_graph_path(
    chain_dir: &Path,
    chain_key: &str,
    storage_kind: StorageAdapterKind,
    metadata: &crate::search::EmbeddingMetadata,
) -> PathBuf {
    let storage_file = chain_storage_filename(chain_key, storage_kind);
    let stem = storage_file
        .strip_suffix(&format!(".{}", storage_kind.file_extension()))
        .unwrap_or(&storage_file);
    let model = sanitize_sidecar_component(&metadata.model_id);
    let version = sanitize_sidecar_component(&metadata.embedding_version);
    chain_dir.join(format!(
        "{stem}.vectors.{model}.{version}.{}d.hnsw.bin",
        metadata.dimension
    ))
}

/// One `(document id, vector)` pair per sidecar entry, sharing the entry's
/// row: building an index from these copies no vector.
type SharedDocuments = Vec<(String, crate::search::flat_store::VectorRow)>;

fn sidecar_entries_to_rows(entries: &[crate::search::VectorSidecarEntry]) -> SharedDocuments {
    entries
        .iter()
        .map(|entry| (entry.thought_id.to_string(), entry.vector.clone()))
        .collect()
}

fn load_or_build_hnsw_backend(
    path: &Path,
    metadata: &crate::search::EmbeddingMetadata,
    documents: SharedDocuments,
) -> VectorBackendBuildResult {
    if path.exists() {
        // Trust the persisted graph only when it was built from exactly these
        // documents: entry count alone would accept a same-size graph whose
        // content (or embedding model) differs.
        let expected = crate::search::hnsw_backend::documents_digest(
            metadata,
            documents.iter().map(|(id, row)| (id.as_str(), &row[..])),
        );
        if let Ok(mut backend) = crate::search::hnsw_backend::HnswBackend::load_from_path_matching(
            path, metadata, &expected,
        ) {
            if backend.document_count() == documents.len() {
                backend.share_cached_rows(&documents);
                return VectorBackendBuildResult::ready(Some(crate::search::VectorBackend::Hnsw(
                    Box::new(backend),
                )));
            }
        }
    }

    // Keep an Exact placeholder available while the approximate graph is built
    // so ranked/vector queries can continue to return results.
    let placeholder = crate::search::VectorIndex::from_rows(metadata.clone(), documents.clone())
        .ok()
        .map(crate::search::VectorBackend::Exact);

    if crate::search::hnsw_backend::hnsw_background_build_enabled() {
        let metadata_for_thread = metadata.clone();
        let path_for_thread = path.to_path_buf();
        let handle = std::thread::spawn(move || {
            let backend =
                crate::search::hnsw_backend::HnswBackend::from_rows(metadata_for_thread, documents)
                    .ok()?;
            if let Err(e) = backend.persist_to_path(&path_for_thread) {
                eprintln!(
                    "[mentisdb] background HNSW build: failed to persist graph to {path_for_thread:?}: {e}"
                );
            }
            Some(crate::search::VectorBackend::Hnsw(Box::new(backend)))
        });
        return VectorBackendBuildResult::with_pending(
            placeholder,
            PendingVectorBackendBuild { handle },
        );
    }

    if let Ok(backend) =
        crate::search::hnsw_backend::HnswBackend::from_rows(metadata.clone(), documents)
    {
        if let Err(e) = backend.persist_to_path(path) {
            eprintln!("[mentisdb] HNSW build: failed to persist graph to {path:?}: {e}");
        }
        VectorBackendBuildResult::ready(Some(crate::search::VectorBackend::Hnsw(Box::new(backend))))
    } else {
        VectorBackendBuildResult::ready(None)
    }
}

/// Result of constructing a [`VectorBackend`], potentially with an ongoing
/// background HNSW graph build.
struct VectorBackendBuildResult {
    backend: Option<crate::search::VectorBackend>,
    pending: Option<PendingVectorBackendBuild>,
}

impl VectorBackendBuildResult {
    fn ready(backend: Option<crate::search::VectorBackend>) -> Self {
        Self {
            backend,
            pending: None,
        }
    }

    fn with_pending(
        backend: Option<crate::search::VectorBackend>,
        pending: PendingVectorBackendBuild,
    ) -> Self {
        Self {
            backend,
            pending: Some(pending),
        }
    }
}

fn build_vector_backend_async(
    metadata: &crate::search::EmbeddingMetadata,
    documents: SharedDocuments,
    graph_path: Option<&Path>,
) -> VectorBackendBuildResult {
    let kind = crate::search::select_backend_kind(documents.len());
    if kind == crate::search::VectorBackendKind::Hnsw {
        if let Some(path) = graph_path {
            return load_or_build_hnsw_backend(path, metadata, documents);
        }
    }
    VectorBackendBuildResult::ready(
        crate::search::VectorIndex::from_rows(metadata.clone(), documents)
            .ok()
            .map(crate::search::VectorBackend::Exact),
    )
}

fn chain_vector_sidecar_config_path(
    chain_dir: &Path,
    chain_key: &str,
    storage_kind: StorageAdapterKind,
) -> PathBuf {
    let storage_file = chain_storage_filename(chain_key, storage_kind);
    let stem = storage_file
        .strip_suffix(&format!(".{}", storage_kind.file_extension()))
        .unwrap_or(&storage_file);
    chain_dir.join(format!("{stem}.vectors.managed.json"))
}

fn chain_auto_edges_path(
    chain_dir: &Path,
    chain_key: &str,
    storage_kind: StorageAdapterKind,
) -> PathBuf {
    let storage_file = chain_storage_filename(chain_key, storage_kind);
    let stem = storage_file
        .strip_suffix(&format!(".{}", storage_kind.file_extension()))
        .unwrap_or(&storage_file);
    chain_dir.join(format!("{stem}.auto_edges.bin"))
}

fn sanitize_sidecar_component(value: &str) -> String {
    let safe: String = value
        .chars()
        .map(|character| match character {
            'a'..='z' | 'A'..='Z' | '0'..='9' => character.to_ascii_lowercase(),
            _ => '-',
        })
        .collect();
    let trimmed = safe.trim_matches('-');
    if trimmed.is_empty() {
        "default".to_string()
    } else {
        trimmed.to_string()
    }
}

fn normalize_managed_vector_sidecar_configs(
    providers: Vec<ManagedVectorSidecarConfig>,
) -> Vec<ManagedVectorSidecarConfig> {
    let mut normalized = BTreeMap::new();
    for provider in providers {
        normalized.insert(provider.provider_kind, provider.enabled);
    }
    if normalized.is_empty() {
        normalized.insert(ManagedVectorProviderKind::LocalTextV1, true);
    }
    normalized
        .into_iter()
        .map(|(provider_kind, enabled)| ManagedVectorSidecarConfig {
            provider_kind,
            enabled,
        })
        .collect()
}

fn load_managed_vector_sidecar_config(
    chain_dir: &Path,
    chain_key: &str,
    storage_kind: StorageAdapterKind,
) -> io::Result<ManagedVectorSidecarConfigFile> {
    let path = chain_vector_sidecar_config_path(chain_dir, chain_key, storage_kind);
    if !path.exists() {
        return Ok(ManagedVectorSidecarConfigFile::default());
    }
    let file = File::open(path)?;
    let mut config: ManagedVectorSidecarConfigFile = serde_json::from_reader(BufReader::new(file))
        .map_err(|error| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("Failed to deserialize managed vector sidecar config: {error}"),
            )
        })?;
    if config.version != MANAGED_VECTOR_SIDECAR_CONFIG_VERSION {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "Unsupported managed vector sidecar config version {}",
                config.version
            ),
        ));
    }
    config.providers = normalize_managed_vector_sidecar_configs(config.providers);
    Ok(config)
}

fn save_managed_vector_sidecar_config(
    chain_dir: &Path,
    chain_key: &str,
    storage_kind: StorageAdapterKind,
    config: &ManagedVectorSidecarConfigFile,
) -> io::Result<()> {
    let path = chain_vector_sidecar_config_path(chain_dir, chain_key, storage_kind);
    if let Some(parent) = path.parent() {
        private_fs::create_dir_all(parent)?;
    }
    write_json_atomic(&path, config, false, "managed vector sidecar config")
}

fn load_agent_registry(
    chain_dir: &Path,
    chain_key: &str,
    storage_kind: StorageAdapterKind,
) -> io::Result<AgentRegistry> {
    let path = chain_agent_registry_path(chain_dir, chain_key, storage_kind);
    if !path.exists() {
        return Ok(AgentRegistry::default());
    }

    let file = fs::File::open(path)?;
    serde_json::from_reader(file).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Failed to deserialize agent registry: {error}"),
        )
    })
}

/// Process-wide guard making every read-modify-write of the chain registry
/// atomic across threads.
static CHAIN_REGISTRY_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Serialize `value` as JSON to `path` through a unique sibling temp file and
/// an atomic rename, so readers and crashes never observe a truncated or
/// half-written registry. No fsync: registries are rewritten on every append
/// and are rebuildable from the canonical chain, so only atomicity matters.
fn write_json_atomic<T: Serialize>(
    path: &Path,
    value: &T,
    pretty: bool,
    what: &str,
) -> io::Result<()> {
    static TEMP_SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let sequence = TEMP_SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut temp_name = path.as_os_str().to_owned();
    temp_name.push(format!(".tmp-{}-{sequence}", std::process::id()));
    let temp_path = PathBuf::from(temp_name);
    let result = (|| {
        let mut writer = BufWriter::new(private_fs::create(&temp_path)?);
        let serialized = if pretty {
            serde_json::to_writer_pretty(&mut writer, value)
        } else {
            serde_json::to_writer(&mut writer, value)
        };
        serialized
            .map_err(|error| io::Error::other(format!("Failed to serialize {what}: {error}")))?;
        writer.flush()?;
        if fsync_on_commit() {
            // Without this the rename can reach disk before the data, leaving a
            // zero-length registry after a power loss. Gated like the chain's
            // group-commit sync (`MENTISDB_FSYNC=1`): a sync per registry per
            // append is milliseconds on macOS.
            writer.get_ref().sync_all()?;
        }
        drop(writer);
        fs::rename(&temp_path, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp_path);
    }
    result
}

fn save_agent_registry(
    chain_dir: &Path,
    chain_key: &str,
    storage_kind: StorageAdapterKind,
    registry: &AgentRegistry,
) -> io::Result<()> {
    let path = chain_agent_registry_path(chain_dir, chain_key, storage_kind);
    if let Some(parent) = path.parent() {
        private_fs::create_dir_all(parent)?;
    }
    write_json_atomic(&path, registry, false, "agent registry")
}

fn chain_entity_type_registry_path(
    chain_dir: &Path,
    chain_key: &str,
    storage_kind: StorageAdapterKind,
) -> PathBuf {
    let storage_file = chain_storage_filename(chain_key, storage_kind);
    let stem = storage_file
        .strip_suffix(&format!(".{}", storage_kind.file_extension()))
        .unwrap_or(&storage_file);
    chain_dir.join(format!("{stem}.entity-types.json"))
}

fn load_entity_type_registry(
    chain_dir: &Path,
    chain_key: &str,
    storage_kind: StorageAdapterKind,
) -> io::Result<EntityTypeRegistry> {
    let path = chain_entity_type_registry_path(chain_dir, chain_key, storage_kind);
    if !path.exists() {
        return Ok(EntityTypeRegistry::default());
    }

    let file = fs::File::open(path)?;
    serde_json::from_reader(file).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Failed to deserialize entity type registry: {error}"),
        )
    })
}

fn save_entity_type_registry(
    chain_dir: &Path,
    chain_key: &str,
    storage_kind: StorageAdapterKind,
    registry: &EntityTypeRegistry,
) -> io::Result<()> {
    let path = chain_entity_type_registry_path(chain_dir, chain_key, storage_kind);
    if let Some(parent) = path.parent() {
        private_fs::create_dir_all(parent)?;
    }
    write_json_atomic(&path, registry, false, "entity type registry")
}

fn load_mentisdb_registry(chain_dir: &Path) -> io::Result<MentisDbRegistry> {
    let path = resolve_registry_path(chain_dir)?;
    if !path.exists() {
        return Ok(MentisDbRegistry {
            version: MENTISDB_CURRENT_VERSION,
            chains: BTreeMap::new(),
        });
    }

    let file = fs::File::open(path)?;
    let mut registry: MentisDbRegistry = serde_json::from_reader(file).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Failed to deserialize MentisDB registry: {error}"),
        )
    })?;
    // Always normalise the in-memory version to the current schema version so
    // callers that compare against `MENTISDB_CURRENT_VERSION` see a consistent
    // value regardless of when the file was last written.
    registry.version = MENTISDB_CURRENT_VERSION;
    Ok(registry)
}

fn save_mentisdb_registry(chain_dir: &Path, registry: &MentisDbRegistry) -> io::Result<()> {
    let path = mentisdb_registry_path(chain_dir);
    if let Some(parent) = path.parent() {
        private_fs::create_dir_all(parent)?;
    }
    write_json_atomic(&path, registry, true, "MentisDB registry")?;

    let legacy_path = legacy_thoughtchain_registry_path(chain_dir);
    if legacy_path.exists() {
        fs::remove_file(legacy_path)?;
    }

    Ok(())
}

pub(crate) fn save_registered_chains<P: AsRef<Path>>(
    chain_dir: P,
    registry: &MentisDbRegistry,
) -> io::Result<()> {
    save_mentisdb_registry(chain_dir.as_ref(), registry)
}

fn resolve_storage_kind_for_chain(
    chain_dir: &Path,
    chain_key: &str,
    default_kind: StorageAdapterKind,
) -> io::Result<StorageAdapterKind> {
    let registry = load_mentisdb_registry(chain_dir)?;
    if let Some(entry) = registry.chains.get(chain_key) {
        if entry.storage_adapter == StorageAdapterKind::Jsonl {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                format!(
                    "JSONL chains are no longer supported for active use; \
                     please run `mentisdb migrate` first to convert chain '{chain_key}' to binary."
                ),
            ));
        }
        return Ok(entry.storage_adapter);
    }

    let jsonl_exists = chain_dir
        .join(chain_storage_filename(chain_key, StorageAdapterKind::Jsonl))
        .exists();
    let binary_exists = chain_dir
        .join(chain_storage_filename(
            chain_key,
            StorageAdapterKind::Binary,
        ))
        .exists();

    match (jsonl_exists, binary_exists) {
        (true, false) => Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!(
                "JSONL chains are no longer supported for active use; \
                 please run `mentisdb migrate` first to convert chain '{chain_key}' to binary."
            ),
        )),
        (false, true) => Ok(StorageAdapterKind::Binary),
        (false, false) => Ok(default_kind),
        (true, true) => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "Conflicting storage files exist for chain '{chain_key}' without a registry entry"
            ),
        )),
    }
}

/// Load the registry of all known thought chains for a storage directory.
pub fn load_registered_chains<P: AsRef<Path>>(chain_dir: P) -> io::Result<MentisDbRegistry> {
    load_mentisdb_registry(chain_dir.as_ref())
}

/// The file of a registered chain in `chain_dir`.
///
/// The chain's own file, if it has one. Only without it, as for a chain an
/// earlier version listed under the name its file carries, does the recorded
/// file count.
///
/// Of the path the registry records only the name counts, and only when it is
/// one of this chain's. A copied or restored data directory can still record
/// the path of the original, whose files belong to another instance. The name
/// can differ from the one made of `chain_key`: a chain opened as `a/b` is
/// registered as `a_b`, under the fingerprint of `a/b`.
fn registered_chain_file(
    chain_dir: &Path,
    chain_key: &str,
    entry: &MentisDbRegistration,
) -> PathBuf {
    let own = chain_dir.join(chain_storage_filename(chain_key, entry.storage_adapter));
    if own.exists() {
        return own;
    }
    let recorded = Path::new(&entry.storage_location)
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| chain_key_from_storage_filename(name).as_deref() == Some(chain_key));
    match recorded {
        Some(name) => chain_dir.join(name),
        None => own,
    }
}

/// Remove a chain from the registry and delete its files from disk: its storage
/// file, agent and entity type registries, vector files, edge overlay and signed
/// checkpoint. Scratch files that a crash left beside other files can remain.
/// Nothing outside `chain_dir` is touched, whatever path the registry records.
///
/// If the chain is not registered this is a no-op. The in-memory cache held by
/// a running daemon must be purged separately by the caller.
pub fn deregister_chain<P: AsRef<Path>>(chain_dir: P, chain_key: &str) -> io::Result<()> {
    let chain_dir = chain_dir.as_ref();
    let removed = {
        let _guard = CHAIN_REGISTRY_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let mut registry = load_mentisdb_registry(chain_dir)?;
        let removed = registry.chains.remove(chain_key);
        if removed.is_some() {
            save_mentisdb_registry(chain_dir, &registry)?;
        }
        removed
    };
    if let Some(entry) = removed {
        let storage_path = registered_chain_file(chain_dir, chain_key, &entry);
        if storage_path.exists() {
            fs::remove_file(storage_path)?;
        }
        let agent_registry_path =
            chain_agent_registry_path(chain_dir, chain_key, entry.storage_adapter);
        if agent_registry_path.exists() {
            fs::remove_file(agent_registry_path)?;
        }
        let entity_type_registry_path =
            chain_entity_type_registry_path(chain_dir, chain_key, entry.storage_adapter);
        if entity_type_registry_path.exists() {
            fs::remove_file(entity_type_registry_path)?;
        }
        let storage_file = chain_storage_filename(chain_key, entry.storage_adapter);
        let stem = storage_file
            .strip_suffix(&format!(".{}", entry.storage_adapter.file_extension()))
            .unwrap_or(&storage_file);
        // Every vector file, whatever its ending: settings, snapshots, logs, graphs and the
        // scratch files of a crash. The stem ends in a hash of the key, so no other chain matches.
        let vector_prefix = format!("{stem}.vectors.");
        // A checkpoint left behind would lock a chain made again under this key.
        let derived = ["auto_edges.bin", "verified.json", "verified.json.tmp"]
            .map(|suffix| format!("{stem}.{suffix}"));
        for file in fs::read_dir(chain_dir)? {
            let file = file?;
            let name = file.file_name();
            let name = name.to_string_lossy();
            if name.starts_with(&vector_prefix) || derived.iter().any(|d| *d == name) {
                let path = file.path();
                if path.is_file() {
                    fs::remove_file(path)?;
                }
            }
        }
    }
    Ok(())
}

/// Refresh stale `thought_count` and `agent_count` values in the on-disk registry
/// by opening each registered chain and reading live counts.
///
/// Call this once at daemon startup to repair any counts that went stale between
/// runs (e.g. from older versions, hard crashes, or chains appended outside the
/// running daemon). Only writes the registry file when at least one entry changes.
pub fn refresh_registered_chain_counts<P: AsRef<Path>>(chain_dir: P) -> io::Result<()> {
    let chain_dir = chain_dir.as_ref();
    let snapshot = load_mentisdb_registry(chain_dir)?;
    if snapshot.chains.is_empty() {
        return Ok(());
    }
    // Counting walks every chain file, which can take a while on big chains.
    // Do it without holding the registry lock, then re-read the registry under
    // the lock and apply only the changes, so a daemon that is appending (and
    // updating the same registry) in the meantime never loses an update. The
    // daemon runs this on a background thread at startup for that reason.
    let mut live: Vec<(String, u64, usize)> = Vec::new();
    for entry in snapshot.chains.values() {
        let path = chain_dir.join(chain_storage_filename(
            &entry.chain_key,
            entry.storage_adapter,
        ));
        let live_thoughts = match entry.storage_adapter {
            StorageAdapterKind::Binary => count_binary_chain_thoughts(&path).ok(),
            StorageAdapterKind::Jsonl => count_jsonl_chain_thoughts(&path).ok(),
        };
        let live_agents = load_agent_registry(chain_dir, &entry.chain_key, entry.storage_adapter)
            .ok()
            .map(|registry| registry.agents.len());
        if let (Some(thoughts), Some(agents)) = (live_thoughts, live_agents) {
            live.push((entry.chain_key.clone(), thoughts, agents));
        }
    }
    let _guard = CHAIN_REGISTRY_LOCK
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let mut registry = load_mentisdb_registry(chain_dir)?;
    let now = Utc::now();
    let mut changed = false;
    for (chain_key, thoughts, agents) in live {
        let (Some(entry), Some(seen)) = (
            registry.chains.get_mut(&chain_key),
            snapshot.chains.get(&chain_key),
        ) else {
            continue;
        };
        // Someone (the daemon) updated this entry while we were counting; its
        // value is newer than ours, so leave it.
        if entry.thought_count != seen.thought_count || entry.agent_count != seen.agent_count {
            continue;
        }
        if entry.thought_count != thoughts || entry.agent_count != agents {
            entry.thought_count = thoughts;
            entry.agent_count = agents;
            entry.updated_at = now;
            changed = true;
        }
    }
    if changed {
        save_mentisdb_registry(chain_dir, &registry)?;
    }
    Ok(())
}

/// Returns `true` if the first thought in a binary chain file uses the legacy JSON hash.
///
/// Used by [`migrate_chain_hash_algorithm`] to detect chains that need rehashing without
/// performing a full integrity check.
fn chain_file_uses_legacy_hashes(path: &Path) -> bool {
    let first = match peek_first_binary_thought(path) {
        Ok(Some(thought)) => thought,
        _ => return false,
    };
    first.hash == compute_thought_hash_legacy(&first) && first.hash != compute_thought_hash(&first)
}

/// Rehash all registered chains that still use the legacy JSON-based hash algorithm.
///
/// This is a one-time migration for deployments upgrading from ≤ 0.7.7 to ≥ 0.7.8.
/// It detects affected chains by peeking at the stored hashes before opening them,
/// so chains that are already up to date are skipped with no I/O overhead beyond the
/// registry read.
///
/// The `progress` callback receives [`MentisDbMigrationEvent::StartedHashRehash`] and
/// [`MentisDbMigrationEvent::CompletedHashRehash`] events.  Returns the number of chains
/// that were rehashed.
pub fn migrate_chain_hash_algorithm<P, F>(chain_dir: P, mut progress: F) -> io::Result<usize>
where
    P: AsRef<Path>,
    F: FnMut(MentisDbMigrationEvent),
{
    let chain_dir = chain_dir.as_ref();
    let registry = load_mentisdb_registry(chain_dir)?;

    // Collect chains whose files still carry legacy JSON hashes.
    let candidates: Vec<(String, StorageAdapterKind)> = registry
        .chains
        .values()
        .filter(|entry| !entry.chain_key.is_empty())
        .filter(|entry| {
            let path = chain_dir.join(chain_storage_filename(
                &entry.chain_key,
                entry.storage_adapter,
            ));
            chain_file_uses_legacy_hashes(&path)
        })
        .map(|entry| (entry.chain_key.clone(), entry.storage_adapter))
        .collect();

    let total = candidates.len();
    for (position, (chain_key, storage_adapter)) in candidates.into_iter().enumerate() {
        let current = position + 1;
        progress(MentisDbMigrationEvent::StartedHashRehash {
            chain_key: chain_key.clone(),
            current,
            total,
        });
        // Opening the chain triggers the transparent rehash + file rewrite in open_with_storage.
        let storage = storage_adapter.for_chain_key(chain_dir, &chain_key);
        MentisDb::open_with_storage(storage)?;
        progress(MentisDbMigrationEvent::CompletedHashRehash {
            chain_key,
            current,
            total,
        });
    }

    Ok(total)
}

/// Migrate all legacy v0 chain files in a storage directory to the current format.
pub fn migrate_registered_chains<P, F>(
    chain_dir: P,
    progress: F,
) -> io::Result<Vec<MentisDbMigrationReport>>
where
    P: AsRef<Path>,
    F: FnMut(MentisDbMigrationEvent),
{
    migrate_registered_chains_with_adapter(chain_dir, StorageAdapterKind::default(), progress)
}

/// Migrate all legacy v0 chain files in a storage directory to the current format
/// and target storage adapter.
pub fn migrate_registered_chains_with_adapter<P, F>(
    chain_dir: P,
    target_storage_adapter: StorageAdapterKind,
    mut progress: F,
) -> io::Result<Vec<MentisDbMigrationReport>>
where
    P: AsRef<Path>,
    F: FnMut(MentisDbMigrationEvent),
{
    let chain_dir = chain_dir.as_ref();
    private_fs::create_dir_all(chain_dir)?;
    let mut registry = load_mentisdb_registry(chain_dir)?;
    let mut discovered = discover_chain_files(chain_dir)?;
    discovered.sort_by(|left, right| left.chain_key.cmp(&right.chain_key));
    let pending: Vec<DiscoveredChainFile> = discovered
        .into_iter()
        .filter(|candidate| {
            registry
                .chains
                .get(&candidate.chain_key)
                .map(|entry| entry.version < MENTISDB_CURRENT_VERSION)
                .unwrap_or(true)
        })
        .collect();

    let total = pending.len();
    let mut reports = Vec::new();

    for (position, candidate) in pending.into_iter().enumerate() {
        let current = position + 1;
        progress(MentisDbMigrationEvent::Started {
            chain_key: candidate.chain_key.clone(),
            from_version: MENTISDB_SCHEMA_V0,
            to_version: MENTISDB_CURRENT_VERSION,
            current,
            total,
        });

        let report = migrate_legacy_chain_v0(chain_dir, &candidate, target_storage_adapter)?;
        upsert_chain_registration_from_report(chain_dir, &mut registry, &report)?;
        save_mentisdb_registry(chain_dir, &registry)?;
        progress(MentisDbMigrationEvent::Completed {
            chain_key: report.chain_key.clone(),
            from_version: report.from_version,
            to_version: report.to_version,
            current,
            total,
        });
        reports.push(report);
    }

    let discovered = discover_chain_files(chain_dir)?;
    let mut discovered_by_key: BTreeMap<String, Vec<DiscoveredChainFile>> = BTreeMap::new();
    for candidate in discovered {
        discovered_by_key
            .entry(candidate.chain_key.clone())
            .or_default()
            .push(candidate);
    }

    let reconciliation_candidates: Vec<String> = registry
        .chains
        .keys()
        .filter(|chain_key| {
            if chain_key.is_empty() {
                eprintln!(
                    "warning: skipping registry entry with empty chain key — \
                     remove the corresponding file and registry entry to suppress this warning"
                );
                return false;
            }
            chain_needs_reconciliation(
                chain_dir,
                chain_key,
                registry.chains.get(*chain_key),
                discovered_by_key
                    .get(*chain_key)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]),
                target_storage_adapter,
            )
        })
        .cloned()
        .collect();

    let reconciliation_total = reconciliation_candidates.len();
    for (position, chain_key) in reconciliation_candidates.into_iter().enumerate() {
        let current = position + 1;
        let discovered = discovered_by_key
            .get(&chain_key)
            .cloned()
            .unwrap_or_default();
        let source_storage_adapter = select_reconciliation_source(
            chain_dir,
            &chain_key,
            registry.chains.get(&chain_key),
            &discovered,
            target_storage_adapter,
        )?
        .map(|(candidate, _)| candidate.storage_kind)
        .unwrap_or(target_storage_adapter);

        progress(MentisDbMigrationEvent::StartedReconciliation {
            chain_key: chain_key.clone(),
            from_storage_adapter: source_storage_adapter,
            to_storage_adapter: target_storage_adapter,
            current,
            total: reconciliation_total,
        });

        if let Some(report) = reconcile_current_chain(
            chain_dir,
            &chain_key,
            registry.chains.get(&chain_key),
            &discovered,
            target_storage_adapter,
        )? {
            upsert_chain_registration_from_report(chain_dir, &mut registry, &report)?;
            save_mentisdb_registry(chain_dir, &registry)?;
            progress(MentisDbMigrationEvent::CompletedReconciliation {
                chain_key: report.chain_key.clone(),
                from_storage_adapter: report.source_storage_adapter,
                to_storage_adapter: report.storage_adapter,
                current,
                total: reconciliation_total,
            });
            reports.push(report);
        }
    }

    Ok(reports)
}

#[derive(Debug, Clone)]
struct DiscoveredChainFile {
    chain_key: String,
    storage_kind: StorageAdapterKind,
    path: PathBuf,
}

fn discover_chain_files(chain_dir: &Path) -> io::Result<Vec<DiscoveredChainFile>> {
    let mut discovered = Vec::new();
    for entry in fs::read_dir(chain_dir)? {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        let file_name = entry.file_name();
        let Some(file_name) = file_name.to_str() else {
            continue;
        };
        let Some(chain_key) = chain_key_from_storage_filename(file_name) else {
            continue;
        };
        if chain_key.is_empty() {
            eprintln!(
                "warning: ignoring chain file with empty key: {} \
                 (created by a tool that passed an empty chain_key; safe to delete)",
                entry.path().display()
            );
            continue;
        }
        let storage_kind = if file_name.ends_with(StorageAdapterKind::Jsonl.file_extension()) {
            StorageAdapterKind::Jsonl
        } else if file_name.ends_with(StorageAdapterKind::Binary.file_extension()) {
            StorageAdapterKind::Binary
        } else {
            continue;
        };
        discovered.push(DiscoveredChainFile {
            chain_key,
            storage_kind,
            path: entry.path(),
        });
    }
    Ok(discovered)
}

fn storage_adapter_for_path(
    storage_kind: StorageAdapterKind,
    path: &Path,
) -> Box<dyn StorageAdapter> {
    match storage_kind {
        StorageAdapterKind::Jsonl => Box::new(LegacyJsonlReadAdapter::new(path.to_path_buf())),
        StorageAdapterKind::Binary => Box::new(BinaryStorageAdapter::new(path.to_path_buf())),
    }
}

fn open_current_chain_at(path: &Path, storage_kind: StorageAdapterKind) -> io::Result<MentisDb> {
    MentisDb::open_with_storage(storage_adapter_for_path(storage_kind, path))
}

fn persist_thoughts_to_path(
    path: &Path,
    storage_kind: StorageAdapterKind,
    thoughts: &[Thought],
) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            private_fs::create_dir_all(parent)?;
        }
    }
    // Write the whole chain to a sibling temp file and rename it over the
    // original, so a crash mid-rewrite leaves either the old or the new chain,
    // never a truncated one.
    let mut temp_name = path.as_os_str().to_owned();
    temp_name.push(".rewrite.tmp");
    let temp_path = PathBuf::from(temp_name);
    let write_result = (|| {
        let mut writer = BufWriter::new(private_fs::create(&temp_path)?);
        for thought in thoughts {
            match storage_kind {
                StorageAdapterKind::Jsonl => {
                    let json = serde_json::to_string(thought).map_err(|error| {
                        io::Error::other(format!("Failed to serialize thought: {error}"))
                    })?;
                    writeln!(writer, "{json}")?;
                }
                StorageAdapterKind::Binary => {
                    let payload =
                        bincode::serde::encode_to_vec(thought, bincode::config::standard())
                            .map_err(|error| {
                                io::Error::other(format!("Failed to serialize thought: {error}"))
                            })?;
                    writer.write_all(&(payload.len() as u64).to_le_bytes())?;
                    writer.write_all(&payload)?;
                }
            }
        }
        writer.flush()?;
        writer.get_ref().sync_all()?;
        drop(writer);
        fs::rename(&temp_path, path)
    })();
    if write_result.is_err() {
        let _ = fs::remove_file(&temp_path);
    }
    write_result
}

fn archive_chain_file(
    chain_dir: &Path,
    source_path: &Path,
    from_version: u32,
    to_version: u32,
) -> io::Result<PathBuf> {
    let archive_dir = chain_dir
        .join("migrations")
        .join(format!("v{}_to_v{}", from_version, to_version));
    private_fs::create_dir_all(&archive_dir)?;
    let archived_path = archive_dir.join(
        source_path
            .file_name()
            .map(|value| value.to_owned())
            .unwrap_or_default(),
    );
    if archived_path.exists() {
        fs::remove_file(&archived_path)?;
    }
    fs::rename(source_path, &archived_path)?;
    Ok(archived_path)
}

fn upsert_chain_registration_from_report(
    chain_dir: &Path,
    registry: &mut MentisDbRegistry,
    report: &MentisDbMigrationReport,
) -> io::Result<()> {
    let now = Utc::now();
    let created_at = registry
        .chains
        .get(&report.chain_key)
        .map(|entry| entry.created_at)
        .unwrap_or(now);
    registry.chains.insert(
        report.chain_key.clone(),
        MentisDbRegistration {
            chain_key: report.chain_key.clone(),
            version: report.to_version,
            storage_adapter: report.storage_adapter,
            storage_location: chain_dir
                .join(chain_storage_filename(
                    &report.chain_key,
                    report.storage_adapter,
                ))
                .display()
                .to_string(),
            thought_count: report.thought_count,
            agent_count: load_agent_registry(chain_dir, &report.chain_key, report.storage_adapter)?
                .agents
                .len(),
            entity_type_count: load_entity_type_registry(
                chain_dir,
                &report.chain_key,
                report.storage_adapter,
            )?
            .entity_types
            .len(),
            has_private: false,
            public_thought_count: report.thought_count,
            created_at,
            updated_at: now,
        },
    );
    Ok(())
}

fn chain_needs_reconciliation(
    chain_dir: &Path,
    chain_key: &str,
    registration: Option<&MentisDbRegistration>,
    discovered: &[DiscoveredChainFile],
    target_storage_adapter: StorageAdapterKind,
) -> bool {
    let Some(registration) = registration else {
        return false;
    };

    if registration.version < MENTISDB_CURRENT_VERSION {
        return false;
    }

    let expected_path = chain_dir.join(chain_storage_filename(chain_key, target_storage_adapter));
    if registration.storage_adapter != target_storage_adapter {
        return true;
    }
    if !expected_path.exists() {
        return true;
    }
    if !chain_storage_file_is_healthy(&expected_path, target_storage_adapter) {
        return true;
    }

    discovered
        .iter()
        .any(|candidate| candidate.path != expected_path)
}

fn select_reconciliation_source(
    chain_dir: &Path,
    chain_key: &str,
    registration: Option<&MentisDbRegistration>,
    discovered: &[DiscoveredChainFile],
    target_storage_adapter: StorageAdapterKind,
) -> io::Result<Option<(DiscoveredChainFile, MentisDb)>> {
    let mut candidates = discovered.to_vec();
    candidates.sort_by_key(|candidate| {
        if registration
            .map(|entry| entry.storage_adapter == candidate.storage_kind)
            .unwrap_or(false)
        {
            0
        } else if candidate.storage_kind == target_storage_adapter {
            1
        } else {
            2
        }
    });

    for candidate in candidates {
        if let Ok(chain) = open_current_chain_at(&candidate.path, candidate.storage_kind) {
            return Ok(Some((candidate, chain)));
        }
    }

    let expected_path = chain_dir.join(chain_storage_filename(chain_key, target_storage_adapter));
    if expected_path.exists() {
        eprintln!(
            "warning: chain '{chain_key}' at {} exists but could not be opened — \
             skipping reconciliation; inspect or remove the file to clear this warning",
            expected_path.display()
        );
    }

    Ok(None)
}

fn reconcile_current_chain(
    chain_dir: &Path,
    chain_key: &str,
    registration: Option<&MentisDbRegistration>,
    discovered: &[DiscoveredChainFile],
    target_storage_adapter: StorageAdapterKind,
) -> io::Result<Option<MentisDbMigrationReport>> {
    let expected_path = chain_dir.join(chain_storage_filename(chain_key, target_storage_adapter));
    let Some((source, chain)) = select_reconciliation_source(
        chain_dir,
        chain_key,
        registration,
        discovered,
        target_storage_adapter,
    )?
    else {
        return Ok(None);
    };

    let source_is_target =
        source.storage_kind == target_storage_adapter && source.path == expected_path;
    let target_missing = !expected_path.exists();
    let target_invalid = expected_path.exists()
        && open_current_chain_at(&expected_path, target_storage_adapter).is_err();
    let has_extra_files = discovered
        .iter()
        .any(|candidate| candidate.path != expected_path);
    if source_is_target && !target_missing && !target_invalid && !has_extra_files {
        return Ok(None);
    }

    let temp_path =
        expected_path.with_extension(format!("{}.tmp", target_storage_adapter.file_extension()));
    if temp_path.exists() {
        fs::remove_file(&temp_path)?;
    }
    persist_thoughts_to_path(&temp_path, target_storage_adapter, chain.thoughts())?;
    save_agent_registry(
        chain_dir,
        chain_key,
        target_storage_adapter,
        chain.agent_registry(),
    )?;

    if expected_path.exists() {
        fs::remove_file(&expected_path)?;
    }
    fs::rename(&temp_path, &expected_path)?;

    let mut archived_path = None;
    for candidate in discovered {
        if candidate.path == expected_path {
            continue;
        }
        if candidate.path.exists() {
            let archived = archive_chain_file(
                chain_dir,
                &candidate.path,
                MENTISDB_CURRENT_VERSION,
                MENTISDB_CURRENT_VERSION,
            )?;
            if archived_path.is_none() {
                archived_path = Some(archived);
            }
        }
    }

    Ok(Some(MentisDbMigrationReport {
        chain_key: chain_key.to_string(),
        from_version: MENTISDB_CURRENT_VERSION,
        to_version: MENTISDB_CURRENT_VERSION,
        source_storage_adapter: source.storage_kind,
        storage_adapter: target_storage_adapter,
        thought_count: chain.thoughts().len() as u64,
        archived_legacy_path: archived_path,
    }))
}

fn migrate_legacy_chain_v0(
    chain_dir: &Path,
    discovered: &DiscoveredChainFile,
    target_storage_adapter: StorageAdapterKind,
) -> io::Result<MentisDbMigrationReport> {
    // Determine the source schema version by peeking at the first thought.
    let from_version = if discovered.storage_kind == StorageAdapterKind::Jsonl {
        // JSONL chains are always V0.
        MENTISDB_SCHEMA_V0
    } else {
        match fs::File::open(&discovered.path) {
            Ok(mut file) => peek_first_schema_version(&mut file).unwrap_or(MENTISDB_SCHEMA_V0),
            Err(_) => MENTISDB_SCHEMA_V0,
        }
    };

    // Load and migrate thoughts using the version-aware binary loader.
    // For JSONL chains, go through the legacy V0 JSONL loader first.
    let thoughts = if discovered.storage_kind == StorageAdapterKind::Jsonl {
        let legacy_thoughts = load_legacy_v0_jsonl_thoughts(&discovered.path)?;
        migrate_legacy_thoughts(legacy_thoughts).0
    } else {
        load_binary_thoughts(&discovered.path)?
    };
    let active_path = chain_dir.join(chain_storage_filename(
        &discovered.chain_key,
        target_storage_adapter,
    ));
    let temp_path =
        active_path.with_extension(format!("{}.tmp", target_storage_adapter.file_extension()));
    if temp_path.exists() {
        fs::remove_file(&temp_path)?;
    }

    for thought in &thoughts {
        match target_storage_adapter {
            StorageAdapterKind::Jsonl => persist_jsonl_thought(&temp_path, thought)?,
            StorageAdapterKind::Binary => persist_binary_thought(&temp_path, thought)?,
        }
    }

    // Rebuild agent registry from migrated thoughts.
    let mut agent_registry = AgentRegistry::default();
    for thought in &thoughts {
        agent_registry.observe(
            &thought.agent_id,
            None,
            None,
            thought.index,
            thought.timestamp,
        );
    }
    save_agent_registry(
        chain_dir,
        &discovered.chain_key,
        target_storage_adapter,
        &agent_registry,
    )?;

    let archived_legacy_path = archive_chain_file(
        chain_dir,
        &discovered.path,
        from_version,
        MENTISDB_CURRENT_VERSION,
    )?;
    fs::rename(&temp_path, &active_path)?;

    Ok(MentisDbMigrationReport {
        chain_key: discovered.chain_key.clone(),
        from_version,
        to_version: MENTISDB_CURRENT_VERSION,
        source_storage_adapter: discovered.storage_kind,
        storage_adapter: target_storage_adapter,
        thought_count: thoughts.len() as u64,
        archived_legacy_path: Some(archived_legacy_path),
    })
}

fn load_legacy_v0_jsonl_thoughts(file_path: &Path) -> io::Result<Vec<LegacyThoughtV0>> {
    if !file_path.exists() {
        return Ok(Vec::new());
    }
    let file = fs::File::open(file_path)?;
    let reader = BufReader::new(file);
    let mut entries = Vec::new();
    for line in reader.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let thought: LegacyThoughtV0 = serde_json::from_str(&line).map_err(|error| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("Failed to parse legacy v0 thought: {error}"),
            )
        })?;
        entries.push(thought);
    }
    Ok(entries)
}

/// Read all length-prefixed bincode-encoded records from an open `Read` source.
///
/// Each record is: `[u64 little-endian length][bincode payload]`.
/// Returns `Err` if any record exceeds `MAX_THOUGHT_PAYLOAD_BYTES` (DoS protection)
/// or if bincode decoding fails.
fn read_length_prefixed_thoughts<T>(reader: &mut impl Read) -> io::Result<Vec<T>>
where
    T: serde::de::DeserializeOwned,
{
    let mut thoughts = Vec::new();
    while let Some(payload) = read_next_binary_payload(reader)? {
        let (thought, _): (T, usize) = bincode::serde::decode_from_slice(
            &payload,
            crate::decode_limits::thought_record_config(),
        )
        .map_err(|e| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("Failed to deserialize thought: {e}"),
            )
        })?;
        thoughts.push(thought);
    }
    Ok(thoughts)
}

fn migrate_legacy_thoughts(legacy_thoughts: Vec<LegacyThoughtV0>) -> (Vec<Thought>, AgentRegistry) {
    let mut migrated = Vec::with_capacity(legacy_thoughts.len());
    let mut agent_registry = AgentRegistry::default();
    let mut prev_hash = String::new();

    for legacy in legacy_thoughts {
        let thought = Thought {
            schema_version: MENTISDB_CURRENT_VERSION,
            id: legacy.id,
            index: legacy.index,
            timestamp: legacy.timestamp,
            session_id: legacy.session_id,
            agent_id: legacy.agent_id.clone(),
            signing_key_id: legacy.signing_key_id,
            thought_signature: legacy.thought_signature,
            thought_type: legacy.thought_type,
            role: legacy.role,
            content: legacy.content,
            confidence: legacy.confidence,
            importance: legacy.importance,
            tags: legacy.tags,
            concepts: legacy.concepts,
            refs: legacy.refs,
            relations: legacy
                .relations
                .into_iter()
                .map(ThoughtRelation::from)
                .collect(),
            entity_type: None,
            source_episode: None,
            prev_hash: prev_hash.clone(),
            hash: String::new(),
        };
        let hash = compute_thought_hash(&thought);
        let thought = Thought { hash, ..thought };
        prev_hash = thought.hash.clone();
        agent_registry.observe(&legacy.agent_id, None, None, legacy.index, legacy.timestamp);
        migrated.push(thought);
    }

    (migrated, agent_registry)
}

// ---------------------------------------------------------------------------
// MEMORY.md import helpers
// ---------------------------------------------------------------------------

/// Parsed representation of a single MEMORY.md thought line.
struct MarkdownThoughtLine {
    thought_type: ThoughtType,
    content: String,
    agent_id: Option<String>,
    role: ThoughtRole,
    importance: f32,
    confidence: Option<f32>,
    tags: Vec<String>,
}

/// Parse a [`ThoughtRole`] from its `{:?}` (Debug) PascalCase representation.
fn parse_thought_role_from_debug(input: &str) -> Option<ThoughtRole> {
    let normalized: String = input
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_lowercase();
    match normalized.as_str() {
        "memory" => Some(ThoughtRole::Memory),
        "workingmemory" => Some(ThoughtRole::WorkingMemory),
        "summary" => Some(ThoughtRole::Summary),
        "compression" => Some(ThoughtRole::Compression),
        "checkpoint" => Some(ThoughtRole::Checkpoint),
        "handoff" => Some(ThoughtRole::Handoff),
        "audit" => Some(ThoughtRole::Audit),
        "retrospective" => Some(ThoughtRole::Retrospective),
        _ => None,
    }
}

/// Find the byte position of the ` (` that begins the metadata block.
///
/// The metadata block always has `agent ` as its first token, so we search
/// for the last ` (agent ` occurrence (handling edge cases where the thought
/// content itself contains parentheses).
fn find_metadata_start(s: &str) -> Option<usize> {
    if !s.ends_with(')') {
        return None;
    }
    let mut search_from = 0;
    let mut last_found = None;
    while let Some(rel_pos) = s[search_from..].find(" (") {
        let abs_pos = search_from + rel_pos;
        if s[abs_pos + 2..].starts_with("agent ") {
            last_found = Some(abs_pos);
        }
        search_from = abs_pos + 1;
    }
    last_found
}

/// Parse a metadata block of the form:
/// `agent alice; role Retrospective; importance 0.75; confidence 0.90; tags tag1, tag2`
///
/// Returns `(agent_id, role, importance, confidence, tags)`.
fn parse_metadata_block(
    meta: &str,
) -> (Option<String>, ThoughtRole, f32, Option<f32>, Vec<String>) {
    let mut agent_id: Option<String> = None;
    let mut role = ThoughtRole::Memory;
    let mut importance = 0.5_f32;
    let mut confidence: Option<f32> = None;
    let mut tags: Vec<String> = Vec::new();

    for token in meta.split("; ") {
        let token = token.trim();
        if let Some(val) = token.strip_prefix("agent ") {
            agent_id = Some(val.trim().to_string());
        } else if let Some(val) = token.strip_prefix("role ") {
            role = parse_thought_role_from_debug(val.trim()).unwrap_or(ThoughtRole::Memory);
        } else if let Some(val) = token.strip_prefix("importance ") {
            importance = val.trim().parse().unwrap_or(0.5);
        } else if let Some(val) = token.strip_prefix("confidence ") {
            confidence = val.trim().parse().ok();
        } else if let Some(val) = token.strip_prefix("tags ") {
            tags = val
                .split(", ")
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty())
                .collect();
        }
    }

    (agent_id, role, importance, confidence, tags)
}

/// Parse a single MEMORY.md bullet line of the format:
///
/// ```text
/// - [#N] TypeName: content (agent agent_id; role RoleName; importance 0.85; ...)
/// ```
///
/// Returns `None` for any line that does not match the expected pattern.
fn parse_memory_markdown_line(line: &str) -> Option<MarkdownThoughtLine> {
    let line = line.trim();

    // Strip leading "- [" prefix.
    let rest = line.strip_prefix("- [")?;

    // Skip past the index digit(s) and the closing "]".
    let bracket_close = rest.find(']')?;
    let after_bracket = rest.get(bracket_close + 1..)?.trim_start();

    // Split on the first ": " to get "TypeName" and "content (meta...)".
    let colon_pos = after_bracket.find(": ")?;
    let type_name = &after_bracket[..colon_pos];
    let content_and_meta = &after_bracket[colon_pos + 2..];

    let thought_type = type_name.parse::<ThoughtType>().ok()?;

    // Split content from metadata block.
    let (content, agent_id, role, importance, confidence, tags) =
        if let Some(meta_start) = find_metadata_start(content_and_meta) {
            let content = content_and_meta[..meta_start].trim();
            // Strip the leading " (" and trailing ")".
            let meta_inner = &content_and_meta[meta_start + 2..content_and_meta.len() - 1];
            let (agent_id, role, importance, confidence, tags) = parse_metadata_block(meta_inner);
            (content, agent_id, role, importance, confidence, tags)
        } else {
            (
                content_and_meta.trim(),
                None,
                ThoughtRole::Memory,
                0.5_f32,
                None,
                Vec::new(),
            )
        };

    if content.is_empty() {
        return None;
    }

    Some(MarkdownThoughtLine {
        thought_type,
        content: content.to_string(),
        agent_id,
        role,
        importance,
        confidence,
        tags,
    })
}

fn append_memory_section(
    markdown: &mut String,
    audience: audience::Audience,
    chain: &MentisDb,
    title: &str,
    thoughts: &[&Thought],
    types: &[ThoughtType],
) {
    let items: Vec<&Thought> = thoughts
        .iter()
        .copied()
        .filter(|thought| types.contains(&thought.thought_type))
        .collect();
    if items.is_empty() {
        return;
    }

    markdown.push_str(&format!("## {title}\n\n"));
    for thought in items {
        markdown.push_str(&format!(
            "- [#{}] {:?}: {}",
            thought.index,
            thought.thought_type,
            prompt_text::inline_text(&thought.content)
        ));
        let mut metadata = Vec::new();
        metadata.push(format!("agent {}", chain.agent_label_for(thought)));
        if thought.role != ThoughtRole::Memory {
            metadata.push(format!("role {:?}", thought.role));
        }
        metadata.push(format!("importance {:.2}", thought.importance));
        if let Some(contester) = chain.live_contester(thought.id, None, audience) {
            metadata.push(format!("contested by #{}", contester.index));
        }
        if let Some(confidence) = thought.confidence {
            metadata.push(format!("confidence {:.2}", confidence));
        }
        if !thought.tags.is_empty() {
            metadata.push(format!(
                "tags {}",
                prompt_text::inline_text(&thought.tags.join(", "))
            ));
        }
        if !metadata.is_empty() {
            markdown.push_str(&format!(" ({})", metadata.join("; ")));
        }
        markdown.push('\n');
    }
    markdown.push('\n');
}

fn contains_case_insensitive(values: &[String], needle: &str) -> bool {
    let needle = needle.to_lowercase();
    values
        .iter()
        .any(|value| value.to_lowercase() == needle || value.to_lowercase().contains(&needle))
}

fn equals_case_insensitive(value: &str, needle: &str) -> bool {
    value.eq_ignore_ascii_case(needle)
}

fn normalize_non_empty_label(value: &str, field_name: &str) -> io::Result<String> {
    let normalized = value.trim();
    if normalized.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{field_name} must not be empty"),
        ));
    }
    Ok(normalized.to_string())
}

fn normalize_strings(values: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut normalized = Vec::new();
    for value in values {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            continue;
        }
        let key = trimmed.to_lowercase();
        if seen.insert(key) {
            normalized.push(trimmed.to_string());
        }
    }
    normalized
}

fn union_position_lists<'a, I>(lists: I) -> Vec<usize>
where
    I: IntoIterator<Item = &'a Vec<usize>>,
{
    let mut positions: Vec<usize> = lists
        .into_iter()
        .flat_map(|entries| entries.iter().copied())
        .collect();
    positions.sort_unstable();
    positions.dedup();
    positions
}

fn matching_index_positions(index: &HashMap<String, Vec<usize>>, needles: &[String]) -> Vec<usize> {
    let normalized_needles: Vec<String> = needles
        .iter()
        .map(|needle| needle.trim().to_lowercase())
        .filter(|needle| !needle.is_empty())
        .collect();
    if normalized_needles.is_empty() {
        return Vec::new();
    }

    union_position_lists(index.iter().filter_map(|(value, positions)| {
        normalized_needles
            .iter()
            .any(|needle| value.contains(needle))
            .then_some(positions)
    }))
}

fn intersect_sorted_positions(left: &[usize], right: &[usize]) -> Vec<usize> {
    let mut result = Vec::with_capacity(left.len().min(right.len()));
    let mut left_index = 0;
    let mut right_index = 0;

    while left_index < left.len() && right_index < right.len() {
        match left[left_index].cmp(&right[right_index]) {
            std::cmp::Ordering::Less => left_index += 1,
            std::cmp::Ordering::Greater => right_index += 1,
            std::cmp::Ordering::Equal => {
                result.push(left[left_index]);
                left_index += 1;
                right_index += 1;
            }
        }
    }

    result
}

fn validate_refs(thoughts: &[Thought], refs: &[u64]) -> io::Result<()> {
    for &reference in refs {
        if reference as usize >= thoughts.len() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("Thought reference {reference} does not exist"),
            ));
        }
    }
    Ok(())
}

fn dedupe_relations(relations: &mut Vec<ThoughtRelation>) {
    let mut seen = HashSet::new();
    relations.retain(|relation| {
        seen.insert((
            relation.kind,
            relation.target_id,
            relation.chain_key.clone(),
            relation.valid_at,
            relation.invalid_at,
        ))
    });
}

fn persist_jsonl_thought(file_path: &Path, thought: &Thought) -> io::Result<()> {
    if let Some(parent) = file_path.parent() {
        private_fs::create_dir_all(parent)?;
    }
    let mut file = private_fs::options()
        .create(true)
        .append(true)
        .open(file_path)?;
    let json = serde_json::to_string(thought)
        .map_err(|error| io::Error::other(format!("Failed to serialize thought: {error}")))?;
    writeln!(file, "{json}")?;
    Ok(())
}

fn load_binary_thoughts(file_path: &Path) -> io::Result<Vec<Thought>> {
    if !file_path.exists() {
        return Ok(Vec::new());
    }
    let mut file = fs::File::open(file_path)?;

    // Fast path: try loading with the current schema. If the chain was written
    // by the same or a newer version of mentisdb, this succeeds immediately.
    // IMPORTANT: older chains with empty relations may accidentally deserialize
    // with the current Thought struct (bincode reads 0 items for Vec, ignoring
    // the element layout). We must check schema_version to detect this.
    if let Ok(thoughts) = read_length_prefixed_thoughts::<Thought>(&mut file) {
        let is_current = thoughts
            .first()
            .is_some_and(|t| t.schema_version == MENTISDB_CURRENT_VERSION);
        if is_current {
            return Ok(thoughts);
        }
        // All thoughts deserialized as V3 but schema is older. This happens
        // when every thought has empty relations. The data is silently wrong
        // (field offsets after relations are misaligned) so we must fall
        // through to the legacy path.
    }

    // Current schema failed — the chain was written with an older schema.
    // Use per-thought schema version detection so that mixed-schema chains
    // (e.g. V1 thoughts followed by V2 thoughts appended by a later daemon)
    // are handled correctly. Each thought's payload is read individually,
    // its schema_version varint is peeked, and the correct legacy type is
    // used for deserialization.
    file.rewind()?;
    load_binary_thoughts_per_thought(&mut file)
}

/// Read a binary chain thought-by-thought, detecting each thought's schema
/// version individually and dispatching to the correct legacy deserializer.
///
/// This handles mixed-schema chains where early thoughts were written by an
/// older daemon (e.g. schema V1 with 2-field `ThoughtRelation`) and later
/// thoughts were appended by a newer daemon (e.g. schema V2 with 3-field
/// `ThoughtRelation`).
fn load_binary_thoughts_per_thought(reader: &mut impl Read) -> io::Result<Vec<Thought>> {
    let mut thoughts = Vec::new();
    let mut stored_schemas = Vec::new();
    while let Some(payload) = read_next_binary_payload(reader)? {
        let stored = bincode::decode_from_slice::<u32, _>(
            &payload,
            crate::decode_limits::thought_record_config(),
        )
        .map(|(version, _)| version)
        .unwrap_or(0);
        stored_schemas.push(stored);
        thoughts.push(deserialize_binary_thought_payload(&payload)?);
    }

    // Chains with records stamped with the March/April 2026 schema-4 alias were
    // hashed with the stored `schema_version`; verify them in that domain and
    // rebuild under schema 3 (never rebuilding what does not verify).
    if stored_schemas.contains(&MENTISDB_LEGACY_SCHEMA_V4_ALIAS) {
        rebuild_alias_chain(&mut thoughts, &stored_schemas)?;
        return Ok(thoughts);
    }

    // Rebuild hash chain and agent registry for migrated thoughts.
    let needs_migration = thoughts
        .first()
        .is_some_and(|t| t.schema_version == MENTISDB_CURRENT_VERSION)
        && thoughts
            .iter()
            .any(|t| t.hash.is_empty() || t.prev_hash.is_empty());
    if needs_migration {
        rebuild_hash_chain(&mut thoughts);
    }

    Ok(thoughts)
}

/// Whether `prev_hash`/`hash` look like the hash fields of a real schema-3
/// record: a full hex SHA-256 hash, and a previous hash only after the first
/// record.
///
/// The schema-3 layouts differ by one or two optional bytes, so a record that
/// is cut short (a torn tail) can decode, exactly and wrongly, as an *older*
/// layout with shifted fields. Such a decode leaves a short or empty `hash`;
/// this check rejects it so only a genuine decode is accepted.
pub(crate) fn plausible_schema3_hashes(index: u64, prev_hash: &str, hash: &str) -> bool {
    let is_hash = |value: &str| value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit());
    is_hash(hash)
        && (if index == 0 {
            prev_hash.is_empty()
        } else {
            is_hash(prev_hash)
        })
}

/// Verify and rebuild a chain that contains schema-4 alias records.
///
/// Alias records must verify under the rule that produced them (stored
/// `schema_version`, linked to the previous stored hash); every other record
/// must verify against the chain as rebuilt under schema 3, which is how the
/// loader that appended it hashed it. Anything else is corruption and the open
/// fails instead of silently re-rooting the chain.
fn rebuild_alias_chain(thoughts: &mut [Thought], stored_schemas: &[u32]) -> io::Result<()> {
    let mut previous_stored = String::new();
    let mut previous_new = String::new();
    for (position, thought) in thoughts.iter_mut().enumerate() {
        let stored_hash = std::mem::take(&mut thought.hash);
        let stored_prev = std::mem::take(&mut thought.prev_hash);
        thought.schema_version = MENTISDB_CURRENT_VERSION;
        thought.prev_hash = previous_new.clone();
        let new_hash = compute_thought_hash(thought);
        let verified = if stored_schemas[position] == MENTISDB_LEGACY_SCHEMA_V4_ALIAS {
            let mut as_stored = thought.clone();
            as_stored.schema_version = MENTISDB_LEGACY_SCHEMA_V4_ALIAS;
            as_stored.prev_hash = stored_prev.clone();
            (stored_prev == previous_stored && stored_hash == compute_thought_hash(&as_stored))
                || stored_hash == new_hash
        } else {
            stored_hash == new_hash
        };
        if !verified {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "Thought chain integrity verification failed at thought {position} \
                     (schema-4 era chain)"
                ),
            ));
        }
        thought.hash = new_hash.clone();
        previous_stored = stored_hash;
        previous_new = new_hash;
    }
    Ok(())
}

/// Rebuild the hash chain for thoughts that have empty `prev_hash` or `hash`
/// fields (typically after per-thought migration from a legacy schema).
fn rebuild_hash_chain(thoughts: &mut [Thought]) {
    let mut prev_hash = String::new();
    for thought in thoughts.iter_mut() {
        thought.prev_hash = prev_hash.clone();
        let hash = compute_thought_hash(thought);
        thought.hash = hash;
        prev_hash = thought.hash.clone();
    }
}

/// Read as many bytes as available into `buf`, returning the count read.
///
/// Unlike [`Read::read_exact`] this reports how much of the buffer was filled
/// when the stream ends early, which lets callers tell a clean EOF from a
/// torn record.
fn read_up_to(reader: &mut impl Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match reader.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(filled)
}

/// Read the next length-prefixed payload, tolerating a torn final record.
///
/// A crash mid-append can leave a partial 8-byte length prefix or a payload
/// shorter than its prefix at the end of the file. Both are treated as end of
/// stream (with a warning) so the good prefix of the chain still loads;
/// [`repair_torn_binary_tail`] removes the garbage before the next append.
fn read_next_binary_payload(reader: &mut impl Read) -> io::Result<Option<Vec<u8>>> {
    let mut length_bytes = [0_u8; 8];
    let prefix_read = read_up_to(reader, &mut length_bytes)?;
    if prefix_read == 0 {
        return Ok(None);
    }
    if prefix_read < length_bytes.len() {
        eprintln!(
            "[mentisdb] torn binary chain tail: partial length prefix ({prefix_read} of 8 bytes)"
        );
        return Ok(None);
    }
    let length_u64 = u64::from_le_bytes(length_bytes);
    if length_u64 > MAX_THOUGHT_PAYLOAD_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "binary thought payload length {length_u64} exceeds maximum {MAX_THOUGHT_PAYLOAD_BYTES}"
            ),
        ));
    }
    let mut payload = vec![0_u8; length_u64 as usize];
    let payload_read = read_up_to(reader, &mut payload)?;
    if payload_read < payload.len() {
        reject_non_torn_partial_payload(&payload[..payload_read], length_u64)?;
        eprintln!(
            "[mentisdb] torn binary chain tail: partial payload ({payload_read} of {length_u64} bytes)"
        );
        return Ok(None);
    }
    Ok(Some(payload))
}

/// Distinguish a genuinely torn final record from a corrupted length prefix.
///
/// A crash mid-append leaves a strict prefix of one serialized thought, which
/// can never decode on its own. If the bytes after a length prefix that points
/// past EOF already decode as a complete thought, the prefix itself is
/// corrupt (for example a mid-file bit flip) and everything after it is real
/// data that must not be truncated, so the chain fails open with `InvalidData`.
fn reject_non_torn_partial_payload(partial: &[u8], claimed_len: u64) -> io::Result<()> {
    if (partial.len() as u64) > MAX_THOUGHT_PAYLOAD_BYTES + 8
        || partial_holds_complete_record(partial)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "binary thought length prefix {claimed_len} points past end of file but the \
                 following {} bytes hold a complete record; refusing to treat it as a torn tail",
                partial.len()
            ),
        ));
    }
    Ok(())
}

/// Whether `bytes` are a whole serialized thought, as opposed to a prefix of one.
///
/// Decoding alone cannot tell: the shorter legacy layouts end exactly where the
/// current layout's optional trailing fields begin, so a prefix of a current
/// record that was cut after those fields parses as a "complete" legacy record,
/// reading its `prev_hash` and `hash` from the zero bytes of the absent `None`
/// tags. Real records always carry a 64-digit hex hash, so require one; this
/// stops a genuinely torn tail from being refused as mid-file corruption.
fn partial_holds_complete_record(bytes: &[u8]) -> bool {
    deserialize_binary_thought(bytes, false).is_ok_and(|thought| {
        thought.hash.len() == 64 && thought.hash.bytes().all(|b| b.is_ascii_hexdigit())
    })
}

/// Result of scanning the record framing of a binary chain file.
struct BinaryChainScan {
    /// Number of complete length-prefixed records.
    count: u64,
    /// Byte offset just past the last complete record.
    good_len: u64,
    /// Actual file length in bytes.
    file_len: u64,
}

/// Walk the record framing of a binary chain without deserializing payloads.
///
/// A partial length prefix or a payload that runs past EOF is not counted and
/// leaves `good_len < file_len`.
fn scan_binary_chain(file_path: &Path) -> io::Result<BinaryChainScan> {
    scan_open_binary_chain(&mut File::open(file_path)?)
}

/// Byte length of the complete records at the start of an open binary chain.
///
/// Only the bytes present when the scan starts are considered, so the result is
/// a record boundary even while another process is appending. It refers to the
/// file behind this handle: read those bytes from the same handle, because a
/// chain rewrite replaces the path.
///
/// # Errors
///
/// `InvalidData` when the framing is corrupt, and any read error.
pub(crate) fn complete_binary_records_len(file: &mut File) -> io::Result<u64> {
    scan_open_binary_chain(file).map(|scan| scan.good_len)
}

/// [`scan_binary_chain`] on a handle positioned at the start of the file.
fn scan_open_binary_chain(file: &mut File) -> io::Result<BinaryChainScan> {
    let file_len = file.metadata()?.len();
    let mut count = 0_u64;
    let mut good_len = 0_u64;
    loop {
        // A prefix that starts inside `file_len` but ends past it was appended
        // after the scan began: it is not part of this scan.
        let mut length_bytes = [0_u8; 8];
        if file_len.saturating_sub(good_len) < length_bytes.len() as u64
            || read_up_to(file, &mut length_bytes)? < length_bytes.len()
        {
            break;
        }
        let length_u64 = u64::from_le_bytes(length_bytes);
        if length_u64 > MAX_THOUGHT_PAYLOAD_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "binary thought payload length {length_u64} exceeds maximum {MAX_THOUGHT_PAYLOAD_BYTES}"
                ),
            ));
        }
        let end = good_len + 8 + length_u64;
        if end > file_len {
            let mut partial = vec![0_u8; (file_len - good_len - 8) as usize];
            let read = read_up_to(file, &mut partial)?;
            reject_non_torn_partial_payload(&partial[..read], length_u64)?;
            break;
        }
        file.seek(SeekFrom::Start(end))?;
        good_len = end;
        count += 1;
    }
    Ok(BinaryChainScan {
        count,
        good_len,
        file_len,
    })
}

/// Truncate a torn final record off a binary chain file.
///
/// The removed bytes are preserved beside the chain as `<file>.torn-<millis>`
/// so no data is destroyed silently. Called before the append writer first
/// opens the file, so new records are never written after garbage.
///
/// Only a single partial record is ever treated as torn; an unreadable
/// remainder that holds a complete record (corrupt mid-file length prefix)
/// fails open with `InvalidData` and the file is left untouched.
///
/// # Single-writer assumption
///
/// MentisDB assumes exactly one writer process per chain directory. This
/// repair performs no cross-process locking: a second process appending while
/// another opens the chain could have its in-flight record truncated.
fn repair_torn_binary_tail(file_path: &Path) -> io::Result<()> {
    if !file_path.exists() {
        return Ok(());
    }
    let scan = scan_binary_chain(file_path)?;
    if scan.good_len == scan.file_len {
        return Ok(());
    }
    eprintln!(
        "[mentisdb] truncating torn tail of {}: keeping {} bytes ({} records), dropping {} bytes",
        file_path.display(),
        scan.good_len,
        scan.count,
        scan.file_len - scan.good_len
    );
    let mut source = File::open(file_path)?;
    source.seek(SeekFrom::Start(scan.good_len))?;
    let mut tail = Vec::new();
    source.read_to_end(&mut tail)?;
    let mut torn_name = file_path.as_os_str().to_owned();
    torn_name.push(format!(".torn-{}", Utc::now().timestamp_millis()));
    // `create_new` refuses to follow or clobber an existing path; 0600 keeps
    // preserved memory content private on unix.
    let mut torn_options = OpenOptions::new();
    torn_options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        torn_options.mode(0o600);
    }
    let mut torn_file = torn_options.open(PathBuf::from(torn_name))?;
    torn_file.write_all(&tail)?;
    torn_file.sync_all()?;
    let file = OpenOptions::new().write(true).open(file_path)?;
    file.set_len(scan.good_len)?;
    file.sync_all()
}

/// Count complete length-prefixed binary thoughts without deserializing payloads.
fn count_binary_chain_thoughts(file_path: &Path) -> io::Result<u64> {
    if !file_path.exists() {
        return Ok(0);
    }
    scan_binary_chain(file_path).map(|scan| scan.count)
}

fn count_jsonl_chain_thoughts(file_path: &Path) -> io::Result<u64> {
    if !file_path.exists() {
        return Ok(0);
    }
    let file = File::open(file_path)?;
    let reader = BufReader::new(file);
    Ok(reader
        .lines()
        .filter(|line| {
            line.as_ref()
                .map(|value| !value.trim().is_empty())
                .unwrap_or(false)
        })
        .count() as u64)
}

fn chain_storage_file_is_healthy(path: &Path, storage_kind: StorageAdapterKind) -> bool {
    match storage_kind {
        StorageAdapterKind::Binary => match count_binary_chain_thoughts(path) {
            Ok(0) => true,
            Ok(_) => peek_first_binary_thought(path).ok().flatten().is_some(),
            Err(_) => false,
        },
        StorageAdapterKind::Jsonl => path.exists() && count_jsonl_chain_thoughts(path).is_ok(),
    }
}

fn deserialize_binary_thought_payload(payload: &[u8]) -> io::Result<Thought> {
    deserialize_binary_thought(payload, true)
}

/// Decode one record payload. With `exact`, a schema-3 layout must consume the
/// whole payload; without it, trailing bytes are allowed, which is what asking
/// "does a complete record start here?" of a buffer holding several needs.
fn deserialize_binary_thought(payload: &[u8], exact: bool) -> io::Result<Thought> {
    let consumed_ok = |used: usize| !exact || used == payload.len();
    let (schema_version, _): (u32, usize) =
        bincode::decode_from_slice(payload, crate::decode_limits::thought_record_config())
            .map_err(|error| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("Failed to decode schema version from thought: {error}"),
                )
            })?;

    match schema_version {
        v if v > MENTISDB_LEGACY_SCHEMA_V4_ALIAS => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "Unknown schema version {v}; this version of mentisdb supports up to schema {MENTISDB_CURRENT_VERSION}. \
                 Please upgrade mentisdb to open this chain."
            ),
        )),
        v if v >= MENTISDB_CURRENT_VERSION => {
            let config = crate::decode_limits::thought_record_config();
            // Schema 3 has three layouts. Each must consume the whole payload:
            // a layout that merely decodes without using every byte read the
            // fields of another one (and used to yield empty hashes).
            if let Ok((mut thought, used)) =
                bincode::serde::decode_from_slice::<Thought, _>(payload, config)
            {
                if consumed_ok(used) {
                    thought.schema_version = MENTISDB_CURRENT_VERSION;
                    return Ok(thought);
                }
            }
            if let Ok((legacy, used)) =
                bincode::serde::decode_from_slice::<LegacyThoughtV3b, _>(payload, config)
            {
                if consumed_ok(used)
                    && plausible_schema3_hashes(legacy.index, &legacy.prev_hash, &legacy.hash)
                {
                    return Ok(Thought {
                        schema_version: MENTISDB_CURRENT_VERSION,
                        id: legacy.id,
                        index: legacy.index,
                        timestamp: legacy.timestamp,
                        session_id: legacy.session_id,
                        agent_id: legacy.agent_id,
                        signing_key_id: legacy.signing_key_id,
                        thought_signature: legacy.thought_signature,
                        thought_type: legacy.thought_type,
                        role: legacy.role,
                        content: legacy.content,
                        confidence: legacy.confidence,
                        importance: legacy.importance,
                        tags: legacy.tags,
                        concepts: legacy.concepts,
                        refs: legacy.refs,
                        relations: legacy.relations,
                        entity_type: legacy.entity_type,
                        source_episode: None,
                        prev_hash: legacy.prev_hash,
                        hash: legacy.hash,
                    });
                }
            }
            let (legacy, used): (LegacyThoughtV2, usize) =
                bincode::serde::decode_from_slice(payload, config).map_err(|error| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("Failed to deserialize thought: {error}"),
                    )
                })?;
            if !consumed_ok(used)
                || !plausible_schema3_hashes(legacy.index, &legacy.prev_hash, &legacy.hash)
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Failed to deserialize thought: the record matches no schema-3 layout",
                ));
            }
            Ok(Thought {
                schema_version: MENTISDB_CURRENT_VERSION,
                id: legacy.id,
                index: legacy.index,
                timestamp: legacy.timestamp,
                session_id: legacy.session_id,
                agent_id: legacy.agent_id,
                signing_key_id: legacy.signing_key_id,
                thought_signature: legacy.thought_signature,
                thought_type: legacy.thought_type,
                role: legacy.role,
                content: legacy.content,
                confidence: legacy.confidence,
                importance: legacy.importance,
                tags: legacy.tags,
                concepts: legacy.concepts,
                refs: legacy.refs,
                relations: legacy.relations,
                entity_type: None,
                source_episode: None,
                prev_hash: legacy.prev_hash,
                hash: legacy.hash,
            })
        }
        0 | 1 => {
            let (legacy, _): (LegacyThoughtV0, usize) =
                bincode::serde::decode_from_slice(payload, crate::decode_limits::thought_record_config())
                    .map_err(|error| {
                        io::Error::new(
                            io::ErrorKind::InvalidData,
                            format!("Failed to deserialize schema-v0/v1 thought: {error}"),
                        )
                    })?;
            Ok(Thought {
                schema_version: MENTISDB_CURRENT_VERSION,
                id: legacy.id,
                index: legacy.index,
                timestamp: legacy.timestamp,
                session_id: legacy.session_id,
                agent_id: legacy.agent_id,
                signing_key_id: legacy.signing_key_id,
                thought_signature: legacy.thought_signature,
                thought_type: legacy.thought_type,
                role: legacy.role,
                content: legacy.content,
                confidence: legacy.confidence,
                importance: legacy.importance,
                tags: legacy.tags,
                concepts: legacy.concepts,
                refs: legacy.refs,
                relations: legacy
                    .relations
                    .into_iter()
                    .map(ThoughtRelation::from)
                    .collect(),
                entity_type: None,
                source_episode: None,
                prev_hash: String::new(),
                hash: String::new(),
            })
        }
        2 => {
            let (legacy, _): (LegacyThoughtV1, usize) =
                bincode::serde::decode_from_slice(payload, crate::decode_limits::thought_record_config())
                    .map_err(|error| {
                        io::Error::new(
                            io::ErrorKind::InvalidData,
                            format!("Failed to deserialize schema-v2 thought: {error}"),
                        )
                    })?;
            Ok(Thought {
                schema_version: MENTISDB_CURRENT_VERSION,
                id: legacy.id,
                index: legacy.index,
                timestamp: legacy.timestamp,
                session_id: legacy.session_id,
                agent_id: legacy.agent_id,
                signing_key_id: legacy.signing_key_id,
                thought_signature: legacy.thought_signature,
                thought_type: legacy.thought_type,
                role: legacy.role,
                content: legacy.content,
                confidence: legacy.confidence,
                importance: legacy.importance,
                tags: legacy.tags,
                concepts: legacy.concepts,
                refs: legacy.refs,
                relations: legacy
                    .relations
                    .into_iter()
                    .map(ThoughtRelation::from)
                    .collect(),
                entity_type: None,
                source_episode: None,
                prev_hash: String::new(),
                hash: String::new(),
            })
        }
        version => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "Unknown schema version {version}; this version of mentisdb supports up to schema {MENTISDB_CURRENT_VERSION}. \
                 Please upgrade mentisdb to open this chain."
            ),
        )),
    }
}

fn peek_first_binary_thought(file_path: &Path) -> io::Result<Option<Thought>> {
    if !file_path.exists() {
        return Ok(None);
    }
    let mut file = File::open(file_path)?;
    if let Some(payload) = read_next_binary_payload(&mut file)? {
        return deserialize_binary_thought_payload(&payload).map(Some);
    }
    Ok(None)
}

/// Peek at the `schema_version` field of the first thought in a binary chain
/// file without fully deserializing the entire chain.
///
/// The bincode layout for each thought is: `[u64 LE length][payload]`.
/// The first field of the payload is `schema_version: u32`, which bincode
/// encodes as a variable-length integer. For small values (0–127) this is a
/// single byte; for values 128–16383 it's two bytes. We read enough of the
/// payload to cover both cases and decode the varint.
fn peek_first_schema_version(reader: &mut impl Read) -> io::Result<u32> {
    let mut length_bytes = [0u8; 8];
    match reader.read_exact(&mut length_bytes) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => {
            return Ok(0);
        }
        Err(e) => return Err(e),
    }
    let length_u64 = u64::from_le_bytes(length_bytes);
    if length_u64 > MAX_THOUGHT_PAYLOAD_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("binary thought payload length {length_u64} exceeds maximum {MAX_THOUGHT_PAYLOAD_BYTES}"),
        ));
    }

    // Bincode encodes u32 as a varint. Read up to 5 bytes (max varint size for u32)
    // but only consume what we need. We'll read the full payload length to avoid
    // corrupting the stream position, then rewind.
    let payload_len = length_u64 as usize;
    let mut payload = vec![0u8; payload_len];
    reader.read_exact(&mut payload)?;

    // Decode the varint schema_version from the start of the payload.
    let (schema_version, _bytes_read): (u32, usize) =
        bincode::decode_from_slice(&payload, crate::decode_limits::thought_record_config())
            .map_err(|e| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("Failed to decode schema version from first thought: {e}"),
                )
            })?;

    Ok(schema_version)
}

fn persist_binary_thought(file_path: &Path, thought: &Thought) -> io::Result<()> {
    let payload = bincode::serde::encode_to_vec(thought, bincode::config::standard())
        .map_err(|error| io::Error::other(format!("Failed to serialize thought: {error}")))?;
    if let Some(parent) = file_path.parent() {
        private_fs::create_dir_all(parent)?;
    }
    let mut file = private_fs::options()
        .create(true)
        .append(true)
        .open(file_path)?;
    file.write_all(&(payload.len() as u64).to_le_bytes())?;
    file.write_all(&payload)?;
    Ok(())
}

/// Recompute `thought.hash` with the chain's hash function.
///
/// Exists so tests can forge a chain file the way an attacker with file access
/// could. Not part of the supported API.
#[doc(hidden)]
pub fn seal_thought_hash(thought: &mut Thought) {
    thought.hash = compute_thought_hash(thought);
}

fn compute_thought_hash(thought: &Thought) -> String {
    // Hash the canonical thought fields using bincode.
    // IMPORTANT: this algorithm is fixed — changing it invalidates all stored hashes.
    // Chains written before this algorithm was adopted are migrated transparently on
    // first open via `compute_thought_hash_legacy` + `rehash_chain_to_bincode`.
    //
    // INTEGRITY GAP: `entity_type` and `source_episode` are excluded from
    // the hash for backward compatibility. This means a malicious actor with
    // write access to the chain file could alter these fields without
    // breaking the hash chain or invalidating detached signatures. This is
    // a known limitation documented on the `Thought` struct. A future schema
    // version should include these fields in the canonical hash with a
    // migration path.
    #[derive(Serialize)]
    struct CanonicalThought<'a> {
        schema_version: u32,
        id: Uuid,
        index: u64,
        timestamp: &'a DateTime<Utc>,
        session_id: Option<Uuid>,
        agent_id: &'a str,
        signing_key_id: Option<&'a str>,
        thought_signature: Option<&'a [u8]>,
        thought_type: ThoughtType,
        role: ThoughtRole,
        content: &'a str,
        confidence: Option<f32>,
        importance: f32,
        tags: &'a [String],
        concepts: &'a [String],
        refs: &'a [u64],
        relations: &'a [ThoughtRelation],
        prev_hash: &'a str,
    }

    let canonical = CanonicalThought {
        schema_version: thought.schema_version,
        id: thought.id,
        index: thought.index,
        timestamp: &thought.timestamp,
        session_id: thought.session_id,
        agent_id: &thought.agent_id,
        signing_key_id: thought.signing_key_id.as_deref(),
        thought_signature: thought.thought_signature.as_deref(),
        thought_type: thought.thought_type,
        role: thought.role,
        content: &thought.content,
        confidence: thought.confidence,
        importance: thought.importance,
        tags: &thought.tags,
        concepts: &thought.concepts,
        refs: &thought.refs,
        relations: &thought.relations,
        prev_hash: &thought.prev_hash,
    };

    let bytes = bincode::serde::encode_to_vec(&canonical, bincode::config::standard())
        .expect("canonical thought bincode serialization should not fail");
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>()
}

/// Legacy hash algorithm used before bincode hashing was adopted.
///
/// Used exclusively during chain migration to detect and rehash old chains.
/// Do NOT use this for new thoughts.
fn compute_thought_hash_legacy(thought: &Thought) -> String {
    #[derive(Serialize)]
    struct CanonicalThought<'a> {
        schema_version: u32,
        id: Uuid,
        index: u64,
        timestamp: &'a DateTime<Utc>,
        session_id: Option<Uuid>,
        agent_id: &'a str,
        signing_key_id: Option<&'a str>,
        thought_signature: Option<&'a [u8]>,
        thought_type: ThoughtType,
        role: ThoughtRole,
        content: &'a str,
        confidence: Option<f32>,
        importance: f32,
        tags: &'a [String],
        concepts: &'a [String],
        refs: &'a [u64],
        relations: &'a [ThoughtRelation],
        prev_hash: &'a str,
    }

    let canonical = CanonicalThought {
        schema_version: thought.schema_version,
        id: thought.id,
        index: thought.index,
        timestamp: &thought.timestamp,
        session_id: thought.session_id,
        agent_id: &thought.agent_id,
        signing_key_id: thought.signing_key_id.as_deref(),
        thought_signature: thought.thought_signature.as_deref(),
        thought_type: thought.thought_type,
        role: thought.role,
        content: &thought.content,
        confidence: thought.confidence,
        importance: thought.importance,
        tags: &thought.tags,
        concepts: &thought.concepts,
        refs: &thought.refs,
        relations: &thought.relations,
        prev_hash: &thought.prev_hash,
    };

    let bytes =
        serde_json::to_vec(&canonical).expect("canonical thought serialization should not fail");
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>()
}

/// Recompute all hashes in a thought list using the canonical bincode algorithm,
/// updating both `hash` and `prev_hash` fields in place.
///
/// This is a one-time migration for chains written with the legacy JSON hasher.
fn rehash_chain_to_bincode(thoughts: &mut [Thought]) {
    let mut prev_hash = String::new();
    for thought in thoughts.iter_mut() {
        thought.prev_hash = prev_hash.clone();
        thought.hash = compute_thought_hash(thought);
        prev_hash = thought.hash.clone();
    }
}

#[cfg(test)]
mod commit_group_tests {
    use super::*;

    /// In-memory chain file that can fail a write part-way through or fail
    /// the final sync, to exercise the group-commit failure paths.
    #[derive(Default)]
    struct FakeFile {
        data: Vec<u8>,
        fail_write_after: Option<usize>,
        fail_sync: bool,
    }

    impl Write for FakeFile {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            if let Some(limit) = self.fail_write_after {
                if self.data.len() + buf.len() > limit {
                    let room = limit.saturating_sub(self.data.len());
                    self.data.extend_from_slice(&buf[..room]);
                    return Err(io::Error::other("injected: no space left on device"));
                }
            }
            self.data.extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl CommitFile for FakeFile {
        fn committed_len(&self) -> io::Result<u64> {
            Ok(self.data.len() as u64)
        }

        fn truncate_to(&mut self, len: u64) -> io::Result<()> {
            self.data.truncate(len as usize);
            Ok(())
        }

        fn sync_data(&self) -> io::Result<()> {
            if self.fail_sync {
                Err(io::Error::other("injected: fsync failed"))
            } else {
                Ok(())
            }
        }
    }

    /// A write that fails part-way must leave the file exactly as it was
    /// before the commit, never a torn record.
    #[test]
    fn test_failed_group_write_is_rolled_back_to_the_previous_length() {
        let mut file = FakeFile {
            data: b"good-prefix".to_vec(),
            fail_write_after: Some(15),
            fail_sync: false,
        };
        let error = commit_group(&mut file, b"0123456789", false).unwrap_err();
        assert!(error.to_string().contains("no space"));
        assert_eq!(file.data, b"good-prefix", "partial bytes must be cut off");
    }

    /// A failed sync is reported, and the complete records stay in the file.
    #[test]
    fn test_failed_group_sync_reports_error_and_keeps_complete_records() {
        let mut file = FakeFile {
            fail_sync: true,
            ..FakeFile::default()
        };
        let error = commit_group(&mut file, b"record", true).unwrap_err();
        assert!(error.to_string().contains("fsync"));
        assert_eq!(file.data, b"record");
        assert!(commit_group(&mut FakeFile::default(), b"record", true).is_ok());
    }

    /// Whatever happens to the commit, the pending buffer is emptied so the
    /// writer's shutdown flush cannot append the same records a second time.
    #[test]
    fn test_pending_buffer_is_cleared_even_when_the_write_fails() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("chain.tcbin");
        std::fs::write(&path, b"existing").unwrap();
        let mut file = Some(File::open(&path).unwrap());
        let mut buffer = b"pending record".to_vec();
        let mut dirty = 3;
        let result = flush_background_buffer(&mut file, &path, &mut buffer, &mut dirty, false);
        assert!(result.is_err(), "writing through a read-only handle fails");
        assert!(buffer.is_empty(), "no duplicate on the shutdown flush");
        assert_eq!(dirty, 0);
        assert_eq!(std::fs::read(&path).unwrap(), b"existing");
    }
}

#[cfg(test)]
mod vector_fusion_tests {
    use super::*;

    /// The relative decay depends only on how a candidate compares with the
    /// query's best lexical score, so a long query (large raw BM25) keeps the
    /// vector channel alive while the absolute decay silences it.
    #[test]
    fn relative_fusion_is_independent_of_query_length() {
        let short = BoundVectorFusion::Relative { best_lexical: 4.0 };
        let long = BoundVectorFusion::Relative { best_lexical: 40.0 };
        let (short_extra, long_extra) = (short.extra(2.0), long.extra(20.0));
        assert!(
            (short_extra - long_extra).abs() < 1e-3,
            "{short_extra} vs {long_extra}"
        );
        // Absolute decay at raw 20 is essentially zero.
        assert!(BoundVectorFusion::Legacy.extra(20.0) < 0.05);
        assert!(long_extra > 1.0);
    }

    /// No lexical signal at all gives the full boost under both strategies.
    #[test]
    fn zero_lexical_gets_the_full_boost() {
        assert!((BoundVectorFusion::Legacy.extra(0.0) - VECTOR_ONLY_BOOST).abs() < 1e-4);
        let rel = BoundVectorFusion::Relative { best_lexical: 9.0 };
        assert!((rel.extra(0.0) - VECTOR_ONLY_BOOST).abs() < 1e-4);
    }

    /// The multiplier falls monotonically as the lexical share grows but stays
    /// substantial at the best lexical hit (about 11x at the default decay), so
    /// the vector channel keeps refining the order among strong lexical matches.
    #[test]
    fn multiplier_decreases_with_lexical_share() {
        let rel = BoundVectorFusion::Relative { best_lexical: 10.0 };
        let (low, mid, best) = (rel.extra(1.0), rel.extra(5.0), rel.extra(10.0));
        assert!(low > mid && mid > best && best > 10.0, "{low} {mid} {best}");
    }
}
