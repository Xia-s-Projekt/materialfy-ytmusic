//! Reboot-resilient AuthService for YouTube Music modeled on Metrolist.
//!
//! - Optimistically restores cached signed-in account on boot so offline/slow-network
//!   startups NEVER appear logged out.
//! - Retries transient network/DNS/5xx failures with exponential backoff without
//!   ever clearing saved credentials.
//! - Only marks the session expired after confirmed `account/account_menu` rejection
//!   (401/403 confirmed after 1s retry, or HTTP 200 `loggedOut: true`).

use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::runtime::Handle;
use tokio::sync::{broadcast, oneshot, watch};

use md3_model::{Account, AccountId};
use mf_platform::{SettingKey, SettingsStore};

use yt_api::{SessionCheck, YtClient, YtError};
use yt_auth::{SavedAccount, Store, WebViewLoginError};
use yt_player::PlayerHandle;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AuthState {
    #[default]
    Idle,
    AwaitingBrowser,
    Waiting,
    Ready,
    Failed,
}
impl AuthState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::AwaitingBrowser => "awaiting_browser",
            Self::Waiting => "waiting",
            Self::Ready => "ready",
            Self::Failed => "failed",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PlaybackAuthState {
    #[default]
    Unavailable,
    Authorizing,
    Authorized,
    Failed,
}
impl PlaybackAuthState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unavailable => "unavailable",
            Self::Authorizing => "authorizing",
            Self::Authorized => "authorized",
            Self::Failed => "failed",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AuthSnapshot {
    pub state: AuthState,
    pub error_text: String,
    pub auth_url: String,
    pub auth_port: u16,
    pub playback: PlaybackAuthState,
    pub playback_error: String,
    pub error_code: String,
    pub playback_error_code: String,
    pub account: Option<Account>,
    pub token_storage: String,
    pub personal_client_id: String,
    pub personal_state: String,
    pub web_state: String,
    pub proxy_state: String,
    pub proxy_error: String,
    pub engine_restart_pending: bool,
    pub has_headers: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum AuthEvent {
    SignedIn(Account),
    SignedOut,
    PlaybackReady(String),
    PremiumRequired,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProxyInput {
    pub mode: String,
    pub host: String,
    pub port: String,
    pub username: String,
    pub password: String,
}

pub struct AuthService {
    rt: Handle,
    settings: Arc<SettingsStore>,
    api: Arc<YtClient>,
    player: PlayerHandle,
    store: Store,
    snapshot: watch::Sender<AuthSnapshot>,
    events: broadcast::Sender<AuthEvent>,
    login_cancel: Arc<Mutex<Option<oneshot::Sender<()>>>>,
}

fn account_from_saved(saved: &SavedAccount) -> Account {
    let display_name = if saved.name.trim().is_empty() {
        "YouTube Music".to_string()
    } else {
        saved.name.clone()
    };
    Account {
        id: saved.channel_id.clone(),
        uri: saved.channel_id.clone(),
        display_name,
        email: saved.email.clone(),
        avatar: saved.avatar.clone(),
        product: "premium".into(),
        premium: true,
        ..Default::default()
    }
}

impl AuthService {
    pub fn new(
        rt: Handle,
        settings: Arc<SettingsStore>,
        api: Arc<YtClient>,
        player: PlayerHandle,
        store: Store,
    ) -> Arc<Self> {
        let initial_snap = if let Some(sess) = store.load_session().filter(|s| s.has_auth()) {
            if let Some(saved) = &sess.cached_account {
                AuthSnapshot {
                    state: AuthState::Ready,
                    playback: PlaybackAuthState::Authorized,
                    account: Some(account_from_saved(saved)),
                    web_state: "ready".into(),
                    personal_state: "ready".into(),
                    has_headers: true,
                    ..Default::default()
                }
            } else {
                AuthSnapshot {
                    state: AuthState::Waiting,
                    web_state: "none".into(),
                    personal_state: "none".into(),
                    has_headers: true,
                    ..Default::default()
                }
            }
        } else {
            AuthSnapshot {
                web_state: "none".into(),
                personal_state: "none".into(),
                has_headers: false,
                ..Default::default()
            }
        };
        let (snapshot, _) = watch::channel(initial_snap);
        let (events, _) = broadcast::channel(64);
        Arc::new(Self {
            rt,
            settings,
            api,
            player,
            store,
            snapshot,
            events,
            login_cancel: Arc::new(Mutex::new(None)),
        })
    }

    pub fn start(&self) {
        let api = self.api.clone();
        let snapshot = self.snapshot.clone();
        let events = self.events.clone();
        let store = self.store.clone();
        let Some(sess) = store.load_session().filter(|s| s.has_auth()) else {
            let _ = snapshot.send_replace(AuthSnapshot {
                web_state: "none".into(),
                personal_state: "none".into(),
                has_headers: false,
                ..Default::default()
            });
            return;
        };

        // Optimistically emit cached account immediately so boot/offline never looks logged out.
        let had_cached = if let Some(saved) = &sess.cached_account {
            let acc = account_from_saved(saved);
            let _ = snapshot.send_replace(AuthSnapshot {
                state: AuthState::Ready,
                playback: PlaybackAuthState::Authorized,
                account: Some(acc.clone()),
                web_state: "ready".into(),
                personal_state: "ready".into(),
                has_headers: true,
                ..Default::default()
            });
            let _ = events.send(AuthEvent::SignedIn(acc));
            let _ = events.send(AuthEvent::PlaybackReady("this-computer".into()));
            true
        } else {
            let _ = snapshot.send_replace(AuthSnapshot {
                state: AuthState::Waiting,
                has_headers: true,
                web_state: "none".into(),
                personal_state: "none".into(),
                ..Default::default()
            });
            false
        };

        let rt = self.rt.clone();
        rt.spawn(async move {
            api.reload_session().await;
            let _ = api.innertube().ensure_visitor_data().await;

            // Retry transient network errors (e.g. Wi-Fi/DNS coming up after reboot)
            // without ever marking the user as logged out.
            let backoffs = [2_u64, 5, 15, 30];
            let mut attempt = 0;
            loop {
                match api.verify_session().await {
                    Ok(SessionCheck::SignedIn(profile)) => {
                        let saved = SavedAccount {
                            channel_id: profile.handle.clone(),
                            name: profile.name.clone(),
                            email: profile.email.clone(),
                            avatar: profile.avatar.clone(),
                        };
                        store.update_cached_account(saved.clone());
                        let account = account_from_saved(&saved);
                        let _ = snapshot.send_replace(AuthSnapshot {
                            state: AuthState::Ready,
                            playback: PlaybackAuthState::Authorized,
                            account: Some(account.clone()),
                            web_state: "ready".into(),
                            personal_state: "ready".into(),
                            has_headers: true,
                            ..Default::default()
                        });
                        let _ = events.send(AuthEvent::SignedIn(account));
                        let _ = events.send(AuthEvent::PlaybackReady("this-computer".into()));
                        return;
                    }
                    Ok(SessionCheck::Expired) => {
                        let _ = snapshot.send_replace(AuthSnapshot {
                            state: AuthState::Failed,
                            error_text: "Your YouTube Music session expired — sign in again".to_string(),
                            error_code: "expired".into(),
                            web_state: "error".into(),
                            personal_state: "error".into(),
                            has_headers: true,
                            ..Default::default()
                        });
                        return;
                    }
                    Err(e) => {
                        if matches!(e, YtError::Network(_)) && attempt < backoffs.len() {
                            tokio::time::sleep(Duration::from_secs(backoffs[attempt])).await;
                            attempt += 1;
                            continue;
                        }
                        // If we already have a cached account, stay signed in optimistically on transient errors.
                        if had_cached {
                            return;
                        }
                        let (text, code) = match &e {
                            YtError::Network(_) => (e.user_text(), "noResponse"),
                            YtError::NotSignedIn => (e.user_text(), "expired"),
                            YtError::Decode => (e.user_text(), "badJson"),
                            _ => (e.user_text(), "other"),
                        };
                        let _ = snapshot.send_replace(AuthSnapshot {
                            state: AuthState::Failed,
                            error_text: text,
                            error_code: code.into(),
                            web_state: "error".into(),
                            personal_state: "error".into(),
                            has_headers: true,
                            ..Default::default()
                        });
                        return;
                    }
                }
            }
        });
    }

    pub fn start_login(&self) {
        self.cancel_login();
        let (tx, rx) = oneshot::channel();
        if let Ok(mut guard) = self.login_cancel.lock() {
            *guard = Some(tx);
        }
        let _ = self.snapshot.send_replace(AuthSnapshot {
            state: AuthState::AwaitingBrowser,
            auth_url: yt_auth::YT_MUSIC_LOGIN_URL.to_string(),
            web_state: "authorizing".into(),
            personal_state: "authorizing".into(),
            has_headers: self.store.has_auth(),
            ..Default::default()
        });

        let api = self.api.clone();
        let store = self.store.clone();
        let snapshot = self.snapshot.clone();
        let events = self.events.clone();
        let login_cancel = self.login_cancel.clone();

        self.rt.spawn(async move {
            let res = yt_auth::run_webview_login(rx).await;
            if let Ok(mut guard) = login_cancel.lock() {
                *guard = None;
            }
            match res {
                Ok(session) => {
                    #[cfg(windows)]
                    if session.google_session().is_some() {
                        // Do not replace an existing account until Music accepts the grant.
                        let probe = yt_api::YtClient::new(None);
                        probe.set_session(session.clone()).await;
                        let _ = probe.innertube().ensure_visitor_data().await;
                        if !matches!(probe.verify_session().await, Ok(SessionCheck::SignedIn(_))) {
                            snapshot.send_replace(AuthSnapshot {
                                state: AuthState::Failed,
                                error_text: "Google authorized Materialfy, but YouTube Music could not verify the account.".into(),
                                error_code: "other".into(),
                                web_state: "error".into(),
                                personal_state: "error".into(),
                                has_headers: store.has_auth(),
                                ..Default::default()
                            });
                            return;
                        }
                    }
                    if let Err(e) = store.save_session(&session) {
                        let _ = snapshot.send_replace(AuthSnapshot {
                            state: AuthState::Failed,
                            error_text: format!("Failed to save YouTube Music session: {e}"),
                            error_code: "other".into(),
                            web_state: "error".into(),
                            personal_state: "error".into(),
                            has_headers: store.has_auth(),
                            ..Default::default()
                        });
                        return;
                    }
                    let _ = snapshot.send_replace(AuthSnapshot {
                        state: AuthState::Waiting,
                        web_state: "authorizing".into(),
                        personal_state: "authorizing".into(),
                        has_headers: true,
                        ..Default::default()
                    });
                    api.reload_session().await;
                    let _ = api.innertube().ensure_visitor_data().await;
                    match api.verify_session().await {
                        Ok(SessionCheck::SignedIn(profile)) => {
                            let saved = SavedAccount {
                                channel_id: profile.handle.clone(),
                                name: profile.name.clone(),
                                email: profile.email.clone(),
                                avatar: profile.avatar.clone(),
                            };
                            store.update_cached_account(saved.clone());
                            let account = account_from_saved(&saved);
                            let _ = snapshot.send_replace(AuthSnapshot {
                                state: AuthState::Ready,
                                playback: PlaybackAuthState::Authorized,
                                account: Some(account.clone()),
                                web_state: "ready".into(),
                                personal_state: "ready".into(),
                                has_headers: true,
                                ..Default::default()
                            });
                            let _ = events.send(AuthEvent::SignedIn(account));
                            let _ = events.send(AuthEvent::PlaybackReady("this-computer".into()));
                        }
                        Ok(SessionCheck::Expired) => {
                            let _ = snapshot.send_replace(AuthSnapshot {
                                state: AuthState::Failed,
                                error_text: "Sign-in cookies were rejected by YouTube Music — try again.".to_string(),
                                error_code: "expired".into(),
                                web_state: "error".into(),
                                personal_state: "error".into(),
                                has_headers: true,
                                ..Default::default()
                            });
                        }
                        Err(e) => {
                            let code = match &e {
                                YtError::Network(_) => "noResponse",
                                YtError::NotSignedIn => "expired",
                                YtError::Decode => "badJson",
                                _ => "other",
                            };
                            let _ = snapshot.send_replace(AuthSnapshot {
                                state: AuthState::Failed,
                                error_text: e.user_text(),
                                error_code: code.into(),
                                web_state: "error".into(),
                                personal_state: "error".into(),
                                has_headers: true,
                                ..Default::default()
                            });
                        }
                    }
                }
                Err(WebViewLoginError::Cancelled) => {
                    if let Some(sess) = store.load_session().filter(|s| s.has_auth()) {
                        if let Some(saved) = &sess.cached_account {
                            let _ = snapshot.send_replace(AuthSnapshot {
                                state: AuthState::Ready,
                                playback: PlaybackAuthState::Authorized,
                                account: Some(account_from_saved(saved)),
                                web_state: "ready".into(),
                                personal_state: "ready".into(),
                                has_headers: true,
                                ..Default::default()
                            });
                            return;
                        }
                    }
                    let _ = snapshot.send_replace(AuthSnapshot {
                        state: AuthState::Idle,
                        web_state: "none".into(),
                        personal_state: "none".into(),
                        has_headers: store.has_auth(),
                        ..Default::default()
                    });
                }
                Err(WebViewLoginError::Unavailable(msg)) => {
                    let _ = yt_auth::open_browser("https://music.youtube.com");
                    let _ = snapshot.send_replace(AuthSnapshot {
                        state: AuthState::Failed,
                        error_text: format!("{msg} Opened music.youtube.com in your browser — paste cookies/headers below."),
                        error_code: "webviewUnavailable".into(),
                        web_state: "error".into(),
                        personal_state: "error".into(),
                        has_headers: store.has_auth(),
                        ..Default::default()
                    });
                }
                Err(WebViewLoginError::Failed(msg)) => {
                    let _ = snapshot.send_replace(AuthSnapshot {
                        state: AuthState::Failed,
                        error_text: msg,
                        error_code: "other".into(),
                        web_state: "error".into(),
                        personal_state: "error".into(),
                        has_headers: store.has_auth(),
                        ..Default::default()
                    });
                }
            }
        });
    }
    pub fn start_web_login(&self) {
        self.start_login();
    }
    pub fn reopen_browser(&self) {
        let _ = yt_auth::open_browser("https://music.youtube.com");
    }
    pub fn cancel_login(&self) {
        if let Ok(mut guard) = self.login_cancel.lock() {
            if let Some(tx) = guard.take() {
                let _ = tx.send(());
            }
        }
    }

    pub fn sign_out(&self) {
        self.store.clear();
        let api = self.api.clone();
        self.rt.spawn(async move {
            api.clear_session().await;
        });
        let _ = self.snapshot.send_replace(AuthSnapshot {
            web_state: "none".into(),
            personal_state: "none".into(),
            has_headers: false,
            ..Default::default()
        });
        let _ = self.events.send(AuthEvent::SignedOut);
    }

    pub fn retry(&self) {
        self.start();
    }
    pub fn refresh_profile(&self) {
        self.start();
    }
    pub fn authorize_playback(&self) {
        self.start();
    }
    pub fn disable_playback(&self) {}
    pub fn restart_engine(&self) {}
    pub fn set_personal_client_id(&self, _client_id: Option<String>) {}
    pub fn apply_proxy(&self, input: ProxyInput) {
        let _ = self
            .settings
            .set(SettingKey::ProxyMode, mf_platform::SettingValue::Str(input.mode.clone()));
    }

    pub fn save_headers(&self, json: &str) -> Result<(), String> {
        self.store.save(json).map_err(|e| e.to_string())?;
        self.start();
        Ok(())
    }

    pub fn is_signed_in(&self) -> bool {
        self.snapshot.borrow().account.is_some()
    }
    pub fn is_premium(&self) -> bool {
        self.snapshot.borrow().account.as_ref().is_some_and(|a| a.premium)
    }
    pub fn account(&self) -> Option<Account> {
        self.snapshot.borrow().account.clone()
    }
    pub fn account_id(&self) -> Option<AccountId> {
        self.snapshot
            .borrow()
            .account
            .as_ref()
            .filter(|a| !a.id.is_empty())
            .map(|a| AccountId::new(a.id.clone()))
    }
    pub fn api(&self) -> Arc<YtClient> {
        self.api.clone()
    }
    pub fn snapshot(&self) -> AuthSnapshot {
        self.snapshot.borrow().clone()
    }
    pub fn watch(&self) -> watch::Receiver<AuthSnapshot> {
        self.snapshot.subscribe()
    }
    pub fn subscribe(&self) -> broadcast::Receiver<AuthEvent> {
        self.events.subscribe()
    }
    pub fn proxy(&self) -> crate::ProxyConfig {
        crate::ProxyConfig::System
    }
    pub fn watch_proxy(&self) -> watch::Receiver<crate::ProxyConfig> {
        let (tx, rx) = watch::channel(crate::ProxyConfig::System);
        let _ = tx;
        rx
    }
    pub fn note_api_error(&self, _error: &YtError) {}
    pub fn player(&self) -> &PlayerHandle {
        &self.player
    }
}

/// Compat shim: old sf-services exposed `Grant`.
pub struct Grant;
impl Grant {
    pub fn shared_web_api() -> Self {
        Self
    }
    pub fn redirect_uri(&self) -> String {
        "https://music.youtube.com".to_string()
    }
}
