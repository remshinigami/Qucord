//! Qucord's release notes, newest first: what changed in each version, in
//! English. The Update page in Settings shows them; a version's notes come
//! from its GitHub release while it is the latest one, and from here once the
//! API's answer is gone (or there's no network).

pub struct Release {
    pub version: &'static str,
    /// Plain text, GitHub-release style: "### Added" headings and "- " bullets.
    pub notes: &'static str,
}

pub const RELEASES: &[Release] = &[Release {
    version: "1.0.0",
    notes: r#"### Added
- New **Update** section in Settings: see the installed version, check for a new release, read what changed and update with one click.
- Updating downloads the new `qucord.exe`, replaces the running program and restarts Qucord, keeping your login, settings, plugins and themes.

### Changed
- The app is now called **Qucord**, with a new Q logo, icon and website to match.
- Qucord now starts at version 1.0.0. After 1.0.9 the next version is 1.1.0.

### Fixed
- Fixed sign-in failing with a 403 "internal network error": Qucord no longer uses the emulated browser connection that Discord's edge rejects.
- Fixed updates for the portable `qucord.exe`: Qucord updates itself straight from its GitHub releases."#,
}];

/// The notes written into the app for `version`, if it's one of the releases
/// listed here.
pub fn notes(version: &str) -> Option<&'static str> {
    RELEASES.iter().find(|r| r.version == version).map(|r| r.notes)
}
