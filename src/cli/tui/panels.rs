use ratatui::crossterm::event::{KeyCode, KeyEvent};

use crate::cli::tui::app::{App, Call, Effect, Pane, Payload, Status, Tab};
use crate::cli::tui::browse::Load;
use crate::domain::PersonaSection;
use crate::schemas::{
    CONFIG_V, ConfigSet, ConfigView, DismissRequest, LOSERS_V, LoserVersion, LosersView,
    SectionLosers, SettingKey, SyncErrorKind, SyncStatus,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthChange {
    Rotate,
    Off,
}

#[derive(Debug, Default)]
pub struct SettingsState {
    pub data: Load<ConfigView>,
    pub row: usize,
    pub input: String,
    pub field_error: Option<String>,
    pub choosing: bool,
    pub confirm: Option<AuthChange>,
    pub token: Option<String>,
    saving: Option<SettingKey>,
}

#[derive(Debug, Default)]
pub struct PersonaState {
    pub data: Load<LosersView>,
    pub row: usize,
    pub viewing: bool,
    pub scroll: u16,
    pub confirm: bool,
    pending: Option<(PersonaSection, String, String)>,
    note: Option<Status>,
}

#[derive(Debug, Default)]
pub struct Panels {
    pub syncing: bool,
    pub settings: SettingsState,
    pub persona: PersonaState,
}

pub const SETTINGS_ROWS: usize = 2;
const INPUT_CAP: usize = 64;
const NOT_LINKED: &str = "not linked; run hippocampus cloud link <url>";

pub fn loser_rows(view: &LosersView) -> Vec<(&SectionLosers, &LoserVersion)> {
    view.sections
        .iter()
        .flat_map(|s| s.losers.iter().map(move |l| (s, l)))
        .collect()
}

pub fn lost_label(loser: &LoserVersion) -> String {
    let device: String = loser.device.chars().take(8).collect();
    let when = chrono::DateTime::from_timestamp_millis(loser.at_ms).map_or_else(
        || "unknown time".to_owned(),
        |t| t.format("%Y-%m-%d %H:%M UTC").to_string(),
    );
    format!("Lost version from device {device}, {when}")
}

fn step(row: &mut usize, len: usize, code: KeyCode) {
    let last = len.saturating_sub(1);
    match code {
        KeyCode::Up | KeyCode::Char('k') => *row = row.saturating_sub(1),
        KeyCode::Down | KeyCode::Char('j') => *row = (*row + 1).min(last),
        KeyCode::Home => *row = 0,
        KeyCode::End => *row = last,
        _ => {}
    }
}

fn is_yes(key: KeyEvent) -> bool {
    matches!(key.code, KeyCode::Char('y' | 'Y'))
}

fn load_config(app: &mut App) -> Vec<Effect> {
    app.panels.settings.data = Load::Loading;
    vec![app.start(Call::Config)]
}

fn load_losers(app: &mut App) -> Vec<Effect> {
    app.panels.persona.data = Load::Loading;
    vec![app.start(Call::Losers)]
}

pub fn on_tab_enter(app: &mut App) -> Vec<Effect> {
    match app.tab {
        Tab::Sync if app.sync.is_none() => vec![app.start(Call::Status)],
        Tab::Settings if matches!(app.panels.settings.data, Load::Idle) => load_config(app),
        Tab::Persona if matches!(app.panels.persona.data, Load::Idle) => load_losers(app),
        _ => Vec::new(),
    }
}

pub fn refresh(app: &mut App) -> Vec<Effect> {
    match app.tab {
        Tab::Settings => load_config(app),
        Tab::Persona => load_losers(app),
        _ => Vec::new(),
    }
}

pub fn modal(app: &App) -> bool {
    let p = &app.panels;
    match app.tab {
        Tab::Settings => {
            p.settings.token.is_some() || p.settings.choosing || p.settings.confirm.is_some()
        }
        Tab::Persona => p.persona.confirm,
        _ => false,
    }
}

pub fn on_key(app: &mut App, key: KeyEvent) -> Vec<Effect> {
    match app.tab {
        Tab::Sync => sync_key(app, key),
        Tab::Settings => settings_key(app, key),
        Tab::Persona => persona_key(app, key),
        _ => Vec::new(),
    }
}

fn kind_label(kind: SyncErrorKind) -> &'static str {
    match kind {
        SyncErrorKind::Transport => "transport",
        SyncErrorKind::Unreachable => "unreachable",
        SyncErrorKind::Unauthorized => "unauthorized",
        SyncErrorKind::Rejected => "rejected",
        SyncErrorKind::TooLarge => "too_large",
        SyncErrorKind::Unsupported => "unsupported",
        SyncErrorKind::Protocol => "protocol",
        SyncErrorKind::Apply => "apply",
        SyncErrorKind::Storage => "storage",
        SyncErrorKind::Certificate => "certificate",
    }
}

fn utc(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms).map_or_else(
        || "unknown".into(),
        |t| t.format("%Y-%m-%d %H:%M UTC").to_string(),
    )
}

pub fn sync_lines(s: &SyncStatus, syncing: bool) -> Vec<String> {
    let mut out = Vec::new();
    if s.linked {
        out.push(format!("Cloud: linked {}", s.url.as_deref().unwrap_or("")));
    } else {
        out.push("Not linked to a cloud: hippocampus cloud link <url>".into());
    }
    out.push(format!("Pending changes (offline queue): {}", s.pending));
    out.push(format!(
        "Last success: {}",
        s.last_success_ms.map_or_else(|| "never".into(), utc)
    ));
    out.push(match s.last_error {
        Some(e) => format!("Last error: {} at {}", kind_label(e.kind), utc(e.at_ms)),
        None => "Last error: none".into(),
    });
    let advice = s.last_error.iter().flat_map(|e| e.kind.advice());
    out.extend(advice.map(|line| format!("  {line}")));
    if s.halted {
        out.push("State: halted (sync stopped; see the last error)".into());
        out.push("  Run: hippocampus cloud relink <url>".into());
    } else {
        out.push("State: active".into());
    }
    if s.blobs_missing > 0 {
        out.push(format!("Blobs missing: {}", s.blobs_missing));
    }
    if syncing {
        out.push("Syncing…".into());
    }
    out
}

fn sync_key(app: &mut App, key: KeyEvent) -> Vec<Effect> {
    if key.code != KeyCode::Char('s') || app.panels.syncing {
        return Vec::new();
    }
    if app.sync.as_ref().is_some_and(|s| !s.linked) {
        app.status = Status::Error(NOT_LINKED.into());
        return Vec::new();
    }
    app.panels.syncing = true;
    vec![app.start(Call::SyncNow)]
}

fn set_setting(app: &mut App, key: SettingKey, value: &str) -> Vec<Effect> {
    app.panels.settings.saving = Some(key);
    let set = ConfigSet {
        v: CONFIG_V,
        key,
        value: value.to_owned(),
    };
    vec![app.start(Call::SetConfig(set))]
}

fn settings_input(app: &mut App, key: KeyEvent) -> Vec<Effect> {
    match key.code {
        KeyCode::Char(c) if app.panels.settings.input.chars().count() < INPUT_CAP => {
            app.panels.settings.input.push(c);
        }
        KeyCode::Backspace => {
            app.panels.settings.input.pop();
        }
        KeyCode::Enter => {
            let value = app.panels.settings.input.trim().to_owned();
            if value.is_empty() {
                app.panels.settings.field_error =
                    Some("enter an IANA name such as Europe/Madrid".into());
            } else {
                return set_setting(app, SettingKey::Timezone, &value);
            }
        }
        _ => {}
    }
    Vec::new()
}

fn settings_key(app: &mut App, key: KeyEvent) -> Vec<Effect> {
    app.panels.settings.field_error = None;
    if app.typing {
        return settings_input(app, key);
    }
    let s = &mut app.panels.settings;
    if s.token.take().is_some() {
        return Vec::new();
    }
    if let Some(change) = s.confirm.take() {
        s.choosing = false;
        if !is_yes(key) {
            return Vec::new();
        }
        return match change {
            AuthChange::Rotate => set_setting(app, SettingKey::LocalAuth, "token"),
            AuthChange::Off => set_setting(app, SettingKey::LocalAuth, "off"),
        };
    }
    if s.choosing {
        match key.code {
            KeyCode::Char('t') => s.confirm = Some(AuthChange::Rotate),
            KeyCode::Char('o') => s.confirm = Some(AuthChange::Off),
            _ => s.choosing = false,
        }
        return Vec::new();
    }
    match key.code {
        KeyCode::Enter if matches!(s.data, Load::Ready(_)) => {
            if s.row == 0 {
                s.input = match &s.data {
                    Load::Ready(v) => v.timezone.clone().unwrap_or_default(),
                    _ => String::new(),
                };
                app.typing = true;
            } else {
                s.choosing = true;
            }
        }
        code => step(&mut s.row, SETTINGS_ROWS, code),
    }
    Vec::new()
}

fn persona_key(app: &mut App, key: KeyEvent) -> Vec<Effect> {
    let p = &mut app.panels.persona;
    if p.confirm {
        p.confirm = false;
        return if is_yes(key) {
            dismiss(app)
        } else {
            Vec::new()
        };
    }
    let count = match &p.data {
        Load::Ready(v) => loser_rows(v).len(),
        _ => 0,
    };
    match key.code {
        KeyCode::Char('e') => return vec![Effect::EditProfile],
        KeyCode::Char('d') if count > 0 => p.confirm = true,
        KeyCode::Enter if count > 0 => {
            p.viewing = true;
            p.scroll = 0;
        }
        KeyCode::Esc => p.viewing = false,
        KeyCode::Up | KeyCode::Char('k') if p.viewing => p.scroll = p.scroll.saturating_sub(1),
        KeyCode::Down | KeyCode::Char('j') if p.viewing => p.scroll = p.scroll.saturating_add(1),
        KeyCode::PageUp if p.viewing => p.scroll = p.scroll.saturating_sub(10),
        KeyCode::PageDown if p.viewing => p.scroll = p.scroll.saturating_add(10),
        code if !p.viewing => step(&mut p.row, count, code),
        _ => {}
    }
    Vec::new()
}

fn dismiss(app: &mut App) -> Vec<Effect> {
    let p = &mut app.panels.persona;
    let Load::Ready(view) = &p.data else {
        return Vec::new();
    };
    let rows = loser_rows(view);
    let Some((section, loser)) = rows.get(p.row.min(rows.len().saturating_sub(1))) else {
        return Vec::new();
    };
    let request = DismissRequest {
        v: LOSERS_V,
        section: section.section,
        rev: loser.rev.clone(),
        device: loser.device.clone(),
    };
    p.pending = Some((request.section, request.rev.clone(), request.device.clone()));
    vec![app.start(Call::Dismiss(request))]
}

fn drop_loser(view: &mut LosersView, section: PersonaSection, rev: &str, device: &str) {
    for s in view.sections.iter_mut().filter(|s| s.section == section) {
        s.losers.retain(|l| !(l.rev == rev && l.device == device));
    }
    view.sections.retain(|s| !s.losers.is_empty());
}

pub fn on_done(app: &mut App, payload: Payload) {
    match payload {
        Payload::SyncNow(r) => {
            app.panels.syncing = false;
            app.sync = Some(r.status);
            app.status = match r.error {
                Some(e) => Status::Error(format!("sync failed ({:?})", e.kind)),
                None => Status::Done("sync finished".into()),
            };
        }
        Payload::Config(view) => app.panels.settings.data = Load::Ready(view),
        Payload::ConfigSet(r) => {
            let s = &mut app.panels.settings;
            let saved = match s.saving.take() {
                Some(SettingKey::Timezone) => {
                    app.typing = false;
                    format!(
                        "timezone = {}",
                        r.view.timezone.as_deref().unwrap_or("not set")
                    )
                }
                _ if r.token.is_some() => "local token rotated".to_owned(),
                _ => "local auth off".to_owned(),
            };
            if r.token.is_some() {
                s.token = r.token;
            }
            s.data = Load::Ready(r.view);
            app.status = Status::Saved(saved);
        }
        Payload::Losers(view) => {
            let p = &mut app.panels.persona;
            let count = loser_rows(&view).len();
            p.row = p.row.min(count.saturating_sub(1));
            p.viewing &= count > 0;
            p.data = Load::Ready(view);
            if let Some(note) = p.note.take() {
                app.status = note;
            }
        }
        Payload::Dismissed(r) => {
            let p = &mut app.panels.persona;
            if let (Some((section, rev, device)), Load::Ready(view)) =
                (p.pending.take(), &mut p.data)
            {
                drop_loser(view, section, &rev, &device);
                let count = loser_rows(view).len();
                p.row = p.row.min(count.saturating_sub(1));
                p.viewing &= count > 0;
            }
            app.status = Status::Done(format!("dismissed; {} left in this section", r.remaining));
        }
        _ => {}
    }
}

pub fn on_error(app: &mut App, pane: Pane, message: &str) {
    match pane {
        Pane::SyncNow => app.panels.syncing = false,
        Pane::Settings => {
            let s = &mut app.panels.settings;
            if s.saving.take().is_some() {
                s.field_error = Some(message.to_owned());
            } else {
                s.data = Load::Failed(message.to_owned());
            }
        }
        Pane::Persona => {
            let p = &mut app.panels.persona;
            if p.pending.take().is_none() {
                p.data = Load::Failed(message.to_owned());
            }
        }
        _ => {}
    }
}

pub fn on_edited(app: &mut App, result: Result<(), String>) -> Vec<Effect> {
    let note = match result {
        Ok(()) => Status::Done("profile edit finished".into()),
        Err(m) => Status::Error(m),
    };
    app.status = note.clone();
    app.panels.persona.note = Some(note);
    load_losers(app)
}

#[cfg(test)]
pub mod fixtures {
    use super::*;
    use crate::schemas::{ConfigSetResponse, SyncStatus};

    pub fn status(linked: bool, pending: u64, halted: bool) -> SyncStatus {
        SyncStatus {
            linked,
            url: linked.then(|| "http://cloud.invented.test".to_owned()),
            pending,
            cursor: 0,
            last_success_ms: None,
            last_error: None,
            next_attempt_ms: None,
            halted,
            blobs_missing: 0,
        }
    }

    pub fn config(restart: bool) -> ConfigView {
        ConfigView {
            v: 1,
            timezone: Some("Europe/Madrid".into()),
            auth: true,
            addr: "127.0.0.1:7473".into(),
            restart_needed: restart,
        }
    }

    pub fn config_set(token: Option<&str>) -> ConfigSetResponse {
        ConfigSetResponse {
            v: 1,
            view: config(true),
            token: token.map(str::to_owned),
        }
    }

    pub fn losers() -> LosersView {
        LosersView {
            v: 1,
            sections: vec![SectionLosers {
                section: PersonaSection::TastesLikes,
                rev: "rev-win".into(),
                current: Some("Invented current: likes kites.".into()),
                losers: vec![
                    LoserVersion {
                        rev: "rev-a".into(),
                        at_ms: 1_773_482_400_000,
                        device: "abcd1234ef".into(),
                        client: "invented".into(),
                        content: "Invented lost: likes boats.".into(),
                    },
                    LoserVersion {
                        rev: "rev-b".into(),
                        at_ms: 1_773_482_500_000,
                        device: "feed5678aa".into(),
                        client: "invented".into(),
                        content: "Invented other: likes hats.".into(),
                    },
                ],
            }],
        }
    }
}

#[cfg(test)]
mod tests {
    use ratatui::crossterm::event::KeyModifiers;

    use super::fixtures::*;
    use super::*;
    use crate::cli::tui::app::{Msg, Service, update};
    use crate::cli::tui::client::{ClientError, Rejection};
    use crate::schemas::{DismissResponse, SyncErrorInfo, SyncErrorKind, SyncNowResponse};

    fn key(app: &mut App, code: KeyCode) -> Vec<Effect> {
        update(app, Msg::Key(KeyEvent::new(code, KeyModifiers::NONE)))
    }

    fn ch(app: &mut App, c: char) -> Vec<Effect> {
        key(app, KeyCode::Char(c))
    }

    fn seq_of(effects: &[Effect]) -> u64 {
        match effects.first() {
            Some(Effect::Call { seq, .. }) => *seq,
            _ => panic!("no call"),
        }
    }

    fn done(app: &mut App, seq: u64, payload: Payload) {
        update(
            app,
            Msg::Done {
                seq,
                result: Ok(payload),
            },
        );
    }

    fn on_tab(tab: Tab) -> App {
        let mut app = App::default();
        app.tab = tab;
        app.service = Service::Up;
        app
    }

    fn settings_app() -> App {
        let mut app = on_tab(Tab::Settings);
        app.panels.settings.data = Load::Ready(config(false));
        app
    }

    fn persona_app() -> App {
        let mut app = on_tab(Tab::Persona);
        app.panels.persona.data = Load::Ready(losers());
        app
    }

    #[test]
    fn sync_tab_shows_queue_and_polls_on_tick() {
        let mut app = App::default();
        ch(&mut app, '4');
        let seq = seq_of(&update(&mut app, Msg::Tick));
        done(&mut app, seq, Payload::Status(status(true, 3, false)));
        assert_eq!(app.sync.as_ref().map(|s| s.pending), Some(3));
        assert_eq!(app.service, Service::Up);
        let again = update(&mut app, Msg::Tick);
        assert!(matches!(
            again.as_slice(),
            [Effect::Call {
                call: Call::Status,
                ..
            }]
        ));
    }

    #[test]
    fn sync_now_key_emits_call_and_shows_syncing() {
        let mut app = on_tab(Tab::Sync);
        app.sync = Some(status(true, 1, false));
        let fx = ch(&mut app, 's');
        assert!(matches!(
            fx.as_slice(),
            [Effect::Call {
                call: Call::SyncNow,
                ..
            }]
        ));
        assert!(app.panels.syncing);
        assert!(ch(&mut app, 's').is_empty());
        update(&mut app, Msg::Tick);
        let seq = seq_of(&fx);
        let report = SyncNowResponse {
            report: None,
            error: None,
            status: status(true, 0, false),
        };
        done(&mut app, seq, Payload::SyncNow(report));
        assert!(!app.panels.syncing);
        assert_eq!(app.status, Status::Done("sync finished".into()));
    }

    #[test]
    fn not_linked_message() {
        let mut app = on_tab(Tab::Sync);
        app.sync = Some(status(false, 0, false));
        assert!(ch(&mut app, 's').is_empty());
        assert_eq!(app.status, Status::Error(NOT_LINKED.into()));
        app.sync = None;
        let fx = ch(&mut app, 's');
        let seq = seq_of(&fx);
        let err = ClientError::Rejected(Rejection {
            status: 409,
            code: "not_linked".into(),
        });
        update(
            &mut app,
            Msg::Done {
                seq,
                result: Err(err),
            },
        );
        assert_eq!(app.status, Status::Error(NOT_LINKED.into()));
        assert!(!app.panels.syncing);
    }

    #[test]
    fn halted_shown_as_word() {
        let mut app = on_tab(Tab::Sync);
        app.sync = Some(status(true, 0, true));
        let e = SyncErrorInfo {
            kind: SyncErrorKind::Unauthorized,
            status: Some(401),
            at_ms: 0,
        };
        if let Some(s) = app.sync.as_mut() {
            s.last_error = Some(e);
        }
        let lines = sync_lines(app.sync.as_ref().unwrap(), false).join("\n");
        assert!(lines.contains("State: halted"));
        assert!(lines.contains("hippocampus cloud relink <url>"));
        assert!(lines.contains("Last error: unauthorized"));
    }

    fn tz_rejection() -> ClientError {
        ClientError::Rejected(Rejection {
            status: 422,
            code: "unknown_timezone".into(),
        })
    }

    #[test]
    fn timezone_edit_submit_emits_set_config() {
        let mut app = settings_app();
        key(&mut app, KeyCode::Enter);
        assert!(app.typing);
        assert_eq!(app.panels.settings.input, "Europe/Madrid");
        for _ in 0..13 {
            key(&mut app, KeyCode::Backspace);
        }
        for c in "Asia/Tokyo".chars() {
            ch(&mut app, c);
        }
        let fx = key(&mut app, KeyCode::Enter);
        match fx.as_slice() {
            [
                Effect::Call {
                    call: Call::SetConfig(set),
                    ..
                },
            ] => {
                assert_eq!(set.key, SettingKey::Timezone);
                assert_eq!(set.value, "Asia/Tokyo");
            }
            other => panic!("unexpected {other:?}"),
        }
        let mut saved = config_set(None);
        saved.view.timezone = Some("Asia/Tokyo".into());
        done(&mut app, seq_of(&fx), Payload::ConfigSet(saved));
        assert!(!app.typing);
        assert_eq!(app.status, Status::Saved("timezone = Asia/Tokyo".into()));
    }

    #[test]
    fn timezone_rejection_shows_inline_error_and_keeps_input() {
        let mut app = settings_app();
        key(&mut app, KeyCode::Enter);
        for c in "x".chars() {
            ch(&mut app, c);
        }
        let fx = key(&mut app, KeyCode::Enter);
        update(
            &mut app,
            Msg::Done {
                seq: seq_of(&fx),
                result: Err(tz_rejection()),
            },
        );
        assert!(app.typing);
        assert_eq!(app.panels.settings.input, "Europe/Madridx");
        let inline = app.panels.settings.field_error.clone().unwrap_or_default();
        assert!(inline.contains("unknown timezone"));
        assert!(matches!(app.status, Status::Error(_)));
    }

    #[test]
    fn auth_rotate_requires_confirm_default_no() {
        for no in [KeyCode::Char('n'), KeyCode::Esc, KeyCode::Enter] {
            let mut app = settings_app();
            key(&mut app, KeyCode::Down);
            key(&mut app, KeyCode::Enter);
            assert!(app.panels.settings.choosing);
            assert!(ch(&mut app, 't').is_empty());
            assert_eq!(app.panels.settings.confirm, Some(AuthChange::Rotate));
            assert!(key(&mut app, no).is_empty());
            assert_eq!(app.panels.settings.confirm, None);
            assert!(!app.panels.settings.choosing);
        }
        let mut app = settings_app();
        key(&mut app, KeyCode::Down);
        key(&mut app, KeyCode::Enter);
        ch(&mut app, 't');
        let fx = ch(&mut app, 'y');
        match fx.as_slice() {
            [
                Effect::Call {
                    call: Call::SetConfig(set),
                    ..
                },
            ] => {
                assert_eq!(set.key, SettingKey::LocalAuth);
                assert_eq!(set.value, "token");
            }
            other => panic!("unexpected {other:?}"),
        }
        key(&mut app, KeyCode::Down);
        key(&mut app, KeyCode::Enter);
        ch(&mut app, 'o');
        let off = ch(&mut app, 'y');
        assert!(matches!(
            off.as_slice(),
            [Effect::Call { call: Call::SetConfig(s), .. }] if s.value == "off"
        ));
    }

    #[test]
    fn rotated_token_overlay_then_cleared_from_state() {
        let mut app = settings_app();
        key(&mut app, KeyCode::Down);
        key(&mut app, KeyCode::Enter);
        ch(&mut app, 't');
        let fx = ch(&mut app, 'y');
        done(
            &mut app,
            seq_of(&fx),
            Payload::ConfigSet(config_set(Some("hpl_invented"))),
        );
        assert_eq!(app.panels.settings.token.as_deref(), Some("hpl_invented"));
        assert!(modal(&app));
        assert!(ch(&mut app, 'q').is_empty());
        assert!(!app.quit);
        assert_eq!(app.panels.settings.token, None);
        assert!(!format!("{app:?}").contains("hpl_invented"));
    }

    #[test]
    fn restart_needed_line() {
        let mut app = settings_app();
        let fx = refresh(&mut app);
        done(&mut app, seq_of(&fx), Payload::Config(config(true)));
        let Load::Ready(v) = &app.panels.settings.data else {
            panic!("not ready")
        };
        assert!(v.restart_needed);
    }

    #[test]
    fn persona_e_emits_edit_profile() {
        let mut app = persona_app();
        assert!(matches!(
            ch(&mut app, 'e').as_slice(),
            [Effect::EditProfile]
        ));
    }

    #[test]
    fn edited_result_status_and_reload() {
        let mut app = persona_app();
        let fx = update(&mut app, Msg::Edited(Ok(())));
        assert_eq!(app.status, Status::Done("profile edit finished".into()));
        assert!(matches!(
            fx.as_slice(),
            [Effect::Call {
                call: Call::Losers,
                ..
            }]
        ));
        done(&mut app, seq_of(&fx), Payload::Losers(losers()));
        assert_eq!(app.status, Status::Done("profile edit finished".into()));
        let fx = update(&mut app, Msg::Edited(Err("boom".into())));
        assert_eq!(app.status, Status::Error("boom".into()));
        assert!(matches!(
            fx.as_slice(),
            [Effect::Call {
                call: Call::Losers,
                ..
            }]
        ));
    }

    #[test]
    fn dismiss_requires_confirm_and_sends_rev_device() {
        let mut app = persona_app();
        assert!(ch(&mut app, 'd').is_empty());
        assert!(app.panels.persona.confirm);
        assert!(ch(&mut app, 'n').is_empty());
        assert!(!app.panels.persona.confirm);
        key(&mut app, KeyCode::Down);
        ch(&mut app, 'd');
        let fx = ch(&mut app, 'y');
        match fx.as_slice() {
            [
                Effect::Call {
                    call: Call::Dismiss(r),
                    ..
                },
            ] => {
                assert_eq!(r.section, PersonaSection::TastesLikes);
                assert_eq!(r.rev, "rev-b");
                assert_eq!(r.device, "feed5678aa");
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn dismiss_success_removes_row_and_shows_remaining() {
        let mut app = persona_app();
        ch(&mut app, 'd');
        let fx = ch(&mut app, 'y');
        done(
            &mut app,
            seq_of(&fx),
            Payload::Dismissed(DismissResponse { v: 1, remaining: 1 }),
        );
        let Load::Ready(v) = &app.panels.persona.data else {
            panic!("not ready")
        };
        let rows = loser_rows(v);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].1.rev, "rev-b");
        assert_eq!(
            app.status,
            Status::Done("dismissed; 1 left in this section".into())
        );
        ch(&mut app, 'd');
        let fx = ch(&mut app, 'y');
        done(
            &mut app,
            seq_of(&fx),
            Payload::Dismissed(DismissResponse { v: 1, remaining: 0 }),
        );
        let Load::Ready(v) = &app.panels.persona.data else {
            panic!("not ready")
        };
        assert!(v.sections.is_empty());
    }

    #[test]
    fn no_conflicts_empty_state() {
        let mut app = on_tab(Tab::Persona);
        let fx = on_tab_enter(&mut app);
        done(
            &mut app,
            seq_of(&fx),
            Payload::Losers(LosersView {
                v: 1,
                sections: Vec::new(),
            }),
        );
        assert!(ch(&mut app, 'd').is_empty());
        assert!(!app.panels.persona.confirm);
        assert!(key(&mut app, KeyCode::Enter).is_empty());
        assert!(!app.panels.persona.viewing);
    }
}
