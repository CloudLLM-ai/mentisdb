//! Bearer-token registry and authorization helpers for MentisDB MCP servers.
//!
//! The registry stores only token hashes on disk. Raw bearer tokens are shown
//! exactly once by token creation flows and cannot be recovered from the
//! persisted registry.
//!
//! # When to use bearer tokens
//!
//! Local MentisDB daemons usually run with bearer-token access disabled so an
//! MCP client on the same workstation can connect without extra setup. Remote
//! or multi-user daemons should enable
//! [`MENTISDB_BEARER_TOKEN_ACCESS_ENV`] and issue tokens through the
//! `mentisdb bearertoken` CLI or the dashboard Settings screen.
//!
//! Tokens can be global or scoped to one or more chains:
//!
//! - [`BearerTokenScope::Global`] authorizes all chains and server-wide tools.
//! - [`BearerTokenScope::Chains`] authorizes an explicit set of chain keys.
//! - [`BearerTokenScope::ChainAccess`] does too, and may only read some of them.
//!
//! # Storage model
//!
//! [`BearerTokenStore`] writes `bearer-tokens.json` under the configured
//! MentisDB directory. Each record contains an alias, SHA-256 token hash,
//! timestamps, revocation state, and scope. Raw tokens are generated and
//! returned once by [`BearerTokenStore::create`]; callers must display or copy
//! that value immediately because it is never persisted.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::Arc;
use subtle::ConstantTimeEq;
use uuid::Uuid;

/// Environment variable that controls server-side bearer-token enforcement.
///
/// Set this to `true`, `1`, `yes`, or `on` to require an active bearer token
/// on MCP requests. The default is disabled for local development.
pub const MENTISDB_BEARER_TOKEN_ACCESS_ENV: &str = "MENTISDB_BEARER_TOKEN_ACCESS";

const BEARER_TOKEN_REGISTRY_FILENAME: &str = "bearer-tokens.json";

/// Authorization scope carried by a bearer token.
///
/// Scope is the durable policy attached to a token record. Global tokens are
/// intended for trusted administrators and automation that may inspect or
/// mutate server-wide state. Chain-scoped tokens are intended for users or
/// agents that should only interact with a specific set of memory chains.
///
/// # String format
///
/// The CLI and dashboard display scopes as:
///
/// - `global`
/// - `chain:<chain_key>`
/// - `chains:<chain_key>,<chain_key>`
/// - `read:<chain_key>,<chain_key>`
/// - `chain:<chain_key>;read:<chain_key>` (or `chains:...;read:...`)
///
/// # Reading and writing
///
/// [`BearerTokenScope::allows_chain`] means *full* access. A chain the token
/// may only read passes [`BearerTokenScope::allows_read`] and nothing else, so
/// a caller that does not know about read-only chains refuses them.
///
/// # Examples
///
/// ```
/// use mentisdb::auth::BearerTokenScope;
///
/// let global = BearerTokenScope::Global;
/// assert!(global.allows_chain("any-chain"));
///
/// let scoped = BearerTokenScope::chain("alice")?;
/// assert!(scoped.allows_chain("alice"));
/// assert!(!scoped.allows_chain("bob"));
/// assert_eq!(scoped.to_string(), "chain:alice");
///
/// let team = BearerTokenScope::chains(["alice", "shared"])?;
/// assert!(team.allows_chain("alice"));
/// assert!(team.allows_chain("shared"));
/// assert!(!team.allows_chain("private"));
/// # Ok::<(), mentisdb::auth::BearerTokenError>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum BearerTokenScope {
    /// Token may authorize requests for any chain.
    #[default]
    Global,
    /// Token may read and write one or more explicit chain keys.
    Chains(Vec<String>),
    /// Token may read at least one chain without writing to it.
    ChainAccess(ChainAccess),
}

/// The chains of a token that may only read some of them.
///
/// Build it with [`BearerTokenScope::with_read_only`]. Always holds at least
/// one read-only chain, and no chain is both read-only and read-write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChainAccess {
    read_write: Vec<String>,
    read_only: Vec<String>,
}

impl ChainAccess {
    /// Chains the token may read and write, sorted. May be empty.
    pub fn read_write(&self) -> &[String] {
        &self.read_write
    }

    /// Chains the token may only read, sorted. Never empty.
    pub fn read_only(&self) -> &[String] {
        &self.read_only
    }
}

/// Stands in the registry file for "no chain with full access".
///
/// A release that predates read-only chains ignores the read-only list but
/// rejects the whole file when a token names no chain. This key holds a control
/// character, which no chain may have, so such a release loads the file and the
/// token opens nothing there.
const NO_FULL_ACCESS_KEY: &str = "\u{1}read-only-token";

impl BearerTokenScope {
    /// Build a chain-scoped token scope after validating the chain key.
    ///
    /// Chain keys must not be empty or whitespace-only. The method keeps
    /// validation close to scope creation so CLI, dashboard, and server code all
    /// share the same rule.
    ///
    /// # Errors
    ///
    /// Returns [`BearerTokenError::InvalidChainKey`] when `chain_key` is empty.
    pub fn chain(chain_key: impl Into<String>) -> Result<Self, BearerTokenError> {
        Self::chains([chain_key.into()])
    }

    /// Build a chain-scoped token scope from one or more chain keys.
    ///
    /// Duplicate chain keys are collapsed, and keys are sorted to make display
    /// and persisted JSON stable across callers.
    ///
    /// # Errors
    ///
    /// Returns [`BearerTokenError::InvalidChainKey`] when any chain key is
    /// empty, or when the final set contains no chain keys.
    pub fn chains<I, S>(chain_keys: I) -> Result<Self, BearerTokenError>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let normalized = normalize_chain_keys(chain_keys)?;
        if normalized.is_empty() {
            return Err(BearerTokenError::InvalidChainKey(String::new()));
        }
        Ok(Self::Chains(normalized.into_iter().collect()))
    }

    /// Build a scope that reads and writes `read_write` and only reads
    /// `read_only`.
    ///
    /// With nothing in `read_only` this is [`BearerTokenScope::chains`].
    ///
    /// # Errors
    ///
    /// Returns [`BearerTokenError::InvalidChainKey`] for a blank key or when both
    /// sets are empty, and [`BearerTokenError::InvalidScope`] when a chain is in
    /// both.
    ///
    /// # Examples
    ///
    /// ```
    /// use mentisdb::auth::BearerTokenScope;
    ///
    /// let scope = BearerTokenScope::with_read_only(["project-a"], ["shared-rules"])?;
    /// assert!(scope.allows_chain("project-a"));
    /// assert!(scope.allows_read("shared-rules"));
    /// assert!(!scope.allows_chain("shared-rules"));
    /// assert_eq!(scope.to_string(), "chain:project-a;read:shared-rules");
    /// # Ok::<(), mentisdb::auth::BearerTokenError>(())
    /// ```
    pub fn with_read_only<W, R>(read_write: W, read_only: R) -> Result<Self, BearerTokenError>
    where
        W: IntoIterator,
        W::Item: Into<String>,
        R: IntoIterator,
        R::Item: Into<String>,
    {
        let read_write = normalize_chain_keys(read_write)?;
        let read_only = normalize_chain_keys(read_only)?;
        if let Some(both) = read_write.intersection(&read_only).next() {
            return Err(BearerTokenError::InvalidScope(format!(
                "chain '{both}' is both read-only and read-write"
            )));
        }
        if read_only.is_empty() {
            return Self::chains(read_write);
        }
        Ok(Self::ChainAccess(ChainAccess {
            read_write: read_write.into_iter().collect(),
            read_only: read_only.into_iter().collect(),
        }))
    }

    /// Return `true` when this scope permits reading and writing `chain_key`.
    ///
    /// Global scopes permit every chain. Chain scopes require exact string
    /// equality with one configured key. A chain the token may only read does
    /// not pass: use [`BearerTokenScope::allows_read`] to gate a read.
    pub fn allows_chain(&self, chain_key: &str) -> bool {
        self.chain_keys()
            .is_none_or(|allowed| allowed.iter().any(|allowed| allowed == chain_key))
    }

    /// Return `true` when this scope permits reading `chain_key`, whether or not
    /// it may also write to it.
    pub fn allows_read(&self, chain_key: &str) -> bool {
        self.allows_chain(chain_key) || self.is_read_only(chain_key)
    }

    /// Return `true` when this scope may read `chain_key` but not write to it.
    pub fn is_read_only(&self, chain_key: &str) -> bool {
        self.read_only_chain_keys()
            .iter()
            .any(|allowed| allowed == chain_key)
    }

    /// Return the explicit chain keys with full access, or `None` for global
    /// scopes. Chains the token may only read are in
    /// [`BearerTokenScope::read_only_chain_keys`].
    pub fn chain_keys(&self) -> Option<&[String]> {
        match self {
            Self::Global => None,
            Self::Chains(chain_keys) => Some(chain_keys),
            Self::ChainAccess(access) => Some(&access.read_write),
        }
    }

    /// Return the chain keys this scope may read but not write to.
    pub fn read_only_chain_keys(&self) -> &[String] {
        match self {
            Self::Global | Self::Chains(_) => &[],
            Self::ChainAccess(access) => &access.read_only,
        }
    }

    /// The chain a request that names none acts on: the only chain with full
    /// access, or the only chain there is. `None` when that is ambiguous and
    /// for global scopes.
    pub fn sole_chain(&self) -> Option<&str> {
        match (self.chain_keys()?, self.read_only_chain_keys()) {
            ([only], _) | ([], [only]) => Some(only),
            _ => None,
        }
    }

    fn validate(&self) -> Result<(), BearerTokenError> {
        if let Some(chain_keys) = self.chain_keys() {
            let _ = Self::with_read_only(chain_keys, self.read_only_chain_keys())?;
        }
        Ok(())
    }
}

impl fmt::Display for BearerTokenScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Global => f.write_str("global"),
            Self::Chains(chain_keys) if chain_keys.len() == 1 => {
                write!(f, "chain:{}", chain_keys[0])
            }
            Self::Chains(chain_keys) => write!(f, "chains:{}", chain_keys.join(",")),
            Self::ChainAccess(access) => {
                if !access.read_write.is_empty() {
                    write!(f, "{};", Self::Chains(access.read_write.clone()))?;
                }
                write!(f, "read:{}", access.read_only.join(","))
            }
        }
    }
}

impl FromStr for BearerTokenScope {
    type Err = BearerTokenError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        if value == "global" {
            return Ok(Self::Global);
        }
        if let Some(read_only) = value.strip_prefix("read:") {
            return Self::with_read_only([""; 0], read_only.split(','));
        }
        if let Some((full, read_only)) = value.split_once(";read:") {
            let full = full.parse::<Self>()?;
            return match full {
                Self::Chains(read_write) => {
                    Self::with_read_only(read_write, read_only.split(',').map(str::to_string))
                }
                _ => Err(BearerTokenError::InvalidScope(value.to_string())),
            };
        }
        if let Some(chain_key) = value.strip_prefix("chain:") {
            return Self::chain(chain_key.to_string());
        }
        if let Some(chain_keys) = value.strip_prefix("chains:") {
            return Self::chains(chain_keys.split(',').map(str::to_string));
        }
        Err(BearerTokenError::InvalidScope(value.to_string()))
    }
}

impl Serialize for BearerTokenScope {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        fn none(keys: &[String]) -> bool {
            keys.is_empty()
        }

        // `read_only_chain_keys` is separate on purpose: a release that does not
        // know it still reads `chain_key(s)`, which must therefore never name a
        // chain the token may not write to.
        #[derive(Serialize)]
        #[serde(tag = "type", rename_all = "snake_case")]
        enum ScopeWire<'a> {
            Global,
            Chain {
                chain_key: &'a str,
                #[serde(skip_serializing_if = "none")]
                read_only_chain_keys: &'a [String],
            },
            Chains {
                chain_keys: &'a [String],
                #[serde(skip_serializing_if = "none")]
                read_only_chain_keys: &'a [String],
            },
        }

        let read_only_chain_keys = self.read_only_chain_keys();
        match self.chain_keys() {
            None => ScopeWire::Global,
            Some([]) => ScopeWire::Chain {
                chain_key: NO_FULL_ACCESS_KEY,
                read_only_chain_keys,
            },
            Some([chain_key]) => ScopeWire::Chain {
                chain_key,
                read_only_chain_keys,
            },
            Some(chain_keys) => ScopeWire::Chains {
                chain_keys,
                read_only_chain_keys,
            },
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for BearerTokenScope {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(tag = "type", rename_all = "snake_case")]
        enum ScopeWire {
            Global,
            Chain {
                chain_key: String,
                #[serde(default)]
                read_only_chain_keys: Vec<String>,
            },
            Chains {
                chain_keys: Vec<String>,
                #[serde(default)]
                read_only_chain_keys: Vec<String>,
            },
        }

        let (mut read_write, read_only) = match ScopeWire::deserialize(deserializer)? {
            ScopeWire::Global => return Ok(Self::Global),
            ScopeWire::Chain {
                chain_key,
                read_only_chain_keys,
            } => (vec![chain_key], read_only_chain_keys),
            ScopeWire::Chains {
                chain_keys,
                read_only_chain_keys,
            } => (chain_keys, read_only_chain_keys),
        };
        if !read_only.is_empty() {
            // A file edited by hand to list a chain twice gets the lesser right,
            // instead of an error that would refuse every token in the file.
            read_write.retain(|key| {
                key != NO_FULL_ACCESS_KEY && !read_only.iter().any(|ro| ro.trim() == key.trim())
            });
        }
        Self::with_read_only(read_write, read_only).map_err(serde::de::Error::custom)
    }
}

/// One bearer token entry persisted in the MentisDB token registry.
///
/// Records are safe to list in an admin UI because they do not contain raw
/// bearer tokens. `token_hash` is a SHA-256 hex digest; the only time the raw
/// token exists is the [`CreatedBearerToken::token`] returned by
/// [`BearerTokenStore::create`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BearerTokenRecord {
    /// Human-friendly token alias chosen by the operator.
    pub alias: String,
    /// SHA-256 hash of the raw bearer token.
    pub token_hash: String,
    /// Time when the token was created.
    pub created_at: DateTime<Utc>,
    /// Last successful authorization time, if known.
    pub last_used_at: Option<DateTime<Utc>>,
    /// Time when the token was revoked.
    pub revoked_at: Option<DateTime<Utc>>,
    /// Chains this token can authorize.
    ///
    /// Older registries written before scoped tokens omit this field, or store
    /// a single `chain` field. The serde default treats missing scopes as
    /// global, and the scope deserializer still accepts single-chain records so
    /// existing deployments continue to work after upgrade.
    #[serde(default)]
    pub scope: BearerTokenScope,
}

impl BearerTokenRecord {
    /// Return `true` when this record can authorize incoming requests.
    ///
    /// This only checks revocation state. Scope checks are performed by
    /// [`BearerTokenStore::authorize_for_chain`],
    /// [`BearerTokenStore::authorize_for_chains`], or
    /// [`BearerTokenStore::authorize_global`].
    pub fn is_active(&self) -> bool {
        self.revoked_at.is_none()
    }
}

/// Returned when a bearer token is created.
///
/// `record` is the metadata persisted to disk. `token` is the raw secret to
/// return to the operator once. Do not log the raw token in long-lived logs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreatedBearerToken {
    /// Persisted token record.
    pub record: BearerTokenRecord,
    /// Raw bearer token. This value is never stored by MentisDB.
    pub token: String,
}

/// Errors raised by bearer-token registry operations.
///
/// The variants are intentionally specific so CLI and dashboard callers can
/// return clear operator-facing messages without string matching.
#[derive(Debug)]
pub enum BearerTokenError {
    /// Alias is empty or contains unsupported characters.
    InvalidAlias(String),
    /// Chain key is empty.
    InvalidChainKey(String),
    /// Token scope string could not be parsed.
    InvalidScope(String),
    /// Alias already exists in the registry.
    AliasExists(String),
    /// Alias was not found in the registry.
    AliasNotFound(String),
    /// Registry file I/O failed.
    Io(io::Error),
    /// Registry JSON could not be parsed or serialized.
    Json(serde_json::Error),
}

impl fmt::Display for BearerTokenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidAlias(alias) => write!(f, "invalid bearer token alias: {alias}"),
            Self::InvalidChainKey(chain_key) => {
                write!(f, "invalid bearer token chain key: {chain_key}")
            }
            Self::InvalidScope(scope) => write!(f, "invalid bearer token scope: {scope}"),
            Self::AliasExists(alias) => write!(f, "bearer token alias already exists: {alias}"),
            Self::AliasNotFound(alias) => write!(f, "bearer token alias not found: {alias}"),
            Self::Io(error) => write!(f, "bearer token registry I/O error: {error}"),
            Self::Json(error) => write!(f, "bearer token registry JSON error: {error}"),
        }
    }
}

impl std::error::Error for BearerTokenError {}

impl From<io::Error> for BearerTokenError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<serde_json::Error> for BearerTokenError {
    fn from(error: serde_json::Error) -> Self {
        Self::Json(error)
    }
}

#[derive(Debug, Clone)]
struct CachedBearerRecords {
    mtime: Option<std::time::SystemTime>,
    records: Arc<Vec<BearerTokenRecord>>,
}

/// Default minimum interval between persisted `last_used_at` writes.
pub const DEFAULT_LAST_USED_PERSIST_INTERVAL: std::time::Duration =
    std::time::Duration::from_secs(60);

/// In-memory `last_used_at` bookkeeping, flushed to disk at most once per
/// interval (or on [`BearerTokenStore::flush_last_used`]).
#[derive(Debug)]
struct LastUsedState {
    pending: std::collections::HashMap<String, chrono::DateTime<Utc>>,
    last_persist: std::time::Instant,
}

/// Durable bearer-token registry backed by a JSON file.
///
/// The store is a small file-backed registry designed for MCP server
/// authentication. It favors operational transparency over database
/// complexity: operators can back up or inspect `bearer-tokens.json`, while
/// authorization still compares token hashes in constant time.
///
/// # Examples
///
/// Create a chain-scoped token and authorize requests against it:
///
/// ```
/// use mentisdb::auth::{BearerTokenScope, BearerTokenStore};
///
/// let dir = std::env::temp_dir().join(format!("mentisdb-auth-doc-{}", uuid::Uuid::new_v4()));
/// let store = BearerTokenStore::new(&dir);
/// let created = store.create("alice-agent", BearerTokenScope::chain("alice")?)?;
///
/// assert!(store.authorize_for_chain(&created.token, "alice"));
/// assert!(!store.authorize_for_chain(&created.token, "bob"));
///
/// store.revoke("alice-agent")?;
/// assert!(!store.authorize_for_chain(&created.token, "alice"));
///
/// let _ = std::fs::remove_dir_all(dir);
/// # Ok::<(), mentisdb::auth::BearerTokenError>(())
/// ```
#[derive(Debug, Clone)]
pub struct BearerTokenStore {
    path: PathBuf,
    /// File-level lock to prevent concurrent read-modify-write races
    /// between `create`, `revoke`, and `authorize_matching` calls.
    /// The lock is per-store instance; clones share the same lock.
    lock: Arc<std::sync::Mutex<()>>,
    /// Last-read registry snapshot, shared across clones.
    cache: Arc<std::sync::Mutex<Option<CachedBearerRecords>>>,
    /// Unpersisted `last_used_at` timestamps, shared across clones.
    last_used: Arc<std::sync::Mutex<LastUsedState>>,
    /// Minimum spacing between `last_used_at` disk writes.
    persist_interval: std::time::Duration,
}

impl BearerTokenStore {
    /// Create a token store under `mentisdb_dir`.
    ///
    /// The registry file is not created until the first mutating operation.
    /// This makes it cheap to construct a store during server startup even when
    /// bearer-token access is disabled.
    pub fn new(mentisdb_dir: impl AsRef<Path>) -> Self {
        Self {
            path: mentisdb_dir.as_ref().join(BEARER_TOKEN_REGISTRY_FILENAME),
            lock: Arc::new(std::sync::Mutex::new(())),
            cache: Arc::new(std::sync::Mutex::new(None)),
            last_used: Arc::new(std::sync::Mutex::new(LastUsedState {
                pending: std::collections::HashMap::new(),
                last_persist: std::time::Instant::now(),
            })),
            persist_interval: DEFAULT_LAST_USED_PERSIST_INTERVAL,
        }
    }

    /// Override how often `last_used_at` is written to disk.
    ///
    /// Authorization keeps `last_used_at` in memory and persists it at most
    /// once per `interval` (default [`DEFAULT_LAST_USED_PERSIST_INTERVAL`]), so
    /// the hot request path does not rewrite the registry on every call.
    /// `Duration::ZERO` restores write-on-every-use behaviour.
    pub fn with_last_used_persist_interval(mut self, interval: std::time::Duration) -> Self {
        self.persist_interval = interval;
        self
    }

    /// Persist any buffered `last_used_at` timestamps now.
    ///
    /// Call this on graceful shutdown so the final usage times are not lost.
    ///
    /// # Errors
    ///
    /// Returns an error when the registry cannot be read or written.
    pub fn flush_last_used(&self) -> Result<(), BearerTokenError> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let has_pending = !self
            .last_used
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pending
            .is_empty();
        if !has_pending {
            return Ok(());
        }
        let records = self.load_records()?;
        self.save_records(records.as_ref())
    }

    /// Overlay buffered `last_used_at` values onto `records` (newest wins).
    fn overlay_last_used(&self, records: &mut [BearerTokenRecord]) {
        let state = self.last_used.lock().unwrap_or_else(|e| e.into_inner());
        for record in records.iter_mut() {
            if let Some(ts) = state.pending.get(&record.alias) {
                if record.last_used_at.is_none_or(|existing| existing < *ts) {
                    record.last_used_at = Some(*ts);
                }
            }
        }
    }

    /// Return the registry file path.
    ///
    /// The file name is always `bearer-tokens.json` under the MentisDB storage
    /// directory supplied to [`BearerTokenStore::new`].
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Create a new active bearer token for `alias`.
    ///
    /// The returned raw token is shown once and is never persisted.
    ///
    /// # Errors
    ///
    /// Returns an error when:
    ///
    /// - `alias` is empty or contains unsupported characters.
    /// - `scope` carries an invalid chain key.
    /// - another token already uses `alias`.
    /// - the registry cannot be read or written.
    ///
    /// # Examples
    ///
    /// ```
    /// use mentisdb::auth::{BearerTokenScope, BearerTokenStore};
    ///
    /// let dir = std::env::temp_dir().join(format!("mentisdb-token-doc-{}", uuid::Uuid::new_v4()));
    /// let store = BearerTokenStore::new(&dir);
    /// let created = store.create("admin", BearerTokenScope::Global)?;
    ///
    /// assert_eq!(created.record.alias, "admin");
    /// assert_eq!(created.record.scope, BearerTokenScope::Global);
    /// assert!(created.token.starts_with("mentisdb_"));
    ///
    /// let _ = std::fs::remove_dir_all(dir);
    /// # Ok::<(), mentisdb::auth::BearerTokenError>(())
    /// ```
    pub fn create(
        &self,
        alias: &str,
        scope: BearerTokenScope,
    ) -> Result<CreatedBearerToken, BearerTokenError> {
        validate_alias(alias)?;
        scope.validate()?;
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut records = self.load_records()?.as_ref().clone();
        if records.iter().any(|record| record.alias == alias) {
            return Err(BearerTokenError::AliasExists(alias.to_string()));
        }

        let token = generate_token();
        let record = BearerTokenRecord {
            alias: alias.to_string(),
            token_hash: hash_token(&token),
            created_at: Utc::now(),
            last_used_at: None,
            revoked_at: None,
            scope,
        };
        records.push(record.clone());
        self.save_records(&records)?;

        Ok(CreatedBearerToken { record, token })
    }

    /// List all known bearer token records.
    ///
    /// The returned records include aliases, scopes, timestamps, and hashes,
    /// but never raw bearer tokens.
    ///
    /// # Errors
    ///
    /// Returns an error when the registry cannot be read or parsed.
    pub fn list(&self) -> Result<Vec<BearerTokenRecord>, BearerTokenError> {
        let mut records = self.load_records()?.as_ref().clone();
        self.overlay_last_used(&mut records);
        Ok(records)
    }

    /// Revoke the bearer token identified by `alias`.
    ///
    /// Revocation is durable: the record remains in the registry with
    /// `revoked_at` set, and subsequent authorization attempts fail.
    /// Use [`BearerTokenStore::delete`] to remove the record entirely from the
    /// registry (for example after revoking a token you no longer want listed).
    ///
    /// # Errors
    ///
    /// Returns [`BearerTokenError::AliasNotFound`] when no record exists for
    /// `alias`, or an I/O/JSON error when the registry cannot be updated.
    pub fn revoke(&self, alias: &str) -> Result<BearerTokenRecord, BearerTokenError> {
        validate_alias(alias)?;
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut records = self.load_records()?.as_ref().clone();
        let now = Utc::now();
        let Some(index) = records.iter().position(|record| record.alias == alias) else {
            return Err(BearerTokenError::AliasNotFound(alias.to_string()));
        };
        records[index].revoked_at = Some(now);
        let record = records[index].clone();
        self.save_records(&records)?;
        Ok(record)
    }

    /// Permanently delete the bearer token identified by `alias`.
    ///
    /// Unlike [`BearerTokenStore::revoke`], the record is removed from the
    /// registry and no longer appears in [`BearerTokenStore::list`]. Use this
    /// for cleanup of revoked or unused tokens. Active tokens may also be
    /// deleted; they immediately stop authorizing requests.
    ///
    /// # Errors
    ///
    /// Returns [`BearerTokenError::AliasNotFound`] when no record exists for
    /// `alias`, or an I/O/JSON error when the registry cannot be updated.
    ///
    /// # Examples
    ///
    /// ```
    /// use mentisdb::auth::{BearerTokenScope, BearerTokenStore};
    ///
    /// let dir = std::env::temp_dir().join(format!("mentisdb-token-delete-{}", uuid::Uuid::new_v4()));
    /// let store = BearerTokenStore::new(&dir);
    /// store.create("alice", BearerTokenScope::chain("alice")?)?;
    /// store.revoke("alice")?;
    /// let removed = store.delete("alice")?;
    /// assert_eq!(removed.alias, "alice");
    /// assert!(store.list()?.is_empty());
    /// let _ = std::fs::remove_dir_all(dir);
    /// # Ok::<(), mentisdb::auth::BearerTokenError>(())
    /// ```
    pub fn delete(&self, alias: &str) -> Result<BearerTokenRecord, BearerTokenError> {
        validate_alias(alias)?;
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut records = self.load_records()?.as_ref().clone();
        let Some(index) = records.iter().position(|record| record.alias == alias) else {
            return Err(BearerTokenError::AliasNotFound(alias.to_string()));
        };
        let record = records.remove(index);
        self.save_records(&records)?;
        Ok(record)
    }

    /// Return the scope of an active token, if `token` matches a live record.
    ///
    /// This looks up the token by hash without updating `last_used_at`. It is
    /// used by request middleware that needs to know whether a single-chain
    /// token should supply a default `chain_key` for write tools.
    pub fn active_scope(&self, token: &str) -> Option<BearerTokenScope> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let Ok(records) = self.load_records() else {
            return None;
        };
        let token_hash = hash_token(token);
        records.iter().find_map(|record| {
            if record.is_active()
                && record
                    .token_hash
                    .as_bytes()
                    .ct_eq(token_hash.as_bytes())
                    .into()
            {
                Some(record.scope.clone())
            } else {
                None
            }
        })
    }

    /// Return `true` when `token` matches any active record.
    ///
    /// This method intentionally ignores scope. It is useful for MCP handshake
    /// or metadata operations that require a valid token but do not touch chain
    /// data. Chain-aware request paths should prefer
    /// [`BearerTokenStore::authorize_for_chain`],
    /// [`BearerTokenStore::authorize_for_chains`], or
    /// [`BearerTokenStore::authorize_global`].
    pub fn authorize(&self, token: &str) -> bool {
        self.authorize_matching(token, |_| true)
    }

    /// Return `true` when `token` matches an active record with full access to
    /// `chain_key`.
    ///
    /// Global tokens always pass. Chain-scoped tokens pass only when
    /// `chain_key` exactly matches a configured chain key they may write to.
    pub fn authorize_for_chain(&self, token: &str, chain_key: &str) -> bool {
        self.authorize_matching(token, |record| record.scope.allows_chain(chain_key))
    }

    /// Return `true` when `token` matches an active record with full access to
    /// every requested chain (a chain it may only read does not count).
    ///
    /// Use this for MCP tools whose arguments can mention multiple chains, such
    /// as federated search, chain merges, branch creation, or relation payloads
    /// that reference thoughts in another chain.
    pub fn authorize_for_chains(&self, token: &str, chain_keys: &[String]) -> bool {
        self.authorize_matching(token, |record| {
            chain_keys
                .iter()
                .all(|chain_key| record.scope.allows_chain(chain_key))
        })
    }

    /// Return `true` when `token` matches an active global record.
    ///
    /// Use this for server-wide operations such as listing all chains or
    /// managing global webhook state. Chain-scoped tokens always fail this
    /// check, even if their configured chain is the default chain.
    pub fn authorize_global(&self, token: &str) -> bool {
        self.authorize_matching(token, |record| {
            matches!(record.scope, BearerTokenScope::Global)
        })
    }

    /// Return `true` when `token` matches an active record whose scope passes
    /// `permits`, recording usage only then.
    pub(crate) fn authorize_when(
        &self,
        token: &str,
        permits: impl Fn(&BearerTokenScope) -> bool,
    ) -> bool {
        self.authorize_matching(token, |record| permits(&record.scope))
    }

    /// Authenticate `token` once and return its scope, recording usage.
    ///
    /// Unlike [`BearerTokenStore::active_scope`] this counts as a use of the
    /// token (buffered `last_used_at`). Request middleware should call it once
    /// per request and evaluate the returned scope locally instead of calling
    /// several `authorize_*` methods.
    pub fn authenticate(&self, token: &str) -> Option<BearerTokenScope> {
        let mut scope = None;
        self.authorize_matching(token, |record| {
            scope = Some(record.scope.clone());
            true
        });
        scope
    }

    fn authorize_matching(
        &self,
        token: &str,
        mut matches_scope: impl FnMut(&BearerTokenRecord) -> bool,
    ) -> bool {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let Ok(records) = self.load_records() else {
            return false;
        };
        let token_hash = hash_token(token);
        let Some(record) = records.iter().find(|record| {
            record.is_active()
                && record
                    .token_hash
                    .as_bytes()
                    .ct_eq(token_hash.as_bytes())
                    .into()
        }) else {
            return false;
        };
        if !matches_scope(record) {
            return false;
        }
        self.note_use(&record.alias, records.as_ref());
        true
    }

    /// Buffer `last_used_at` for `alias` and persist when the interval elapsed.
    fn note_use(&self, alias: &str, records: &[BearerTokenRecord]) {
        let due = {
            let mut state = self.last_used.lock().unwrap_or_else(|e| e.into_inner());
            state.pending.insert(alias.to_string(), Utc::now());
            state.last_persist.elapsed() >= self.persist_interval
        };
        if due {
            if let Err(e) = self.save_records(records) {
                eprintln!("[mentisdb] failed to persist last_used_at for bearer token: {e}");
            }
        }
    }

    fn file_mtime(&self) -> Option<std::time::SystemTime> {
        fs::metadata(&self.path)
            .and_then(|meta| meta.modified())
            .ok()
    }

    fn store_cache(&self, records: Arc<Vec<BearerTokenRecord>>) {
        if let Ok(mut cache) = self.cache.lock() {
            *cache = Some(CachedBearerRecords {
                mtime: self.file_mtime(),
                records,
            });
        }
    }

    fn load_records(&self) -> Result<Arc<Vec<BearerTokenRecord>>, BearerTokenError> {
        let mtime = self.file_mtime();
        if let Ok(cache) = self.cache.lock() {
            if let Some(cached) = cache.as_ref() {
                if cached.mtime == mtime {
                    return Ok(Arc::clone(&cached.records));
                }
            }
        }
        let records: Vec<BearerTokenRecord> = match fs::read_to_string(&self.path) {
            Ok(content) => serde_json::from_str(&content).map_err(BearerTokenError::from)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(error) => return Err(BearerTokenError::Io(error)),
        };
        let records = Arc::new(records);
        self.store_cache(Arc::clone(&records));
        Ok(records)
    }

    fn save_records(&self, records: &[BearerTokenRecord]) -> Result<(), BearerTokenError> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        let temp_path = self.path.with_extension("json.tmp");
        // Fold buffered usage timestamps into whatever is being written so a
        // create/revoke/delete never loses them, then reset the buffer.
        let mut merged = records.to_vec();
        self.overlay_last_used(&mut merged);
        let content = serde_json::to_string_pretty(&merged)?;
        write_private_file(&temp_path, content.as_bytes())?;
        fs::rename(temp_path, &self.path)?;
        self.store_cache(Arc::new(merged));
        let mut state = self.last_used.lock().unwrap_or_else(|e| e.into_inner());
        state.pending.clear();
        state.last_persist = std::time::Instant::now();
        Ok(())
    }
}

/// Writes `bytes` to `path`, readable and writable by the owner only (0600 on
/// Unix), replacing any stale file left by an interrupted save.
///
/// The token registry names every credential's alias, scope and hash; other
/// local users have no business reading it.
fn write_private_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let _ = fs::remove_file(path);
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path)?;
    io::Write::write_all(&mut file, bytes)
}

/// Parse whether bearer-token access is enabled from an environment-style value.
///
/// Accepted truthy values are `1`, `true`, `yes`, and `on`, matched
/// case-insensitively after trimming whitespace. Any other value is false.
pub fn parse_bearer_token_access(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

/// Return whether bearer-token access is enabled by environment.
///
/// This reads [`MENTISDB_BEARER_TOKEN_ACCESS_ENV`] from the process
/// environment. Missing or unrecognized values disable enforcement.
pub fn bearer_token_access_from_env() -> bool {
    std::env::var(MENTISDB_BEARER_TOKEN_ACCESS_ENV)
        .ok()
        .is_some_and(|value| parse_bearer_token_access(&value))
}

fn validate_alias(alias: &str) -> Result<(), BearerTokenError> {
    let valid = !alias.is_empty()
        && alias
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'));
    if valid {
        Ok(())
    } else {
        Err(BearerTokenError::InvalidAlias(alias.to_string()))
    }
}

fn validate_chain_key(chain_key: &str) -> Result<(), BearerTokenError> {
    if chain_key.trim().is_empty() {
        Err(BearerTokenError::InvalidChainKey(chain_key.to_string()))
    } else {
        Ok(())
    }
}

fn normalize_chain_key(chain_key: impl Into<String>) -> Result<String, BearerTokenError> {
    let chain_key = chain_key.into();
    validate_chain_key(&chain_key)?;
    Ok(chain_key.trim().to_string())
}

fn normalize_chain_keys<I>(chain_keys: I) -> Result<BTreeSet<String>, BearerTokenError>
where
    I: IntoIterator,
    I::Item: Into<String>,
{
    chain_keys.into_iter().map(normalize_chain_key).collect()
}

fn generate_token() -> String {
    format!(
        "mentisdb_{}{}{}",
        Uuid::new_v4().simple(),
        Uuid::new_v4().simple(),
        Uuid::new_v4().simple()
    )
}

fn hash_token(token: &str) -> String {
    hex_encode(&Sha256::digest(token.as_bytes()))
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}
