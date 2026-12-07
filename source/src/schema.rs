//! The list of every setting the Settings pages offer, with its page, label, kind and choices, found by
//! walking the same page rows the TV draws. The management server's web page is drawn from it, so it shows
//! every setting with its proper name without knowing this app's version.

use crate::app::App;
use crate::ui_menu::{Act, Kind, MenuPage, Row};
use crate::util;
use channelboard_proto::{Schema, SchemaRow};

/// Settings that are state, not choices, and are never synced.
/// Settings kept on the TV only. `auto_update` is for TVs that aren't managed; managed ones follow the server's switch.
pub const INTERNAL: &[&str] = &["epg_last", "epg_status", "subs_addon_seeded", "cinemeta_seeded", "restore", "auto_update", "auto_update_checked"];

const START: [MenuPage; 9] = [
    MenuPage::General,
    MenuPage::Epg,
    MenuPage::Appearance,
    MenuPage::Playback,
    MenuPage::Parental,
    MenuPage::Other,
    MenuPage::Movies,
    MenuPage::WatchSync,
    MenuPage::Sports,
];

impl App {
    /// Rows come in the order the TV shows them: its Settings pages in their order, and each page's rows
    /// followed by the pages it leads to, so the web page can lay them out the same way.
    pub fn build_schema(&self) -> Schema {
        let mut rows: Vec<SchemaRow> = Vec::new();
        let mut seen_pages: Vec<MenuPage> = Vec::new();
        for page in START {
            self.schema_page(page, "", &mut rows, &mut seen_pages);
        }
        let hash = util::sha256_hex(&serde_json::to_string(&rows).unwrap_or_default())[..16].to_string();
        Schema { hash, app_version: util::APP_VERSION.to_string(), rows }
    }

    fn schema_page(&self, page: MenuPage, parent: &str, rows: &mut Vec<SchemaRow>, seen_pages: &mut Vec<MenuPage>) {
        if seen_pages.contains(&page) {
            return;
        }
        seen_pages.push(page.clone());
        let (title, page_rows) = self.menu_rows(&page);
        let path = if parent.is_empty() { title } else { format!("{parent} > {title}") };
        let mut subpages = Vec::new();
        for row in &page_rows {
            self.schema_row(row, &path, rows, &mut subpages);
        }
        for sub in subpages {
            self.schema_page(sub, &path, rows, seen_pages);
        }
    }

    fn schema_row(&self, row: &Row, page: &str, out: &mut Vec<SchemaRow>, subpages: &mut Vec<MenuPage>) {
        let mut push = |key: &str, kind: &str, choices: Vec<(String, String)>| {
            if key.contains(':') || INTERNAL.contains(&key) || out.iter().any(|r| r.key == key) {
                return;
            }
            let default = crate::options::default_of(key).to_string();
            out.push(SchemaRow { key: key.to_string(), page: page.to_string(), label: row.label.clone(), kind: kind.to_string(), choices, default });
        };
        match &row.act {
            Act::Toggle(key) if matches!(row.kind, Kind::Switch(_)) => push(key, "switch", Vec::new()),
            Act::Text { key, password, .. } => push(key, if *password || key.ends_with("_key") { "secret" } else { "text" }, Vec::new()),
            Act::Go(MenuPage::List { key, options, .. }) => push(key, "choice", options.clone()),
            Act::Go(page @ (MenuPage::Playlist(_) | MenuPage::Addon(_) | MenuPage::Confirm { .. } | MenuPage::EpgSource(_))) => {
                let _ = page;
            }
            Act::Go(page) => {
                if !matches!(page, MenuPage::Remote | MenuPage::RemoteJoin | MenuPage::RemoteLog | MenuPage::Playlists | MenuPage::AddType) {
                    subpages.push(page.clone());
                }
            }
            _ => {}
        }
    }
}

impl App {
    /// Settings that have no row on any page and aren't marked internal. Logged at start so a new setting can't be forgotten.
    pub fn schema_gaps(&self, schema: &Schema) -> Vec<String> {
        crate::options::DEFAULTS
            .iter()
            .map(|(k, _)| k.to_string())
            .filter(|k| !schema.rows.iter().any(|r| r.key == *k) && !INTERNAL.contains(&k.as_str()))
            .collect()
    }
}
