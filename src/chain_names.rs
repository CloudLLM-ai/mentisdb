//! A chain's key, and the name its files carry.
//!
//! A file name keeps letters, digits, `-` and `_` of a key, turns every other
//! character into `_` and adds a fingerprint of the whole key. A key that this
//! changes cannot be read back from the file name, so it is written beside the
//! chain in `{stem}.name.json`, and its side files carry the same stem.
//!
//! Earlier versions kept the side files of such a chain under the stem of the
//! changed name, shared with the chain of that very name. They are copied to
//! the chain's own stem when it is first opened by its key, and before a delete
//! removes the shared ones.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{
    chain_key_from_storage_filename, chain_storage_filename, private_fs, BinaryStorageAdapter,
    StorageAdapter, StorageAdapterKind,
};

/// The side files that cannot be rebuilt from a chain.
const KEPT_SIDE_FILES: [&str; 3] = ["agents.json", "entity-types.json", "vectors.managed.json"];

#[derive(Serialize, Deserialize)]
struct NameFile {
    chain_key: String,
}

/// What `chain_key` becomes in the names of its files.
pub(crate) fn filed_as(chain_key: &str) -> String {
    chain_key
        .chars()
        .map(|character| {
            if character.is_alphanumeric() || character == '-' || character == '_' {
                character
            } else {
                '_'
            }
        })
        .collect()
}

/// The part of the file name that all files of the chain share.
pub(crate) fn stem_of(chain_key: &str) -> String {
    let file = chain_storage_filename(chain_key, StorageAdapterKind::Binary);
    let end = file.rfind('.').unwrap_or(file.len());
    file[..end].to_string()
}

fn name_file(chain_file: &Path) -> PathBuf {
    chain_file.with_extension("name.json")
}

/// The key of the chain in `chain_file`: the one written beside it, if its
/// fingerprint is the file's, else what the file name says.
pub(crate) fn stored_key(chain_file: &Path) -> Option<String> {
    let file_name = chain_file.file_name()?.to_str()?;
    let from_name = chain_key_from_storage_filename(file_name)?;
    let written = fs::read(name_file(chain_file))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<NameFile>(&bytes).ok())
        .map(|name| name.chain_key)
        .filter(|key| chain_file.file_stem() == Some(stem_of(key).as_ref()));
    Some(written.unwrap_or(from_name))
}

/// Write `chain_key` beside `chain_file`, if the file name does not give it.
pub(crate) fn record_key(chain_file: &Path, chain_key: &str) -> io::Result<()> {
    if filed_as(chain_key) == chain_key {
        return Ok(());
    }
    let name = NameFile {
        chain_key: chain_key.to_string(),
    };
    let temporary = chain_file.with_extension("name.json.tmp");
    private_fs::write(&temporary, &serde_json::to_vec(&name)?)?;
    fs::rename(temporary, name_file(chain_file))
}

/// The stem of the side files of the chain in `chain_file`: its key's, unless
/// an earlier version's chain without a name file has them under its own.
pub(crate) fn side_stem(chain_file: &Path, chain_key: &str) -> String {
    let own = chain_file.file_stem().and_then(|stem| stem.to_str());
    match own {
        Some(own)
            if !name_file(chain_file).exists()
                && chain_file.with_extension("agents.json").is_file() =>
        {
            own.to_string()
        }
        _ => stem_of(chain_key),
    }
}

/// Give a chain of an earlier version, which may share its side files with the
/// chain of the name its file carries, a copy of its own. Returns the names of
/// the files written.
pub(crate) fn split_side_files(chain_file: &Path) -> io::Result<Vec<String>> {
    let (Some(chain_dir), Some(filed), Some(stem)) = (
        chain_file.parent(),
        chain_file
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(chain_key_from_storage_filename),
        chain_file.file_stem().and_then(|stem| stem.to_str()),
    ) else {
        return Ok(Vec::new());
    };
    let shared = stem_of(&filed);
    if shared == stem || name_file(chain_file).exists() {
        return Ok(Vec::new());
    }
    copy_side_files(chain_dir, &shared, stem)
}

/// Give the chain in `to_stem` the side files of `from_stem` that it lacks.
fn copy_side_files(chain_dir: &Path, from_stem: &str, to_stem: &str) -> io::Result<Vec<String>> {
    let mut copied = Vec::new();
    for kind in KEPT_SIDE_FILES {
        let (from, to) = (
            chain_dir.join(format!("{from_stem}.{kind}")),
            chain_dir.join(format!("{to_stem}.{kind}")),
        );
        if from.is_file() && !to.exists() {
            fs::copy(from, to)?;
            copied.push(format!("{to_stem}.{kind}"));
        }
    }
    Ok(copied)
}

/// Copy the signed checkpoint of `from_stem` if it was made of `chain_file`.
fn copy_checkpoint(chain_file: &Path, from_stem: &str) -> io::Result<()> {
    let from = chain_file.with_file_name(format!("{from_stem}.verified.json"));
    let to = chain_file.with_extension("verified.json");
    if !from.is_file() || to.exists() {
        return Ok(());
    }
    let head = fs::read(&from)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .and_then(|checkpoint| Some(checkpoint.get("head_hash")?.as_str()?.to_string()));
    let thoughts = BinaryStorageAdapter::new(chain_file.to_path_buf()).load_thoughts()?;
    if head.is_some_and(|head| thoughts.iter().any(|thought| thought.hash == head)) {
        fs::copy(from, to)?;
    }
    Ok(())
}

/// Ready the files of the chain about to be opened as `chain_key`.
///
/// # Errors
///
/// `InvalidInput` when `chain_key` is only the changed name of another chain
/// that an earlier version listed under it: opening it would show an empty
/// chain and take that one off the list.
pub(crate) fn adopt(chain_dir: &Path, chain_key: &str) -> io::Result<()> {
    let file = chain_dir.join(chain_storage_filename(
        chain_key,
        StorageAdapterKind::Binary,
    ));
    let shared = filed_as(chain_key);
    if shared == chain_key {
        return refuse_listed_name(chain_dir, chain_key);
    }
    if name_file(&file).exists() {
        return Ok(());
    }
    if file.exists() {
        let (own, shared) = (stem_of(chain_key), stem_of(&shared));
        copy_side_files(chain_dir, &shared, &own)?;
        copy_checkpoint(&file, &shared)?;
    }
    // Written last: it says that the chain has its own side files.
    record_key(&file, chain_key)
}

/// Fail if `chain_key` has no chain file of its own and the registry lists
/// another chain's file under it, as an earlier version did.
pub(crate) fn refuse_listed_name(chain_dir: &Path, chain_key: &str) -> io::Result<()> {
    let own = chain_storage_filename(chain_key, StorageAdapterKind::Binary);
    if filed_as(chain_key) != chain_key || chain_dir.join(&own).exists() {
        return Ok(());
    }
    let registry = crate::load_registered_chains(chain_dir)?;
    let twin = registry
        .chains
        .get(chain_key)
        .and_then(|entry| Path::new(&entry.storage_location).file_name()?.to_str())
        .filter(|name| *name != own)
        .filter(|name| chain_key_from_storage_filename(name).as_deref() == Some(chain_key))
        .filter(|name| chain_dir.join(name).exists());
    match twin {
        Some(twin) => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "'{chain_key}' is the listed name of a chain whose key has other characters \
                 than letters, digits, '-' and '_' (file {twin}): open it by that key"
            ),
        )),
        None => Ok(()),
    }
}

/// Before the side files of `chain_key` are removed along with `removed`, give
/// them to every chain that still shares them: those an earlier version made
/// under another key with the same file name, not yet opened since.
pub(crate) fn keep_for_twins(chain_dir: &Path, chain_key: &str, removed: &Path) -> io::Result<()> {
    if filed_as(chain_key) != chain_key {
        return Ok(());
    }
    let shared = stem_of(chain_key);
    for entry in fs::read_dir(chain_dir)? {
        let path = entry?.path();
        let twin = path
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| name.ends_with(".tcbin"))
            .and_then(chain_key_from_storage_filename)
            .is_some_and(|filed| filed == chain_key);
        let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        if twin && stem != shared && path != removed && !name_file(&path).exists() {
            copy_side_files(chain_dir, &shared, stem)?;
        }
    }
    Ok(())
}
