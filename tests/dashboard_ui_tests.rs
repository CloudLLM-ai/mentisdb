//! The dashboard's look: the embedded style sheet and fonts over the real
//! router, and the rules the pages keep (nothing from another host, one theme
//! for both pages, switches that work before the first paint). How it looks
//! needs a browser and is checked by hand.

#![cfg(feature = "server")]

pub use mentisdb::access;
pub use mentisdb::audience;
pub use mentisdb::auth;
pub use mentisdb::operator;
pub use mentisdb::search;
pub use mentisdb::{
    chain_storage_filename, deregister_chain, load_registered_chains, AgentStatus,
    BinaryStorageAdapter, ManagedVectorProviderKind, MentisDb, PublicKeyAlgorithm,
    RankedSearchGraph, RankedSearchHit, RankedSearchQuery, SkillFormat, SkillRegistry, SkillUpload,
    StorageAdapterKind, Thought, ThoughtInput, ThoughtQuery, ThoughtRelation, ThoughtRelationKind,
    ThoughtRole, ThoughtType,
};

#[path = "../src/dashboard.rs"]
mod dashboard_impl;

mod dashboard_cov_common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use dashboard_cov_common::{protected_with, Fixture};
use dashboard_impl::ui::UI_ASSETS;
use tower::util::ServiceExt;

const ASSETS: &str = "/dashboard/assets/ui";
const INDEX: &str = include_str!("../src/dashboard_static/index.html");
const LOGIN: &str = include_str!("../src/dashboard_static/login.html");
const THEME: &str = include_str!("../src/dashboard_static/ui/theme.css");
const VIEWER: &str = include_str!("../src/dashboard_static/graph3d/graph3d.css");

async fn get(fx: &Fixture, path: &str, headers: &[(&str, &str)]) -> axum::response::Response {
    let mut request = Request::get(path);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let request = request.body(Body::empty()).unwrap();
    fx.app.clone().oneshot(request).await.unwrap()
}

fn header_of<'a>(response: &'a axum::response::Response, name: &str) -> &'a str {
    response
        .headers()
        .get(name)
        .map_or("", |value| value.to_str().unwrap())
}

/// The `url(...)` targets of a style sheet, without quotes.
fn urls(css: &str) -> Vec<&str> {
    css.split("url(")
        .skip(1)
        .map(|rest| match rest.chars().next().unwrap() {
            quote @ ('"' | '\'') => rest[1..].split(quote).next().unwrap(),
            _ => rest.split(')').next().unwrap(),
        })
        .collect()
}

#[tokio::test]
async fn theme_files_reach_the_sign_in_page_without_a_pin() {
    let fx = protected_with(|_| {});
    for embedded in &UI_ASSETS {
        let response = get(&fx, &format!("{ASSETS}/{}", embedded.path), &[]).await;
        assert_eq!(response.status(), StatusCode::OK, "{}", embedded.path);
        let expected = match embedded.path.rsplit('.').next().unwrap() {
            "css" => "text/css; charset=utf-8",
            "woff2" => "font/woff2",
            _ => "text/plain; charset=utf-8",
        };
        assert_eq!(header_of(&response, "content-type"), expected);
        assert_eq!(header_of(&response, "x-content-type-options"), "nosniff");
        assert!(header_of(&response, "content-security-policy").starts_with("default-src 'self';"));
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(body, embedded.body);
    }
}

/// Being outside the PIN opens nothing else: other paths, other hosts and the
/// 3D view's files answer as before.
#[tokio::test]
async fn theme_route_serves_only_its_own_files() {
    let fx = protected_with(|_| {});
    let css = format!("{ASSETS}/theme.css");
    let first = get(&fx, &css, &[]).await;
    let tag = header_of(&first, "etag").to_string();
    assert!(!tag.is_empty());
    let again = get(&fx, &css, &[("if-none-match", &tag)]).await;
    assert_eq!(again.status(), StatusCode::NOT_MODIFIED);
    for path in [
        "nope.css",
        "../index.html",
        "%2e%2e/index.html",
        "fonts/README.md",
    ] {
        let status = get(&fx, &format!("{ASSETS}/{path}"), &[]).await.status();
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
    }
    let foreign = get(&fx, &css, &[("host", "evil.example")]).await;
    assert!(foreign.status().is_client_error());
    let viewer = get(&fx, "/dashboard/assets/graph3d/view.js", &[]).await;
    assert_eq!(viewer.status(), StatusCode::SEE_OTHER);
}

#[test]
fn styles_load_only_embedded_files_and_every_font_has_its_licence() {
    for url in urls(THEME) {
        if url.starts_with("data:image/") {
            continue;
        }
        let path = url.trim_start_matches("./");
        assert!(UI_ASSETS.iter().any(|a| a.path == path), "{url}");
    }
    assert!(urls(VIEWER).is_empty());
    assert!(!THEME.contains("@import"));
    for font in UI_ASSETS.iter().filter(|a| a.path.ends_with(".woff2")) {
        assert!(font.body.starts_with(b"wOF2"), "{}", font.path);
        assert!(THEME.contains(font.path), "{} is never used", font.path);
        let family = font.path["fonts/".len()..].split('-').next().unwrap();
        let licence = format!("fonts/OFL-{}.txt", family.to_lowercase());
        let text = UI_ASSETS
            .iter()
            .find(|a| a.path == licence)
            .expect(&licence);
        let text = std::str::from_utf8(text.body).unwrap();
        assert!(text.contains("SIL OPEN FONT LICENSE"), "{licence}");
    }
}

/// A variable that nothing defines silently drops the whole declaration.
#[test]
fn every_css_variable_in_use_is_defined() {
    // `--c` is a color the viewer's script sets on single elements.
    let defined = |name: &str| name == "--c" || THEME.contains(&format!("{name}:"));
    for (file, text) in [
        ("index", INDEX),
        ("login", LOGIN),
        ("theme", THEME),
        ("viewer", VIEWER),
    ] {
        for rest in text.split("var(").skip(1) {
            let name = rest.split([')', ',']).next().unwrap().trim();
            let local = text.contains(&format!("{name}:"));
            assert!(local || defined(name), "{file} uses {name}");
        }
    }
}

#[test]
fn both_pages_share_the_theme_and_the_display_switches() {
    for (name, html) in [("index", INDEX), ("login", LOGIN)] {
        let link = html.find("/dashboard/assets/ui/theme.css").expect(name);
        let early = html.find("dataset.crt").expect(name);
        let body = html.find("<body").expect(name);
        assert!(link < body && early < body, "{name} would flash unstyled");
        assert!(!html.contains("<style"), "{name} has its own styles");
        for key in ["mentis-crt", "mentis-motion", "prefers-reduced-motion"] {
            assert!(html.contains(key), "{name} lacks {key}");
        }
        for switch in ["data-display=\"crt\"", "data-display=\"motion\""] {
            assert!(html.contains(switch), "{name} lacks {switch}");
        }
    }
    assert!(LOGIN.contains(r#"name="pin""#) && LOGIN.contains(r#"action="/dashboard/login""#));
}

/// The sign-in page must stay usable in a short window (a phone on its side,
/// a page at 200% zoom): it scrolls, and the display switches leave the fixed
/// corner and follow the form instead of covering it.
#[test]
fn the_sign_in_page_scrolls_and_makes_room_for_the_display_switches() {
    let screen = THEME
        .lines()
        .find(|line| line.starts_with(".title-screen {"))
        .expect("title screen rule");
    assert!(screen.contains("overflow-y: auto"), "{screen}");
    assert!(!screen.contains("overflow: hidden"), "{screen}");
    assert!(
        THEME.contains(".title-screen .retro-dock { position: fixed;"),
        "the dock sits in the corner by default"
    );
    let start = THEME
        .find("@media (max-height: 560px) {")
        .expect("short-window media query");
    let body = &THEME[start..];
    let body = &body[..body.find("\n}\n").expect("end of the media query")];
    assert!(
        body.contains(".title-screen .retro-dock { position: static;"),
        "{body}"
    );
    assert!(body.contains(".title-screen {"), "{body}");
}

/// Arrow keys walk the agent cards as they walk menu links and table rows.
#[test]
fn the_arrow_keys_also_walk_the_agent_cards() {
    assert!(INDEX.contains("at.matches('.party-member')"));
    assert!(INDEX.contains("ArrowLeft: -1, ArrowRight: 1"));
    assert!(INDEX.contains("'.party-member'"));
}

/// The first page load asks for the chain list once: the chain list screen
/// asks itself and shows the totals, so the load-time request is skipped then.
#[test]
fn the_chain_list_is_requested_once_on_load() {
    assert!(INDEX.contains("_chainsRequested = true;"));
    assert!(INDEX.contains("if (!_chainsRequested) api('/dashboard/api/chains').then(showTotals)"));
    let route_call = INDEX
        .find("    route();\n    // The chain list loads")
        .expect("route first");
    let totals = INDEX.find("if (!_chainsRequested)").unwrap();
    assert!(route_call < totals);
}

/// An empty dashboard still shows its totals (zero chains, zero thoughts): the
/// chain list updates them before it returns for the empty case.
#[test]
fn the_chain_list_updates_the_totals_before_the_empty_case() {
    let list = INDEX
        .find("_chainListCache = Array.isArray(chains) ? chains : [];")
        .expect("cache set from the answer");
    let totals = INDEX[list..].find("showTotals(_chainListCache);").unwrap();
    let empty = INDEX[list..]
        .find("No chains found. Bootstrap one above!")
        .unwrap();
    assert!(totals < empty, "totals come after the empty-list return");
}

/// One arrow, drawn once, marks the chosen menu item in full and what is under
/// the pointer or the focus fainter. The 3D view points with the same arrow.
#[test]
fn one_arrow_marks_the_chosen_item_and_fainter_what_would_be() {
    assert_eq!(THEME.matches("--arrow:").count(), 1);
    assert_eq!(THEME.matches("clip-path: var(--arrow)").count(), 1);
    assert!(THEME.contains(
        ".nav-links a:not(.active)::before, tr.clickable > td:first-child::before { opacity: 0.45; }"
    ));
    let graph = include_str!("../src/dashboard_static/graph3d/graph3d.css");
    assert!(graph.contains("clip-path: var(--arrow)"));
    assert!(!THEME.contains("--hand") && !graph.contains("--hand"));
}

/// Branch and Merge into stand in the chain's Manage menu, which opens as a
/// `details` element and so takes the keyboard. Escape closes it.
#[test]
fn branch_and_merge_into_are_in_the_manage_menu_of_a_chain() {
    let row = &INDEX[INDEX.find("<details class=\"menu\"").expect("a menu")..];
    let menu = &row[..row.find("</details>").unwrap()];
    assert!(menu.contains("<summary"));
    assert!(menu.contains("Branch") && menu.contains("Merge into"));
    assert!(INDEX.contains("closeMenus"));
}

/// On a narrow window a table row is a card, so every cell that shows a value
/// there names its column.
#[test]
fn every_table_of_records_becomes_cards_on_a_narrow_window() {
    assert!(THEME.contains(".stack thead { display: none; }"));
    for label in [
        "Thoughts", "Agents", "Chain", "Type", "Role", "Agent", "Date", "Status", "Scope",
    ] {
        assert!(
            INDEX.contains(&format!("data-label=\"{label}\"")),
            "no cell is labelled {label}"
        );
    }
}

/// The explorer, an agent's page and an agent's thoughts draw one table.
#[test]
fn thoughts_are_drawn_by_one_table() {
    assert_eq!(INDEX.matches("function thoughtTable(").count(), 1);
    assert!(INDEX.matches("thoughtTable(").count() >= 4);
}

/// Buttons and fields share one height, which grows on a phone.
#[test]
fn buttons_and_fields_share_one_height() {
    assert!(THEME.contains("--tap: 40px;") && THEME.contains("--tap: 44px;"));
    assert!(!INDEX.contains("min-height:30px"));
}

/// The menu marks Agents while an agent's thoughts are open, and Chains while
/// a chain's 3D view is.
#[test]
fn the_menu_marks_the_section_of_every_page() {
    assert!(INDEX.contains("{ graph: 'chains', 'agent-thoughts': 'agents' }[section] || section"));
}
