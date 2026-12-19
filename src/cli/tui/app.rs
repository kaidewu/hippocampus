use std::collections::HashMap;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use super::browse;
use super::client::{ClientError, DocQuery, NodeQuery, SearchQuery};
use super::panels;
use crate::schemas::{
    ConfigSet, ConfigSetResponse, ConfigView, DismissRequest, DismissResponse, LibraryDoc,
    LibraryNode, ListPage, LosersView, ReadOutput, SearchResponse, SyncNowResponse, SyncStatus,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Search,
    Nodes,
    Documents,
    Sync,
    Settings,
    Persona,
}

impl Tab {
    pub const ALL: [Tab; 6] = [
        Tab::Search,
        Tab::Nodes,
        Tab::Documents,
        Tab::Sync,
        Tab::Settings,
        Tab::Persona,
    ];

    pub fn index(self) -> usize {
        Tab::ALL.iter().position(|t| *t == self).unwrap_or(0)
    }

    pub fn title(self) -> &'static str {
        match self {
            Tab::Search => "Search",
            Tab::Nodes => "Nodes",
            Tab::Documents => "Documents",
            Tab::Sync => "Sync",
            Tab::Settings => "Settings",
            Tab::Persona => "Persona",
        }
    }

    fn step(self, forward: bool) -> Tab {
        let n = Tab::ALL.len();
        let i = self.index();
        Tab::ALL[if forward {
            (i + 1) % n
        } else {
            (i + n - 1) % n
        }]
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Service {
    #[default]
    Unknown,
    Up,
    Down,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Status {
    #[default]
    Idle,
    Loading,
    Error(String),
    Saved(String),
    Done(String),
}

#[derive(Clone, Debug)]
pub enum Call {
    Status,
    SyncNow,
    Search(SearchQuery),
    Nodes(NodeQuery),
    Docs(DocQuery),
    Read { handle: String, offset: Option<u32> },
    Losers,
    Dismiss(DismissRequest),
    Config,
    SetConfig(ConfigSet),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Payload {
    Status(SyncStatus),
    SyncNow(SyncNowResponse),
    Search(SearchResponse),
    Nodes(ListPage<LibraryNode>),
    Docs(ListPage<LibraryDoc>),
    Read(ReadOutput),
    Losers(LosersView),
    Dismissed(DismissResponse),
    Config(ConfigView),
    ConfigSet(ConfigSetResponse),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Pane {
    Sync,
    SyncNow,
    Search,
    Nodes,
    Docs,
    Detail,
    Settings,
    Persona,
}

impl Call {
    fn pane(&self) -> Pane {
        match self {
            Call::Status => Pane::Sync,
            Call::SyncNow => Pane::SyncNow,
            Call::Search(_) => Pane::Search,
            Call::Nodes(_) => Pane::Nodes,
            Call::Docs(_) => Pane::Docs,
            Call::Read { .. } => Pane::Detail,
            Call::Losers | Call::Dismiss(_) => Pane::Persona,
            Call::Config | Call::SetConfig(_) => Pane::Settings,
        }
    }
}

#[derive(Debug)]
pub enum Msg {
    Key(KeyEvent),
    Tick,
    Done {
        seq: u64,
        result: Result<Payload, ClientError>,
    },
    Edited(Result<(), String>),
}

#[derive(Debug)]
pub enum Effect {
    Call { seq: u64, call: Call },
    EditProfile,
}

#[derive(Debug, Default)]
pub struct App {
    pub tab: Tab,
    pub service: Service,
    pub status: Status,
    pub help: bool,
    pub quit: bool,
    pub typing: bool,
    pub addr: String,
    pub sync: Option<SyncStatus>,
    pub browse: browse::Browse,
    pub panels: panels::Panels,
    waiting: HashMap<u64, Pane>,
    seq: u64,
}

impl App {
    pub fn new(addr: String) -> Self {
        Self {
            addr,
            ..Self::default()
        }
    }

    pub fn start(&mut self, call: Call) -> Effect {
        self.seq += 1;
        let pane = call.pane();
        self.waiting.retain(|_, p| *p != pane);
        self.waiting.insert(self.seq, pane);
        Effect::Call {
            seq: self.seq,
            call,
        }
    }

    fn refresh(&mut self) -> Vec<Effect> {
        match self.tab {
            Tab::Sync => vec![self.start(Call::Status)],
            Tab::Settings | Tab::Persona => panels::refresh(self),
            _ => browse::refresh(self),
        }
    }

    fn done(&mut self, seq: u64, result: Result<Payload, ClientError>) {
        let Some(pane) = self.waiting.remove(&seq) else {
            return;
        };
        match result {
            Ok(payload) => {
                self.service = Service::Up;
                self.status = Status::Idle;
                match payload {
                    Payload::Status(s) => self.sync = Some(s),
                    other => {
                        browse::on_done(self, other.clone());
                        panels::on_done(self, other);
                    }
                }
            }
            Err(e) => {
                browse::on_error(self, pane, e.to_string());
                panels::on_error(self, pane, &e.to_string());
                if e == ClientError::Down {
                    self.service = Service::Down;
                } else {
                    self.status = Status::Error(e.to_string());
                }
            }
        }
    }

    fn key(&mut self, key: KeyEvent) -> Vec<Effect> {
        if key.kind != KeyEventKind::Press {
            return Vec::new();
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            self.quit = true;
            return Vec::new();
        }
        if matches!(self.status, Status::Error(_)) {
            self.status = Status::Idle;
        }
        if self.help {
            if matches!(key.code, KeyCode::Esc | KeyCode::Char('?')) {
                self.help = false;
            }
            return Vec::new();
        }
        if panels::modal(self) {
            return panels::on_key(self, key);
        }
        if self.typing {
            if key.code == KeyCode::Esc {
                self.typing = false;
                return Vec::new();
            }
            return self.tab_key(key);
        }
        match key.code {
            KeyCode::Char('q') => self.quit = true,
            KeyCode::Char('?') => self.help = true,
            KeyCode::Char('r') => return self.refresh(),
            KeyCode::Tab => return self.goto(self.tab.step(true)),
            KeyCode::BackTab => return self.goto(self.tab.step(false)),
            KeyCode::Char(c @ '1'..='6') => return self.goto(Tab::ALL[c as usize - '1' as usize]),
            _ => return self.tab_key(key),
        }
        Vec::new()
    }

    fn tab_key(&mut self, key: KeyEvent) -> Vec<Effect> {
        match self.tab {
            Tab::Sync | Tab::Settings | Tab::Persona => panels::on_key(self, key),
            _ => browse::on_key(self, key),
        }
    }

    fn goto(&mut self, tab: Tab) -> Vec<Effect> {
        if tab != self.tab {
            self.browse.stack.clear();
        }
        self.tab = tab;
        let mut effects = browse::on_tab_enter(self);
        effects.extend(panels::on_tab_enter(self));
        effects
    }
}

pub fn update(app: &mut App, msg: Msg) -> Vec<Effect> {
    match msg {
        Msg::Key(key) => app.key(key),
        Msg::Tick => {
            if app.service != Service::Up || app.tab == Tab::Sync {
                vec![app.start(Call::Status)]
            } else {
                Vec::new()
            }
        }
        Msg::Done { seq, result } => {
            app.done(seq, result);
            Vec::new()
        }
        Msg::Edited(result) => panels::on_edited(app, result),
    }
}

#[cfg(test)]
mod tests {
    use ratatui::crossterm::event::KeyEventState;

    use super::*;

    fn press(code: KeyCode) -> Msg {
        Msg::Key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    fn ch(c: char) -> Msg {
        press(KeyCode::Char(c))
    }

    fn status() -> SyncStatus {
        SyncStatus {
            linked: false,
            url: None,
            pending: 0,
            cursor: 0,
            last_success_ms: None,
            last_error: None,
            next_attempt_ms: None,
            halted: false,
            blobs_missing: 0,
        }
    }

    fn probe(app: &mut App) -> u64 {
        match update(app, Msg::Tick).pop() {
            Some(Effect::Call { seq, call }) => {
                assert!(matches!(call, Call::Status));
                seq
            }
            Some(Effect::EditProfile) | None => panic!("no probe"),
        }
    }

    #[test]
    fn tabs_by_number_and_tab_key() {
        let mut app = App::default();
        update(&mut app, ch('4'));
        assert_eq!(app.tab, Tab::Sync);
        update(&mut app, press(KeyCode::Tab));
        assert_eq!(app.tab, Tab::Settings);
        update(&mut app, press(KeyCode::BackTab));
        assert_eq!(app.tab, Tab::Sync);
        update(&mut app, ch('1'));
        update(&mut app, press(KeyCode::BackTab));
        assert_eq!(app.tab, Tab::Persona);
        update(&mut app, press(KeyCode::Tab));
        assert_eq!(app.tab, Tab::Search);
    }

    #[test]
    fn q_quits_but_not_while_typing() {
        let mut app = App {
            typing: true,
            ..App::default()
        };
        update(&mut app, ch('q'));
        assert!(!app.quit);
        update(&mut app, press(KeyCode::Esc));
        update(&mut app, ch('q'));
        assert!(app.quit);
    }

    #[test]
    fn ctrl_c_always_quits() {
        let mut app = App {
            typing: true,
            help: true,
            ..App::default()
        };
        let key = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
        update(&mut app, Msg::Key(key));
        assert!(app.quit);
    }

    #[test]
    fn release_events_ignored() {
        let mut app = App::default();
        let mut key = KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE);
        key.kind = KeyEventKind::Release;
        key.state = KeyEventState::NONE;
        update(&mut app, Msg::Key(key));
        assert!(!app.quit);
        key.kind = KeyEventKind::Repeat;
        update(&mut app, Msg::Key(key));
        assert!(!app.quit);
    }

    #[test]
    fn stale_result_dropped() {
        let mut app = App::default();
        let first = probe(&mut app);
        let second = probe(&mut app);
        assert_ne!(first, second);
        let stale = Msg::Done {
            seq: first,
            result: Ok(Payload::Status(status())),
        };
        update(&mut app, stale);
        assert_eq!(app.service, Service::Unknown);
        assert!(app.sync.is_none());
        let fresh = Msg::Done {
            seq: second,
            result: Ok(Payload::Status(status())),
        };
        update(&mut app, fresh);
        assert_eq!(app.service, Service::Up);
        assert!(app.sync.is_some());
    }

    #[test]
    fn down_then_tick_probes_status() {
        let mut app = App::default();
        let seq = probe(&mut app);
        update(
            &mut app,
            Msg::Done {
                seq,
                result: Err(ClientError::Down),
            },
        );
        assert_eq!(app.service, Service::Down);
        probe(&mut app);
    }

    #[test]
    fn success_marks_up() {
        let mut app = App {
            service: Service::Down,
            ..App::default()
        };
        let seq = probe(&mut app);
        update(
            &mut app,
            Msg::Done {
                seq,
                result: Ok(Payload::Status(status())),
            },
        );
        assert_eq!(app.service, Service::Up);
        assert!(update(&mut app, Msg::Tick).is_empty());
    }

    #[test]
    fn error_status_cleared_on_next_key() {
        let mut app = App::default();
        let seq = probe(&mut app);
        update(
            &mut app,
            Msg::Done {
                seq,
                result: Err(ClientError::Transport),
            },
        );
        assert!(matches!(app.status, Status::Error(_)));
        update(&mut app, ch('2'));
        assert_eq!(app.status, Status::Idle);
    }

    #[test]
    fn help_toggles() {
        let mut app = App::default();
        update(&mut app, ch('?'));
        assert!(app.help);
        update(&mut app, ch('q'));
        assert!(!app.quit);
        update(&mut app, press(KeyCode::Esc));
        assert!(!app.help);
        update(&mut app, ch('?'));
        update(&mut app, ch('?'));
        assert!(!app.help);
    }
}
