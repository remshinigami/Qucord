//! Qucord's release notes, newest first: what changed in each version, in
//! English. The Update page in Settings shows them; a version's notes come
//! from its GitHub release while it is the latest one, and from here once the
//! API's answer is gone (or there's no network).

pub struct Release {
    pub version: &'static str,
    /// Plain text, GitHub-release style: "### Added" headings and "- " bullets.
    pub notes: &'static str,
}

pub const RELEASES: &[Release] = &[
    Release {
        version: "1.0.5",
        notes: r#"### Changed
- Much lower CPU use while a call shows video (cameras, streams, Go Live): when Qucord is behind another window, video frames are only converted, uploaded and redrawn a couple of times a second instead of every frame; full-rate video comes back as soon as Qucord is in front.
- Animated stickers and other Lottie pictures no longer re-parse and copy their animation data on every frame, so they play with less CPU and fewer allocations.

### Fixed
- Fixed the log filling up with renderer warnings from animated stickers made of lines or empty shapes, which also slowed their playback."#,
    },
    Release {
        version: "1.0.4",
        notes: r#"### Fixed
- Fixed signing in taking a very long time or failing outright: each sign-in attempt is now time-limited and retried once on a network hiccup, preparing the connection no longer blocks a sign-in already in flight, and a verification widget that never answers is closed after a short wait so you can try again.
- Fixed voice channels not letting you join after signing in (nobody showing in voice channels, stuck on "RTC Connecting…"): the app now handles older passive server summaries, switches to the classic gateway READY when the supplemental one doesn't arrive, and retries a voice join Discord doesn't answer instead of waiting forever.
- The login screen now shows Qucord's own base logo instead of a drawn badge."#,
    },
    Release {
        version: "1.0.3",
        notes: r#"### Added
- New native sign-in screen in Qucord's purple and orange: email or phone and password, two-factor codes (authenticator, SMS or backup code) and captcha, all right inside Qucord with no Discord web page.
- Qucord's purple and orange theme is now the default look on a fresh install (you can still pick any other theme in Settings → Appearance).
- Smooth hover animations across Qucord: standard buttons, call controls and lobby buttons, and the voice menu ease in and out instead of snapping.

### Changed
- Signing in, adding an account and switching accounts are much faster: credentials go straight over Qucord's own connection, the connection is prepared ahead of time at startup, and the previous account's memory is released in the background instead of freezing the window.

### Fixed
- Fixed people in a voice call sometimes not being heard: audio that arrives before Discord announces who is speaking, or before their encryption key is ready, is now held briefly and played instead of dropped; dead or reused audio streams are recovered automatically, and speaker announcements are accepted for everyone in the call.
- Fixed the Restart button after an update not responding: the restart confirmation now opens on top of every other window and starts the new version reliably."#,
    },
    Release {
        version: "1.0.2",
        notes: r#"### Added
- Settings → Appearance now has a **Speaking Glow** section: pick the colour of the ring, halo and border around whoever is talking in a call, and set how strong they are (0-200%).
- New **Pitch** slider for your microphone in the voice menu and in Settings → Voice & Video: lower your voice up to 5 semitones deeper or raise it up to 5 semitones higher; 0 leaves it unchanged.
- The Direct Messages button at the top of the server list is now just the big Q logo, with no tile behind it.

### Changed
- Lower memory use while browsing images and messages: decoded pictures and downloaded files are kept for less time, and memory left over after reading far back in a channel is returned right away. Every feature and visual stays the same.
- Cleaned up leftover old project names in the project files, credits and bundled fonts."#,
    },
    Release {
        version: "1.0.1",
        notes: r#"### Added
- Clicking someone in a voice call — their tile, or their avatar in a DM call — now brings them onto the big stage view with a short animation. Right-click still opens their menu and profile.

### Changed
- Removed the transparency controls from Settings → Appearance: Window Transparency and the see-through theme's transparency options are gone.

### Fixed
- Fixed updates that restarted on the new version but still showed the old one; the installer now replaces the app with the new build.
- Friend requests now show a visible confirmation: the add button turns into a green check, and the full profile shows a disabled "Friend Request Sent" button.
- Fixed visual glitches in DM voice calls when streaming or turning cameras on, including the stage's member strip tiles being cut off."#,
    },
    Release {
    version: "1.0.0",
    notes: r#"### Added
- New **Update** section in Settings: see the installed version, check for a new release, read what changed and update with one click.
- Qucord now comes with a Windows installer (**QucordSetup**): it installs Qucord in your Programs folder, adds desktop and Start menu shortcuts and adds Qucord to Installed apps.
- Updating downloads the new installer, installs it and restarts Qucord, keeping your login, settings, plugins and themes.

### Changed
- The app is now called **Qucord**, with a new Q logo, icon and website to match.
- Qucord now starts at version 1.0.0. After 1.0.9 the next version is 1.1.0.

### Fixed
- Fixed sign-in failing with a 403 "internal network error": Qucord no longer uses the emulated browser connection that Discord's edge rejects."#,
    },
];

/// The notes written into the app for `version`, if it's one of the releases
/// listed here.
pub fn notes(version: &str) -> Option<&'static str> {
    RELEASES.iter().find(|r| r.version == version).map(|r| r.notes)
}
