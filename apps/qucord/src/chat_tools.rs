//! Channel tools from the channel and DM right-click menus:
//! - Silent Delete All: silently deletes every one of your messages in the
//!   channel (same replacement-then-delete flow as SilentDelete), at most two
//!   messages per second, by default 500 ms apart like Vencord's purgeInterval.
//! - Download Chat: walks the channel's whole history and saves it as one
//!   self-contained Discord-style HTML file.

use crate::app::Qucord;
use discord::model::{Id, Message};
use serde::Deserialize;
use serde_json::Value;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Minimum spacing between two silent deletions in Silent Delete All: two per second.
const MIN_PURGE_INTERVAL: Duration = Duration::from_millis(500);
/// Delay between two history pages while deleting (Vencord sleeps 100 ms).
const PAGE_GAP: Duration = Duration::from_millis(100);
const PAGE_SIZE: usize = 100;
const LIST_TAG: &str = "chat:purge:list";
const EXPORT_TAG: &str = "chat:export:page";

#[derive(Default)]
pub struct ChatTools {
    purge: Option<PurgeJob>,
    export: Option<ExportJob>,
}

struct PurgeJob {
    channel: Id,
    /// Your message ids found but not deleted yet, newest first.
    queue: VecDeque<Id>,
    /// Paging cursor: `before` of the next history page; `None` once history is exhausted.
    before: Option<Id>,
    scan_done: bool,
    scanning: bool,
    next_scan: Instant,
    /// The message currently being silently deleted.
    active: Option<Id>,
    /// Earliest start of the next silent delete.
    next_at: Instant,
    /// Spacing between silent deletes (>= 500 ms).
    interval: Duration,
    started: usize,
}

struct ExportJob {
    channel: Id,
    path: PathBuf,
    before: Option<Id>,
    scanning: bool,
    next_at: Instant,
    /// Newest-first pages as Discord sends them; sorted before rendering.
    messages: Vec<Message>,
}

/// The SilentDelete settings in effect (the plugin's if it's enabled, else the defaults).
/// The SilentDelete plugin's settings, as a delete spec for each message.
fn purge_spec(q: &Qucord) -> qucord::SilentDeleteSpec {
    let entry = q.qucord.enabled("SilentDelete");
    let raw = entry.map_or_else(|| "** **".to_string(), |e| e.settings.text("replacementText"));
    let replacement = if raw.is_empty() { "** **".to_string() } else { raw };
    let delay = entry.map_or(200.0, |e| e.settings.number("deleteDelay")).clamp(0.0, 5000.0) as u64;
    let suppress = entry.is_none_or(|e| e.settings.bool("suppressNotifications"));
    let delete_original = entry.is_none_or(|e| e.settings.bool("deleteOriginal"));
    qucord::SilentDeleteSpec { replacement, delete_delay_ms: delay, suppress_notifications: suppress, delete_original }
}

/// Gap between two messages of a Silent Delete All run (at most 2 per
/// second, the user's purgeInterval clamped to 500 ms..5 s).
fn purge_interval(q: &Qucord) -> Duration {
    let entry = q.qucord.enabled("SilentDelete");
    let interval_ms = entry.map_or(500.0, |e| e.settings.number("purgeInterval")).clamp(500.0, 5000.0) as u64;
    Duration::from_millis(interval_ms)
}

fn history_path(channel: Id, before: Option<Id>) -> String {
    match before {
        Some(b) => format!("/channels/{channel}/messages?limit={PAGE_SIZE}&before={b}"),
        None => format!("/channels/{channel}/messages?limit={PAGE_SIZE}"),
    }
}

fn last_message_id(page: &[Value]) -> Option<Id> {
    page.last()
        .and_then(|v| v.get("id"))
        .and_then(Value::as_str)
        .and_then(|s| s.parse::<u64>().ok())
        .map(Id)
}

impl Qucord {
    /// Right-click → "Silent Delete All": silently deletes all your messages
    /// in `channel`, two per second at most.
    pub fn start_silent_delete_all(&mut self, channel: Id) {
        let channel = channel;
        let interval = purge_interval(self);
        let now = Instant::now();
        self.chat_tools.purge = Some(PurgeJob {
            channel,
            queue: VecDeque::new(),
            before: None,
            scan_done: false,
            scanning: false,
            next_scan: now,
            active: None,
            next_at: now,
            interval: interval.max(MIN_PURGE_INTERVAL),
            started: 0,
        });
        // A leftover export mustn't feed on this job's answers.
        self.api_take(LIST_TAG);
        self.ctx.request_repaint();
    }

    /// Right-click → "Download Chat": asks where to save, then walks the
    /// whole history and writes a Discord-style HTML file.
    pub fn start_chat_export(&mut self, channel: Id) {
        let Some(c) = self.store.channels.get(&channel) else { return };
        let label = crate::store::Store::channel_label(c);
        let file = format!("{}_chat.html", safe_file_stem(&label));
        let Some(path) = rfd::FileDialog::new()
            .set_title(crate::i18n::tr("Save Chat"))
            .set_file_name(&file)
            .add_filter("HTML", &["html"])
            .save_file()
        else {
            return;
        };
        let now = Instant::now();
        self.chat_tools.export = Some(ExportJob { channel, path, before: None, scanning: false, next_at: now, messages: Vec::new() });
        self.api_take(EXPORT_TAG);
        self.ctx.request_repaint();
    }

    /// Advances the Silent Delete All and Download Chat jobs; called every frame.
    pub fn chat_tools_tick(&mut self) {
        self.purge_tick();
        self.export_tick();
    }

    fn purge_tick(&mut self) {
        let Some(mut job) = self.chat_tools.purge.take() else { return };
        let now = Instant::now();
        // ---- history scan (one page at a time, 100 ms apart at most) ----
        if job.scanning {
            if let Some(result) = self.api_take(LIST_TAG) {
                job.scanning = false;
                match result {
                    Ok(Value::Array(items)) => {
                        if let Some(me) = self.store.me_id() {
                            for v in &items {
                                let mine = v.get("author").and_then(|a| a.get("id")).and_then(Value::as_str).and_then(|s| s.parse::<u64>().ok()).is_some_and(|id| Id(id) == me);
                                let id = v.get("id").and_then(Value::as_str).and_then(|s| s.parse::<u64>().ok()).map(Id);
                                if mine {
                                    if let Some(id) = id {
                                        job.queue.push_back(id);
                                    }
                                }
                            }
                        }
                        if items.len() < PAGE_SIZE {
                            job.scan_done = true;
                            job.before = None;
                        } else {
                            job.before = last_message_id(&items);
                            if job.before.is_none() {
                                job.scan_done = true;
                            }
                            job.next_scan = now + PAGE_GAP;
                        }
                    }
                    Ok(_) => {
                        log::warn!("silent delete all: history answer wasn't a list");
                        job.scan_done = true;
                    }
                    Err(e) => {
                        log::warn!("silent delete all: couldn't list messages: {e}");
                        self.toast(crate::i18n::trf("Couldn't silently delete: {e}", &[("e", &e)]), true);
                        if job.started == 0 {
                            return;
                        }
                        job.scan_done = true;
                    }
                }
            }
        }
        // ---- deletion step: one silent delete at a time, `interval` apart ----
        if let Some(active) = job.active {
            let busy = self.silent_delete_queue.iter().any(|j| j.channel == job.channel && j.original == active);
            if busy {
                self.ctx.request_repaint_after(Duration::from_millis(50));
                self.chat_tools.purge = Some(job);
                return;
            }
            job.active = None;
            job.next_at = job.next_at.max(now);
        }
        if job.active.is_none() && now >= job.next_at {
            if let Some(msg) = job.queue.pop_front() {
                if self.store.message(job.channel, msg).is_some_and(|m| m.meta.deleted) {
                    // Already gone in this client (MessageLogger keeps deletions): skip.
                } else {
                    let spec = purge_spec(self);
                    self.queue_silent_delete(job.channel, msg, spec);
                    job.active = Some(msg);
                    job.started += 1;
                    job.next_at = now + job.interval;
                }
            }
        }
        // ---- start the next page when the queue is empty ----
        if job.active.is_none() && job.queue.is_empty() && !job.scan_done && !job.scanning && now >= job.next_scan {
            let path = history_path(job.channel, job.before);
            self.api(LIST_TAG, reqwest::Method::GET, path, None);
            job.scanning = true;
        }
        // ---- done? ----
        if job.scan_done && !job.scanning && job.queue.is_empty() && job.active.is_none() {
            let n = job.started;
            self.toast(crate::i18n::trf("Silently deleted {n} message(s).", &[("n", &n)]), false);
            return;
        }
        // Wake for the next paced step (or when a REST answer is due).
        let mut wake = job.next_at.saturating_duration_since(now);
        if !job.scanning && job.active.is_none() && job.queue.is_empty() && !job.scan_done {
            wake = wake.min(job.next_scan.saturating_duration_since(now));
        }
        if job.scanning || job.active.is_some() {
            wake = wake.min(Duration::from_millis(100));
        }
        self.ctx.request_repaint_after(wake.max(Duration::from_millis(16)));
        self.chat_tools.purge = Some(job);
    }

    fn export_tick(&mut self) {
        let Some(mut job) = self.chat_tools.export.take() else { return };
        let now = Instant::now();
        if job.scanning {
            if let Some(result) = self.api_take(EXPORT_TAG) {
                job.scanning = false;
                match result {
                    Ok(Value::Array(items)) => {
                        let count = items.len();
                        for v in &items {
                            if let Ok(m) = Message::deserialize(v) {
                                job.messages.push(m);
                            }
                        }
                        if count < PAGE_SIZE {
                            let path = job.path.clone();
                            let result = self.write_chat_export(&job.channel, &mut job.messages, &path);
                            match result {
                                Ok(n) => self.toast(crate::i18n::trf("Saved {n} messages to {path}", &[("n", &n), ("path", &path.display())]), false),
                                Err(e) => self.toast(crate::i18n::trf("Couldn't save the chat: {e}", &[("e", &e)]), true),
                            }
                            return;
                        }
                        job.before = last_message_id(&items);
                        if job.before.is_none() {
                            let path = job.path.clone();
                            match self.write_chat_export(&job.channel, &mut job.messages, &path) {
                                Ok(n) => self.toast(crate::i18n::trf("Saved {n} messages to {path}", &[("n", &n), ("path", &path.display())]), false),
                                Err(e) => self.toast(crate::i18n::trf("Couldn't save the chat: {e}", &[("e", &e)]), true),
                            }
                            return;
                        }
                        job.next_at = now + PAGE_GAP;
                    }
                    Ok(_) => {
                        self.toast(crate::i18n::tr("Couldn't save the chat: unexpected answer from Discord.").to_string(), true);
                        return;
                    }
                    Err(e) => {
                        self.toast(crate::i18n::trf("Couldn't save the chat: {e}", &[("e", &e)]), true);
                        return;
                    }
                }
            }
        }
        if !job.scanning && now >= job.next_at {
            let path = history_path(job.channel, job.before);
            self.api(EXPORT_TAG, reqwest::Method::GET, path, None);
            job.scanning = true;
        }
        let wake = if job.scanning { Duration::from_millis(100) } else { job.next_at.saturating_duration_since(now).max(Duration::from_millis(16)) };
        self.ctx.request_repaint_after(wake);
        self.chat_tools.export = Some(job);
    }

    fn write_chat_export(&self, channel: &Id, messages: &mut Vec<Message>, path: &std::path::Path) -> Result<usize, String> {
        messages.sort_by_key(|m| m.id.0);
        messages.dedup_by_key(|m| m.id);
        let cname = self.store.channels.get(channel).map(crate::store::Store::channel_label).unwrap_or_else(|| "chat".into());
        let gname = self.store.channels.get(channel).and_then(|c| c.guild_id).and_then(|g| self.store.guilds.get(&g)).map(|g| g.guild.name.clone());
        let me = self.store.me_id();
        let html = chat_html(&cname, gname.as_deref(), messages, me);
        std::fs::write(path, html).map_err(|e| e.to_string())?;
        Ok(messages.len())
    }
}

/// A file-name-safe stem ("My Channel" → "My Channel"; punctuation → "_").
pub fn safe_file_stem(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ' ') { c } else { '_' })
        .collect();
    let trimmed = cleaned.trim().trim_matches('_').trim();
    if trimmed.is_empty() { "chat".into() } else { trimmed.chars().take(60).collect() }
}

fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

/// Turn (already escaped) text into links for http(s) URLs.
fn linkify(escaped: &str) -> String {
    let mut out = String::with_capacity(escaped.len() + 32);
    let mut rest = escaped;
    while let Some(at) = rest.find("https://").or_else(|| rest.find("http://")) {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        let end = tail.find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"')).unwrap_or(tail.len());
        let mut url = &tail[..end];
        // Sentence punctuation stays outside the link.
        while let Some(last) = url.chars().last() {
            if matches!(last, '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']') {
                url = &url[..url.len() - last.len_utf8()];
            } else {
                break;
            }
        }
        let trail = &tail[url.len()..];
        if url.len() > "https://".len() {
            out.push_str(&format!("<a href=\"{url}\" target=\"_blank\" rel=\"noreferrer\">{url}</a>"));
        } else {
            out.push_str(url);
        }
        rest = trail;
    }
    out.push_str(rest);
    out
}

/// Discord-lite markdown on plain (unescaped) text: code blocks, inline code,
/// bold, strikethrough, block quotes, links and newlines.
pub fn format_content(raw: &str) -> String {
    let mut out = String::new();
    let mut rest = raw;
    while let Some(at) = rest.find("```") {
        let (before, after) = rest.split_at(at);
        out.push_str(&format_inline(before));
        let after = &after[3..];
        match after.find("```") {
            Some(end) => {
                let block = &after[..end];
                // Drop an optional language line on the opening fence.
                let body = match block.find('\n') {
                    Some(nl) if !block[..nl].trim().is_empty() && block[..nl].trim().chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '_' | '#')) => &block[nl + 1..],
                    _ => block,
                };
                out.push_str("<pre><code>");
                out.push_str(&esc(body.trim_end_matches('\n')));
                out.push_str("</code></pre>");
                rest = &after[end + 3..];
            }
            None => {
                out.push_str(&esc(after));
                rest = "";
            }
        }
    }
    out.push_str(&format_inline(rest));
    out
}

fn format_inline(raw: &str) -> String {
    let mut out = String::new();
    let mut lines: Vec<&str> = raw.split('\n').collect();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        if let Some(quote) = line.strip_prefix("> ") {
            let mut quoted = vec![esc(quote)];
            i += 1;
            while i < lines.len() {
                if let Some(q) = lines[i].strip_prefix("> ") {
                    quoted.push(esc(q));
                    i += 1;
                } else {
                    break;
                }
            }
            out.push_str("<blockquote>");
            out.push_str(&quote_markup(&quoted.join("\n")));
            out.push_str("</blockquote>");
            if i < lines.len() {
                out.push('\n');
            }
            continue;
        }
        out.push_str(&quote_markup(&esc(line)));
        i += 1;
        if i < lines.len() {
            out.push('\n');
        }
    }
    lines.clear();
    out
}

/// Bold, strikethrough and inline code on an already escaped line.
fn quote_markup(escaped: &str) -> String {
    let mut out = String::new();
    let parts: Vec<&str> = escaped.split('`').collect();
    for (i, part) in parts.iter().enumerate() {
        if i % 2 == 1 && i + 1 < parts.len() {
            out.push_str("<code>");
            out.push_str(part);
            out.push_str("</code>");
            continue;
        }
        if i % 2 == 1 {
            // Unpaired backtick: keep it.
            out.push('`');
        }
        let mut s = linkify(part);
        s = pair_markup(&s, "**", "strong");
        s = pair_markup(&s, "~~", "del");
        s = pair_markup(&s, "||", "span class=\"spoiler\"");
        s = pair_markup(&s, "*", "em");
        out.push_str(&s);
    }
    out
}

/// Wrap every `open ... close` pair in `tag`. For "span class=..." the closing tag is `span`.
fn pair_markup(s: &str, marker: &str, tag: &str) -> String {
    let close = if tag.contains(' ') { tag.split(' ').next().unwrap_or(tag) } else { tag };
    let open = format!("<{tag}>");
    let close = format!("</{close}>");
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(a) = rest.find(marker) {
        let after = &rest[a + marker.len()..];
        // For a single "*" don't match the "**" left over or empty pairs.
        if marker == "*" && (after.starts_with('*') || after.is_empty() || after.starts_with(char::is_whitespace)) {
            out.push_str(&rest[..a + 1]);
            rest = &rest[a + 1..];
            continue;
        }
        match after.find(marker) {
            Some(b) if b > 0 => {
                out.push_str(&rest[..a]);
                out.push_str(&open);
                out.push_str(&after[..b]);
                out.push_str(&close);
                rest = &after[b + marker.len()..];
            }
            _ => {
                out.push_str(&rest[..a + marker.len()]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

fn author_color(id: u64) -> &'static str {
    const COLORS: [&str; 8] = ["#f23f43", "#f0b232", "#23a55a", "#00a8fc", "#5865f2", "#eb459e", "#f47c1c", "#9b84ff"];
    COLORS[(id % COLORS.len() as u64) as usize]
}

fn format_time(iso: &str) -> String {
    match chrono::DateTime::parse_from_rfc3339(iso) {
        Ok(t) => t.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string(),
        Err(_) => iso.to_string(),
    }
}

/// The Discord-style, self-contained HTML of a chat.
pub fn chat_html(channel: &str, guild: Option<&str>, messages: &[Message], me: Option<Id>) -> String {
    let title = match guild {
        Some(g) => format!("#{channel} · {g}"),
        None => channel.to_string(),
    };
    let exported = chrono::Local::now().format("%Y-%m-%d %H:%M").to_string();
    let mut body = String::new();
    for m in messages {
        let author = crate::streamer::name(&m.author);
        let color = match Some(m.author.id) {
            id if id == me => "#f47c1c",
            _ => author_color(m.author.id.0),
        };
        let img = m.author.avatar_url(64).unwrap_or_else(|| "https://cdn.discordapp.com/embed/avatars/0.png".into());
        let time = format_time(&m.timestamp);
        let edited = m.edited_timestamp.as_ref().map(|_| " <span class=\"edited\">(edited)</span>").unwrap_or_default();
        // Regular user messages (0) and replies (19) have an avatar and a
        // header; the system kinds are shown as a short grey line.
        let system = !matches!(m.kind, 0 | 19 | 20 | 21);
        body.push_str("<div class=\"message");
        if system {
            body.push_str(" system");
        }
        body.push_str("\">");
        if !system {
            body.push_str(&format!("<img class=\"avatar\" src=\"{}\" alt=\"\" loading=\"lazy\">", esc(&img)));
        }
        body.push_str("<div class=\"main\">");
        if !system {
            body.push_str(&format!(
                "<div class=\"head\"><span class=\"author\" style=\"color:{color}\">{}</span><span class=\"time\">{time}</span>{edited}</div>",
                esc(&author)
            ));
        }
        if m.message_reference.is_some() {
            let reply = m.referenced_message.as_deref();
            let who = reply.map(|r| crate::streamer::name(&r.author).into_owned()).unwrap_or_else(|| "a message".into());
            let snip: String = reply.map(|r| r.content.chars().take(90).collect()).unwrap_or_default();
            body.push_str(&format!(
                "<div class=\"reply\"><span class=\"reply-line\"></span><span class=\"reply-who\">@{}</span> {}</div>",
                esc(&who),
                esc(&snip)
            ));
        }
        if !m.content.is_empty() {
            body.push_str("<div class=\"content\">");
            body.push_str(&format_content(&m.content));
            body.push_str("</div>");
        }
        for a in &m.attachments {
            let is_img = a.content_type.as_deref().is_some_and(|t| t.starts_with("image/")) || a.filename.to_ascii_lowercase().ends_with(".png") || a.filename.to_ascii_lowercase().ends_with(".jpg") || a.filename.to_ascii_lowercase().ends_with(".jpeg") || a.filename.to_ascii_lowercase().ends_with(".gif") || a.filename.to_ascii_lowercase().ends_with(".webp");
            if is_img {
                body.push_str(&format!("<div class=\"attachment\"><a href=\"{}\" target=\"_blank\" rel=\"noreferrer\"><img src=\"{}\" alt=\"{}\" loading=\"lazy\"></a></div>", esc(&a.url), esc(&a.url), esc(&a.filename)));
            } else {
                body.push_str(&format!(
                    "<div class=\"attachment file\"><a href=\"{}\" target=\"_blank\" rel=\"noreferrer\">{} <span class=\"size\">({} KB)</span></a></div>",
                    esc(&a.url),
                    esc(&a.filename),
                    a.size / 1024
                ));
            }
        }
        for e in &m.embeds {
            let border = e.color.map(|c| format!("#{:06x}", c & 0xffffff)).unwrap_or_else(|| "#4f545c".into());
            body.push_str(&format!("<div class=\"embed\" style=\"border-left-color:{border}\">"));
            if let Some(a) = &e.author {
                body.push_str(&format!("<div class=\"embed-author\">{}</div>", esc(&a.name)));
            }
            if let Some(t) = &e.title {
                match &e.url {
                    Some(url) if url.starts_with("http") => body.push_str(&format!("<div class=\"embed-title\"><a href=\"{}\" target=\"_blank\" rel=\"noreferrer\">{}</a></div>", esc(url), esc(t))),
                    _ => body.push_str(&format!("<div class=\"embed-title\">{}</div>", esc(t))),
                }
            }
            if let Some(d) = &e.description {
                body.push_str(&format!("<div class=\"embed-desc\">{}</div>", format_content(d)));
            }
            for f in &e.fields {
                body.push_str(&format!("<div class=\"embed-field\"><div class=\"embed-field-name\">{}</div><div>{}</div></div>", esc(&f.name), esc(&f.value)));
            }
            if let Some(img) = &e.image {
                body.push_str(&format!("<div class=\"attachment\"><img src=\"{}\" alt=\"\" loading=\"lazy\"></div>", esc(&img.url)));
            }
            if let Some(f) = &e.footer {
                body.push_str(&format!("<div class=\"embed-footer\">{}</div>", esc(&f.text)));
            }
            body.push_str("</div>");
        }
        for s in &m.sticker_items {
            body.push_str(&format!("<div class=\"sticker\">[Sticker: {}]</div>", esc(&s.name)));
        }
        body.push_str("</div></div>\n");
    }
    let count = messages.len();
    format!(
        r##"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{title}</title>
<style>
:root {{ color-scheme: dark; }}
* {{ box-sizing: border-box; }}
body {{ margin: 0; background: #313338; color: #dbdee1; font-family: "gg sans", "Segoe UI", Roboto, Helvetica, Arial, sans-serif; font-size: 15px; line-height: 1.45; }}
header {{ position: sticky; top: 0; z-index: 2; display: flex; align-items: center; gap: 10px; padding: 14px 20px; background: #2b2d31; border-bottom: 1px solid #1e1f22; }}
header .hash {{ color: #80848e; font-size: 22px; }}
header h1 {{ margin: 0; font-size: 17px; color: #f2f3f5; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }}
header .guild {{ color: #949ba4; font-size: 13px; }}
header .meta {{ margin-left: auto; color: #949ba4; font-size: 12px; white-space: nowrap; }}
.chat {{ max-width: 980px; margin: 0 auto; padding: 18px 12px 60px; }}
.message {{ display: flex; gap: 14px; padding: 6px 12px; margin-top: 10px; border-radius: 6px; }}
.message:hover {{ background: #2e3035; }}
.message .avatar {{ width: 40px; height: 40px; border-radius: 50%; flex: none; background: #1e1f22; }}
.message .main {{ min-width: 0; flex: 1; }}
.message .head {{ display: flex; align-items: baseline; gap: 8px; flex-wrap: wrap; }}
.author {{ font-weight: 600; font-size: 15px; }}
.time, .edited {{ color: #949ba4; font-size: 12px; }}
.system {{ color: #949ba4; font-size: 14px; margin-top: 4px; }}
.content {{ white-space: pre-wrap; overflow-wrap: anywhere; color: #dbdee1; }}
.content a, .embed a, .attachment a {{ color: #00a8fc; text-decoration: none; }}
.content a:hover, .embed a:hover, .attachment a:hover {{ text-decoration: underline; }}
code {{ background: #1e1f22; padding: 1px 4px; border-radius: 4px; font-family: Consolas, "Courier New", monospace; font-size: 13.5px; }}
pre {{ background: #2b2d31; border: 1px solid #1e1f22; border-radius: 6px; padding: 10px 12px; overflow-x: auto; margin: 6px 0; }}
pre code {{ background: none; padding: 0; }}
blockquote {{ margin: 4px 0; padding: 0 0 0 10px; border-left: 4px solid #4f545c; color: #c4c9ce; }}
.spoiler {{ background: #1e1f22; color: #1e1f22; border-radius: 3px; padding: 0 2px; }}
.spoiler:hover {{ color: inherit; }}
.reply {{ display: flex; align-items: center; gap: 6px; margin: 2px 0 4px; font-size: 13px; color: #b5bac1; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }}
.reply-line {{ width: 24px; height: 12px; border-left: 2px solid #4f545c; border-top: 2px solid #4f545c; border-top-left-radius: 6px; flex: none; }}
.reply-who {{ font-weight: 600; color: #dbdee1; }}
.attachment {{ margin-top: 6px; }}
.attachment img {{ max-width: min(480px, 100%); max-height: 420px; border-radius: 8px; display: block; background: #1e1f22; }}
.attachment.file a {{ display: inline-block; padding: 10px 12px; border: 1px solid #1e1f22; border-radius: 6px; background: #2b2d31; }}
.attachment .size {{ color: #949ba4; font-size: 12px; }}
.embed {{ margin-top: 6px; max-width: 520px; background: #2b2d31; border-left: 4px solid #4f545c; border-radius: 4px; padding: 8px 12px; }}
.embed-author, .embed-footer {{ font-size: 12px; color: #b5bac1; }}
.embed-title {{ font-weight: 600; color: #f2f3f5; margin: 2px 0; }}
.embed-desc {{ font-size: 14px; color: #dbdee1; white-space: pre-wrap; }}
.embed-field {{ margin-top: 4px; font-size: 13.5px; }}
.embed-field-name {{ font-weight: 600; color: #f2f3f5; }}
.embed .attachment img {{ max-width: 100%; margin-top: 6px; }}
.sticker {{ margin-top: 4px; color: #b5bac1; font-size: 13px; }}
.empty {{ color: #949ba4; text-align: center; padding: 60px 0; }}
</style>
</head>
<body>
<header>
<span class="hash">#</span>
<h1>{title_plain}</h1>
{guild_html}
<span class="meta">{count} messages · exported {exported}</span>
</header>
<main class="chat">
{body_html}{empty}
</main>
</body>
</html>
"##,
        title = esc(&title),
        title_plain = esc(channel),
        guild_html = guild.map(|g| format!("<span class=\"guild\">{}</span>", esc(g))).unwrap_or_default(),
        count = count,
        exported = esc(&exported),
        body_html = body,
        empty = if count == 0 { "<div class=\"empty\">No messages in this chat.</div>" } else { "" },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_html_and_keeps_links_safe() {
        let html = format_content("<script>alert(1)</script> & **bold** https://example.com/a?x=1&y=2.");
        assert!(!html.contains("<script>"));
        assert!(html.contains("&lt;script&gt;"));
        assert!(html.contains("<strong>bold</strong>"));
        assert!(html.contains("href=\"https://example.com/a?x=1&amp;y=2\""));
        assert!(html.contains("</a>."));
    }

    #[test]
    fn formats_code_blocks_and_quotes() {
        let html = format_content("hello `code` and\n> quoted **line**\n```rust\nfn main() {}\n```");
        assert!(html.contains("<code>code</code>"));
        assert!(html.contains("<blockquote>quoted <strong>line</strong></blockquote>"));
        assert!(html.contains("<pre><code>fn main() {}</code></pre>"));
    }

    #[test]
    fn file_names_are_safe() {
        assert_eq!(safe_file_stem("general"), "general");
        assert_eq!(safe_file_stem("a/b:c*d"), "a_b_c_d");
        assert_eq!(safe_file_stem("???"), "chat");
    }

    #[test]
    fn html_contains_channel_header_and_messages() {
        let mut m = Message { id: Id(1), channel_id: Id(2), content: "hello <world>".into(), timestamp: "2026-12-24T10:00:00+00:00".into(), ..Default::default() };
        m.author.id = Id(9);
        m.author.username = "kai".into();
        let html = chat_html("general", Some("Rust Lounge"), &[m], Some(Id(9)));
        assert!(html.contains("<h1>general</h1>"));
        assert!(html.contains("Rust Lounge"));
        assert!(html.contains("hello &lt;world&gt;"));
        assert!(html.contains("1 messages"));
        assert!(html.contains("#f47c1c"));
    }
}
