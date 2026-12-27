//! The rows of the Chains, Agents and Skills tables.
//!
//! The view has no PIN, so it shows what a dashboard without one shows: the
//! public thought count of a private chain, none of its agents or its size, and
//! no skill that is private to a chain.

use super::{AgentInfo, ChainInfo, SkillInfo};
use crate::audience::Audience;
use crate::{
    load_registered_chains, skill_chain_scope, MentisDb, MentisDbRegistration, SkillRegistry,
};
use std::collections::HashMap;
use std::path::Path;

/// The rows of the three tables.
#[derive(Clone, Default)]
pub struct Tables {
    /// One row per registered chain, ordered by key.
    pub chains: Vec<ChainInfo>,
    /// The agents of every public chain, ordered by chain key then agent id.
    pub agents: Vec<AgentInfo>,
    /// The global skills.
    pub skills: Vec<SkillInfo>,
}

/// Reads the tables from the data directory, opening each registered chain.
///
/// A chain that cannot be opened keeps the counts the registry holds, and a
/// directory or registry that cannot be read gives empty tables.
///
/// # Examples
///
/// ```
/// let dir = std::env::temp_dir().join("mentisdb-doc-empty");
/// assert!(mentisdb::tui::load_tables(&dir).chains.is_empty());
/// ```
pub fn load_tables(chain_dir: &Path) -> Tables {
    let mut tables = Tables::default();
    let registry = load_registered_chains(chain_dir).unwrap_or_default();
    for (chain_key, registration) in &registry.chains {
        let adapter = registration.storage_adapter;
        match MentisDb::open_with_storage(adapter.for_chain_key(chain_dir, chain_key)) {
            Ok(chain) => {
                let (row, agents) = chain_rows(&chain, chain_key, registration);
                tables.chains.push(row);
                tables.agents.extend(agents);
            }
            Err(error) => {
                log::warn!("chain '{chain_key}' could not be read: {error}");
                tables.chains.push(registry_row(chain_key, registration));
            }
        }
    }
    if let Ok(skills) = SkillRegistry::open(chain_dir) {
        tables.skills = skill_rows(&skills);
    }
    tables
}

/// The rows of an open chain: its own, and one per agent unless it is private.
fn chain_rows(
    chain: &MentisDb,
    chain_key: &str,
    registration: &MentisDbRegistration,
) -> (ChainInfo, Vec<AgentInfo>) {
    let private = chain.segments().has_private();
    let records = &chain.agent_registry().agents;
    let row = ChainInfo {
        key: chain_key.to_string(),
        version: registration.version,
        adapter: registration.storage_adapter.to_string(),
        thoughts: chain.visible_thought_count(Audience::Public),
        agents: if private { 0 } else { records.len() },
        total_storage: if private {
            String::new()
        } else {
            storage_size(&registration.storage_location)
        },
        storage_path: registration.storage_location.clone(),
        private,
    };
    if private {
        return (row, Vec::new());
    }
    let mut written: HashMap<&str, usize> = HashMap::new();
    for thought in chain.thoughts() {
        *written.entry(thought.agent_id.as_str()).or_default() += 1;
    }
    let agents = records
        .values()
        .map(|agent| AgentInfo {
            chain_key: chain_key.to_string(),
            name: agent.display_name.clone(),
            id: agent.agent_id.clone(),
            status: agent.status.to_string(),
            memories: written.get(agent.agent_id.as_str()).copied().unwrap_or(0),
            description: agent
                .description
                .as_deref()
                .filter(|text| !text.trim().is_empty())
                .unwrap_or("—")
                .to_string(),
        })
        .collect();
    (row, agents)
}

/// The row of a chain from the registry alone.
fn registry_row(chain_key: &str, registration: &MentisDbRegistration) -> ChainInfo {
    let private = registration.has_private;
    ChainInfo {
        key: chain_key.to_string(),
        version: registration.version,
        adapter: registration.storage_adapter.to_string(),
        thoughts: if private {
            registration.public_thought_count as usize
        } else {
            registration.thought_count as usize
        },
        agents: if private { 0 } else { registration.agent_count },
        total_storage: if private {
            String::new()
        } else {
            storage_size(&registration.storage_location)
        },
        storage_path: registration.storage_location.clone(),
        private,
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

/// The size on disk of a chain file and its sidecar files, ready to show.
fn storage_size(storage_location: &str) -> String {
    format_bytes(storage_bytes(Path::new(storage_location)))
}

fn storage_bytes(chain_file: &Path) -> u64 {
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

fn format_bytes(bytes: u64) -> String {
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
