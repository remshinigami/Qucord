//! Login screen: Qucord's own native sign-in card, purple and orange like the
//! installer, talking to Discord directly (`discord::auth`). No web page is
//! loaded for it: the only embedded view is the captcha widget, when Discord
//! asks for one, placed over the card's challenge slot.
//!
//! The notice bar above (Discord ended a session, "Log in to add an account")
//! is the same as before, with its ×.

use crate::app::Qucord;
use crate::ui::gradient;
use eframe::egui::{self, pos2, vec2, Align, Align2, Color32, CentralPanel, CursorIcon, FontId, Frame, Id, Key, Margin, Painter, Pos2, Rect, Response, RichText, Sense, Stroke, TextEdit, Ui};
use std::time::Duration;

/// Discord's notice bar: 36 px, 14 px medium text, centred.
const NOTICE: f32 = 36.0;

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgba_premultiplied((hex >> 16) as u8, (hex >> 8) as u8, hex as u8, 255)
}

fn alpha(hex: u32, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied((hex >> 16) as u8, (hex >> 8) as u8, hex as u8, a)
}

// The launcher's palette: orange for the action, purple into orange for the
// brand line, the same dark surfaces.
const PURPLE: Color32 = rgb(0x6a5cff);
const ORANGE: Color32 = rgb(0xf74c00);
const ORANGE_LIGHT: Color32 = rgb(0xff7a33);
const ORANGE_TOP: Color32 = rgb(0xff6a1f);
const ORANGE_BOTTOM: Color32 = rgb(0xe54700);
const CARD: Color32 = rgb(0x191524);
const CARD_BORDER: Color32 = rgb(0x332c48);
const FIELD: Color32 = rgb(0x0e0c15);
const FIELD_BORDER: Color32 = rgb(0x2c2740);
const TEXT: Color32 = rgb(0xf2f3f5);
const TEXT_SOFT: Color32 = rgb(0xb5bac1);
const HINT: Color32 = rgb(0x6d6f78);
const ERROR_TEXT: Color32 = Color32::from_rgb(0xff, 0xb4, 0xb4);

/// Purple → magenta → orange, the brand line used on the card's top edge and badge.
const BRAND: [(f32, Color32); 3] = [(0.0, PURPLE), (0.55, rgb(0xb14bff)), (1.0, ORANGE)];

impl Qucord {
    pub fn login_ui(&mut self, ctx: &egui::Context) {
        let t = self.theme.clone();
        self.login.webview_rect = None;
        let adding = self.adding_account && self.login.notice.is_none();
        let notice = self.login.notice.clone().or_else(|| adding.then(|| crate::i18n::tr("Log in to add an account").to_string()));
        let mut offset_y = 0.0_f32;
        CentralPanel::default().frame(Frame::none().fill(rgb(0x0f0e14))).show(ctx, |ui| {
            let area = ui.max_rect();
            paint_backdrop(ui.painter(), area);
            if let Some(text) = notice {
                // (A long notice wraps, and the bar grows to fit it.)
                let galley = ui.painter().layout(text, crate::style::medium(14.0), Color32::WHITE, (area.width() - 2.0 * NOTICE).max(100.0));
                let bar = Rect::from_min_size(area.min, vec2(area.width(), NOTICE.max(galley.size().y + 18.0)));
                offset_y = bar.height() * 0.5;
                ui.painter().rect_filled(bar, 0.0, if adding { t.accent } else { t.danger });
                let text_rect = Align2::CENTER_CENTER.anchor_size(bar.center(), galley.size());
                ui.painter().galley(text_rect.min, galley, Color32::WHITE);
                let close = Rect::from_center_size(pos2(bar.right() - NOTICE / 2.0, bar.center().y), vec2(24.0, 24.0));
                let b = ui.interact(close, Id::new("login_notice_close"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
                let c = if b.hovered() { Color32::WHITE } else { crate::style::rgba(255, 255, 255, 200) };
                let (m, h) = (ui.painter().round_pos_to_pixels(close.center()), 4.5);
                ui.painter().line_segment([m + vec2(-h, -h), m + vec2(h, h)], Stroke::new(1.5_f32, c));
                ui.painter().line_segment([m + vec2(-h, h), m + vec2(h, -h)], Stroke::new(1.5_f32, c));
                if b.clicked() {
                    if self.adding_account {
                        self.cancel_add_account();
                    } else {
                        self.login.notice = None;
                    }
                }
            }
        });
        if self.screen != crate::app::Screen::Login {
            return;
        }
        let screen = ctx.screen_rect();
        let card_w = 420.0_f32.min(screen.width() - 24.0);
        egui::Area::new(Id::new("login_card"))
            .order(egui::Order::Foreground)
            .anchor(Align2::CENTER_CENTER, vec2(0.0, offset_y))
            .show(ctx, |ui| {
                // Fades and settles into place on open, and again whenever
                // the card moves to another step (password → code → check).
                let step = if self.login.mfa.is_some() { 1 } else if self.login.captcha.is_some() { 2 } else { 0 };
                crate::ui::motion::tag(ui, crate::ui::motion::Motion::Auto, step);
                // A soft drop shadow, then the card itself.
                Frame::none()
                    .fill(CARD)
                    .rounding(20.0)
                    .stroke(Stroke::new(1.0_f32, CARD_BORDER))
                    .inner_margin(Margin::same(30.0))
                    .show(ui, |ui| {
                        ui.set_width(card_w - 60.0);
                        self.login_card(ui);
                    });
            });
        if self.demo && crate::diagnostics::dev_var("QUCORD_DEV_VIEW").as_deref() == Ok("login-done") {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
    }

    fn login_card(&mut self, ui: &mut Ui) {
        let width = ui.available_width();
        let (bar, _) = ui.allocate_exact_size(vec2(width, 3.0), Sense::hover());
        gradient::rounded_rect(ui.painter(), bar, 1.5, 90.0, &BRAND);
        ui.add_space(22.0);
        let (head, _) = ui.allocate_exact_size(vec2(width, 136.0), Sense::hover());
        let p = ui.painter();
        let cx = head.center().x;
        let badge = Rect::from_center_size(pos2(cx, head.top() + 34.0), vec2(64.0, 64.0));
        p.circle_filled(badge.center(), 48.0, alpha(0x7a52ff, 24));
        gradient::rounded_rect(p, badge, 18.0, 155.0, &BRAND);
        p.text(badge.center() + vec2(0.0, -2.0), Align2::CENTER_CENTER, "Q", crate::style::bold_font(36.0), Color32::WHITE);
        p.text(pos2(cx, head.top() + 92.0), Align2::CENTER_CENTER, "Qucord", crate::style::bold_font(27.0), TEXT);
        let subtitle = if self.login.mfa.is_some() {
            crate::i18n::tr("Two-factor authentication")
        } else if self.login.captcha.is_some() {
            crate::i18n::tr("Verification")
        } else {
            crate::i18n::tr("Log in with your Discord account")
        };
        p.text(pos2(cx, head.top() + 120.0), Align2::CENTER_CENTER, subtitle, FontId::proportional(14.0), TEXT_SOFT);
        ui.add_space(8.0);
        if self.login.mfa.is_some() {
            self.mfa_step(ui);
        } else if self.login.captcha.is_some() {
            self.captcha_step(ui);
        } else {
            self.password_step(ui);
        }
    }

    fn password_step(&mut self, ui: &mut Ui) {
        let mut submit = false;
        field_label(ui, crate::i18n::tr("Email or Phone Number"));
        let (resp, _) = text_field(ui, Id::new("login_email"), &mut self.login.login, "name@example.com", false, &mut self.login.focus_login, 0.0, 15.5, 128);
        if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            submit = true;
        }
        ui.add_space(12.0);
        field_label(ui, crate::i18n::tr("Password"));
        let (resp, rect) = text_field(ui, Id::new("login_password"), &mut self.login.password, crate::i18n::tr("Your password"), !self.login.show_password, &mut self.login.focus_password, 62.0, 15.5, 256);
        if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            submit = true;
        }
        let eye = Rect::from_min_max(pos2(rect.right() - 62.0, rect.top() + 1.0), pos2(rect.right() - 6.0, rect.bottom() - 1.0));
        let er = ui.interact(eye, Id::new("login_eye"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        let eye_label = if self.login.show_password { crate::i18n::tr("Hide") } else { crate::i18n::tr("Show") };
        ui.painter().text(eye.center(), Align2::CENTER_CENTER, eye_label, crate::style::medium(12.5), if er.hovered() { Color32::WHITE } else { ORANGE_LIGHT });
        if er.clicked() {
            self.login.show_password = !self.login.show_password;
            self.login.focus_password = true;
        }
        if let Some(e) = self.login.error.clone() {
            ui.add_space(14.0);
            error_box(ui, &e);
        }
        ui.add_space(20.0);
        let time = ui.input(|i| i.time) as f32;
        if primary_button(ui, Id::new("login_submit"), crate::i18n::tr("Log In"), self.login.busy, time).clicked() {
            submit = true;
        }
        if submit && !self.login.busy {
            self.submit_login(None);
        }
        if self.login.busy {
            ui.ctx().request_repaint_after(Duration::from_millis(16));
        }
    }

    fn mfa_step(&mut self, ui: &mut Ui) {
        let Some(challenge) = self.login.mfa.clone() else { return };
        let methods: Vec<discord::auth::MfaMethod> = [discord::auth::MfaMethod::Totp, discord::auth::MfaMethod::Sms, discord::auth::MfaMethod::Backup]
            .into_iter()
            .filter(|m| challenge.allows(*m))
            .collect();
        let mut method = self
            .login
            .mfa_method
            .filter(|m| challenge.allows(*m))
            .or_else(|| methods.first().copied())
            .unwrap_or(discord::auth::MfaMethod::Totp);
        self.login.mfa_method = Some(method);
        let width = ui.available_width();
        if methods.len() > 1 {
            let gap = 6.0_f32;
            let pw = (width - gap * (methods.len() - 1) as f32) / methods.len() as f32;
            let mut picked = None;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for m in &methods {
                    let (r, _) = ui.allocate_exact_size(vec2(pw, 34.0), Sense::hover());
                    let ix = match m {
                        discord::auth::MfaMethod::Totp => 0,
                        discord::auth::MfaMethod::Sms => 1,
                        discord::auth::MfaMethod::Backup => 2,
                    };
                    let on = *m == method;
                    let resp = ui.interact(r, Id::new(("login_mfa_tab", ix)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
                    if on {
                        gradient::rounded_rect(ui.painter(), r, 9.0, 180.0, &[(0.0, rgb(0x3a2a66)), (1.0, rgb(0x2a1e48))]);
                        ui.painter().rect_stroke(r, 9.0, Stroke::new(1.0_f32, ORANGE));
                    } else {
                        ui.painter().rect(r, 9.0, Color32::TRANSPARENT, Stroke::new(1.0_f32, if resp.hovered() { rgb(0x4b3f6a) } else { FIELD_BORDER }));
                    }
                    ui.painter().text(r.center(), Align2::CENTER_CENTER, method_name(*m), crate::style::medium(12.5), if on { Color32::WHITE } else { TEXT_SOFT });
                    if resp.clicked() && !on {
                        picked = Some(*m);
                    }
                }
            });
            if let Some(m) = picked {
                method = m;
                self.login.mfa_method = Some(m);
                self.login.code.clear();
                self.login.sms_sent = false;
                self.login.error = None;
                self.login.focus_code = true;
            }
            ui.add_space(16.0);
        }
        let desc = match method {
            discord::auth::MfaMethod::Totp => crate::i18n::tr("Enter the 6-digit code from your authenticator app.").to_string(),
            discord::auth::MfaMethod::Sms => {
                if self.login.sms_sent {
                    crate::i18n::tr("Enter the 6-digit code we sent to your phone.").to_string()
                } else {
                    crate::i18n::tr("We'll text you a 6-digit code to confirm it's you.").to_string()
                }
            }
            discord::auth::MfaMethod::Backup => crate::i18n::tr("Enter one of your 8-character backup codes.").to_string(),
        };
        centered_text(ui, &desc, FontId::proportional(14.0), TEXT_SOFT);
        ui.add_space(16.0);
        field_label(ui, if method == discord::auth::MfaMethod::Backup { crate::i18n::tr("Backup Code") } else { crate::i18n::tr("Verification Code") });
        let hint = if method == discord::auth::MfaMethod::Backup { "XXXX-XXXX" } else { "000000" };
        let (resp, _) = text_field(ui, Id::new("login_code"), &mut self.login.code, hint, false, &mut self.login.focus_code, 0.0, 18.0, 16);
        let mut submit = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        if method == discord::auth::MfaMethod::Sms {
            ui.add_space(10.0);
            let label = if self.login.sms_sent { crate::i18n::tr("Resend code") } else { crate::i18n::tr("Send code") };
            if !self.login.busy && link_button(ui, Id::new("login_sms"), label) {
                self.send_sms();
            }
        }
        if let Some(e) = self.login.error.clone() {
            ui.add_space(14.0);
            error_box(ui, &e);
        }
        ui.add_space(18.0);
        let time = ui.input(|i| i.time) as f32;
        if primary_button(ui, Id::new("login_verify"), crate::i18n::tr("Verify"), self.login.busy, time).clicked() {
            submit = true;
        }
        ui.add_space(8.0);
        if !self.login.busy && link_button(ui, Id::new("login_back"), crate::i18n::tr("Back")) {
            self.mfa_back();
            return;
        }
        if submit && !self.login.busy {
            self.submit_mfa();
        }
        if self.login.busy {
            ui.ctx().request_repaint_after(Duration::from_millis(16));
        }
    }

    fn captcha_step(&mut self, ui: &mut Ui) {
        let width = ui.available_width();
        centered_text(ui, crate::i18n::tr("Discord asked for a quick check before signing in."), FontId::proportional(14.0), TEXT_SOFT);
        ui.add_space(16.0);
        let (slot, _) = ui.allocate_exact_size(vec2(width, 86.0), Sense::hover());
        let error = self.login.captcha_error.clone();
        let time = ui.input(|i| i.time) as f32;
        if let Some(e) = &error {
            ui.painter().rect(slot, 10.0, rgb(0x15121d), Stroke::new(1.0_f32, FIELD_BORDER));
            let galley = ui.painter().layout(e.clone(), FontId::proportional(13.0), ERROR_TEXT, width - 32.0);
            let pos = pos2(slot.center().x - galley.size().x / 2.0, slot.center().y - galley.size().y / 2.0);
            ui.painter().galley(pos, galley, ERROR_TEXT);
        } else if self.login.busy {
            ui.painter().rect(slot, 10.0, rgb(0x15121d), Stroke::new(1.0_f32, FIELD_BORDER));
            spinner(ui.painter(), pos2(slot.center().x - 46.0, slot.center().y), 8.0, time);
            ui.painter().text(pos2(slot.center().x - 30.0, slot.center().y), Align2::LEFT_CENTER, crate::i18n::tr("Checking…"), crate::style::medium(14.0), TEXT_SOFT);
            ui.ctx().request_repaint_after(Duration::from_millis(16));
        } else {
            // The captcha webview sits exactly over this slot (see `manage_login_view`).
            let w = 304.0_f32.min(width);
            let widget = Rect::from_center_size(slot.center(), vec2(w, 80.0));
            ui.painter().rect_filled(widget, 8.0, Color32::from_rgb(0x2b, 0x2d, 0x31));
            self.login.webview_rect = Some(widget);
        }
        ui.add_space(18.0);
        if error.is_some() {
            if primary_button(ui, Id::new("login_captcha_retry"), crate::i18n::tr("Try Again"), false, time).clicked() {
                self.cancel_login_captcha(false);
                self.submit_login(None);
            }
            ui.add_space(8.0);
        }
        if !self.login.busy && link_button(ui, Id::new("login_captcha_back"), crate::i18n::tr("Back")) {
            self.cancel_login_captcha(true);
        }
        if self.login.busy {
            ui.ctx().request_repaint_after(Duration::from_millis(16));
        }
    }
}

/// The dark backdrop: deep violet at the top fading to the launcher's near
/// black, with a purple glow top-left and an orange one bottom-right.
fn paint_backdrop(p: &Painter, area: Rect) {
    gradient::rounded_rect(p, area, 0.0, 180.0, &[(0.0, rgb(0x1c1433)), (0.55, rgb(0x121019)), (1.0, rgb(0x0d0c11))]);
    let size = area.width().max(area.height());
    let glow = |center: Pos2, radius: f32, hex: u32, peak: f32| {
        move |q: Pos2| {
            let d = ((q - center).length() / radius).clamp(0.0, 1.0);
            let t = (1.0 - d) * (1.0 - d) * peak;
            alpha(hex, (t * 255.0) as u8)
        }
    };
    gradient::shaded(p, area, 0.0, 40, 24, glow(area.left_top() + vec2(area.width() * 0.10, area.height() * 0.04), size * 0.85, 0x6b4bff, 0.55));
    gradient::shaded(p, area, 0.0, 40, 24, glow(area.right_bottom() - vec2(area.width() * 0.06, area.height() * 0.02), size * 0.80, 0xf74c00, 0.45));
}

fn method_name(m: discord::auth::MfaMethod) -> &'static str {
    match m {
        discord::auth::MfaMethod::Totp => crate::i18n::tr("Authenticator App"),
        discord::auth::MfaMethod::Sms => crate::i18n::tr("SMS"),
        discord::auth::MfaMethod::Backup => crate::i18n::tr("Backup Code"),
    }
}

fn field_label(ui: &mut Ui, text: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
    ui.painter().text(pos2(rect.left(), rect.center().y), Align2::LEFT_CENTER, text, crate::style::medium(12.5), TEXT_SOFT);
    ui.add_space(6.0);
}

/// A dark rounded field with an orange focus edge. `right_pad` leaves room
/// for a trailing control (Show/Hide).
fn text_field(ui: &mut Ui, id: Id, value: &mut String, hint: &str, password: bool, focus: &mut bool, right_pad: f32, font_size: f32, limit: usize) -> (Response, Rect) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, 46.0), Sense::hover());
    let focused = ui.memory(|m| m.has_focus(id));
    let hovered = ui.ctx().pointer_hover_pos().is_some_and(|p| rect.contains(p));
    let stroke = if focused {
        Stroke::new(1.5_f32, ORANGE)
    } else if hovered {
        Stroke::new(1.0_f32, rgb(0x4b3f6a))
    } else {
        Stroke::new(1.0_f32, FIELD_BORDER)
    };
    ui.painter().rect(rect, 10.0, FIELD, stroke);
    let inner = Rect::from_min_max(pos2(rect.left() + 14.0, rect.top() + 1.0), pos2(rect.right() - 10.0 - right_pad, rect.bottom() - 1.0));
    let mut edit = TextEdit::singleline(value)
        .id(id)
        .frame(false)
        .margin(Margin::symmetric(0.0, 0.0))
        .hint_text(RichText::new(hint).color(HINT))
        .font(FontId::proportional(font_size))
        .text_color(TEXT)
        .desired_width(f32::INFINITY)
        .vertical_align(Align::Center)
        .char_limit(limit);
    if password {
        edit = edit.password(true);
    }
    let resp = ui.put(inner, edit);
    if std::mem::take(focus) {
        resp.request_focus();
    }
    (resp, rect)
}

fn error_box(ui: &mut Ui, text: &str) {
    let width = ui.available_width();
    let galley = ui.painter().layout(text.to_string(), FontId::proportional(13.5), ERROR_TEXT, width - 24.0);
    let (rect, _) = ui.allocate_exact_size(vec2(width, galley.size().y + 20.0), Sense::hover());
    ui.painter().rect(rect, 9.0, alpha(0xed4245, 34), Stroke::new(1.0_f32, alpha(0xed4245, 110)));
    ui.painter().galley(pos2(rect.left() + 12.0, rect.top() + 10.0), galley, ERROR_TEXT);
}

fn centered_text(ui: &mut Ui, text: &str, font: FontId, color: Color32) {
    let width = ui.available_width();
    let galley = ui.painter().layout(text.to_string(), font, color, width);
    let (rect, _) = ui.allocate_exact_size(vec2(width, galley.size().y), Sense::hover());
    let pos = pos2(rect.left() + ((width - galley.size().x) * 0.5).max(0.0), rect.top());
    ui.painter().galley(pos, galley, color);
}

fn spinner(p: &Painter, center: Pos2, radius: f32, time: f32) {
    let n = 24;
    let sweep = std::f32::consts::TAU * 0.78;
    let start = time * 5.5;
    for i in 0..n {
        let t = i as f32 / n as f32;
        let a0 = start + t * sweep;
        let a1 = a0 + sweep / n as f32 * 1.08;
        let a = 0.12 + 0.88 * t;
        p.line_segment(
            [center + vec2(a0.cos(), a0.sin()) * radius, center + vec2(a1.cos(), a1.sin()) * radius],
            Stroke::new(2.2_f32, Color32::from_rgba_unmultiplied(255, 255, 255, (a * 255.0) as u8)),
        );
    }
}

/// The card's main action: the launcher's orange, top-lit gradient, with a
/// spinner in place of nothing while a request is out.
fn primary_button(ui: &mut Ui, id: Id, label: &str, busy: bool, time: f32) -> Response {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, 46.0), Sense::hover());
    let resp = ui.interact(rect, id, if busy { Sense::hover() } else { Sense::click() }).on_hover_cursor(if busy { CursorIcon::Default } else { CursorIcon::PointingHand });
    let hover = ui.ctx().animate_bool_with_time(id.with("hover"), resp.hovered() && !busy, 0.12);
    let down = resp.is_pointer_button_down_on() && !busy;
    let p = ui.painter();
    if busy {
        gradient::rounded_rect(p, rect, 10.0, 180.0, &[(0.0, rgb(0x7a3410)), (1.0, rgb(0x5f290d))]);
        let font = crate::style::bold_font(15.5);
        let label_w = p.layout(label.to_string(), font.clone(), Color32::WHITE, 1000.0).size().x;
        let total = 8.0 + 16.0 + label_w;
        let x = rect.center().x - total * 0.5;
        spinner(p, pos2(x + 8.0, rect.center().y), 8.0, time);
        p.text(pos2(x + 24.0, rect.center().y), Align2::LEFT_CENTER, label, font, alpha(0xffffff, 215));
    } else {
        let (top, bottom) = if down {
            (rgb(0xd94a00), rgb(0xb83e00))
        } else {
            (ORANGE_TOP.lerp_to_gamma(rgb(0xff8b4a), hover), ORANGE_BOTTOM.lerp_to_gamma(ORANGE_TOP, hover))
        };
        gradient::rounded_rect(p, rect, 10.0, 180.0, &[(0.0, top), (1.0, bottom)]);
        p.text(rect.center(), Align2::CENTER_CENTER, label, crate::style::bold_font(15.5), Color32::WHITE);
    }
    resp
}

fn link_button(ui: &mut Ui, id: Id, label: &str) -> bool {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
    let w = ui.painter().layout(label.to_string(), crate::style::medium(13.5), TEXT_SOFT, 1000.0).size().x;
    let hit = Rect::from_center_size(rect.center(), vec2(w + 28.0, 24.0));
    let resp = ui.interact(hit, id, Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, label, crate::style::medium(13.5), if resp.hovered() { Color32::WHITE } else { TEXT_SOFT });
    resp.clicked()
}
