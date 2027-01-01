//! Learning about a new version. GitHub answers one address with the address of the newest release.

use crate::day::Day;
use crate::db::Db;
use crate::settings;
use std::fmt;

pub const HOST: &str = "github.com";
pub const PATH: &str = "/Moha279/Tasksteady/releases/latest";
const RELEASES: &str = "https://github.com/Moha279/Tasksteady/releases";

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Version(pub u32, pub u32, pub u32);

impl Version {
    pub fn running() -> Version {
        Version::read(env!("CARGO_PKG_VERSION")).expect("the version has three numbers")
    }

    fn read(text: &str) -> Option<Version> {
        let mut parts = text.split('.').map(|part| part.parse().ok());
        let version = Version(parts.next()??, parts.next()??, parts.next()??);
        // Refuses everything else that came along, such as a fourth part, a sign or a leading zero.
        (version.to_string() == text).then_some(version)
    }

    pub fn from_tag(tag: &str) -> Option<Version> {
        Version::read(tag.strip_prefix('v')?)
    }

    /// From the address GitHub answers with.
    pub fn from_location(address: &str) -> Option<Version> {
        Version::from_tag(address.strip_prefix(RELEASES)?.strip_prefix("/tag/")?)
    }

    pub fn installer(self) -> String {
        format!("{RELEASES}/download/v{self}/Tasksteady-Setup.exe")
    }

    pub fn page(self) -> String {
        format!("{RELEASES}/tag/v{self}")
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

/// The version found last, if it is newer than the running one.
pub fn waiting(stored: Option<&str>, running: Version) -> Option<Version> {
    Version::read(stored?).filter(|found| *found > running)
}

/// Whether the daily check should run. Never without a yes.
pub fn is_due(agreed: Option<bool>, last: Option<Day>, today: Day) -> bool {
    agreed == Some(true) && last != Some(today)
}

/// Whether to look now. With `asked` always, otherwise once a day and only if the user agreed.
pub fn may_look(db: &Db, asked: bool, today: Day) -> rusqlite::Result<bool> {
    let last = settings::get(db, "update_day")?.and_then(|day| day.parse().ok());
    let now = asked || is_due(settings::flag(db, "update_check")?, last, today);
    if now {
        // Stored first, so a check without an answer is not repeated all day.
        settings::set(db, "update_day", &today.to_string())?;
    }
    Ok(now)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_version_tags_are_read() {
        assert_eq!(Version::from_tag("v1.10.0"), Some(Version(1, 10, 0)));
        for bad in
            ["", "1.2.3", "v1.2", "v1.2.3.4", "v1.2.3-beta", "v1.2.3/../x", "v01.2.3", "v+1.2.3", "v1.2.99999999999", "v1.2.3\n"]
        {
            assert_eq!(Version::from_tag(bad), None, "{bad}");
        }
        assert_eq!(Version::from_tag(&"v1.".repeat(9999)), None);
    }

    #[test]
    fn only_the_own_release_page_is_read() {
        let page = "https://github.com/Moha279/Tasksteady/releases/tag/v1.3.0";
        assert_eq!(Version::from_location(page), Some(Version(1, 3, 0)));
        for bad in [
            "http://github.com/Moha279/Tasksteady/releases/tag/v1.3.0",
            "https://example.com/Moha279/Tasksteady/releases/tag/v1.3.0",
            "https://github.com/Moha279/Tasksteady/releases",
            "https://github.com/login",
        ] {
            assert_eq!(Version::from_location(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_addresses_are_built_from_the_numbers() {
        let version = Version(1, 3, 0);
        assert_eq!(version.page(), "https://github.com/Moha279/Tasksteady/releases/tag/v1.3.0");
        let installer = "https://github.com/Moha279/Tasksteady/releases/download/v1.3.0/Tasksteady-Setup.exe";
        assert_eq!(version.installer(), installer);
    }

    #[test]
    fn versions_compare_as_numbers() {
        assert!(Version(1, 10, 0) > Version(1, 9, 0));
        assert!(Version(2, 0, 0) > Version(1, 99, 99));
    }

    #[test]
    fn an_installed_version_is_no_longer_waiting() {
        assert_eq!(waiting(Some("1.3.0"), Version(1, 2, 0)), Some(Version(1, 3, 0)));
        assert_eq!(waiting(Some("1.3.0"), Version(1, 3, 0)), None);
        assert_eq!(waiting(Some("1.3.0"), Version(1, 4, 0)), None);
        assert_eq!(waiting(Some("x"), Version(1, 2, 0)), None);
        assert_eq!(waiting(None, Version(1, 2, 0)), None);
    }

    #[test]
    fn the_daily_check_needs_a_yes_and_a_new_day() {
        let day = |d| Day::from_ymd_opt(2027, 2, d).unwrap();
        for answer in [None, Some(false)] {
            assert!(!is_due(answer, None, day(10)));
        }
        assert!(is_due(Some(true), None, day(10)));
        assert!(is_due(Some(true), Some(day(9)), day(10)));
        assert!(is_due(Some(true), Some(day(11)), day(10)), "the clock went back");
        assert!(!is_due(Some(true), Some(day(10)), day(10)));
    }

    #[test]
    fn looking_by_itself_needs_a_yes_and_happens_once_a_day() {
        let db = crate::db::open_memory();
        let day = |d| Day::from_ymd_opt(2027, 2, d).unwrap();
        let look = |asked, d| may_look(&db, asked, day(d)).unwrap();
        assert!(!look(false, 10), "not answered yet");
        settings::set_flag(&db, "update_check", false).unwrap();
        assert!(!look(false, 10));
        assert!(look(true, 9), "asked for by a click");
        settings::set_flag(&db, "update_check", true).unwrap();
        assert_eq!([look(false, 10), look(false, 10), look(false, 11)], [true, false, true]);
        assert!(look(true, 11), "a click may ask again");
    }

    #[test]
    fn the_running_version_can_be_read() {
        assert_eq!(Version::running().to_string(), env!("CARGO_PKG_VERSION"));
    }
}
