//! Native sign-in: the same unauthenticated REST calls Discord's own login page
//! makes, sent on Qucord's connection to discord.com (`http::discord_client`)
//! with the client identity every later request carries. So the session is
//! issued to the client that then presents it, with no webview in between.
//!
//! Wire shapes follow Serein's `crates/discord-api/src/login.rs` (MIT OR
//! Apache-2.0), itself read from SakuraCord and discord-userdoccers.
//!
//! Every call is one attempt: nothing is retried by itself, and a captcha is
//! only ever answered by the person. Passwords, codes and tickets are never
//! logged; failures are fixed labels, never remote text.

use crate::model::CaptchaAnswer;
use reqwest::{Method, StatusCode};
use std::time::Duration;

/// Login answers are small; the cap also bounds a hostile or broken response.
const MAX_BYTES: usize = 64 * 1024;
const LOGIN_PAGE: &str = "https://discord.com/login";
/// A ticket longer than this is not one Discord issued.
const MAX_TICKET: usize = 4096;
/// One sign-in request's whole exchange (connect, send, answer): a stalled or
/// half-open connection fails here instead of holding the form.
const ATTEMPT_TIMEOUT: Duration = Duration::from_secs(7);
/// How long the background fingerprint lookups may take.
const PREPARE_TIMEOUT: Duration = Duration::from_secs(4);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoginError {
    InvalidLogin,
    /// Discord emailed a link that approves this location; signing in works after it is opened.
    NewLocation,
    PasswordReset,
    InvalidCode,
    /// The MFA ticket ran out; the password step has to be repeated.
    TicketExpired,
    /// A second challenge followed a solved one. It is not solved again.
    CaptchaRejected,
    UnsupportedMfa,
    /// Discord signed the account in but wants a step first, such as a new password.
    RequiredAction,
    UnsupportedCaptcha,
    Restricted,
    Blocked,
    /// Seconds Discord asked to wait.
    RateLimited(u32),
    Network,
    Rejected(u16),
    Protocol,
}

impl LoginError {
    pub fn message(&self) -> String {
        match self {
            Self::InvalidLogin => "Login or password is invalid.".into(),
            Self::NewLocation => "New login location detected. Open the link Discord emailed you, then log in again.".into(),
            Self::PasswordReset => "Discord requires a password reset for this account. Reset it at discord.com, then log in again.".into(),
            Self::InvalidCode => "That code was not accepted. Check it and try again.".into(),
            Self::TicketExpired => "This sign-in took too long. Enter your password again.".into(),
            Self::CaptchaRejected => "Discord asked for another verification after the first one. Wait a moment and try again.".into(),
            Self::UnsupportedMfa => "This account only allows a security key or passkey here. Use the QR code or Discord's web page instead.".into(),
            Self::RequiredAction => "Discord wants an account step first, such as a new password. Finish it on Discord's web page, then log in again.".into(),
            Self::UnsupportedCaptcha => "Discord asked for a verification this client cannot show. Use Discord's web page instead.".into(),
            Self::Restricted => "Discord stopped this sign-in for account reasons. Check the official client.".into(),
            Self::Blocked => "Discord blocked this request. Wait before trying again.".into(),
            Self::RateLimited(seconds) => format!("Discord is rate limiting sign-in. Wait {seconds} seconds before trying again."),
            Self::Network => "Could not reach Discord. Check your connection and try again.".into(),
            Self::Rejected(status) => format!("Discord answered sign-in with HTTP {status}."),
            Self::Protocol => "Discord sent a sign-in response Qucord does not understand.".into(),
        }
    }
}

impl std::fmt::Display for LoginError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message())
    }
}

impl std::error::Error for LoginError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MfaMethod {
    Totp,
    Sms,
    Backup,
}

impl MfaMethod {
    fn route(self) -> &'static str {
        match self {
            Self::Totp => "/auth/mfa/totp",
            Self::Sms => "/auth/mfa/sms",
            Self::Backup => "/auth/mfa/backup",
        }
    }

    /// The code as Discord's own form submits it; `None` when it cannot be a valid one.
    fn normalize(self, code: &str) -> Option<String> {
        let code: String = match self {
            Self::Totp | Self::Sms => code.chars().filter(char::is_ascii_digit).collect(),
            Self::Backup => code.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect(),
        };
        let length = if self == Self::Backup { 8 } else { 6 };
        (code.len() == length).then_some(code)
    }
}

/// The second step Discord asked for after a correct password.
#[derive(Clone, Debug, PartialEq)]
pub struct MfaChallenge {
    pub ticket: String,
    pub instance: Option<String>,
    pub totp: bool,
    pub sms: bool,
    pub backup: bool,
}

impl MfaChallenge {
    pub fn allows(&self, method: MfaMethod) -> bool {
        match method {
            MfaMethod::Totp => self.totp,
            MfaMethod::Sms => self.sms,
            MfaMethod::Backup => self.backup,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptchaService {
    HCaptcha,
    Turnstile,
}

/// A captcha Discord wants solved before it takes the sign-in. The app shows it
/// in `captcha_view` and sends the solved answer back with the same form.
#[derive(Clone, Debug, PartialEq)]
pub struct LoginCaptcha {
    pub service: CaptchaService,
    pub sitekey: String,
    pub rqdata: Option<String>,
    pub rqtoken: Option<String>,
    pub session_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    /// Signed in. `locale` is the account's language, for its requests from now on.
    Token { token: String, locale: Option<String> },
    Mfa(MfaChallenge),
    Captcha(LoginCaptcha),
}

/// Discord's pre-login fingerprint, asked for once and kept for the run.
/// `Some(None)` after an attempt that got none, so a failure is not asked for
/// again on every request.
fn fingerprint_slot() -> &'static tokio::sync::Mutex<Option<Option<String>>> {
    static SLOT: std::sync::OnceLock<tokio::sync::Mutex<Option<Option<String>>>> = std::sync::OnceLock::new();
    SLOT.get_or_init(|| tokio::sync::Mutex::new(None))
}

struct Answer {
    status: StatusCode,
    bytes: Vec<u8>,
    retry_after: Option<f64>,
    /// Cloudflare answers a blocked client with a page, not the API's JSON.
    page: bool,
}

/// What the login screen asks before its first submit, as Discord's own page
/// does when it opens: the experiments (whose answer carries the fingerprint
/// later requests send), then the location metadata. The fingerprint is issued
/// by Discord and never made up; sign-in proceeds without it. Call this when
/// the login screen opens so the first submit does not wait on it.
pub async fn prepare() {
    let client = crate::http::discord_client();
    let _ = prepare_with(&client).await;
}

async fn prepare_with(client: &wreq::Client) -> Option<String> {
    {
        let slot = fingerprint_slot().lock().await;
        if let Some(known) = &*slot {
            return known.clone();
        }
    }
    let fetch = async {
        let headers = crate::http::discord_headers();
        let req = crate::http::identified(client, Method::GET, &format!("{}/experiments?with_guild_experiments=true", crate::http::API_BASE), headers)
            .header("x-context-properties", "eyJsb2NhdGlvbiI6Ii9sb2dpbiJ9");
        let response = req.send().await.ok()?;
        if !response.status().is_success() {
            return None;
        }
        let bytes = read(response, 256 * 1024).await?;
        let v: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
        let fingerprint = v.get("fingerprint")?.as_str()?.to_string();
        let valid = (1..=256).contains(&fingerprint.len()) && fingerprint.bytes().all(|b| b.is_ascii_graphic());
        valid.then_some(fingerprint)
    };
    let fingerprint = tokio::time::timeout(PREPARE_TIMEOUT, fetch).await.ok().flatten();
    // Read and dropped: only the fingerprint is kept.
    let metadata = async {
        let mut headers = crate::http::discord_headers();
        if let Some(fp) = &fingerprint {
            if let Ok(value) = reqwest::header::HeaderValue::from_str(fp) {
                headers.insert("x-fingerprint", value);
            }
        }
        let req = crate::http::identified(client, Method::GET, &format!("{}/auth/location-metadata", crate::http::API_BASE), headers);
        let response = req.send().await.ok()?;
        read(response, MAX_BYTES).await
    };
    let _ = tokio::time::timeout(PREPARE_TIMEOUT, metadata).await;
    let mut slot = fingerprint_slot().lock().await;
    if slot.is_none() {
        *slot = Some(fingerprint.clone());
    }
    slot.clone().flatten()
}

/// The fingerprint if `prepare` already finished; never waits for it. A
/// sign-in submit goes out at once, with or without it (it is optional).
fn cached_fingerprint() -> Option<String> {
    fingerprint_slot().try_lock().ok().and_then(|slot| slot.clone().flatten())
}

fn request(client: &wreq::Client, method: Method, path: &str, fingerprint: Option<&str>) -> wreq::RequestBuilder {
    let mut headers = crate::http::discord_headers();
    if let Some(fp) = fingerprint {
        if let Ok(value) = reqwest::header::HeaderValue::from_str(fp) {
            headers.insert("x-fingerprint", value);
        }
    }
    if let Ok(value) = reqwest::header::HeaderValue::from_str(LOGIN_PAGE) {
        headers.insert(reqwest::header::REFERER, value);
    }
    let req = crate::http::identified(client, method, &format!("{}{path}", crate::http::API_BASE), headers);
    // (`identified` already sets Origin on writes; Referer to the login page is
    // the one header that differs from the authenticated requests.)
    req
}

async fn attempt_post(client: &wreq::Client, path: &str, payload: &[u8], fingerprint: Option<&str>, solved: Option<&CaptchaAnswer>) -> Result<Answer, LoginError> {
    let mut req = request(client, Method::POST, path, fingerprint)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(payload.to_vec());
    if let Some(solved) = solved {
        for (name, value) in [
            ("x-captcha-key", Some(solved.key.clone())),
            ("x-captcha-rqtoken", solved.rqtoken.clone()),
            ("x-captcha-session-id", solved.session_id.clone()),
        ] {
            if let Some(value) = value {
                if !value.is_empty() {
                    req = req.header(name, value);
                }
            }
        }
    }
    let exchange = async {
        let response = req.send().await.map_err(|_| LoginError::Network)?;
        let status = response.status();
        let header = |name: &str| {
            response
                .headers()
                .get(name)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.parse::<f64>().ok())
        };
        let retry_after = header("retry-after").or_else(|| header("x-ratelimit-reset-after"));
        let page = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.starts_with("text/html") || value.starts_with("text/plain"));
        let bytes = match read(response, MAX_BYTES).await {
            Some(bytes) => bytes,
            // The wait a rate limit asks for is in its status and headers, body or not.
            None if status == StatusCode::TOO_MANY_REQUESTS => Vec::new(),
            None => return Err(LoginError::Protocol),
        };
        Ok(Answer { status, bytes, retry_after, page })
    };
    tokio::time::timeout(ATTEMPT_TIMEOUT, exchange).await.map_err(|_| LoginError::Network)?
}

async fn post(path: &str, body: &impl serde::Serialize, solved: Option<&CaptchaAnswer>) -> Result<Answer, LoginError> {
    if solved.is_some() && solved.is_some_and(|s| s.key.is_empty() || s.key.len() > 4096) {
        return Err(LoginError::CaptchaRejected);
    }
    let payload = serde_json::to_vec(body).map_err(|_| LoginError::Protocol)?;
    let client = crate::http::discord_client();
    // Never waits for the background fingerprint: the sign-in goes out at once.
    let fingerprint = cached_fingerprint();
    match attempt_post(&client, path, &payload, fingerprint.as_deref(), solved).await {
        Ok(answer) => Ok(answer),
        // A dropped connection or a stalled request gets one more try on a
        // fresh connection (the first may have been a half-open socket after
        // a network change). Refusals and challenges are never retried.
        Err(LoginError::Network) => {
            tokio::time::sleep(Duration::from_millis(200)).await;
            attempt_post(&client, path, &payload, fingerprint.as_deref(), solved).await
        }
        Err(e) => Err(e),
    }
}

/// Submits the login form once. `solved` replays it with the challenge the
/// person completed.
pub async fn login(login: &str, password: &str, solved: Option<&CaptchaAnswer>) -> Result<Step, LoginError> {
    #[derive(serde::Serialize)]
    struct Form<'a> {
        login: &'a str,
        password: &'a str,
        undelete: bool,
        login_source: Option<()>,
        gift_code_sku_id: Option<()>,
    }
    let answer = post(
        "/auth/login",
        &Form { login, password, undelete: false, login_source: None, gift_code_sku_id: None },
        solved,
    )
    .await?;
    if let Some(challenge) = captcha(&answer) {
        return if solved.is_some() {
            Err(LoginError::CaptchaRejected)
        } else {
            Ok(Step::Captcha(challenge?))
        };
    }
    granted(&answer)
}

/// Submits one MFA code for the ticket the password step returned. Returns the
/// login token and the account's language, if given.
pub async fn mfa(challenge: &MfaChallenge, method: MfaMethod, code: &str) -> Result<(String, Option<String>), LoginError> {
    #[derive(serde::Serialize)]
    struct Form<'a> {
        code: &'a str,
        ticket: &'a str,
        #[serde(skip_serializing_if = "Option::is_none")]
        login_instance_id: Option<&'a str>,
        login_source: Option<()>,
        gift_code_sku_id: Option<()>,
    }
    if !challenge.allows(method) {
        return Err(LoginError::UnsupportedMfa);
    }
    let code = method.normalize(code).ok_or(LoginError::InvalidCode)?;
    let answer = post(
        method.route(),
        &Form {
            code: &code,
            ticket: &challenge.ticket,
            login_instance_id: challenge.instance.as_deref(),
            login_source: None,
            gift_code_sku_id: None,
        },
        None,
    )
    .await?;
    match granted(&answer)? {
        Step::Token { token, locale } => Ok((token, locale)),
        Step::Mfa(_) | Step::Captcha(_) => Err(LoginError::Protocol),
    }
}

/// Asks Discord to text the account's phone a code for this ticket.
pub async fn send_sms(challenge: &MfaChallenge) -> Result<(), LoginError> {
    #[derive(serde::Serialize)]
    struct Form<'a> {
        ticket: &'a str,
    }
    if !challenge.sms {
        return Err(LoginError::UnsupportedMfa);
    }
    let answer = post("/auth/mfa/sms/send", &Form { ticket: &challenge.ticket }, None).await?;
    rejected(&answer)
}

/// Reads a body of at most `max` bytes; `None` when it is longer or the read fails.
async fn read(response: wreq::Response, max: usize) -> Option<Vec<u8>> {
    if response.content_length().is_some_and(|n| n > max as u64) {
        return None;
    }
    let bytes = response.bytes().await.ok()?;
    (bytes.len() <= max).then(|| bytes.to_vec())
}

/// A challenge the person can solve, when the answer asks for one. `Some(Err)`
/// is a challenge this client cannot show. A rate limit is never answered with
/// a challenge.
fn captcha(answer: &Answer) -> Option<Result<LoginCaptcha, LoginError>> {
    if answer.status.is_success() || answer.page || answer.status == StatusCode::TOO_MANY_REQUESTS || answer.bytes.is_empty() {
        return None;
    }
    let v: serde_json::Value = serde_json::from_slice(&answer.bytes).ok()?;
    let asked = !v["captcha_key"].is_null() || !v["captcha_sitekey"].is_null();
    if !asked {
        return None;
    }
    let Some(sitekey) = v["captcha_sitekey"].as_str().filter(|k| !k.is_empty() && k.len() <= 64 && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')) else {
        return Some(Err(LoginError::UnsupportedCaptcha));
    };
    let service = match v["captcha_service"].as_str() {
        None | Some("hcaptcha") => CaptchaService::HCaptcha,
        Some("turnstile") => CaptchaService::Turnstile,
        Some(_) => return Some(Err(LoginError::UnsupportedCaptcha)),
    };
    let text = |k: &str| v[k].as_str().map(String::from);
    Some(Ok(LoginCaptcha {
        service,
        sitekey: sitekey.to_string(),
        rqdata: text("captcha_rqdata"),
        rqtoken: text("captcha_rqtoken"),
        session_id: text("captcha_session_id"),
    }))
}

/// Maps a refused answer to its fixed label; `Ok` for a 2xx. Only the fields
/// that decide the label are read.
fn rejected(answer: &Answer) -> Result<(), LoginError> {
    #[derive(serde::Deserialize, Default)]
    struct Refusal {
        code: Option<u64>,
        retry_after: Option<f64>,
        suspended_user_token: Option<serde::de::IgnoredAny>,
        required_actions: Option<serde::de::IgnoredAny>,
        #[serde(default)]
        errors: serde_json::Value,
    }
    if answer.status.is_success() {
        return Ok(());
    }
    let body = if answer.page {
        Refusal::default()
    } else {
        serde_json::from_slice::<Refusal>(&answer.bytes).unwrap_or_default()
    };
    // The wait comes first, whatever else the answer carries.
    if answer.status == StatusCode::TOO_MANY_REQUESTS {
        let seconds = body
            .retry_after
            .into_iter()
            .chain(answer.retry_after)
            .filter(|seconds| seconds.is_finite())
            .fold(1.0_f64, f64::max);
        return Err(LoginError::RateLimited(seconds.ceil().min(86_400.0) as u32));
    }
    if answer.page {
        return Err(LoginError::Blocked);
    }
    match body.code {
        Some(60008) => return Err(LoginError::InvalidCode),
        Some(60006 | 60009) => return Err(LoginError::TicketExpired),
        _ => {}
    }
    if body.suspended_user_token.is_some()
        || body.required_actions.is_some()
        || matches!(body.code, Some(20013 | 40002 | 40007))
        || matches!(answer.status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN)
    {
        return Err(LoginError::Restricted);
    }
    if answer.status != StatusCode::BAD_REQUEST {
        return Err(LoginError::Rejected(answer.status.as_u16()));
    }
    Err(match field_code(&body.errors, 0) {
        Some("ACCOUNT_LOGIN_VERIFICATION_EMAIL") => LoginError::NewLocation,
        Some("ACCOUNT_COMPROMISED_RESET_PASSWORD") => LoginError::PasswordReset,
        Some("INVALID_TOTP_CODE" | "INVALID_CODE") => LoginError::InvalidCode,
        _ => LoginError::InvalidLogin,
    })
}

/// The first `_errors[].code` under a form-error object, at most four fields deep.
fn field_code(errors: &serde_json::Value, depth: u8) -> Option<&str> {
    let fields = errors.as_object()?;
    if let Some(code) = fields
        .get("_errors")
        .and_then(|list| list.as_array())
        .and_then(|list| list.iter().find_map(|error| error["code"].as_str()))
    {
        return Some(code);
    }
    if depth == 4 {
        return None;
    }
    fields.values().take(16).find_map(|field| field_code(field, depth + 1))
}

/// Reads a 2xx login or MFA answer: the token, or the second step it asks for.
fn granted(answer: &Answer) -> Result<Step, LoginError> {
    #[derive(serde::Deserialize)]
    struct Granted {
        token: Option<String>,
        ticket: Option<String>,
        #[serde(default)]
        mfa: bool,
        #[serde(default)]
        totp: Option<bool>,
        #[serde(default)]
        sms: Option<bool>,
        #[serde(default)]
        backup: Option<bool>,
        login_instance_id: Option<String>,
        required_actions: Option<Vec<serde::de::IgnoredAny>>,
        user_settings: Option<serde_json::Value>,
    }
    rejected(answer)?;
    let body = serde_json::from_slice::<Granted>(&answer.bytes).map_err(|_| LoginError::Protocol)?;
    // A step such as `update_password` that only Discord's own page can finish.
    // The session it came with is not used.
    if body.required_actions.as_ref().is_some_and(|actions| !actions.is_empty()) {
        return Err(LoginError::RequiredAction);
    }
    if let Some(token) = body.token {
        let valid = (16..=2048).contains(&token.len()) && !token.contains(char::is_whitespace);
        if !valid {
            return Err(LoginError::Protocol);
        }
        let locale = body
            .user_settings
            .as_ref()
            .and_then(|s| s.get("locale"))
            .and_then(|l| l.as_str())
            .filter(|l| (2..=10).contains(&l.len()) && l.chars().all(|c| c.is_ascii_alphabetic() || c == '-'))
            .map(String::from);
        return Ok(Step::Token { token, locale });
    }
    let ticket = body.ticket.ok_or(LoginError::Protocol)?;
    let valid = |value: &str| (1..=MAX_TICKET).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_graphic());
    let instance = body.login_instance_id;
    if !body.mfa || !valid(&ticket) || instance.as_deref().is_some_and(|id| !valid(id)) {
        return Err(LoginError::Protocol);
    }
    let challenge = MfaChallenge {
        ticket,
        instance,
        totp: body.totp == Some(true),
        sms: body.sms == Some(true),
        backup: body.backup == Some(true),
    };
    if !(challenge.totp || challenge.sms || challenge.backup) {
        return Err(LoginError::UnsupportedMfa);
    }
    Ok(Step::Mfa(challenge))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(status: u16, body: &str) -> Answer {
        Answer {
            status: StatusCode::from_u16(status).unwrap(),
            bytes: body.as_bytes().to_vec(),
            retry_after: None,
            page: false,
        }
    }

    #[test]
    fn granted_reads_token_mfa_and_required_actions() {
        let step = granted(&answer(200, r#"{"token":"abcdefghijklmnopqrstuvwx","user_settings":{"locale":"it"}}"#)).unwrap();
        assert_eq!(step, Step::Token { token: "abcdefghijklmnopqrstuvwx".into(), locale: Some("it".into()) });
        let step = granted(&answer(200, r#"{"mfa":true,"ticket":"tick","login_instance_id":"inst","totp":true,"sms":false,"backup":true}"#)).unwrap();
        let Step::Mfa(m) = step else { panic!("expected mfa") };
        assert!(m.allows(MfaMethod::Totp) && m.allows(MfaMethod::Backup) && !m.allows(MfaMethod::Sms));
        assert_eq!(m.instance.as_deref(), Some("inst"));
        assert_eq!(granted(&answer(200, r#"{"token":"abcdefghijklmnopqrstuvwx","required_actions":["UPDATE_PASSWORD"]}"#)), Err(LoginError::RequiredAction));
        assert_eq!(granted(&answer(200, r#"{"mfa":true,"ticket":"tick"}"#)), Err(LoginError::UnsupportedMfa));
        assert_eq!(granted(&answer(200, r#"{"token":"short"}"#)), Err(LoginError::Protocol));
    }

    #[test]
    fn refused_answers_map_to_fixed_labels() {
        assert_eq!(rejected(&answer(429, r#"{"retry_after":12.2}"#)), Err(LoginError::RateLimited(13)));
        assert_eq!(rejected(&answer(429, "")), Err(LoginError::RateLimited(1)));
        assert_eq!(rejected(&answer(400, r#"{"code":60008}"#)), Err(LoginError::InvalidCode));
        assert_eq!(rejected(&answer(400, r#"{"code":60009}"#)), Err(LoginError::TicketExpired));
        assert_eq!(rejected(&answer(403, r#"{"code":20013}"#)), Err(LoginError::Restricted));
        assert_eq!(rejected(&answer(400, r#"{"errors":{"login":{"_errors":[{"code":"INVALID_LOGIN","message":"x"}]}}}"#)), Err(LoginError::InvalidLogin));
        assert_eq!(rejected(&answer(400, r#"{"errors":{"captcha_key":{"_errors":[{"code":"ACCOUNT_LOGIN_VERIFICATION_EMAIL"}]}}}"#)), Err(LoginError::NewLocation));
        assert_eq!(rejected(&answer(400, r#"{"errors":{"a":{"b":{"c":{"d":{"e":{"_errors":[{"code":"INVALID_TOTP_CODE"}]}}}}}}}"#)), Err(LoginError::InvalidLogin));
        let mut blocked = answer(403, "<html>blocked</html>");
        blocked.page = true;
        assert_eq!(rejected(&blocked), Err(LoginError::Blocked));
    }

    #[test]
    fn captcha_answers_are_parsed() {
        let c = captcha(&answer(400, r#"{"captcha_key":["captcha-required"],"captcha_sitekey":"a9b5fb07","captcha_service":"hcaptcha","captcha_session_id":"sess","captcha_rqdata":"data","captcha_rqtoken":"tok"}"#)).unwrap().unwrap();
        assert_eq!(c.service, CaptchaService::HCaptcha);
        assert_eq!((c.sitekey.as_str(), c.rqdata.as_deref(), c.rqtoken.as_deref(), c.session_id.as_deref()), ("a9b5fb07", Some("data"), Some("tok"), Some("sess")));
        let c = captcha(&answer(400, r#"{"captcha_key":["x"],"captcha_sitekey":"0x4AA","captcha_service":"turnstile"}"#)).unwrap().unwrap();
        assert_eq!(c.service, CaptchaService::Turnstile);
        assert_eq!(captcha(&answer(400, r#"{"captcha_key":["x"],"captcha_sitekey":"a\"; alert(1);"}"#)).unwrap(), Err(LoginError::UnsupportedCaptcha));
        assert_eq!(captcha(&answer(400, r#"{"captcha_key":["x"],"captcha_sitekey":"abc","captcha_service":"recaptcha"}"#)).unwrap(), Err(LoginError::UnsupportedCaptcha));
        assert!(captcha(&answer(400, r#"{"message":"Invalid Form Body","errors":{}}"#)).is_none());
        assert!(captcha(&answer(429, r#"{"captcha_key":["x"],"captcha_sitekey":"abc"}"#)).is_none());
    }

    #[test]
    fn a_cached_fingerprint_never_waits_for_prepare() {
        // While a background prepare holds the slot, a sign-in submit does not block on it.
        let held = fingerprint_slot().try_lock().expect("fingerprint slot is free in tests");
        assert!(cached_fingerprint().is_none());
        drop(held);
    }

    #[test]
    fn codes_are_normalized_as_discord_expects() {
        assert_eq!(MfaMethod::Totp.normalize(" 12-34 56 "), Some("123456".into()));
        assert_eq!(MfaMethod::Totp.normalize("12345"), None);
        assert_eq!(MfaMethod::Backup.normalize("AB-12 cd!34"), Some("ab12cd34".into()));
        assert_eq!(MfaMethod::Backup.normalize("abc"), None);
        assert_eq!(MfaMethod::Sms.normalize("123456"), Some("123456".into()));
    }
}
