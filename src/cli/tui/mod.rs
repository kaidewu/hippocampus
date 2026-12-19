use std::io::{IsTerminal, Write};
use std::sync::Arc;
use std::sync::mpsc::{Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event};

use super::CliError;
use super::sync::service_addr;
use crate::schemas::config::Config;

pub mod app;
pub mod browse;
pub mod client;
pub mod panels;
pub mod theme;
pub mod view;

use app::{App, Call, Effect, Msg, Payload, update};
use client::{ClientError, ServiceClient};
use theme::Theme;

const POLL: Duration = Duration::from_millis(50);
const TICK: Duration = Duration::from_secs(5);

struct TerminalGuard {
    term: DefaultTerminal,
}

impl TerminalGuard {
    fn enter() -> std::io::Result<Self> {
        match ratatui::try_init() {
            Ok(term) => Ok(Self { term }),
            Err(e) => {
                let _ = ratatui::try_restore();
                Err(e)
            }
        }
    }
}

impl TerminalGuard {
    fn suspend(&mut self) -> std::io::Result<()> {
        ratatui::try_restore()
    }

    fn resume(&mut self) -> std::io::Result<()> {
        ratatui::crossterm::terminal::enable_raw_mode()?;
        ratatui::crossterm::execute!(
            std::io::stdout(),
            ratatui::crossterm::terminal::EnterAlternateScreen
        )?;
        self.term.clear()
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        ratatui::restore();
    }
}

fn execute(client: &ServiceClient, call: Call) -> Result<Payload, ClientError> {
    match call {
        Call::Status => client.status().map(Payload::Status),
        Call::SyncNow => client.sync_now().map(Payload::SyncNow),
        Call::Search(q) => client.search(&q).map(Payload::Search),
        Call::Nodes(q) => client.nodes(&q).map(Payload::Nodes),
        Call::Docs(q) => client.documents(&q).map(Payload::Docs),
        Call::Read { handle, offset } => client.read(&handle, offset).map(Payload::Read),
        Call::Losers => client.losers().map(Payload::Losers),
        Call::Dismiss(r) => client.dismiss(&r).map(Payload::Dismissed),
        Call::Config => client.config().map(Payload::Config),
        Call::SetConfig(s) => client.set_config(&s).map(Payload::ConfigSet),
    }
}

fn edit_profile(guard: &mut TerminalGuard, config: &Config) -> Result<(), String> {
    guard.suspend().map_err(|e| e.to_string())?;
    println!("Opening your editor for the profile…");
    let result = super::profile::run_for(config).map_err(|e| e.to_string());
    if let Err(message) = &result {
        println!("Error: {message}");
    }
    print!("Press Enter to return to hippocampus tui");
    let _ = std::io::stdout().flush();
    let _ = std::io::stdin().read_line(&mut String::new());
    guard.resume().map_err(|e| e.to_string())?;
    result
}

struct Runtime {
    guard: TerminalGuard,
    config: Config,
    client: Arc<ServiceClient>,
    tx: Sender<Msg>,
}

impl Runtime {
    fn apply(&mut self, app: &mut App, effects: Vec<Effect>) {
        for effect in effects {
            match effect {
                Effect::Call { seq, call } => {
                    let (client, tx) = (self.client.clone(), self.tx.clone());
                    // ponytail: one thread per call; a small pool if call volume ever matters
                    thread::spawn(move || {
                        let result = execute(&client, call);
                        let _ = tx.send(Msg::Done { seq, result });
                    });
                }
                Effect::EditProfile => {
                    let result = edit_profile(&mut self.guard, &self.config);
                    let next = update(app, Msg::Edited(result));
                    self.apply(app, next);
                }
            }
        }
    }

    fn dispatch(&mut self, app: &mut App, msg: Msg) {
        let effects = update(app, msg);
        self.apply(app, effects);
    }
}

pub fn run(config: Config) -> Result<(), CliError> {
    if !(std::io::stdin().is_terminal() && std::io::stdout().is_terminal()) {
        return Err(CliError::NoTuiTerminal);
    }
    let addr = service_addr(&config);
    let client = Arc::new(ServiceClient::new(addr, config.local.token.clone()));
    let theme = Theme::from_env();
    let (tx, rx) = channel::<Msg>();
    let guard = TerminalGuard::enter()?;
    let mut rt = Runtime {
        guard,
        config,
        client,
        tx,
    };
    let mut app = App::new(addr.to_string());
    let mut dirty = true;
    let mut last_tick = Instant::now();
    rt.dispatch(&mut app, Msg::Tick);
    while !app.quit {
        if dirty {
            rt.guard.term.draw(|f| view::render(&app, f, &theme))?;
            dirty = false;
        }
        if event::poll(POLL)? {
            match event::read()? {
                Event::Key(key) => {
                    rt.dispatch(&mut app, Msg::Key(key));
                    dirty = true;
                }
                Event::Resize(..) => dirty = true,
                _ => {}
            }
        }
        while let Ok(msg) = rx.try_recv() {
            rt.dispatch(&mut app, msg);
            dirty = true;
        }
        if last_tick.elapsed() >= TICK {
            last_tick = Instant::now();
            rt.dispatch(&mut app, Msg::Tick);
            dirty = true;
        }
    }
    Ok(())
}
