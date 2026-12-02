//! Skills private to one chain: scoped ids, who can see them, and that the
//! on-disk registry keeps working.

use mentisdb::{
    chain_scoped_skill_id, skill_chain_scope, SkillFormat, SkillQuery, SkillRegistry, SkillUpload,
    SkillView,
};

fn skill(name: &str) -> String {
    format!("---\nname: {name}\ndescription: about {name}\n---\n\n# {name}\n\nBody of {name}.\n")
}

fn upload(registry: &mut SkillRegistry, name: &str, scope: Option<&str>) -> String {
    let content = skill(name);
    let mut request = SkillUpload::new("norman", SkillFormat::Markdown, &content);
    if let Some(chain) = scope {
        request = request.with_chain_scope(chain);
    }
    registry.upload_skill(request).unwrap().skill_id
}

fn ids(skills: &[mentisdb::SkillSummary]) -> Vec<&str> {
    let mut ids: Vec<&str> = skills.iter().map(|s| s.skill_id.as_str()).collect();
    ids.sort_unstable();
    ids
}

#[test]
fn test_a_scoped_id_is_the_chain_then_the_normalised_name() {
    assert_eq!(
        chain_scoped_skill_id("paulina", "File Naming!").unwrap(),
        "paulina/file-naming"
    );
    assert_eq!(skill_chain_scope("paulina/file-naming"), Some("paulina"));
    assert_eq!(skill_chain_scope("file-naming"), None);
}

#[test]
fn test_a_chain_scope_must_be_a_plain_chain_key() {
    for bad in ["", "  ", "a/b", "two words"] {
        assert!(chain_scoped_skill_id(bad, "x").is_err(), "{bad:?}");
    }
}

#[test]
fn test_a_scoped_upload_is_stored_under_the_chain_and_reports_its_scope() {
    let dir = tempfile::tempdir().unwrap();
    let mut registry = SkillRegistry::open(dir.path()).unwrap();
    let id = upload(&mut registry, "File Naming", Some("paulina"));
    assert_eq!(id, "paulina/file-naming");
    let summary = registry.skill_summary(&id).unwrap();
    assert_eq!(summary.chain_scope.as_deref(), Some("paulina"));
    let global = upload(&mut registry, "File Naming", None);
    assert_eq!(global, "file-naming");
    assert_eq!(registry.skill_summary(&global).unwrap().chain_scope, None);
}

#[test]
fn test_the_same_name_can_be_global_and_private_to_several_chains() {
    let dir = tempfile::tempdir().unwrap();
    let mut registry = SkillRegistry::open(dir.path()).unwrap();
    upload(&mut registry, "Style", None);
    upload(&mut registry, "Style", Some("paulina"));
    upload(&mut registry, "Style", Some("frostwire"));
    assert_eq!(registry.list_skills().len(), 3);
}

#[test]
fn test_a_chain_sees_the_global_skills_and_its_own_only() {
    let dir = tempfile::tempdir().unwrap();
    let mut registry = SkillRegistry::open(dir.path()).unwrap();
    upload(&mut registry, "Shared", None);
    upload(&mut registry, "Family Rules", Some("paulina"));
    upload(&mut registry, "Release Steps", Some("frostwire"));

    let paulina = registry.list_skills_in(SkillView::Chain("paulina"));
    assert_eq!(ids(&paulina), ["paulina/family-rules", "shared"]);
    let frostwire = registry.list_skills_in(SkillView::Chain("frostwire"));
    assert_eq!(ids(&frostwire), ["frostwire/release-steps", "shared"]);
    let nobody = registry.list_skills_in(SkillView::Chain("mentisdb"));
    assert_eq!(ids(&nobody), ["shared"]);
    assert_eq!(registry.list_skills_in(SkillView::All).len(), 3);
}

#[test]
fn test_search_never_returns_another_chains_skill_and_the_limit_counts_visible_ones() {
    let dir = tempfile::tempdir().unwrap();
    let mut registry = SkillRegistry::open(dir.path()).unwrap();
    // Newest first: the other chain's skills would fill a limit of 2.
    upload(&mut registry, "Shared Rules", None);
    upload(&mut registry, "Rules A", Some("frostwire"));
    upload(&mut registry, "Rules B", Some("frostwire"));
    let query = SkillQuery {
        text: Some("rules".to_string()),
        limit: Some(2),
        ..SkillQuery::default()
    };
    let found = registry.search_skills_in(&query, SkillView::Chain("paulina"));
    assert_eq!(ids(&found), ["shared-rules"]);
    let all = registry.search_skills_in(&query, SkillView::All);
    assert_eq!(all.len(), 2, "the operator's limit still applies");
}

#[test]
fn test_scoped_skills_survive_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let mut registry = SkillRegistry::open(dir.path()).unwrap();
    upload(&mut registry, "Family Rules", Some("paulina"));
    upload(&mut registry, "Shared", None);

    let reopened = SkillRegistry::open(dir.path()).unwrap();
    let paulina = reopened.list_skills_in(SkillView::Chain("paulina"));
    assert_eq!(ids(&paulina), ["paulina/family-rules", "shared"]);
    assert_eq!(
        reopened
            .skill_summary("paulina/family-rules")
            .unwrap()
            .chain_scope
            .as_deref(),
        Some("paulina")
    );
}

#[test]
fn test_view_membership_rules() {
    let chain = SkillView::Chain("paulina");
    assert!(chain.allows("anything"));
    assert!(chain.allows("paulina/anything"));
    assert!(!chain.allows("paulina-x/anything"));
    assert!(!chain.allows("other/anything"));
    assert!(SkillView::All.allows("other/anything"));
}
