//! The storage manager (docs/specs/site-data-and-vault.md, Settings › Sites): every site with
//! stored data, per persona, with its size and last visit. The sites are those the history and
//! the open tabs know in the persona, and those its cookies are set for; sizes come from
//! `Storage.getUsageAndQuota` per origin (S8), asked through a tab of the persona. ponytail: a
//! persona with no tab open is listed without sizes; a hidden page per persona would measure it.

use serde_json::{Value, json};

/// A site in a persona.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub persona: String,
    pub site: String,
    /// Its origins Renegade knows of: those measured and cleared.
    pub origins: Vec<String>,
    /// Storage, all origins added up; `None` while it cannot be measured (no tab in the persona).
    pub bytes: Option<u64>,
    pub cookies: usize,
    /// Its last visit, in milliseconds since 1970; 0 for none kept.
    pub last: i64,
}

/// One reading of every persona's sites.
#[derive(Default)]
pub struct Scan {
    pub rows: Vec<Row>,
    /// DevTools answers still awaited.
    pub pending: usize,
}

impl Scan {
    /// The row of `site` in `persona`, added the first time.
    pub fn row(&mut self, persona: &str, site: &str) -> &mut Row {
        let at = (self.rows.iter()).position(|r| r.persona == persona && r.site == site);
        let at = at.unwrap_or_else(|| {
            self.rows.push(Row {
                persona: persona.to_owned(),
                site: site.to_owned(),
                ..Row::default()
            });
            self.rows.len() - 1
        });
        &mut self.rows[at]
    }

    /// What Settings shows: the rows with data, or not measurable; `label` names a persona.
    pub fn json(&self, label: impl Fn(&str) -> String) -> Value {
        let kept = (self.rows.iter()).filter(|r| r.bytes != Some(0) || r.cookies > 0);
        let rows: Vec<Value> = kept
            .map(|r| {
                json!({
                    "persona": r.persona,
                    "label": label(&r.persona),
                    "site": r.site,
                    "bytes": r.bytes,
                    "cookies": r.cookies,
                    "last": r.last,
                })
            })
            .collect();
        json!({ "rows": rows, "measuring": self.pending > 0 })
    }
}

/// The sites a `Storage.getCookies` answer has cookies for, each with how many.
pub fn cookie_sites(listed: &str) -> Vec<(String, usize)> {
    let answer: Value = serde_json::from_str(listed).unwrap_or(Value::Null);
    let cookies = answer["cookies"].as_array().map_or(&[][..], Vec::as_slice);
    let mut sites: Vec<(String, usize)> = Vec::new();
    for cookie in cookies {
        let domain = cookie["domain"].as_str().unwrap_or_default();
        let url = format!("https://{}/", domain.trim_start_matches('.'));
        let Some(site) = renegade_shield::site(&url) else {
            continue;
        };
        match sites.iter_mut().find(|(s, _)| *s == site) {
            Some((_, n)) => *n += 1,
            None => sites.push((site, 1)),
        }
    }
    sites
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cookies_are_counted_by_site() {
        let listed = r#"{"cookies": [
            {"name": "a", "domain": ".a.example"},
            {"name": "b", "domain": "www.a.example"},
            {"name": "c", "domain": "b.example"}
        ]}"#;
        assert_eq!(
            cookie_sites(listed),
            [("a.example".to_owned(), 2), ("b.example".to_owned(), 1)]
        );
        assert!(cookie_sites("not json").is_empty());
    }

    #[test]
    fn rows_without_data_are_not_listed() {
        let mut scan = Scan::default();
        scan.row("p", "empty.example").bytes = Some(0);
        scan.row("p", "big.example").bytes = Some(5);
        scan.row("p", "cookie.example").cookies = 1;
        scan.row("q", "unmeasured.example");
        let shown = scan.json(|p| p.to_uppercase());
        let sites: Vec<&str> = (shown["rows"].as_array().unwrap().iter())
            .map(|r| r["site"].as_str().unwrap())
            .collect();
        assert_eq!(
            sites,
            ["big.example", "cookie.example", "unmeasured.example"]
        );
        assert_eq!(shown["rows"][0]["label"], "P");
        assert_eq!(shown["measuring"], false);
    }
}
