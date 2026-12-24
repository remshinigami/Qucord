//! Port of Vencord's SilentDelete by Aurick and appleflyer: replaces one of
//! your messages with a short placeholder and then deletes the replacement, so
//! message loggers that keep deletions or edits only ever see the placeholder.
//! The replacement is posted with notifications suppressed (flag 4096), which
//! posts it without pinging anyone again.

use crate::{
    ActionIcon, ActionOutcome, Category, Cx, MessageAction, Plugin, PluginMeta, SettingDef, SettingKind, SilentDeleteSpec,
};
use discord::model::Message;

pub struct SilentDelete;

/// Discord's SUPPRESS_NOTIFICATIONS message flag.
pub const SUPPRESS_NOTIFICATIONS: u64 = 4096;
const DEFAULT_REPLACEMENT: &str = "** **";

fn settings_defs() -> Vec<SettingDef> {
    vec![
        SettingDef {
            key: "replacementText",
            label: "Replacement text",
            description: "Text the message is replaced with before deletion.",
            kind: SettingKind::Text { default: DEFAULT_REPLACEMENT, multiline: false, placeholder: DEFAULT_REPLACEMENT },
        },
        SettingDef::number("deleteDelay", "Delete delay (ms)", "Delay before deleting the replacement message (recommended: 100-500).", 200.0, 0.0, 5000.0),
        SettingDef::bool("suppressNotifications", "Suppress notifications", "Post the replacement without notifications, so mentioned users are not pinged again.", true),
        SettingDef::bool("deleteOriginal", "Delete original", "Delete the original message from the server. If off, the original can reappear after a client restart.", true),
        SettingDef::bool("silentDeleteOnEmptyEdit", "Silent delete on empty edit", "Silently delete your message whenever you submit an edit with the content fully erased.", false),
        SettingDef::number("purgeInterval", "Silent Delete All interval (ms)", "Delay between messages in Silent Delete All (at least 500 ms: two per second at most).", 500.0, 500.0, 5000.0),
        SettingDef {
            key: "accentColor",
            label: "Accent color",
            description: "Accent color for the Silent Delete icon (hex code).",
            kind: SettingKind::Text { default: "#ed4245", multiline: false, placeholder: "#ed4245" },
        },
    ]
}

fn accent(cx: &Cx) -> Option<[u8; 3]> {
    let raw = cx.settings.text("accentColor");
    let hex = raw.trim().trim_start_matches('#');
    if hex.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(hex, 16).ok()?;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

fn spec(cx: &Cx, delete_original: bool) -> SilentDeleteSpec {
    let s = cx.settings;
    let replacement = s.text("replacementText");
    SilentDeleteSpec {
        replacement: if replacement.is_empty() { DEFAULT_REPLACEMENT.into() } else { replacement },
        delete_delay_ms: s.number("deleteDelay").clamp(0.0, 5000.0) as u64,
        suppress_notifications: s.bool("suppressNotifications"),
        delete_original,
    }
}

impl Plugin for SilentDelete {
    fn meta(&self) -> PluginMeta {
        PluginMeta {
            id: "SilentDelete",
            name: "SilentDelete",
            description: "\"Silently\" deletes a message: replaces it with a placeholder before deleting it, so message loggers keep only the placeholder.",
            authors: &["Aurick", "appleflyer"],
            vencord_equivalent: Some("SilentDelete"),
            default_enabled: false,
            category: Category::PrivacyAndSafety,
        }
    }

    fn settings(&self) -> Vec<SettingDef> {
        settings_defs()
    }

    fn message_actions(&self, cx: &Cx, msg: &Message) -> Vec<MessageAction> {
        if Some(msg.author.id) != cx.me {
            return Vec::new();
        }
        if msg.meta.deleted {
            // A deleted message kept in history (MessageLogger): scrub it too.
            vec![MessageAction { id: "history", label: "Silent Delete History".into(), danger: true, hover_bar: None, accent: accent(cx) }]
        } else if !msg.meta.pending && !msg.meta.failed {
            // A live message of yours: button on the hover bar and in the menu.
            vec![MessageAction { id: "delete", label: "Silent Delete".into(), danger: true, hover_bar: Some(ActionIcon::Trash), accent: accent(cx) }]
        } else {
            Vec::new()
        }
    }

    fn run_message_action(&mut self, cx: &Cx, action: &str, msg: &mut Message) -> ActionOutcome {
        if Some(msg.author.id) != cx.me {
            return ActionOutcome::Nothing;
        }
        match action {
            "delete" if !msg.meta.deleted => ActionOutcome::SilentDelete(spec(cx, cx.settings.bool("deleteOriginal"))),
            // The original is already gone: replace and clean up the replacement only.
            "history" if msg.meta.deleted => ActionOutcome::SilentDelete(spec(cx, false)),
            _ => ActionOutcome::Nothing,
        }
    }

    fn silent_delete_on_edit(&mut self, cx: &Cx, msg: &Message, new_content: &str) -> Option<SilentDeleteSpec> {
        if !cx.settings.bool("silentDeleteOnEmptyEdit") || !new_content.is_empty() {
            return None;
        }
        if Some(msg.author.id) != cx.me || msg.meta.deleted || msg.meta.pending || msg.meta.failed {
            return None;
        }
        Some(spec(cx, cx.settings.bool("deleteOriginal")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PluginSettings, SettingValue};
    use discord::model::Id;

    fn msg(author: u64) -> Message {
        let mut m = Message { id: Id(1), channel_id: Id(2), content: "secret".into(), ..Default::default() };
        m.author.id = Id(author);
        m
    }

    fn settings() -> PluginSettings {
        PluginSettings::new(SilentDelete.settings(), Default::default())
    }

    #[test]
    fn metadata_and_defaults_match_vencord() {
        let meta = SilentDelete.meta();
        assert_eq!(meta.id, "SilentDelete");
        assert_eq!(meta.vencord_equivalent, Some("SilentDelete"));
        assert!(!meta.default_enabled);
        assert_eq!(meta.authors, &["Aurick", "appleflyer"]);
        let s = settings();
        assert_eq!(s.text("replacementText"), "** **");
        assert_eq!(s.number("deleteDelay"), 200.0);
        assert!(s.bool("suppressNotifications"));
        assert!(s.bool("deleteOriginal"));
        assert!(!s.bool("silentDeleteOnEmptyEdit"));
        assert_eq!(s.number("purgeInterval"), 500.0);
        assert_eq!(s.text("accentColor"), "#ed4245");
    }

    #[test]
    fn live_own_message_offers_hover_button_and_returns_spec() {
        let s = settings();
        let cx = Cx { me: Some(Id(9)), settings: &s };
        let mut m = msg(9);
        let actions = SilentDelete.message_actions(&cx, &m);
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].id, "delete");
        assert_eq!(actions[0].label, "Silent Delete");
        assert_eq!(actions[0].hover_bar, Some(ActionIcon::Trash));
        assert_eq!(actions[0].accent, Some([0xed, 0x42, 0x45]));
        assert_eq!(actions[0].danger, true);
        let ActionOutcome::SilentDelete(spec) = SilentDelete.run_message_action(&cx, "delete", &mut m) else {
            panic!("expected a silent delete");
        };
        assert_eq!(spec, SilentDeleteSpec { replacement: "** **".into(), delete_delay_ms: 200, suppress_notifications: true, delete_original: true });
    }

    #[test]
    fn other_peoples_messages_are_left_alone() {
        let s = settings();
        let cx = Cx { me: Some(Id(9)), settings: &s };
        let mut m = msg(5);
        assert!(SilentDelete.message_actions(&cx, &m).is_empty());
        assert_eq!(SilentDelete.run_message_action(&cx, "delete", &mut m), ActionOutcome::Nothing);
    }

    #[test]
    fn deleted_history_message_keeps_the_original_gone() {
        let s = settings();
        let cx = Cx { me: Some(Id(9)), settings: &s };
        let mut m = msg(9);
        m.meta.deleted = true;
        let actions = SilentDelete.message_actions(&cx, &m);
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].id, "history");
        assert_eq!(actions[0].label, "Silent Delete History");
        assert_eq!(actions[0].hover_bar, None);
        let ActionOutcome::SilentDelete(spec) = SilentDelete.run_message_action(&cx, "history", &mut m) else {
            panic!("expected a silent delete");
        };
        assert!(!spec.delete_original);
    }

    #[test]
    fn settings_shape_the_spec() {
        let mut s = settings();
        s.set("replacementText", SettingValue::Text("~~gone~~".into()));
        s.set("deleteDelay", SettingValue::Number(900.0));
        s.set("suppressNotifications", SettingValue::Bool(false));
        s.set("deleteOriginal", SettingValue::Bool(false));
        s.set("accentColor", SettingValue::Text("#00ff00".into()));
        let cx = Cx { me: Some(Id(9)), settings: &s };
        let mut m = msg(9);
        assert_eq!(SilentDelete.message_actions(&cx, &m)[0].accent, Some([0, 255, 0]));
        let ActionOutcome::SilentDelete(spec) = SilentDelete.run_message_action(&cx, "delete", &mut m) else {
            panic!("expected a silent delete");
        };
        assert_eq!(spec.replacement, "~~gone~~");
        assert_eq!(spec.delete_delay_ms, 900);
        assert!(!spec.suppress_notifications);
        assert!(!spec.delete_original);
        // An emptied replacement text falls back to the spacer placeholder.
        s.set("replacementText", SettingValue::Text(String::new()));
        let cx = Cx { me: Some(Id(9)), settings: &s };
        let ActionOutcome::SilentDelete(spec) = SilentDelete.run_message_action(&cx, "delete", &mut m) else {
            panic!("expected a silent delete");
        };
        assert_eq!(spec.replacement, "** **");
    }

    #[test]
    fn empty_edit_only_silently_deletes_when_enabled() {
        let mut s = settings();
        let cx = Cx { me: Some(Id(9)), settings: &s };
        let m = msg(9);
        assert!(SilentDelete.silent_delete_on_edit(&cx, &m, "").is_none());
        s.set("silentDeleteOnEmptyEdit", SettingValue::Bool(true));
        let cx = Cx { me: Some(Id(9)), settings: &s };
        assert!(SilentDelete.silent_delete_on_edit(&cx, &m, "still here").is_none());
        let spec = SilentDelete.silent_delete_on_edit(&cx, &m, "").expect("empty edit should delete");
        assert!(spec.delete_original);
        let mut deleted = msg(9);
        deleted.meta.deleted = true;
        assert!(SilentDelete.silent_delete_on_edit(&cx, &deleted, "").is_none());
    }
}
