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
        version: "1.0.8",
        notes: r#"### Changed
- Much lower CPU and GPU use when starting a stream or screen share: the preview Qucord draws for your own stream is now smaller and refreshed less often, banners animate at a calmer rate, the capture rate drops automatically when the transport asks for a low bitrate, and unchanged desktop frames skip colour conversion and encoding instead of being processed again.
- Qucord's theme now leads the Default Themes row in Settings → Appearance, above Discord's round colour swatches, instead of sitting among them.
- The camera, Share Your Screen and Soundboard buttons are now solid orange (including in the voice panel), and More Options and other accents use Qucord purple.
- The desktop and taskbar icon is much larger inside its frame.

### Added
- Every stream quality and frame rate can now be picked and changed while already live, not only before going live.

### Fixed
- Silent Delete and Silent Delete All no longer leave invisible placeholder messages behind or stall for minutes: deletes are retried with backoff until the placeholder is really gone, replacement posts are paced under Discord's per-channel rate limit so they no longer fail with "too fast", and multiple messages are processed in a pipelined queue instead of one at a time."#,
    },
    Release {
        version: "1.0.7",
        notes: r#"### Fixed
- Fixed people in a voice call going silent for the rest of the call: unencrypted voice audio from someone in the call is now always played instead of being dropped a few seconds after joining.
- Voice call diagnostics: when audio from someone in the call cannot be played, the log now records their speaker ID and the exact reason instead of dropping the packets silently, so any remaining voice problem can be traced from the log."#,
    },
    Release {
        version: "1.0.6",
        notes: r#"### Added
- New **SilentDelete** plugin (from Vencord's SilentDelete by Aurick and appleflyer): right-click one of your own messages → **Silent Delete** (or the trash button on its hover bar). Qucord replaces the message with a short placeholder and then deletes the replacement along with the original, so message loggers keep only the placeholder. Its settings let you change the placeholder text, delays, notification suppression, original deletion, delete-on-empty-edit and accent colour.
- Right-click a text channel, thread or direct message → **Silent Delete All** deletes all of your own messages in that chat, two messages per second, using your SilentDelete settings. **Download Chat** in the same menu saves the whole conversation as a self-contained Discord-style HTML file with avatars, replies, attachments, embeds and formatting.
- New **Custom Background** in Settings → Appearance: choose a local picture, GIF or video up to 10 MB to show behind Qucord, with a Dim slider and a switch to pause animations. Your colour theme's gradients stay on the chat, panels and popups so everything remains readable.

### Changed
- Much lower CPU and GPU use while scrolling or interacting with Qucord: drawing is capped at 60 FPS and hover animations finish in a fraction of the time, so touching the window or scrolling no longer causes usage spikes.
- Settings → Appearance now shows the default themes as large live preview cards. Qucord's orange is used for more accents across the client: camera, screen share, soundboard and more-options buttons in calls, the soundboard panel, and the theme previews.

### Fixed
- Fixed people in some voice channels being completely inaudible (stuck at 0 even at full volume): Qucord now accepts unencrypted voice audio and plays it instead of stalling or dropping the frames.
- Voice channels that don't use Discord's end-to-end voice encryption (DAVE) can now be joined instead of being refused: Qucord connects with transport encryption only and shows "Transport Encryption" in the voice panel while you're in such a channel."#,
    },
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
