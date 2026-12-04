//! Site icons for the tabs (D159): the icon each host's pages last showed, fetched by the tab
//! itself (the engine's `FaviconChanged`), kept in memory and, outside burners and with the
//! history on, in the store. The shell shows them from `renegade://shell/favicon/<host>`, so a
//! tab not loaded yet (restored, resumed, imported) shows its site's icon too.

use std::collections::HashMap;

/// Icons larger than this are not kept: a page's icon at 32 pixels is a few KB.
const MAX_BYTES: usize = 64 * 1024;

// ponytail: every icon kept is loaded at start and held in memory (a few KB per host the history
// knows); read them from the store on demand if profiles with tens of thousands of sites show up.
#[derive(Default)]
pub(super) struct Favicons {
    /// By host: the icon's PNG and its number, which changes with the icon so the shell's
    /// image cache never shows an old one.
    icons: HashMap<String, (u32, Vec<u8>)>,
    next: u32,
}

impl Favicons {
    pub(super) fn new(kept: Vec<(String, Vec<u8>)>) -> Self {
        let mut favicons = Self::default();
        for (host, png) in kept {
            favicons.set(&host, png);
        }
        favicons
    }

    /// Keeps `png` as `host`'s icon. False when it was that already, or is too large.
    pub(super) fn set(&mut self, host: &str, png: Vec<u8>) -> bool {
        if png.is_empty() || png.len() > MAX_BYTES {
            return false;
        }
        if self.icons.get(host).is_some_and(|(_, old)| *old == png) {
            return false;
        }
        self.next += 1;
        self.icons.insert(host.to_owned(), (self.next, png));
        true
    }

    pub(super) fn png(&self, host: &str) -> Option<&[u8]> {
        self.icons.get(host).map(|(_, png)| png.as_slice())
    }

    /// The address the shell loads `url`'s icon from, relative to `renegade://shell/`, if one
    /// is kept for its host.
    pub(super) fn path(&self, url: &str) -> Option<String> {
        let host = renegade_shield::host(url)?;
        let (number, _) = self.icons.get(&host)?;
        Some(format!("favicon/{host}?{number}"))
    }

    /// Forgets the icons of `site` and its subdomains (Forget site).
    pub(super) fn forget_site(&mut self, site: &str) {
        let dotted = format!(".{site}");
        self.icons
            .retain(|host, _| host != site && !host.ends_with(&dotted));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_are_kept_by_host_and_numbered_by_change() {
        let mut icons = Favicons::new(vec![("a.example".into(), vec![1])]);
        assert_eq!(
            icons.path("https://a.example/x?y").as_deref(),
            Some("favicon/a.example?1")
        );
        assert_eq!(icons.path("https://b.example/"), None);
        assert_eq!(icons.path("renegade://settings/"), None);
        // The same icon again changes nothing; a new one gets a new number.
        assert!(!icons.set("a.example", vec![1]));
        assert!(icons.set("a.example", vec![2]));
        assert_eq!(
            icons.path("http://a.example/").as_deref(),
            Some("favicon/a.example?2")
        );
        assert_eq!(icons.png("a.example"), Some(&[2][..]));
        assert!(!icons.set("big.example", vec![0; MAX_BYTES + 1]));
        assert!(!icons.set("empty.example", Vec::new()));
        // Forget site takes the site and its subdomains, not a lookalike.
        icons.set("mail.a.example", vec![3]);
        icons.set("nota.example", vec![4]);
        icons.forget_site("a.example");
        assert_eq!(icons.png("a.example"), None);
        assert_eq!(icons.png("mail.a.example"), None);
        assert_eq!(icons.png("nota.example"), Some(&[4][..]));
    }
}
