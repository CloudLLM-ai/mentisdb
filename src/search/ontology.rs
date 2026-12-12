//! Opt-in, source-backed assertions. An entity's type and stable key form
//! its identity within a chain. Similar text never establishes identity.
//! This is a read projection over ordinary thoughts, with no storage migration.
//! Claims represent what a writer asserted, not independently verified truth.

use crate::{audience::Audience, MentisDb, ThoughtInput, ThoughtQuery, ThoughtType};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

const TAG: &str = "ontology:v1";

/// A chain-local entity. Both identifiers are case sensitive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entity {
    /// Class such as service, repository or person.
    pub kind: String,
    /// Stable key within the class, independent of display name.
    pub key: String,
}

/// An explicit, directed assertion. No implicit inverse or transitivity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Claim {
    /// Source entity.
    pub subject: Entity,
    /// Relationship identifier, for example depends_on.
    pub predicate: String,
    /// Target entity.
    pub object: Entity,
    /// An explicit denial differs from missing evidence.
    pub denied: bool,
}

/// A visible assertion with its evidence identifier on the queried chain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Evidence {
    /// Parsed claim, including polarity.
    pub claim: Claim,
    /// Original thought ID for attribution and corrections.
    pub thought_id: Uuid,
}

impl Claim {
    fn valid(&self) -> bool {
        [
            &self.subject.kind,
            &self.subject.key,
            &self.predicate,
            &self.object.kind,
            &self.object.key,
        ]
        .iter()
        .all(|s| {
            !s.is_empty() && s.len() <= 256 && s.trim() == **s && !s.chars().any(char::is_control)
        })
    }

    /// Encode one claim for the normal append and signing path.
    /// Returns None for empty, padded, control-containing or oversized identifiers.
    pub fn to_input(&self) -> Option<ThoughtInput> {
        if !self.valid() {
            return None;
        }
        Some(
            ThoughtInput::new(ThoughtType::Finding, serde_json::to_string(self).ok()?)
                .with_tags([TAG]),
        )
    }
}

impl MentisDb {
    /// Return currently visible claims for an exact subject and optional
    /// predicate, oldest first. Both polarities survive until corrected or
    /// invalidated. Malformed tagged data is ignored. Callers must pass the
    /// audience derived from their access policy, including on subsequent hops.
    pub fn claims_for(
        &self,
        audience: Audience,
        subject: &Entity,
        predicate: Option<&str>,
    ) -> Vec<Evidence> {
        let query = ThoughtQuery::new()
            .with_audience(audience)
            .with_tags_any([TAG]);
        self.query(&query)
            .into_iter()
            .filter_map(|row| {
                let claim: Claim = serde_json::from_str(&row.content).ok()?;
                (claim.valid()
                    && &claim.subject == subject
                    && predicate.is_none_or(|p| claim.predicate == p))
                .then_some(Evidence {
                    claim,
                    thought_id: row.id,
                })
            })
            .collect()
    }
}
