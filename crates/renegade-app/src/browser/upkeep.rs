//! Upkeep's schedule and its hidden view (docs/specs/shield.md, layer 6; D148). Off by default:
//! switched on in Settings › AI, the app checks each site with an AI fix at most once a day,
//! while the user is away and not on battery, by loading the site's latest page in a hidden view
//! in the persona it was visited in. The page agent and the verifier judge that page as they
//! judge any (D98); a drifted fix is written again by D105's rules. The view never shows, takes
//! no focus, is muted, and goes once the verifier has looked or after [`TIMEOUT_MS`]: one at a
//! time.

use std::collections::BTreeMap;
use std::time::Duration;

use super::{State, Tab, now};
use renegade_engine::{Engine, PageCommand, ViewId, Waker};

/// A site is checked at most once in this long (a visit of the user's counts).
const DAY_MS: i64 = 86_400_000;
/// The user is away after this long without a key or a mouse move.
const AWAY_MS: u32 = 5 * 60_000;
/// A check's view goes after this long, whatever it did. Two minutes: a hidden page may be
/// frozen by Chromium once loaded (D42), and frozen pages wake for 5 s each minute.
const TIMEOUT_MS: i64 = 120_000;
/// How often the app looks whether a check is due.
const TICK: Duration = Duration::from_secs(60);

/// A check under way: its hidden tab, in no window's list, history or session.
pub(super) struct Check {
    pub(super) tab: Box<Tab>,
    site: String,
    pub(super) began: i64,
}

/// The site to check now: of `sites`, the one checked longest ago (never checked first), once
/// its last check is a day old.
fn due<'a>(sites: &[&'a str], checked: &BTreeMap<String, i64>, now: i64) -> Option<&'a str> {
    let at = |site: &str| checked.get(site).copied().unwrap_or(i64::MIN);
    let oldest = sites.iter().copied().min_by_key(|s| at(s))?;
    (at(oldest) <= now - DAY_MS).then_some(oldest)
}

/// The user is away: no input for [`AWAY_MS`], and the computer is not on battery (unknown
/// counts as mains).
pub(super) fn away() -> bool {
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    use windows_sys::Win32::System::SystemInformation::GetTickCount;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    let mut input = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    let mut power = SYSTEM_POWER_STATUS {
        ACLineStatus: 255,
        BatteryFlag: 0,
        BatteryLifePercent: 0,
        SystemStatusFlag: 0,
        BatteryLifeTime: 0,
        BatteryFullLifeTime: 0,
    };
    // SAFETY: both take a pointer to a struct of theirs, sized as asked, and only write it.
    let (read, _) = unsafe {
        (
            GetLastInputInfo(&mut input),
            GetSystemPowerStatus(&mut power),
        )
    };
    // SAFETY: no arguments.
    let idle = unsafe { GetTickCount() }.wrapping_sub(input.dwTime);
    read != 0 && idle >= AWAY_MS && power.ACLineStatus != 0
}

/// Wakes the app every [`TICK`], for [`State::upkeep_tick`]. ponytail: a thread asleep for the
/// whole run, even with the schedule off; a timer on the engine's UI thread if one is ever added.
pub(super) fn tick(waker: Waker) {
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(TICK);
            waker();
        }
    });
}

impl<E: Engine> State<E> {
    /// Upkeep's schedule: a check that ran out of time goes; with the schedule on and the user
    /// away (`away`), the site due is loaded in a hidden view. One at a time.
    pub(super) fn upkeep_tick(&mut self) {
        let now = now();
        if self
            .check
            .as_ref()
            .is_some_and(|c| now - c.began >= TIMEOUT_MS)
        {
            self.end_check();
        }
        if self.check.is_some() || !self.ai.may_check() || !(self.away)() {
            return;
        }
        let sites = self.recipes.upkept();
        let Some(site) = due(&sites, &self.recipes.checked, now).map(str::to_owned) else {
            return;
        };
        // Tried at most once a day, whatever comes of it.
        self.recipes.check(&self.store, &site, now);
        let latest = self.history.latest_page(&site);
        let url = latest.map_or_else(|| format!("https://{site}/"), |(url, _)| url.to_owned());
        // The persona the site was visited in; never a burner (no visit of one is kept).
        let persona = latest.and_then(|(_, p)| p).map(str::to_owned);
        let persona = persona
            .filter(|p| self.personas.iter().any(|q| q.id == *p && !q.burner))
            .unwrap_or_else(|| self.first_persona());
        log::info!("Upkeep: checking {site}'s fix in a hidden view");
        let tab = self.make_tab(url, String::new(), persona);
        self.check = Some(Check {
            tab: Box::new(tab),
            site,
            began: now,
        });
    }

    /// Whether `view` is Upkeep's hidden view.
    pub(super) fn is_check(&self, view: ViewId) -> bool {
        self.check.as_ref().is_some_and(|c| c.tab.view == view)
    }

    /// The hidden view's page started: it makes no sound.
    pub(super) fn check_started(&self, view: ViewId) {
        if self.is_check(view) {
            self.engine.page_command(view, PageCommand::Mute);
        }
    }

    /// The verifier looked at `view`'s page: a check is over, unless Forge waits for its HTML
    /// (D105's re-ask), which ends it once read.
    pub(super) fn check_judged(&mut self, view: ViewId) {
        let reading = (self.forge.as_ref()).is_some_and(|f| f.view == view && f.capture.is_some());
        if self.is_check(view) && !reading {
            self.end_check();
        }
    }

    /// The check under way goes, its view closed. A Forge run still reading its page ends.
    pub(super) fn end_check(&mut self) {
        let Some(check) = self.check.take() else {
            return;
        };
        let view = check.tab.view;
        if let Some(forge) = (self.forge.as_mut()).filter(|f| f.view == view && f.capture.is_some())
        {
            forge.end("The site's page could not be read in time.".into());
        }
        log::debug!("Upkeep: {}'s check is over", check.site);
        self.engine.close_view(view);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_site_is_due_once_a_day_the_longest_unchecked_first() {
        let now = 10 * DAY_MS;
        let mut checked = BTreeMap::new();
        assert_eq!(due(&[], &checked, now), None);
        // Never checked: due, before any checked one.
        checked.insert("a.example".to_owned(), now - 2 * DAY_MS);
        assert_eq!(
            due(&["a.example", "b.example"], &checked, now),
            Some("b.example")
        );
        // Checked longest ago first.
        checked.insert("b.example".to_owned(), now - 3 * DAY_MS);
        assert_eq!(
            due(&["a.example", "b.example"], &checked, now),
            Some("b.example")
        );
        // Nothing checked a day ago or more: nothing due.
        checked.insert("a.example".to_owned(), now - DAY_MS + 1);
        checked.insert("b.example".to_owned(), now - 60_000);
        assert_eq!(due(&["a.example", "b.example"], &checked, now), None);
        checked.insert("a.example".to_owned(), now - DAY_MS);
        assert_eq!(
            due(&["a.example", "b.example"], &checked, now),
            Some("a.example")
        );
    }
}
