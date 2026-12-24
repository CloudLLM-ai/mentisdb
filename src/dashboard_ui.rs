//! The dashboard's look: its style sheet and fonts, compiled into the binary.
//!
//! `GET /dashboard/assets/ui/{*path}` answers without the PIN, because the
//! sign-in page needs them too. They are the same for every installation and
//! hold no data; the Host allowlist and the security headers still apply.

use super::graph::{serve_embedded, GraphAsset};
use axum::{extract::Path, http::HeaderMap, response::Response};

const CSS: &str = "text/css; charset=utf-8";
const FONT: &str = "font/woff2";
const TEXT: &str = "text/plain; charset=utf-8";

macro_rules! ui_asset {
    ($path:literal, $content_type:expr) => {
        GraphAsset {
            path: $path,
            content_type: $content_type,
            gzip: false,
            body: include_bytes!(concat!("dashboard_static/ui/", $path)),
        }
    };
}

/// Every file of the theme. The fonts are under the SIL Open Font License,
/// whose text has to travel with them (`src/dashboard_static/ui/fonts/README.md`).
pub(crate) const UI_ASSETS: [GraphAsset; 9] = [
    ui_asset!("theme.css", CSS),
    ui_asset!("fonts/PressStart2P-Regular.woff2", FONT),
    ui_asset!("fonts/Silkscreen-Regular.woff2", FONT),
    ui_asset!("fonts/Silkscreen-Bold.woff2", FONT),
    ui_asset!("fonts/AtkinsonHyperlegible-Regular.woff2", FONT),
    ui_asset!("fonts/AtkinsonHyperlegible-Bold.woff2", FONT),
    ui_asset!("fonts/OFL-pressstart2p.txt", TEXT),
    ui_asset!("fonts/OFL-silkscreen.txt", TEXT),
    ui_asset!("fonts/OFL-atkinsonhyperlegible.txt", TEXT),
];

/// `GET /dashboard/assets/ui/{*path}`
pub(crate) async fn serve_ui_asset(Path(path): Path<String>, headers: HeaderMap) -> Response {
    serve_embedded(&UI_ASSETS, &path, &headers)
}
