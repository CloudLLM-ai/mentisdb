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
mod node;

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

/// The sign-in page shows the running version under the PIN box. The server
/// writes it into the page, so no script asks for it and nothing else is shown.
#[tokio::test]
async fn the_sign_in_page_shows_the_running_version_under_the_pin_box() {
    let fx = protected_with(|_| {});
    let response = get(&fx, "/dashboard/login", &[]).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let page = std::str::from_utf8(&body).unwrap();
    let version = format!(r#"<p class="version">v{}</p>"#, env!("CARGO_PKG_VERSION"));
    let shown = page.find(&version).expect("the version is on the page");
    let window = page.find(r#"<div class="window">"#).expect("the PIN box");
    let stack_end = page.find("</main>").expect("end of the title stack");
    assert!(window < shown && shown < stack_end, "under the PIN box");
    assert!(!page.contains("{{"), "no placeholder left on the page");
    assert!(!page.contains("api/version"), "no script asks for it");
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
/// `details` element and so takes the keyboard.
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

/// Text that people or other programs chose wraps: in a badge, in the heading
/// of a chain on the Agents page and in the context bundles of a search.
#[test]
fn long_text_wraps_in_badges_headings_and_bundles() {
    let badge = THEME
        .lines()
        .find(|line| line.starts_with(".badge, .status-pill {"))
        .unwrap();
    assert!(badge.contains("max-width: 100%") && badge.contains("overflow-wrap: break-word"));
    assert!(!badge.contains("nowrap"));
    assert!(THEME.contains(".section-label a { overflow-wrap: anywhere; }"));
    assert!(THEME.contains(".bundle-stack { display: grid; overflow-wrap: anywhere; "));
}

/// The theme styles text fields by their `type`, so a field without one is
/// left with the browser's own look and height.
#[test]
fn every_input_names_its_type() {
    for (at, _) in INDEX.match_indices("<input ") {
        let tag = &INDEX[at..at + INDEX[at..].find('\n').unwrap()];
        // The one without an id is the text of a replacement, not a tag.
        assert!(
            tag.contains("type=\"") || !tag.contains("id=\""),
            "no type: {tag}"
        );
    }
}

/// A page of plain objects for the code of the chain dialogs: elements that
/// know their classes, listeners and focus, and requests a test answers itself.
const DIALOG_PAGE: &str = r##"
const elements = {}, onDocument = [], requests = [], timers = [];
let listDrawn = 0, listShown = true;
function element(id) {
  const classes = new Set(id.endsWith('-modal') ? ['hidden'] : []);
  const on = {};
  return {
    id, value: '', textContent: '', innerHTML: '', disabled: false,
    classList: { add: c => classes.add(c), remove: c => classes.delete(c) },
    get open() { return !classes.has('hidden'); },
    addEventListener(type, fn) { (on[type] ||= []).push(fn); },
    fire(type) { (on[type] || []).forEach(fn => fn.call(this, { type, target: this })); },
    click() { if (!this.disabled) this.fire('click'); },
    focus() { document.activeElement = this; },
    closest: () => null,
    querySelector: () => $({ 'cl-delete-modal': 'cl-del-confirm', 'cl-merge-modal': 'cl-mrg-target', 'cl-branch-modal': 'cl-br-name' }[id]),
    appendChild() {},
  };
}
const $ = id => elements[id] ||= element(id);
const window = {};
const document = {
  activeElement: null,
  getElementById: id => (id === 'cl-body' && !listShown ? null : $(id)),
  createElement: () => element('option'),
  addEventListener(type, fn) { onDocument.push(fn); },
  querySelector: () => {
    const shown = { 'cl-delete-modal': 'cl-del-x', 'cl-merge-modal': 'cl-mrg-x', 'cl-branch-modal': 'cl-br-x' };
    const id = Object.keys(shown).find(id => $(id).open);
    return id ? $(shown[id]) : null;
  },
};
const setTimeout = fn => { timers.push(fn); };
const api = (url, options) => new Promise((ok, fail) => requests.push({ url, method: options?.method || 'GET', ok, fail }));
const esc = text => String(text);
const closeModal = () => {};
const renderChainList = () => { listDrawn++; };
const showFeedback = (el, ok, text) => { el.textContent = text; };
let _delChainKey = null, _mergeSourceKey = null, _branchSourceKey = null, _chainListCache = [];
const settle = () => new Promise(done => setImmediate(done));
const runTimers = () => timers.splice(0).forEach(fn => fn());
const press = key => {
  let stopped = false;
  const event = { key, stopImmediatePropagation() { stopped = true; } };
  onDocument.forEach(fn => { if (!stopped) fn(event); });
  return stopped;
};
"##;

/// Run the code of the chain dialogs in that page, then `driver`.
fn chain_dialogs(driver: &str) -> Option<serde_json::Value> {
    run_block("chain-dialogs", DIALOG_PAGE, driver)
}

/// Run `page`, then the code between the page's BEGIN and END markers of
/// `block`, then `driver`, which prints one JSON value; `None` where the test may
/// skip.
fn run_block(block: &str, page: &str, driver: &str) -> Option<serde_json::Value> {
    if !node::available() {
        return None;
    }
    static RUNS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let code = &INDEX[INDEX
        .find(&format!("// BEGIN {block}"))
        .expect("BEGIN marker")
        ..INDEX.find(&format!("// END {block}")).expect("END marker")];
    let script = std::env::temp_dir().join(format!(
        "mentisdb_{block}_{}_{}.js",
        std::process::id(),
        RUNS.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    ));
    std::fs::write(
        &script,
        format!("{page}\n{code}\n(async () => {{ {driver} }})();"),
    )
    .unwrap();
    let output = std::process::Command::new("node").arg(&script).output();
    let _ = std::fs::remove_file(&script);
    let output = output.unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Some(serde_json::from_slice(&output.stdout).unwrap())
}

/// A dialog takes the focus, and Escape closes it and gives the focus back.
/// The key press ends there, so the 3D view below keeps its selected thought.
#[test]
fn a_chain_dialog_takes_the_focus_and_escape_gives_it_back() {
    let Some(seen) = chain_dialogs(
        r#"
        const seen = [];
        for (const [open, id] of [['_openBranchChain', 'cl-branch-modal'], ['_openMergeChain', 'cl-merge-modal'], ['_openDeleteChain', 'cl-delete-modal']]) {
          $('opener').focus();
          window[open]('a');
          const inside = document.activeElement.id, opened = $(id).open;
          seen.push([opened, inside, press('Escape'), $(id).open, document.activeElement.id]);
        }
        console.log(JSON.stringify({ seen, idle: press('Escape') }));
        "#,
    ) else {
        return;
    };
    assert_eq!(
        seen,
        serde_json::json!({
            "seen": [
                [true, "cl-br-name", true, false, "opener"],
                [true, "cl-mrg-target", true, false, "opener"],
                [true, "cl-del-confirm", true, false, "opener"],
            ],
            "idle": false,
        })
    );
}

/// A merge or a branch that fails after its dialog was closed says so in no
/// other dialog; while its own is open, it can be tried again there.
#[test]
fn a_failed_request_answers_only_in_its_own_dialog() {
    let Some(seen) = chain_dialogs(
        r#"
        const cases = [
          ['_openMergeChain', 'cl-mrg-submit', 'cl-mrg-fb'],
          ['_openBranchChain', 'cl-br-submit', 'cl-br-fb'],
        ];
        const seen = [];
        for (const [open, submit, feedback] of cases) {
          for (const reopened of [false, true]) {
            window[open]('first', 'thought');
            $('cl-mrg-target').value = 'target';
            $(submit).click();
            const sent = requests.findLast(r => r.method === 'POST');
            if (reopened) { press('Escape'); window[open]('second', 'thought'); $(submit).disabled = true; }
            sent.fail(new Error('late'));
            await settle();
            seen.push([$(feedback).textContent, $(submit).disabled]);
            press('Escape');
          }
        }
        window._openBranchChain('first');
        const first = requests.at(-1);
        press('Escape');
        window._openBranchChain('second');
        first.ok({ thoughts: [{ id: 'of-first', content: '' }] });
        await settle();
        console.log(JSON.stringify({ seen, mixed: $('cl-br-thoughts').innerHTML.includes('of-first') }));
        "#,
    ) else {
        return;
    };
    assert_eq!(
        seen,
        serde_json::json!({
            "seen": [["late", false], ["", true], ["late", false], ["", true]],
            "mixed": false,
        })
    );
}

/// A deletion that fails after its dialog was closed must not enable "Delete
/// Forever" in the dialog of another chain, whose name nobody typed.
#[test]
fn a_late_failed_delete_leaves_the_next_delete_dialog_locked() {
    let Some(seen) = chain_dialogs(
        r#"
        window._openDeleteChain('first');
        $('cl-del-confirm').value = 'first';
        $('cl-del-confirm').fire('input');
        $('cl-del-submit').click();
        press('Escape');
        window._openDeleteChain('second');
        requests[0].fail(new Error('late'));
        await settle();
        $('cl-del-submit').click();
        console.log(JSON.stringify({ locked: $('cl-del-submit').disabled, sent: requests.map(r => r.url), error: $('cl-del-fb').textContent }));
        "#,
    ) else {
        return;
    };
    assert_eq!(
        seen,
        serde_json::json!({ "locked": true, "sent": ["/dashboard/api/chains/first"], "error": "" })
    );
}

/// The timer of a finished request closes only its own dialog, and draws the
/// chain list only while that is the page shown.
#[test]
fn a_finished_request_closes_only_its_own_dialog() {
    let Some(seen) = chain_dialogs(
        r#"
        const answer = { thoughts_copied: 1, branch_chain_key: 'b', branch_thought_id: '0123456789' };
        const cases = [
          ['_openDeleteChain', 'cl-delete-modal', 'cl-del-submit', 'DELETE'],
          ['_openMergeChain', 'cl-merge-modal', 'cl-mrg-submit', 'POST'],
          ['_openBranchChain', 'cl-branch-modal', 'cl-br-submit', 'POST'],
        ];
        const seen = [];
        for (const [open, id, submit, method] of cases) {
          for (const [reopened, listPage] of [[false, true], [true, true], [true, false]]) {
            window[open]('first', 'thought');
            $('cl-mrg-target').value = 'target';
            $(submit).disabled = false;
            $(submit).click();
            if (reopened) { press('Escape'); window[open]('second', 'thought'); }
            requests.findLast(r => r.method === method).ok(answer);
            await settle();
            listShown = listPage;
            listDrawn = 0;
            runTimers();
            listShown = true;
            seen.push([$(id).open, listDrawn]);
            press('Escape');
          }
        }
        console.log(JSON.stringify(seen));
        "#,
    ) else {
        return;
    };
    // Its own request closes the dialog; an earlier one leaves it open. The list
    // is drawn again either way, but not over another page.
    let each = [(false, 1), (true, 1), (true, 0)];
    assert_eq!(seen, serde_json::json!(each.repeat(3)));
}

/// The Manage menu closes with Escape, and when the focus moves on to something
/// else. The row around it is not something else: Safari gives that the focus
/// when a choice in the menu is pressed, before the click.
#[test]
fn the_manage_menu_closes_when_the_focus_moves_on() {
    let page = r#"
        const on = {}, window = { addEventListener() {} };
        const summary = { focused: false, focus() { this.focused = true; } };
        const menu = { open: false, firstElementChild: summary, contains: n => n === choice };
        const choice = { closest: () => (menu.open ? menu : null), contains: () => false };
        const row = { contains: n => n === menu }, next = { contains: () => false };
        const document = {
          addEventListener(type, fn) { on[type] = fn; },
          querySelectorAll: () => (menu.open ? [menu] : []),
        };
    "#;
    let Some(seen) = run_block(
        "menus",
        page,
        r#"
        const stays = to => { menu.open = true; on.focusout({ target: choice, relatedTarget: to }); return menu.open; };
        const seen = { choice: stays(choice), row: stays(row), nowhere: stays(null), next: stays(next) };
        menu.open = true;
        on.keydown({ key: 'Escape' });
        console.log(JSON.stringify({ ...seen, escape: menu.open, focused: summary.focused }));
        "#,
    ) else {
        return;
    };
    assert_eq!(
        seen,
        serde_json::json!({
            "choice": true, "row": true, "nowhere": true, "next": false,
            "escape": false, "focused": true,
        })
    );
}

/// The page footer, the sign-in page and the command line say who makes
/// MentisDB and where to find them.
#[test]
fn mentisdb_says_mentisware_makes_it() {
    for page in [
        include_str!("../src/dashboard_static/index.html"),
        include_str!("../src/dashboard_static/login.html"),
    ] {
        assert!(page.contains(
            r#"<a href="https://mentisware.com" target="_blank" rel="noopener noreferrer">MentisWare</a>"#
        ));
    }
    let help = std::process::Command::new(env!("CARGO_BIN_EXE_mentisdb"))
        .arg("--help")
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&help.stdout).contains("https://mentisware.com"));
}
