//! Backup and restore for MentisDB instances.
//!
//! MentisDB backups are zip archives (`.mentis`) containing a manifest and all
//! storage files needed to replicate a running instance on another machine or after
//! a failure. This module handles both creating backups and restoring from them.
//!
//! # Backup Format
//!
//! A backup is a ZIP archive named `mentisdb-YYYY-MM-DD-HH-MM-SS.mentis` containing:
//!
//! - `mentisdb.manifest.json` — metadata and file清单
//! - All chain data files (`.tcbin`, `.agents.json`, `.entity-types.json`, vector sidecars, auto-edge overlays)
//! - `mentisdb-registry.json` — global chain registry
//! - `mentisdb-skills.bin` — skill registry (if present)
//! - `mentisdb-webhooks.json` — webhook registrations (if present)
//! - `tls/` — TLS certificates and keys (if present)
//!
//! # Manifest
//!
//! The manifest is a JSON file listing every packed file with its SHA-256 hash,
//! uncompressed size, and original relative path. This lets restore verify
//! integrity before committing any data to disk.
//!
//! # Example: Create a backup
//!
//! ```ignore
//! use mentisdb::backup::{create_backup, BackupOptions};
//! use std::path::PathBuf;
//!
//! let options = BackupOptions {
//!     source_dir: PathBuf::from("/home/user/.cloudllm/mentisdb"),
//!     output_path: Some(PathBuf::from("/backups/mentisdb-2026-04-14.mentis")),
//!     flush_before_backup: false,
//!     include_tls: true,
//! };
//!
//! let manifest = create_backup(&options).unwrap();
//! println!("Backed up {} files, {} bytes total",
//!     manifest.files.len(), manifest.total_uncompressed_bytes);
//! ```
//!
//! # Example: Restore a backup
//!
//! ```ignore
//! use mentisdb::backup::restore_backup;
//! use std::path::PathBuf;
//!
//! restore_backup(
//!     PathBuf::from("/backups/mentisdb-2026-04-14.mentis"),
//!     PathBuf::from("/home/user/.cloudllm/mentisdb"),
//!     RestoreOptions { overwrite: false },
//! ).unwrap();
//! ```

use crate::{
    chain_names, chain_storage_filename, complete_binary_records_len, load_registered_chains,
    save_registered_chains, BinaryStorageAdapter, MentisDb, MentisDbRegistration, MentisDbRegistry,
    StorageAdapter, StorageAdapterKind, Thought,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Seek, Write};
use std::path::{Component, Path, PathBuf};
use walkdir::WalkDir;
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

/// Current backup archive format version.
pub const BACKUP_FORMAT_VERSION: u32 = 1;
/// Filename prefix for backup archives.
pub const BACKUP_FILENAME_PREFIX: &str = "mentisdb-";
/// Filename extension for backup archives.
pub const BACKUP_EXTENSION: &str = "mentis";
/// Name of the chain registry file in a data directory.
const REGISTRY_FILENAME: &str = "mentisdb-registry.json";
/// Name of the manifest file inside a backup archive.
pub const MANIFEST_FILENAME: &str = "mentisdb.manifest.json";

/// Upper bound on the declared uncompressed size of any single backup entry
/// accepted by [`restore_backup`] (64 GiB). Guards against decompression bombs.
pub const MAX_RESTORE_ENTRY_BYTES: u64 = 64 * 1024 * 1024 * 1024;
/// Upper bound on the declared total uncompressed size accepted by
/// [`restore_backup`] (256 GiB).
pub const MAX_RESTORE_TOTAL_BYTES: u64 = 256 * 1024 * 1024 * 1024;

/// Upper bound on the manifest JSON size [`restore_backup`] will read (8 MiB).
pub const MAX_RESTORE_MANIFEST_BYTES: u64 = 8 * 1024 * 1024;
/// Upper bound on the number of files a restorable backup may declare.
pub const MAX_RESTORE_FILE_COUNT: usize = 100_000;

/// SHA-256 hex digest of a backed-up file, computed at backup time and
/// verified at restore time.
pub type FileChecksum = String;

/// Metadata describing one file inside a backup archive.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BackupFileEntry {
    /// Relative path of the file inside the archive and relative to the
    /// `MENTISDB_DIR` root on the source machine.
    pub relative_path: String,
    /// SHA-256 hex digest of the uncompressed file contents.
    pub sha256: FileChecksum,
    /// Size of the uncompressed file in bytes.
    pub uncompressed_bytes: u64,
    /// True if this file is required for a functional restore; false if it
    /// is optional (e.g. TLS certificates the user may not have generated).
    pub required: bool,
}

/// Complete manifest describing a backup archive.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BackupManifest {
    /// Schema version of this manifest format. Currently [`BACKUP_FORMAT_VERSION`].
    pub format_version: u32,
    /// Version of mentisdb that created this backup.
    pub mentisdb_version: String,
    /// RFC 3339 timestamp when the backup was created.
    pub created_at: DateTime<Utc>,
    /// Host platform where the backup was created.
    pub host_platform: String,
    /// All files included in this backup, in arbitrary order.
    pub files: Vec<BackupFileEntry>,
    /// Sum of [`BackupFileEntry::uncompressed_bytes`] across all files.
    pub total_uncompressed_bytes: u64,
    /// Number of chain data directories detected in the source.
    pub chain_count: usize,
}

impl BackupManifest {
    /// Verify that every `required` file in the manifest is present in the
    /// extracted archive and matches the stored SHA-256 digest.
    ///
    /// Returns `Ok(Vec::new())` if all required files are present and valid.
    /// Returns `Err` listing any missing or corrupted files.
    ///
    /// # Example
    ///
    /// ```
    /// # use mentisdb::backup::{BackupManifest, MANIFEST_FILENAME};
    /// # use std::io;
    /// # fn example(manifest: BackupManifest, archive_path: std::path::PathBuf) -> io::Result<()> {
    /// use std::fs::File;
    /// use std::io::{BufReader, Read};
    /// use zip::ZipArchive;
    ///
    /// let file = File::open(archive_path)?;
    /// let mut archive = ZipArchive::new(BufReader::new(file))?;
    ///
    /// let manifest_file = archive.by_name(MANIFEST_FILENAME)?;
    /// let manifest: BackupManifest = serde_json::from_reader(manifest_file)?;
    ///
    /// manifest.verify_archive(&mut archive)?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn verify_archive<R: Read + io::Seek>(
        &self,
        archive: &mut ZipArchive<R>,
    ) -> io::Result<Vec<String>> {
        let mut mismatches = Vec::new();
        for entry in &self.files {
            let Ok(mut file) = archive.by_name(&entry.relative_path) else {
                mismatches.push(format!("missing: {}", entry.relative_path));
                continue;
            };
            let mut hasher = Sha256::new();
            let mut buf = [0u8; 8192];
            // Never read more than one byte past the declared size: a lying
            // archive must not be able to inflate unboundedly during verify.
            let mut limited = (&mut file).take(entry.uncompressed_bytes.saturating_add(1));
            let mut total = 0u64;
            loop {
                let n = limited.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                total += n as u64;
                hasher.update(&buf[..n]);
            }
            if total > entry.uncompressed_bytes {
                mismatches.push(format!(
                    "size exceeds declared {} bytes for {}",
                    entry.uncompressed_bytes, entry.relative_path
                ));
                continue;
            }
            let computed = hasher
                .finalize()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>();
            if computed != entry.sha256 {
                mismatches.push(format!(
                    "checksum mismatch for {}: expected {} got {}",
                    entry.relative_path, entry.sha256, computed
                ));
            }
        }
        if mismatches.is_empty() {
            Ok(Vec::new())
        } else {
            Err(io::Error::new(
                io::ErrorKind::InvalidData,
                mismatches.join("; "),
            ))
        }
    }
}

/// Options for [`create_backup`].
#[derive(Debug, Clone, PartialEq)]
pub struct BackupOptions {
    /// Root `MENTISDB_DIR` to back up.
    pub source_dir: PathBuf,
    /// Path where the `.mentis` archive should be written. If `None`, a
    /// timestamped filename is generated in the current working directory.
    pub output_path: Option<PathBuf>,
    /// Ignored by [`create_backup`], which reads what is on disk: it has no
    /// handle on a running daemon's open chains. To include a daemon's latest
    /// thoughts, call `POST /v1/admin/flush` on it first, as `mentisdb backup`
    /// does.
    pub flush_before_backup: bool,
    /// Include the `tls/` subdirectory (certificates and keys) in the backup.
    pub include_tls: bool,
}

/// Options for [`restore_backup`].
#[derive(Debug, Clone, PartialEq)]
pub struct RestoreOptions {
    /// If `false` (the default), existing files in the target directory are
    /// preserved and the restore skips them. If `true`, existing files are
    /// overwritten with the backed-up versions.
    pub overwrite: bool,
}

/// Generate a timestamped backup filename based on the current UTC time.
///
/// # Example
///
/// ```
/// use mentisdb::backup::generate_backup_filename;
///
/// let filename = generate_backup_filename();
/// assert!(filename.starts_with("mentisdb-"));
/// assert!(filename.ends_with(".mentis"));
/// ```
pub fn generate_backup_filename() -> String {
    let now = chrono::Utc::now();
    format!(
        "{}{}.{}",
        BACKUP_FILENAME_PREFIX,
        now.format("%Y-%m-%d-%H-%M-%S"),
        BACKUP_EXTENSION
    )
}

/// Folders of a data directory that a backup never reads: the operator key and
/// what the file system keeps at the root of a volume. Hidden ones are left out
/// too.
const FOLDERS_LEFT_OUT: [&str; 2] = ["operator", "lost+found"];

/// Every file a backup of `source` may read, sorted by path. A folder that
/// cannot be listed is an error: without its files the archive would only look
/// complete. One that goes during the walk is not.
fn walkdir_sorted(source: &Path, include_tls: bool) -> io::Result<Vec<PathBuf>> {
    let walk = WalkDir::new(source).into_iter().filter_entry(|entry| {
        let name = entry.file_name().to_string_lossy();
        entry.depth() != 1
            || !entry.file_type().is_dir()
            || !(name.starts_with('.')
                || FOLDERS_LEFT_OUT.contains(&name.as_ref())
                || (name == "tls" && !include_tls))
    });
    let mut files = Vec::new();
    for entry in walk {
        match entry {
            Ok(entry) if entry.file_type().is_file() => files.push(entry.into_path()),
            Ok(_) => {}
            Err(error)
                if error.depth() > 0
                    && error.io_error().map(io::Error::kind) == Some(io::ErrorKind::NotFound) => {}
            Err(error) => return Err(error.into()),
        }
    }
    files.sort();
    Ok(files)
}

fn relative_path(root: &Path, file: &Path) -> Option<PathBuf> {
    file.strip_prefix(root).ok().map(|p| p.to_path_buf())
}

fn validate_restore_relative_path(relative_path: &str) -> io::Result<()> {
    let path = Path::new(relative_path);
    if path.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("backup contains absolute path: {relative_path}"),
        ));
    }

    for component in path.components() {
        match component {
            Component::Normal(_) => {}
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("backup contains unsafe path: {relative_path}"),
                ));
            }
        }
    }

    Ok(())
}

/// Reminder that backups do not carry the operator key.
///
/// `mentisdb backup` and `mentisdb restore` print it, and the docs repeat it.
/// Without `<data dir>/operator/operator.key` a restored instance cannot
/// change the access policy of its private chains (it can still read and
/// append to public ones).
///
/// # Examples
///
/// ```
/// assert!(mentisdb::backup::OPERATOR_KEY_BACKUP_REMINDER.contains("operator.key"));
/// ```
pub const OPERATOR_KEY_BACKUP_REMINDER: &str =
    "Note: backups do not include operator/operator.key, the key that governs private chains. \
Back it up separately (owner-only, never in the same place as the archive); \
without it a restored instance cannot change who may read or write its private chains.";

/// One file selected for a backup.
struct BackupSource {
    relative_path: String,
    required: bool,
}

/// True for the scratch files of an atomic replace (`x.json.tmp`,
/// `x.json.tmp-<pid>-<n>`), which hold nothing a restore needs.
fn is_temp_file(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension == "tmp" || extension.starts_with("tmp-"))
}

/// The files to archive besides the registry, in the order they must be read:
/// the chain files, then everything else. A sidecar read after its chain holds
/// at least every agent key the archived records were signed with.
fn backup_sources(
    source: &Path,
    output_path: &Path,
    include_tls: bool,
) -> io::Result<Vec<BackupSource>> {
    let output_name = output_path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy();
    let mut sources = Vec::new();
    for file_path in walkdir_sorted(source, include_tls)? {
        let Some(rel) = relative_path(source, &file_path) else {
            continue;
        };
        let rel_str = rel.to_string_lossy();

        // Hidden files, scratch files, the archive being written, and state that
        // belongs to this installation (the wizard, known browsers and wrong-PIN
        // counts) stay out.
        if rel_str.starts_with('.')
            || is_temp_file(&rel)
            || rel_str == output_name
            || rel_str == REGISTRY_FILENAME
            || rel_str == "cli-wizard-state.json"
            || rel_str.starts_with("dashboard-pin-guard.json")
        {
            continue;
        }

        let required = if rel_str.starts_with("tls/")
            || rel_str == "mentisdb-skills.bin"
            || rel_str == "mentisdb-webhooks.json"
        {
            false
        } else if rel_str.ends_with(".tcbin")
            || rel_str.ends_with(".agents.json")
            || rel_str.ends_with(".entity-types.json")
            || rel_str.ends_with(".name.json")
            || rel_str.contains(".vectors.")
            || rel_str.ends_with(".auto_edges.bin")
        {
            true
        } else {
            continue;
        };
        sources.push(BackupSource {
            relative_path: rel_str.into_owned(),
            required,
        });
    }

    // Stable: files of the same rank keep their path order.
    sources.sort_by_key(|entry| !entry.relative_path.ends_with(".tcbin"));
    Ok(sources)
}

/// How many bytes of an open source file go into the archive.
///
/// A chain is cut after its last complete record, so a record being appended is
/// left out. A chain whose framing is corrupt is taken whole: a backup must keep
/// what is there. Every other file is taken at its length now: a sidecar is
/// replaced by rename, or rebuilt from its chain when its log is cut.
fn archivable_len(file: &mut File, relative_path: &str) -> io::Result<u64> {
    let len = if relative_path.ends_with(".tcbin") {
        match complete_binary_records_len(file) {
            Ok(len) => Some(len),
            Err(error) if error.kind() == io::ErrorKind::InvalidData => None,
            Err(error) => return Err(error),
        }
    } else {
        None
    };
    let len = match len {
        Some(len) => len,
        None => file.metadata()?.len(),
    };
    file.rewind()?;
    Ok(len)
}

/// Copy `reader` into `writer`, returning the SHA-256 and length of exactly the
/// bytes written.
fn copy_hashed(reader: &mut impl Read, writer: &mut impl Write) -> io::Result<(String, u64)> {
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 131_072];
    let mut size = 0u64;
    loop {
        let n = match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        writer.write_all(&buf[..n])?;
        hasher.update(&buf[..n]);
        size += n as u64;
    }
    let digest = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Ok((digest, size))
}

/// Fail when the registry copy names a chain that was deleted or merged away
/// while the backup ran: the archive would list a chain it does not hold.
fn reject_deleted_chains(
    source: &Path,
    archived_registry: &[u8],
    archived: &[BackupFileEntry],
) -> io::Result<()> {
    // A registry that does not parse is archived as it is.
    let Ok(listed) = serde_json::from_slice::<MentisDbRegistry>(archived_registry) else {
        return Ok(());
    };
    let without_file: Vec<&MentisDbRegistration> = listed
        .chains
        .values()
        .filter(|entry| {
            Path::new(&entry.storage_location)
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| {
                    name.ends_with(".tcbin")
                        && !archived.iter().any(|file| file.relative_path == name)
                })
        })
        .collect();
    if without_file.is_empty() {
        return Ok(());
    }
    // A chain that is still registered had no file before the backup started,
    // unless it was deleted and made again.
    let current = load_registered_chains(source)?;
    match without_file.into_iter().find(|entry| {
        current
            .chains
            .get(&entry.chain_key)
            .is_none_or(|now| now.created_at != entry.created_at)
    }) {
        Some(entry) => Err(changed_during_backup(&format!(
            "chain '{}'",
            entry.chain_key
        ))),
        None => Ok(()),
    }
}

fn changed_during_backup(what: &str) -> io::Error {
    io::Error::other(format!(
        "{what} was removed while the backup ran; run the backup again"
    ))
}

/// Create a backup of the given `MENTISDB_DIR` and write an `.mentis` archive.
///
/// This function walks the source directory and writes a timestamped ZIP archive,
/// reading each file once: the manifest holds the SHA-256 and size of the bytes
/// that were archived, so an archive taken while a daemon writes still restores.
/// A chain is cut after its last complete record. Thoughts a daemon has not yet
/// flushed to disk are not included. The archive is compatible with
/// [`restore_backup`] on any machine with the same `MENTISDB_DIR` structure.
///
/// Files are always included:
/// - `mentisdb-registry.json`
/// - All `*.tcbin` chain data files
/// - All `*.agents.json` files
/// - All `*.entity-types.json` files
/// - All `*.vectors.*.json` vector sidecar files
/// - All `*.auto_edges.bin` implicit edge overlay files
/// - `mentisdb-skills.bin` (if present)
/// - `mentisdb-webhooks.json` (if present)
/// - `tls/` directory contents (if `options.include_tls` is true and the directory exists)
///
/// Hidden folders, `operator/` and `lost+found/` are never read.
///
/// The function returns the manifest so callers can display summary information
/// or log it for audit purposes.
///
/// # Permissions and the operator key
///
/// An archive holds plaintext thoughts (including the private segments of
/// private chains) and, with `include_tls`, the TLS private key, so the archive
/// file is created owner-only (`0600`, also when it replaces an older archive)
/// and every entry inside it records mode `0600` (Unix; no-ops elsewhere).
///
/// A backup deliberately **excludes** `operator/operator.key`, the key that
/// governs private chains: keeping it out of an archive that travels keeps one
/// stolen archive from also carrying the means to change who may read or
/// write. Back the key up separately and keep it somewhere only the owner can
/// read, or the restored chains cannot be governed; see
/// [`OPERATOR_KEY_BACKUP_REMINDER`].
///
/// # Errors
///
/// Returns an error if the source directory does not exist, if the output file
/// cannot be created, if a file cannot be read or a folder cannot be listed, or
/// if a chain is deleted or merged while the backup runs. An existing
/// output file is replaced only by a complete archive. A link at the output path
/// is followed; anything else there is an error.
///
/// # Example
///
/// ```
/// use mentisdb::backup::{create_backup, BackupOptions};
///
/// let dir = tempfile::tempdir().unwrap();
/// let source_dir = dir.path().join("mentisdb");
/// std::fs::create_dir(&source_dir).unwrap();
/// std::fs::write(source_dir.join("mentisdb-webhooks.json"), "[]").unwrap();
///
/// let opts = BackupOptions {
///     source_dir,
///     output_path: Some(dir.path().join("my-backup.mentis")),
///     flush_before_backup: false,
///     include_tls: true,
/// };
///
/// let manifest = create_backup(&opts).unwrap();
/// assert_eq!(manifest.files.len(), 1);
/// println!("Created {} with {} files",
///     opts.output_path.unwrap().display(), manifest.files.len());
/// ```
pub fn create_backup(options: &BackupOptions) -> io::Result<BackupManifest> {
    create_backup_with_hook(options, &mut |_| {})
}

/// [`create_backup`] with a hook that runs before each file is opened, given its
/// relative path: the point a running daemon can change the source.
#[doc(hidden)]
pub fn create_backup_with_hook(
    options: &BackupOptions,
    before_file: &mut dyn FnMut(&str),
) -> io::Result<BackupManifest> {
    let output_path = options
        .output_path
        .clone()
        .unwrap_or_else(|| PathBuf::from(generate_backup_filename()));
    // A rename replaces what is at the path: write to the file a link points
    // to, and never replace a device or a directory.
    let output_path = follow_links(output_path);
    if fs::metadata(&output_path).is_ok_and(|existing| !existing.is_file()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} is not a regular file", output_path.display()),
        ));
    }
    // Built beside its destination and renamed into place, so a backup that
    // fails leaves an older archive as it was. The scratch name keeps it out of
    // a backup of the directory that holds it.
    let mut temp_name = output_path.as_os_str().to_owned();
    temp_name.push(format!(".tmp-{}", uuid::Uuid::new_v4().simple()));
    let temp_path = PathBuf::from(temp_name);

    let written =
        write_archive(options, &output_path, &temp_path, before_file).and_then(|manifest| {
            fs::rename(&temp_path, &output_path)?;
            Ok(manifest)
        });
    if written.is_err() {
        let _ = fs::remove_file(&temp_path);
    }
    written
}

/// The path that the link `path` leads to, whether or not a file is there yet;
/// `path` itself when it is not a link.
fn follow_links(mut path: PathBuf) -> PathBuf {
    // As many links as Linux follows, so that a loop of links ends.
    for _ in 0..40 {
        let Ok(target) = fs::read_link(&path) else {
            break;
        };
        // Relative to the directory of the link; an absolute one replaces it.
        path.pop();
        path.push(target);
    }
    path
}

/// Write the archive of `options.source_dir` to the new file `temp_path`.
/// `output_path` is where it is going, which the archive must not include.
fn write_archive(
    options: &BackupOptions,
    output_path: &Path,
    temp_path: &Path,
    before_file: &mut dyn FnMut(&str),
) -> io::Result<BackupManifest> {
    let source = &options.source_dir;

    // The archive holds plaintext private segments and, with `include_tls`, the
    // TLS private key: owner-only.
    let file = crate::private_fs::options()
        .write(true)
        .create_new(true)
        .open(temp_path)?;
    crate::private_fs::restrict(temp_path)?;
    let mut zip = ZipWriter::new(BufWriter::with_capacity(1024 * 1024, file));
    let zip_opts: SimpleFileOptions = SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .unix_permissions(0o600)
        // Without ZIP64 sizes an entry over 4 GiB cannot be written.
        .large_file(true);

    // Each file is read once, and the manifest describes the bytes written.
    let mut files: Vec<BackupFileEntry> = Vec::new();
    // The registry is read before the folder is listed: a chain made in between
    // is archived without being listed, never listed without its file.
    let mut registry = Vec::new();
    if source.join(REGISTRY_FILENAME).exists() {
        before_file(REGISTRY_FILENAME);
        registry = fs::read(source.join(REGISTRY_FILENAME))?;
        zip.start_file(REGISTRY_FILENAME, zip_opts)?;
        let (sha256, uncompressed_bytes) = copy_hashed(&mut registry.as_slice(), &mut zip)?;
        files.push(BackupFileEntry {
            relative_path: REGISTRY_FILENAME.into(),
            sha256,
            uncompressed_bytes,
            required: true,
        });
    }
    for entry in backup_sources(source, output_path, options.include_tls)? {
        before_file(&entry.relative_path);
        let is_chain = is_chain_data_file(&entry.relative_path);
        let mut src_file = match File::open(source.join(&entry.relative_path)) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                if is_chain {
                    return Err(changed_during_backup(&entry.relative_path));
                }
                continue;
            }
            Err(error) => return Err(error),
        };
        zip.start_file(&entry.relative_path, zip_opts)?;
        let len = archivable_len(&mut src_file, &entry.relative_path)?;
        let (sha256, uncompressed_bytes) = copy_hashed(&mut src_file.take(len), &mut zip)?;
        files.push(BackupFileEntry {
            relative_path: entry.relative_path,
            sha256,
            uncompressed_bytes,
            required: entry.required,
        });
    }
    reject_deleted_chains(source, &registry, &files)?;

    let manifest = BackupManifest {
        format_version: BACKUP_FORMAT_VERSION,
        mentisdb_version: env!("CARGO_PKG_VERSION").to_string(),
        created_at: chrono::Utc::now(),
        host_platform: format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
        total_uncompressed_bytes: files.iter().map(|file| file.uncompressed_bytes).sum(),
        chain_count: files
            .iter()
            .filter(|file| is_chain_data_file(&file.relative_path))
            .count(),
        files,
    };
    zip.start_file(MANIFEST_FILENAME, zip_opts)?;
    let manifest_json = serde_json::to_string_pretty(&manifest)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    zip.write_all(manifest_json.as_bytes())?;

    let writer = zip.finish()?;
    // On disk before it takes the place of an older archive.
    writer
        .into_inner()
        .map_err(io::IntoInnerError::into_error)?
        .sync_all()?;

    Ok(manifest)
}

/// What a restore did with one chain of the archive.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum RestoreOutcome {
    /// The chain was copied in, or extended with the archive's later thoughts.
    Restored,
    /// The directory already had the chain, as new as the archive's copy or newer.
    AlreadyThere,
    /// A different chain has the name, so this one was added under another one.
    AddedAs(String),
    /// The chain could not be restored, for example because the archive's copy
    /// cannot be read.
    NotRestored(String),
}

impl std::fmt::Display for RestoreOutcome {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Restored => f.write_str("restored"),
            Self::AlreadyThere => f.write_str("already there"),
            Self::AddedAs(chain_key) => write!(f, "added as {chain_key}"),
            Self::NotRestored(reason) => write!(f, "not restored: {reason}"),
        }
    }
}

/// One chain of a [`RestoreReport`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChainRestore {
    /// The chain's name in the archive.
    pub chain_key: String,
    /// What the restore did with it.
    pub outcome: RestoreOutcome,
}

/// What a restore did with every chain of the archive.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RestoreReport {
    /// One entry per chain.
    pub chains: Vec<ChainRestore>,
}

impl RestoreReport {
    /// Fails if a chain was not restored.
    ///
    /// # Errors
    ///
    /// `InvalidData`, naming every chain that was not restored and why.
    pub fn into_result(self) -> io::Result<()> {
        let failed: Vec<String> = self
            .chains
            .iter()
            .filter_map(|chain| match &chain.outcome {
                RestoreOutcome::NotRestored(reason) => {
                    Some(format!("'{}' ({reason})", chain.chain_key))
                }
                _ => None,
            })
            .collect();
        if failed.is_empty() {
            return Ok(());
        }
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "restore incomplete, every other chain is in place. Not restored: {}",
                failed.join(", ")
            ),
        ))
    }
}

/// Restore a backup archive into a target `MENTISDB_DIR`.
///
/// This function extracts all files from an `.mentis` archive into the target
/// directory. By default, existing files are preserved (idempotent restore).
///
/// # Verification
///
/// Before writing any files, the archive's manifest is read and every file's
/// SHA-256 digest is verified against the stored value. If any file is
/// missing or corrupted, restore aborts with an error and the target directory
/// is not modified.
///
/// A chain that matches its digest but cannot be opened does not stop the
/// others: they are all restored, and the error then names each one that was
/// not. [`restore_backup_with_report`] also says what became of the others.
///
/// # File collisions
///
/// By default (`options.overwrite == false`), if a file already exists in the
/// target directory it is skipped. Set `options.overwrite = true` to overwrite
/// all files with their backed-up versions. In a directory that holds chains,
/// the files of a chain that is replaced are kept in `restore-replaced/`. A
/// chain that cannot be read from the archive is never written.
///
/// # Example
///
/// ```
/// use mentisdb::backup::{restore_backup, RestoreOptions};
/// use std::path::PathBuf;
///
/// let result = restore_backup(
///     PathBuf::from("/backups/mentisdb-2026-04-14.mentis"),
///     PathBuf::from("/home/bob/.cloudllm/mentisdb"),
///     RestoreOptions { overwrite: false },
/// );
///
/// match result {
///     Ok(()) => println!("Restore complete"),
///     Err(e) => eprintln!("Restore failed: {}", e),
/// }
/// ```
pub fn restore_backup(
    archive_path: PathBuf,
    target_dir: PathBuf,
    options: RestoreOptions,
) -> io::Result<()> {
    restore_backup_with_report(archive_path, target_dir, options)?.into_result()
}

/// [`restore_backup`], returning what became of each chain.
///
/// A chain that could not be restored is an entry of the report, not an error:
/// call [`RestoreReport::into_result`] to treat it as one.
///
/// # Errors
///
/// When the archive is rejected or the target cannot be written as a whole.
pub fn restore_backup_with_report(
    archive_path: PathBuf,
    target_dir: PathBuf,
    options: RestoreOptions,
) -> io::Result<RestoreReport> {
    let file = File::open(&archive_path)?;
    let mut archive = ZipArchive::new(BufReader::new(file))?;

    // ── Read and verify manifest ────────────────────────────────────────────────
    if archive.len() > MAX_RESTORE_FILE_COUNT.saturating_add(1) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("archive holds more than {MAX_RESTORE_FILE_COUNT} entries"),
        ));
    }
    let manifest_file = archive.by_name(MANIFEST_FILENAME)?;
    if manifest_file.size() > MAX_RESTORE_MANIFEST_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("manifest larger than {MAX_RESTORE_MANIFEST_BYTES} bytes"),
        ));
    }
    // Never trust the declared size alone: bound the actual read as well.
    let mut manifest_bytes = Vec::new();
    manifest_file
        .take(MAX_RESTORE_MANIFEST_BYTES + 1)
        .read_to_end(&mut manifest_bytes)?;
    if manifest_bytes.len() as u64 > MAX_RESTORE_MANIFEST_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("manifest larger than {MAX_RESTORE_MANIFEST_BYTES} bytes"),
        ));
    }
    let manifest: BackupManifest = serde_json::from_slice(&manifest_bytes).map_err(|e| {
        io::Error::new(io::ErrorKind::InvalidData, format!("invalid manifest: {e}"))
    })?;

    if manifest.format_version != BACKUP_FORMAT_VERSION {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "backup format version mismatch: archive is v{} but this binary supports v{}",
                manifest.format_version, BACKUP_FORMAT_VERSION
            ),
        ));
    }

    if manifest.files.len() > MAX_RESTORE_FILE_COUNT {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "backup declares {} files, over the {MAX_RESTORE_FILE_COUNT} file limit",
                manifest.files.len()
            ),
        ));
    }
    for entry in &manifest.files {
        validate_restore_relative_path(&entry.relative_path)?;
    }
    validate_manifest_size_limits(&manifest)?;
    verify_declared_sizes_match_archive(&manifest, &mut archive)?;

    // Verify all checksums before writing anything
    manifest.verify_archive(&mut archive).map_err(|e| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("archive corrupted: {e}"),
        )
    })?;

    let staging = create_restore_staging_dir(&target_dir)?;
    let restore_result = (|| {
        ensure_free_space(&staging, manifest.total_uncompressed_bytes)?;
        extract_archive_to_staging(&mut archive, &manifest, &staging)?;
        let split = split_shared_side_files(&staging, &manifest)?;
        crate::private_fs::create_dir_all(&target_dir)?;

        if target_is_effectively_empty(&target_dir)? {
            restore_full_instance(&staging, &target_dir, &manifest, &split, options.overwrite)
        } else {
            restore_into_existing_instance(&staging, &target_dir, &manifest, options.overwrite)
        }
    })();
    let _ = fs::remove_dir_all(&staging);
    restore_result
}

/// Rejects manifests whose declared sizes exceed the restore caps.
///
/// # Errors
///
/// Returns `InvalidData` when any entry exceeds [`MAX_RESTORE_ENTRY_BYTES`] or
/// the (overflow-checked) total exceeds [`MAX_RESTORE_TOTAL_BYTES`].
pub fn validate_manifest_size_limits(manifest: &BackupManifest) -> io::Result<()> {
    let too_big = |what: String| io::Error::new(io::ErrorKind::InvalidData, what);
    if manifest.files.len() > MAX_RESTORE_FILE_COUNT {
        return Err(too_big(format!(
            "backup declares {} files, over the {MAX_RESTORE_FILE_COUNT} file limit",
            manifest.files.len()
        )));
    }
    let mut total: u64 = 0;
    for entry in &manifest.files {
        if entry.uncompressed_bytes > MAX_RESTORE_ENTRY_BYTES {
            return Err(too_big(format!(
                "backup entry {} declares {} bytes, over the {} byte limit",
                entry.relative_path, entry.uncompressed_bytes, MAX_RESTORE_ENTRY_BYTES
            )));
        }
        total = total
            .checked_add(entry.uncompressed_bytes)
            .ok_or_else(|| too_big("backup total size overflows".to_string()))?;
    }
    if total > MAX_RESTORE_TOTAL_BYTES
        || manifest.total_uncompressed_bytes > MAX_RESTORE_TOTAL_BYTES
    {
        return Err(too_big(format!(
            "backup declares more than {MAX_RESTORE_TOTAL_BYTES} uncompressed bytes"
        )));
    }
    Ok(())
}

/// Cross-checks every manifest-declared size against the uncompressed size the
/// zip central directory reports for that entry.
///
/// The manifest is attacker-controlled data inside the archive; the central
/// directory is parsed independently by the zip reader. A mismatch means one of
/// them is lying about how much data will be extracted.
///
/// # Errors
///
/// Returns `InvalidData` when an entry is missing or its sizes disagree.
pub fn verify_declared_sizes_match_archive<R: Read + io::Seek>(
    manifest: &BackupManifest,
    archive: &mut ZipArchive<R>,
) -> io::Result<()> {
    let mut central_total: u64 = 0;
    for entry in &manifest.files {
        let file = archive.by_name(&entry.relative_path).map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("archive is missing {}", entry.relative_path),
            )
        })?;
        if file.size() != entry.uncompressed_bytes {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "manifest declares {} bytes for {} but the archive directory reports {}",
                    entry.uncompressed_bytes,
                    entry.relative_path,
                    file.size()
                ),
            ));
        }
        central_total = central_total.saturating_add(file.size());
    }
    if central_total > MAX_RESTORE_TOTAL_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("archive holds more than {MAX_RESTORE_TOTAL_BYTES} uncompressed bytes"),
        ));
    }
    Ok(())
}

/// Fails with `StorageFull` when the filesystem holding `dir` has fewer than
/// `needed` bytes available to unprivileged users.
///
/// Implemented with `statvfs` on unix; on other platforms (or when the query
/// fails) the check is skipped rather than blocking a restore.
pub fn ensure_free_space(dir: &Path, needed: u64) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        if let Ok(c_path) = std::ffi::CString::new(dir.as_os_str().as_bytes()) {
            let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
            // SAFETY: `c_path` is a valid NUL-terminated string and `stat` is a
            // properly sized, writable `statvfs` struct.
            let rc = unsafe { libc::statvfs(c_path.as_ptr(), &mut stat) };
            if rc == 0 {
                let available = (stat.f_bavail as u64).saturating_mul(stat.f_frsize as u64);
                if available < needed {
                    return Err(io::Error::new(
                        io::ErrorKind::StorageFull,
                        format!(
                            "not enough free disk space to restore: need {needed} bytes, {available} available"
                        ),
                    ));
                }
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (dir, needed);
    }
    Ok(())
}

/// Creates the restore staging directory next to the target (same
/// filesystem, so staged data never lands in a possibly tiny `/tmp`), falling
/// back to the system temp dir when the parent is not writable.
fn create_restore_staging_dir(target_dir: &Path) -> io::Result<PathBuf> {
    let name = format!(".mentisdb-restore-{}", uuid::Uuid::new_v4());
    if let Some(parent) = target_dir
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        let candidate = parent.join(&name);
        if crate::private_fs::create_dir_all(&candidate).is_ok() {
            return Ok(candidate);
        }
    }
    let path = std::env::temp_dir().join(name);
    crate::private_fs::create_dir_all(&path)?;
    Ok(path)
}

fn extract_archive_to_staging<R: Read + io::Seek>(
    archive: &mut ZipArchive<R>,
    manifest: &BackupManifest,
    staging_dir: &Path,
) -> io::Result<()> {
    for entry in &manifest.files {
        let dest = staging_dir.join(&entry.relative_path);
        if let Some(parent) = dest.parent() {
            crate::private_fs::create_dir_all(parent)?;
        }
        let src = archive.by_name(&entry.relative_path)?;
        let mut dest_file = crate::private_fs::create(&dest)?;
        let mut limited = src.take(entry.uncompressed_bytes.saturating_add(1));
        let written = io::copy(&mut limited, &mut dest_file)?;
        if written > entry.uncompressed_bytes {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "backup entry {} exceeds its declared size",
                    entry.relative_path
                ),
            ));
        }
    }
    Ok(())
}

/// Give every chain of an earlier version its own copy of the side files it
/// shares with another, before anything of that one is left out or kept.
/// Returns the names of the files written to the staging folder.
fn split_shared_side_files(
    staging_dir: &Path,
    manifest: &BackupManifest,
) -> io::Result<Vec<String>> {
    let mut written = Vec::new();
    for entry in &manifest.files {
        if is_chain_data_file(&entry.relative_path) {
            let chain_file = staging_dir.join(&entry.relative_path);
            written.extend(chain_names::split_side_files(&chain_file)?);
        }
    }
    Ok(written)
}

fn restore_full_instance(
    staging_dir: &Path,
    target_dir: &Path,
    manifest: &BackupManifest,
    split: &[String],
    overwrite: bool,
) -> io::Result<RestoreReport> {
    // A chain that cannot be read is left out, with everything that belongs to it.
    let mut chains = Vec::new();
    let mut left_out = Vec::new();
    for entry in &manifest.files {
        let Some((chain_key, file_name)) = chain_of(staging_dir, &entry.relative_path) else {
            continue;
        };
        if let Err(error) = open_staged_chain(&staging_dir.join(&entry.relative_path)) {
            left_out.push(format!("{}.", stem_of_file(file_name)));
            chains.push(ChainRestore {
                chain_key,
                outcome: RestoreOutcome::NotRestored(unreadable(&error)),
            });
        }
    }

    let files = manifest.files.iter().map(|entry| &entry.relative_path);
    for relative_path in files.chain(split) {
        let belongs_to_left_out = top_level_name(relative_path)
            .is_some_and(|name| left_out.iter().any(|stem| name.starts_with(stem)));
        if belongs_to_left_out {
            continue;
        }
        let should_overwrite = overwrite || relative_path == "mentisdb-registry.json";
        copy_staged_file(staging_dir, target_dir, relative_path, should_overwrite)?;
    }
    forget_chains(target_dir, &chains)?;
    chains.extend(normalize_restored_chain_registrations(
        target_dir,
        load_staged_registry(staging_dir)?.as_ref(),
    )?);
    Ok(RestoreReport { chains })
}

/// The key and file name of the chain whose data file `relative_path` is.
fn chain_of<'a>(staging_dir: &Path, relative_path: &'a str) -> Option<(String, &'a str)> {
    if !is_chain_data_file(relative_path) {
        return None;
    }
    let file_name = top_level_name(relative_path)?;
    let chain_key = chain_names::stored_key(&staging_dir.join(file_name))?;
    Some((chain_key, file_name))
}

fn stem_of_file(file_name: &str) -> &str {
    file_name.strip_suffix(".tcbin").unwrap_or(file_name)
}

/// Drop the registry entries of chains that were left out of a restore.
fn forget_chains(target_dir: &Path, chains: &[ChainRestore]) -> io::Result<()> {
    if chains.is_empty() {
        return Ok(());
    }
    let mut registry = load_registered_chains(target_dir)?;
    let before = registry.chains.len();
    for chain in chains {
        registry.chains.remove(&chain.chain_key);
    }
    if registry.chains.len() == before {
        return Ok(());
    }
    save_registered_chains(target_dir, &registry)
}

fn unreadable(error: &io::Error) -> String {
    format!("the archive's copy cannot be read: {error}")
}

fn restore_into_existing_instance(
    staging_dir: &Path,
    target_dir: &Path,
    manifest: &BackupManifest,
    overwrite: bool,
) -> io::Result<RestoreReport> {
    let backup_registry = load_staged_registry(staging_dir)?;
    copy_non_chain_files_into_existing_instance(staging_dir, target_dir, manifest)?;

    let mut report = RestoreReport::default();
    for entry in manifest
        .files
        .iter()
        .filter(|entry| is_chain_data_file(&entry.relative_path))
    {
        let Some((chain_key, file_name)) = chain_of(staging_dir, &entry.relative_path) else {
            copy_staged_file(staging_dir, target_dir, &entry.relative_path, overwrite)?;
            continue;
        };
        let outcome = import_chain_from_staging(
            staging_dir,
            target_dir,
            &chain_key,
            file_name,
            backup_registry.as_ref(),
            overwrite,
        )
        .unwrap_or_else(|error| RestoreOutcome::NotRestored(error.to_string()));
        report.chains.push(ChainRestore { chain_key, outcome });
    }

    Ok(report)
}

fn target_is_effectively_empty(target_dir: &Path) -> io::Result<bool> {
    if !target_dir.exists() {
        return Ok(true);
    }

    let mut meaningful_entries = Vec::new();
    for entry in fs::read_dir(target_dir)? {
        let entry = entry?;
        let file_name = entry.file_name();
        let file_name = file_name.to_string_lossy();
        if file_name.starts_with('.') {
            continue;
        }
        meaningful_entries.push(entry.path());
    }

    if meaningful_entries.is_empty() {
        return Ok(true);
    }
    if meaningful_entries.len() == 1
        && meaningful_entries[0]
            .file_name()
            .and_then(|value| value.to_str())
            == Some("mentisdb-registry.json")
    {
        return load_registered_chains(target_dir)
            .map(|registry| registry.chains.is_empty())
            .or(Ok(false));
    }

    Ok(false)
}

fn load_staged_registry(staging_dir: &Path) -> io::Result<Option<MentisDbRegistry>> {
    let path = staging_dir.join("mentisdb-registry.json");
    if !path.exists() {
        return Ok(None);
    }
    let file = File::open(path)?;
    let registry = serde_json::from_reader(file).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Failed to deserialize staged MentisDB registry: {error}"),
        )
    })?;
    Ok(Some(registry))
}

fn copy_staged_file(
    staging_dir: &Path,
    target_dir: &Path,
    relative_path: &str,
    overwrite: bool,
) -> io::Result<bool> {
    copy_staged_file_as(
        staging_dir,
        target_dir,
        relative_path,
        relative_path,
        overwrite,
    )
}

fn copy_non_chain_files_into_existing_instance(
    staging_dir: &Path,
    target_dir: &Path,
    manifest: &BackupManifest,
) -> io::Result<()> {
    for entry in &manifest.files {
        if entry.relative_path == "mentisdb-registry.json"
            || is_chain_data_file(&entry.relative_path)
            || is_chain_sidecar_file(&entry.relative_path)
        {
            continue;
        }
        copy_staged_file(staging_dir, target_dir, &entry.relative_path, false)?;
    }
    Ok(())
}

/// The name of a file at the top of a data directory, where the live chains are.
/// Below it are copies, such as those a migration keeps and later purges.
fn top_level_name(relative_path: &str) -> Option<&str> {
    let mut parts = Path::new(relative_path)
        .components()
        .filter(|part| *part != Component::CurDir);
    match (parts.next(), parts.next()) {
        (Some(Component::Normal(name)), None) => name.to_str(),
        _ => None,
    }
}

fn is_chain_data_file(relative_path: &str) -> bool {
    top_level_name(relative_path).is_some_and(|file_name| file_name.ends_with(".tcbin"))
}

fn is_chain_sidecar_file(relative_path: &str) -> bool {
    top_level_name(relative_path).is_some_and(|file_name| {
        file_name.ends_with(".agents.json")
            || file_name.ends_with(".entity-types.json")
            || file_name.ends_with(".name.json")
            || file_name.contains(".vectors.")
            || file_name.ends_with(".auto_edges.bin")
    })
}

fn import_chain_from_staging(
    staging_dir: &Path,
    target_dir: &Path,
    chain_key: &str,
    file_name: &str,
    backup_registry: Option<&MentisDbRegistry>,
    overwrite: bool,
) -> io::Result<RestoreOutcome> {
    let staged_chain_path = staging_dir.join(file_name);
    let dest_path = target_dir.join(file_name);
    // A chain that cannot be read is neither copied in nor put over another.
    let backup_chain = match open_staged_chain(&staged_chain_path) {
        Ok(chain) => chain,
        Err(error) => return Ok(RestoreOutcome::NotRestored(unreadable(&error))),
    };

    if !dest_path.exists() {
        copy_chain_bundle(staging_dir, target_dir, file_name, file_name, false)?;
        normalize_imported_chain(target_dir, file_name, chain_key, backup_registry)?;
        return Ok(RestoreOutcome::Restored);
    }

    let add_renamed = || -> io::Result<RestoreOutcome> {
        let renamed_key = next_import_chain_key(target_dir, chain_key)?;
        let renamed_file = chain_storage_filename(&renamed_key, StorageAdapterKind::Binary);
        copy_chain_bundle(staging_dir, target_dir, file_name, &renamed_file, false)?;
        chain_names::record_key(&target_dir.join(&renamed_file), &renamed_key)?;
        normalize_imported_chain(target_dir, &renamed_file, chain_key, backup_registry)?;
        Ok(RestoreOutcome::AddedAs(renamed_key))
    };

    let local_chain = open_chain_file(&dest_path).ok();
    let Some(local_chain) = local_chain else {
        if !overwrite {
            return add_renamed();
        }
        keep_replaced_chain(target_dir, file_name)?;
        copy_chain_bundle(staging_dir, target_dir, file_name, file_name, true)?;
        normalize_imported_chain(target_dir, file_name, chain_key, backup_registry)?;
        return Ok(RestoreOutcome::Restored);
    };

    match classify_chain_relationship(local_chain.thoughts(), backup_chain.thoughts()) {
        ChainRelationship::Identical | ChainRelationship::LocalExtendsBackup => {
            Ok(RestoreOutcome::AlreadyThere)
        }
        // The suffix is spliced in as raw records, bypassing the write policy
        // `append_thought` enforces. On a governed chain a backup may extend it
        // only if every record of the suffix is one the policy of its moment
        // would have accepted (valid policy continuations, valid signatures by
        // allowed keys, checked with the backup's own registry). Otherwise the
        // backup is kept as a separate, renamed chain, unchanged.
        ChainRelationship::BackupExtendsLocal { suffix_start }
            if local_chain.segments().has_private() =>
        {
            let acceptable = backup_chain
                .verify_governed_suffix(suffix_start, backup_chain.agent_registry())
                .is_ok();
            if !acceptable {
                return add_renamed();
            }
            append_verified_suffix(&dest_path, &backup_chain.thoughts()[suffix_start..])?;
            Ok(RestoreOutcome::Restored)
        }
        ChainRelationship::BackupExtendsLocal { suffix_start } => {
            append_verified_suffix(&dest_path, &backup_chain.thoughts()[suffix_start..])?;
            Ok(RestoreOutcome::Restored)
        }
        ChainRelationship::Divergent => add_renamed(),
    }
}

/// Copy the files of a chain that overwrite is about to replace into
/// `restore-replaced/<time>/`, where they stay until removed by hand.
fn keep_replaced_chain(target_dir: &Path, file_name: &str) -> io::Result<()> {
    let stem = stem_of_file(file_name);
    let folder = target_dir
        .join("restore-replaced")
        .join(chrono::Utc::now().format("%Y%m%dT%H%M%S%.6fZ").to_string());
    reject_symlinks_in_destination(target_dir, &folder)?;
    crate::private_fs::create_dir_all(&folder)?;
    let sidecars = ["agents", "entity-types", "name"].map(|kind| format!("{stem}.{kind}.json"));
    for name in std::iter::once(file_name).chain(sidecars.iter().map(String::as_str)) {
        let path = target_dir.join(name);
        if path.is_file() {
            fs::copy(path, folder.join(name))?;
        }
    }
    Ok(())
}

fn open_chain_file(path: &Path) -> io::Result<MentisDb> {
    MentisDb::open_with_storage(Box::new(BinaryStorageAdapter::new(path.to_path_buf())))
}

/// Read a chain of the archive from a copy: opening an older chain upgrades it
/// where it lies, and the restore must copy what the archive holds, so that the
/// original is preserved beside the restored chain.
fn open_staged_chain(path: &Path) -> io::Result<MentisDb> {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name().and_then(|n| n.to_str())) else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "chain path has no file name",
        ));
    };
    let stem = stem_of_file(name);
    let copy_dir = dir.join(format!(".read-{}", uuid::Uuid::new_v4()));
    crate::private_fs::create_dir_all(&copy_dir)?;
    let sidecars = ["agents", "entity-types", "name"].map(|kind| format!("{stem}.{kind}.json"));
    for file in std::iter::once(name.to_string()).chain(sidecars) {
        if dir.join(&file).is_file() {
            fs::copy(dir.join(&file), copy_dir.join(&file))?;
        }
    }
    let chain = open_chain_file(&copy_dir.join(name));
    let _ = fs::remove_dir_all(&copy_dir);
    chain
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChainRelationship {
    Identical,
    BackupExtendsLocal { suffix_start: usize },
    LocalExtendsBackup,
    Divergent,
}

fn classify_chain_relationship(local: &[Thought], backup: &[Thought]) -> ChainRelationship {
    let common = local
        .iter()
        .zip(backup.iter())
        .take_while(|(left, right)| left.hash == right.hash)
        .count();

    if common == local.len() && common == backup.len() {
        return ChainRelationship::Identical;
    }
    if common == local.len()
        && backup.get(common).is_some_and(|thought| {
            thought.prev_hash == local.last().map(|t| t.hash.as_str()).unwrap_or("")
        })
    {
        return ChainRelationship::BackupExtendsLocal {
            suffix_start: common,
        };
    }
    if common == backup.len() {
        return ChainRelationship::LocalExtendsBackup;
    }
    ChainRelationship::Divergent
}

fn append_verified_suffix(chain_file: &Path, suffix: &[Thought]) -> io::Result<()> {
    if suffix.is_empty() {
        return Ok(());
    }
    let adapter = BinaryStorageAdapter::new(chain_file.to_path_buf());
    for thought in suffix {
        adapter.append_thought(thought)?;
    }
    adapter.flush()?;
    open_chain_file(chain_file)?.persist_import_metadata()
}

fn copy_chain_bundle(
    staging_dir: &Path,
    target_dir: &Path,
    source_file: &str,
    destination_file: &str,
    overwrite: bool,
) -> io::Result<()> {
    let source_stem = stem_of_file(source_file);
    let destination_stem = stem_of_file(destination_file);
    let renamed = source_stem != destination_stem;

    copy_staged_file_as(
        staging_dir,
        target_dir,
        source_file,
        destination_file,
        overwrite,
    )?;
    // The chain file was replaced: its signed verification checkpoint described
    // the old file and would read as tampering. The chain is verified afresh.
    let _ = fs::remove_file(target_dir.join(format!("{destination_stem}.verified.json")));

    for entry in fs::read_dir(staging_dir)? {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        let file_name = entry.file_name();
        let file_name = file_name.to_string_lossy();
        let Some(suffix) = file_name.strip_prefix(source_stem) else {
            continue;
        };
        if suffix == ".tcbin" {
            continue;
        }
        if !(suffix == ".agents.json"
            || suffix == ".entity-types.json"
            || (suffix == ".name.json" && !renamed)
            || suffix.starts_with(".vectors.")
            || suffix == ".auto_edges.bin")
        {
            continue;
        }
        let destination_relative_path = format!("{destination_stem}{suffix}");
        copy_staged_file_as(
            staging_dir,
            target_dir,
            &file_name,
            &destination_relative_path,
            overwrite,
        )?;
    }
    Ok(())
}

fn copy_staged_file_as(
    staging_dir: &Path,
    target_dir: &Path,
    source_relative_path: &str,
    destination_relative_path: &str,
    overwrite: bool,
) -> io::Result<bool> {
    let src = staging_dir.join(source_relative_path);
    let dest = target_dir.join(destination_relative_path);
    reject_symlinks_in_destination(target_dir, &dest)?;
    if dest.exists() && !overwrite {
        return Ok(false);
    }
    if let Some(parent) = dest.parent() {
        crate::private_fs::create_dir_all(parent)?;
        reject_symlinks_in_destination(target_dir, &dest)?;
    }
    // Copy beside the destination, then rename into place so a crash or I/O
    // error never leaves a truncated file at the final path.
    let tmp = dest.with_file_name(format!(
        ".{}.restore-tmp",
        dest.file_name().and_then(|n| n.to_str()).unwrap_or("file")
    ));
    if let Err(error) = fs::copy(&src, &tmp).and_then(|_| fs::rename(&tmp, &dest)) {
        let _ = fs::remove_file(&tmp);
        return Err(error);
    }
    Ok(true)
}

/// Fails if `dest` or any existing ancestor between `target_dir` and `dest` is
/// a symlink, so a planted link in the target cannot redirect restored data
/// outside the restore root.
fn reject_symlinks_in_destination(target_dir: &Path, dest: &Path) -> io::Result<()> {
    let mut current = dest;
    loop {
        if current == target_dir {
            return Ok(());
        }
        if let Ok(meta) = fs::symlink_metadata(current) {
            if meta.file_type().is_symlink() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("refusing to restore through symlink: {}", current.display()),
                ));
            }
        }
        match current.parent() {
            Some(parent) if parent.starts_with(target_dir) => current = parent,
            _ => return Ok(()),
        }
    }
}

fn normalize_restored_chain_registrations(
    target_dir: &Path,
    backup_registry: Option<&MentisDbRegistry>,
) -> io::Result<Vec<ChainRestore>> {
    let mut chain_files = Vec::new();
    for entry in fs::read_dir(target_dir)? {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        let file_name = entry.file_name();
        let Some(file_name) = file_name.to_str() else {
            continue;
        };
        if !file_name.ends_with(".tcbin") {
            continue;
        }
        if let Some(chain_key) = chain_names::stored_key(&entry.path()) {
            chain_files.push((chain_key, file_name.to_string()));
        }
    }
    chain_files.sort();
    Ok(chain_files
        .into_iter()
        .map(|(chain_key, file_name)| {
            let outcome =
                match normalize_imported_chain(target_dir, &file_name, &chain_key, backup_registry)
                {
                    Ok(()) => RestoreOutcome::Restored,
                    Err(error) => RestoreOutcome::NotRestored(error.to_string()),
                };
            ChainRestore { chain_key, outcome }
        })
        .collect())
}

fn normalize_imported_chain(
    target_dir: &Path,
    file_name: &str,
    source_chain_key: &str,
    backup_registry: Option<&MentisDbRegistry>,
) -> io::Result<()> {
    let path = target_dir.join(file_name);
    open_chain_file(&path)?.persist_import_metadata()?;
    let imported_chain_key =
        chain_names::stored_key(&path).unwrap_or_else(|| source_chain_key.to_string());
    apply_backup_registration_hint(
        target_dir,
        &imported_chain_key,
        source_chain_key,
        backup_registry,
    )
}

fn apply_backup_registration_hint(
    target_dir: &Path,
    imported_chain_key: &str,
    source_chain_key: &str,
    backup_registry: Option<&MentisDbRegistry>,
) -> io::Result<()> {
    let Some(hint) = backup_registry.and_then(|registry| registry.chains.get(source_chain_key))
    else {
        return Ok(());
    };
    let mut local_registry = load_registered_chains(target_dir)?;
    if let Some(entry) = local_registry.chains.get_mut(imported_chain_key) {
        entry.created_at = hint.created_at;
        entry.updated_at = hint.updated_at;
    }
    save_registered_chains(target_dir, &local_registry)
}

fn next_import_chain_key(target_dir: &Path, base_key: &str) -> io::Result<String> {
    let registry = load_registered_chains(target_dir).unwrap_or_default();
    let mut occupied = registry.chains.keys().cloned().collect::<Vec<_>>();
    for entry in fs::read_dir(target_dir)? {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        let file_name = entry.file_name();
        if file_name
            .to_str()
            .is_some_and(|name| name.ends_with(".tcbin"))
        {
            occupied.extend(chain_names::stored_key(&entry.path()));
        }
    }

    let mut candidate = format!("{base_key}-imported");
    let mut counter = 2usize;
    while occupied.iter().any(|key| key == &candidate)
        || target_dir
            .join(chain_storage_filename(
                &candidate,
                StorageAdapterKind::Binary,
            ))
            .exists()
    {
        candidate = format!("{base_key}-imported-{counter}");
        counter += 1;
    }
    Ok(candidate)
}

/// List the files inside a backup archive without extracting them.
///
/// This is useful for previewing what a backup contains before restoring it.
///
/// # Example
///
/// ```ignore
/// use mentisdb::backup::list_backup_contents;
/// use std::path::PathBuf;
///
/// let files = list_backup_contents(PathBuf::from("/backups/mentisdb-2026-04-14.mentis")).unwrap();
///
/// for f in files {
///     println!("{} ({} bytes)", f.relative_path, f.uncompressed_bytes);
/// }
/// ```
pub fn list_backup_contents(archive_path: PathBuf) -> io::Result<Vec<BackupFileEntry>> {
    let file = File::open(&archive_path)?;
    let mut archive = ZipArchive::new(BufReader::new(file))?;
    let manifest_file = archive.by_name(MANIFEST_FILENAME)?;
    let manifest: BackupManifest = serde_json::from_reader(manifest_file)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    Ok(manifest.files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::TempDir;

    fn create_minimal_source(tmp: &TempDir) -> PathBuf {
        let source = tmp.path().to_path_buf();
        let registry = source.join("mentisdb-registry.json");
        fs::write(&registry, r#"{"version":3,"chains":{}}"#).unwrap();
        source
    }

    #[test]
    fn test_backup_and_restore_roundtrip() {
        let tmp = TempDir::new().unwrap();
        let source = create_minimal_source(&tmp);
        let backup_path = tmp.path().join("test.mentis");

        let manifest = create_backup(&BackupOptions {
            source_dir: source.clone(),
            output_path: Some(backup_path.clone()),
            flush_before_backup: false,
            include_tls: false,
        })
        .unwrap();

        assert_eq!(manifest.format_version, BACKUP_FORMAT_VERSION);
        assert_eq!(manifest.chain_count, 0);
        assert!(manifest
            .files
            .iter()
            .any(|f| f.relative_path == "mentisdb-registry.json"));

        // Restore to a different directory
        let restore_target = tmp.path().join("restore");
        fs::create_dir(&restore_target).unwrap();
        restore_backup(
            backup_path.clone(),
            restore_target.clone(),
            RestoreOptions { overwrite: false },
        )
        .unwrap();

        // Registry should be present in restore target
        assert!(restore_target.join("mentisdb-registry.json").exists());
    }

    #[test]
    fn test_list_backup_contents() {
        let tmp = TempDir::new().unwrap();
        let source = create_minimal_source(&tmp);
        let backup_path = tmp.path().join("test.mentis");

        create_backup(&BackupOptions {
            source_dir: source,
            output_path: Some(backup_path.clone()),
            flush_before_backup: false,
            include_tls: false,
        })
        .unwrap();

        let files = list_backup_contents(backup_path).unwrap();
        assert!(!files.is_empty());
    }

    #[test]
    fn test_checksum_verification_detects_corruption() {
        let tmp = TempDir::new().unwrap();
        let source = create_minimal_source(&tmp);
        let backup_path = tmp.path().join("test.mentis");

        let manifest = create_backup(&BackupOptions {
            source_dir: source,
            output_path: Some(backup_path.clone()),
            flush_before_backup: false,
            include_tls: false,
        })
        .unwrap();

        // Read the ORIGINAL correct hash from the manifest
        let original_entry = manifest
            .files
            .iter()
            .find(|f| f.relative_path == "mentisdb-registry.json")
            .unwrap();

        // Corrupt the zip by reading data, modifying it, and writing it back
        // with a manifest that still has the ORIGINAL (correct) hash.
        use std::io::Read;

        let file = File::open(&backup_path).unwrap();
        let mut archive = ZipArchive::new(BufReader::new(file)).unwrap();

        // Read the registry entry data
        let original_data = {
            let mut registry_entry = archive.by_name("mentisdb-registry.json").unwrap();
            let mut data = Vec::new();
            registry_entry.read_to_end(&mut data).unwrap();
            data
        };
        drop(archive);

        // Create corrupted data (flip one byte)
        let mut corrupted_data = original_data.clone();
        if !corrupted_data.is_empty() {
            corrupted_data[0] = corrupted_data[0].wrapping_add(1);
        }

        // Rewrite the zip with CORRUPTED data but ORIGINAL hash in manifest
        let file = File::create(&backup_path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);

        // Write manifest with the ORIGINAL (correct) hash
        zip.start_file(MANIFEST_FILENAME, options).unwrap();
        let manifest_json = serde_json::to_string(&BackupManifest {
            format_version: BACKUP_FORMAT_VERSION,
            mentisdb_version: env!("CARGO_PKG_VERSION").to_string(),
            created_at: chrono::Utc::now(),
            host_platform: format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
            files: vec![BackupFileEntry {
                relative_path: "mentisdb-registry.json".into(),
                sha256: original_entry.sha256.clone(),
                uncompressed_bytes: corrupted_data.len() as u64,
                required: true,
            }],
            total_uncompressed_bytes: corrupted_data.len() as u64,
            chain_count: 0,
        })
        .unwrap();
        zip.write_all(manifest_json.as_bytes()).unwrap();

        // Write the CORRUPTED data (hash won't match)
        zip.start_file("mentisdb-registry.json", options).unwrap();
        zip.write_all(&corrupted_data).unwrap();
        let writer = zip.finish().unwrap();
        drop(writer);

        // Verify should fail because data is corrupted
        let file = File::open(&backup_path).unwrap();
        let mut archive = ZipArchive::new(BufReader::new(file)).unwrap();
        let manifest_file = archive.by_name(MANIFEST_FILENAME).unwrap();
        let manifest: BackupManifest = serde_json::from_reader(manifest_file).unwrap();

        let result = manifest.verify_archive(&mut archive);
        assert!(
            result.is_err(),
            "verification should fail on corrupted file data"
        );
    }

    #[test]
    fn test_generate_backup_filename() {
        let name = generate_backup_filename();
        assert!(name.starts_with(BACKUP_FILENAME_PREFIX));
        let expected_suffix = format!(".{}", BACKUP_EXTENSION);
        assert!(name.ends_with(&expected_suffix));
        // Should be timestamp-like: mentisdb-YYYY-MM-DD-HH-MM-SS.mentis
        assert!(name.len() >= 30);
    }

    #[test]
    fn test_restore_rejects_path_traversal_entries() {
        let tmp = TempDir::new().unwrap();
        let backup_path = tmp.path().join("unsafe.mentis");

        let payload = b"malicious";
        let sha256 = Sha256::digest(payload)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();

        let file = File::create(&backup_path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);

        zip.start_file(MANIFEST_FILENAME, options).unwrap();
        let manifest_json = serde_json::to_string(&BackupManifest {
            format_version: BACKUP_FORMAT_VERSION,
            mentisdb_version: env!("CARGO_PKG_VERSION").to_string(),
            created_at: chrono::Utc::now(),
            host_platform: format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
            files: vec![BackupFileEntry {
                relative_path: "../escape.txt".into(),
                sha256,
                uncompressed_bytes: payload.len() as u64,
                required: true,
            }],
            total_uncompressed_bytes: payload.len() as u64,
            chain_count: 0,
        })
        .unwrap();
        zip.write_all(manifest_json.as_bytes()).unwrap();

        zip.start_file("../escape.txt", options).unwrap();
        zip.write_all(payload).unwrap();
        zip.finish().unwrap();

        let target_dir = tmp.path().join("restore-target");
        fs::create_dir(&target_dir).unwrap();

        let error = restore_backup(
            backup_path,
            target_dir.clone(),
            RestoreOptions { overwrite: false },
        )
        .unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert!(!tmp.path().join("escape.txt").exists());
        assert!(fs::read_dir(&target_dir).unwrap().next().is_none());
    }
}
