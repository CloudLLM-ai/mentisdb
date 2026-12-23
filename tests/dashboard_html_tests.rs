//! Static checks over the embedded dashboard HTML/JS.

const INDEX_HTML: &str = include_str!("../src/dashboard_static/index.html");

#[test]
fn dashboard_has_no_inline_event_handlers_with_interpolation() {
    for attr in [
        "onclick=",
        "onchange=",
        "oninput=",
        "onsubmit=",
        "onkeydown=",
    ] {
        for (i, line) in INDEX_HTML.lines().enumerate() {
            if let Some(pos) = line.find(attr) {
                assert!(
                    !line[pos..].contains("${"),
                    "line {}: inline {attr} handler interpolates data (XSS risk): {}",
                    i + 1,
                    line.trim()
                );
            }
        }
    }
}

#[test]
fn dashboard_api_helper_always_sends_csrf_header() {
    assert!(INDEX_HTML.contains("'X-MentisDB-Dashboard': '1'"));
    assert_eq!(
        INDEX_HTML.matches("fetch(").count(),
        1,
        "all requests must go through the api() helper"
    );
}

#[test]
fn dashboard_opens_and_closes_the_3d_view() {
    assert!(INDEX_HTML.contains(r##"href="#graph/${encodeURIComponent(chainKey)}""##));
    let route = INDEX_HTML.find("function route()").unwrap();
    let route = &INDEX_HTML[route..route + 1200];
    let opens = route.find("renderGraph(").expect("the graph route");
    let closes = route.find("closeGraph();").expect("leaving the view");
    let first_page = route.find("renderExplorer(").unwrap();
    assert!(opens < closes && closes < first_page);
    // Loaded on demand, from the daemon only.
    assert!(INDEX_HTML.contains("const GRAPH_ASSETS = '/dashboard/assets/graph3d/';"));
    assert!(INDEX_HTML.contains("import(GRAPH_ASSETS + 'view.js')"));
    assert!(!INDEX_HTML.contains("<script src"));
}
