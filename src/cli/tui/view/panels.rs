use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, List, ListItem, ListState, Paragraph, Wrap};

use super::browse::{clip, wrap_text};
use crate::cli::tui::app::{App, Tab};
use crate::cli::tui::browse::Load;
use crate::cli::tui::panels::{AuthChange, loser_rows, lost_label, sync_lines};
use crate::cli::tui::theme::Theme;

const TAIL: &str = "Tab next tab  ? help  q quit";
const WRAP: usize = 80;

pub fn hints(app: &App) -> Option<String> {
    let p = &app.panels;
    let head = match app.tab {
        Tab::Sync => "s sync now  r refresh",
        Tab::Settings if p.settings.token.is_some() => return Some(" Any key closes".into()),
        Tab::Settings if p.settings.confirm.is_some() => {
            return Some(" y confirm  any other key cancels".into());
        }
        Tab::Settings if p.settings.choosing => {
            return Some(" t new token  o off  Esc cancel".into());
        }
        Tab::Settings if app.typing => return Some(" Enter save  Esc cancel".into()),
        Tab::Settings => "↑↓ field  Enter edit  r refresh",
        Tab::Persona if p.persona.confirm => {
            return Some(" y dismiss  any other key cancels".into());
        }
        Tab::Persona if p.persona.viewing => {
            "↑↓ PgUp PgDn scroll  d dismiss  e edit profile  Esc back"
        }
        Tab::Persona => "↑↓ move  Enter view  d dismiss  e edit profile  r refresh",
        _ => return None,
    };
    Some(format!(" {head}  {TAIL}"))
}

pub fn render(app: &App, frame: &mut Frame, theme: &Theme, area: Rect) {
    match app.tab {
        Tab::Sync => render_sync(app, frame, theme, area),
        Tab::Settings => render_settings(app, frame, theme, area),
        _ => render_persona(app, frame, theme, area),
    }
}

fn block(theme: &Theme, title: &str) -> Block<'static> {
    Block::default()
        .borders(Borders::ALL)
        .border_style(theme.focus())
        .title(format!(" {title} "))
}

fn render_sync(app: &App, frame: &mut Frame, theme: &Theme, area: Rect) {
    let text = match &app.sync {
        Some(s) => sync_lines(s, app.panels.syncing).join("\n"),
        None => "Loading…".into(),
    };
    frame.render_widget(Paragraph::new(text).block(block(theme, "Sync")), area);
}

fn row_line(theme: &Theme, selected: bool, text: String) -> Line<'static> {
    if selected {
        Line::from(Span::styled(format!("> {text}"), theme.selected()))
    } else {
        Line::raw(format!("  {text}"))
    }
}

fn render_settings(app: &App, frame: &mut Frame, theme: &Theme, area: Rect) {
    let s = &app.panels.settings;
    let outer = block(theme, "Settings");
    let view = match &s.data {
        Load::Ready(v) => v,
        Load::Failed(m) => {
            return frame.render_widget(Paragraph::new(format!("Error: {m}")).block(outer), area);
        }
        _ => return frame.render_widget(Paragraph::new("Loading…").block(outer), area),
    };
    let tz = view.timezone.as_deref().unwrap_or("not set");
    let mut lines = vec![
        row_line(theme, s.row == 0, format!("Timezone    {tz}")),
        row_line(
            theme,
            s.row == 1,
            format!("Local auth  {}", if view.auth { "on" } else { "off" }),
        ),
        Line::raw(format!(
            "  Address     {} (change with hippocampus config set local.addr)",
            view.addr
        )),
    ];
    if view.restart_needed {
        lines.push(Line::raw(
            "Restart needed: run hippocampus service install, or restart hippocampus serve. \
             Until then the service, agents and other CLI commands keep the old token.",
        ));
    }
    if app.typing {
        lines.push(Line::raw(format!("Timezone: {}▏", s.input)));
    }
    if let Some(e) = &s.field_error {
        lines.push(Line::from(Span::styled(
            format!("Error: {e}"),
            theme.error(),
        )));
    }
    if s.choosing && s.confirm.is_none() {
        lines.push(Line::raw("Local auth: t new token  o off  Esc cancel"));
    }
    match s.confirm {
        Some(AuthChange::Rotate) => lines.push(Line::raw(
            "Create a new token? The old one stops working after the service restarts. [y/N]",
        )),
        Some(AuthChange::Off) => lines.push(Line::raw(
            "Turn local auth off? Any local process could then use the service. [y/N]",
        )),
        None => {}
    }
    frame.render_widget(
        Paragraph::new(lines).wrap(Wrap { trim: true }).block(outer),
        area,
    );
    if let Some(token) = &s.token {
        render_token(frame, theme, area, token);
    }
}

fn render_token(frame: &mut Frame, theme: &Theme, body: Rect, token: &str) {
    let width = 70.min(body.width);
    let height = 8.min(body.height);
    let area = Rect::new(
        body.x + (body.width - width) / 2,
        body.y + (body.height - height) / 2,
        width,
        height,
    );
    let text = format!(
        "{token}\n\nCopy it now; agents need it in their MCP config (hippocampus init prints \
         it). It applies after the service restarts. Shown once; any key closes."
    );
    frame.render_widget(Clear, area);
    frame.render_widget(
        Paragraph::new(text)
            .wrap(Wrap { trim: true })
            .block(block(theme, "New local token")),
        area,
    );
}

fn render_persona(app: &App, frame: &mut Frame, theme: &Theme, area: Rect) {
    persona_body(app, frame, theme, area);
    if app.panels.persona.confirm && area.height > 2 {
        let line = Rect::new(
            area.x + 1,
            area.y + area.height - 2,
            area.width.saturating_sub(2),
            1,
        );
        frame.render_widget(Clear, line);
        frame.render_widget(
            Paragraph::new("Dismiss this lost version on this device? [y/N]").style(theme.error()),
            line,
        );
    }
}

fn persona_body(app: &App, frame: &mut Frame, theme: &Theme, area: Rect) {
    let p = &app.panels.persona;
    let outer = block(theme, "Persona");
    let view = match &p.data {
        Load::Ready(v) => v,
        Load::Failed(m) => {
            return frame.render_widget(Paragraph::new(format!("Error: {m}")).block(outer), area);
        }
        _ => return frame.render_widget(Paragraph::new("Loading…").block(outer), area),
    };
    let rows = loser_rows(view);
    if rows.is_empty() {
        let text = "No persona conflicts.\n\nPress e to edit your profile.";
        return frame.render_widget(Paragraph::new(text).block(outer), area);
    }
    let row = p.row.min(rows.len() - 1);
    let inner = area.width.saturating_sub(4) as usize;
    if p.viewing {
        let (section, loser) = rows[row];
        let width = inner.min(WRAP);
        let mut lines = vec![
            format!("Section: {}", section.section.as_str()),
            String::new(),
        ];
        lines.push("Current".into());
        lines.extend(wrap_text(
            section.current.as_deref().unwrap_or("(empty)"),
            width,
        ));
        lines.push(String::new());
        lines.push(lost_label(loser));
        lines.extend(wrap_text(&loser.content, width));
        let scroll = (p.scroll as usize).min(lines.len().saturating_sub(1)) as u16;
        let text = lines.join("\n");
        return frame.render_widget(Paragraph::new(text).scroll((scroll, 0)).block(outer), area);
    }
    let items: Vec<ListItem> = rows
        .iter()
        .map(|(s, l)| {
            let head = format!("[{}]  {}  ", s.section.as_str(), lost_label(l));
            let room = inner.saturating_sub(head.chars().count() + 2).max(8);
            ListItem::new(Line::raw(format!("{head}{}", clip(&l.content, room))))
        })
        .collect();
    let title = format!(" Persona: {} conflicting versions ", rows.len());
    let list = List::new(items)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(theme.focus())
                .title(title),
        )
        .highlight_symbol("> ")
        .highlight_style(theme.selected());
    let mut state = ListState::default().with_selected(Some(row));
    frame.render_stateful_widget(list, area, &mut state);
}

#[cfg(test)]
mod tests {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    use super::*;
    use crate::cli::tui::app::Service;
    use crate::cli::tui::panels::fixtures::{config, losers, status};
    use crate::schemas::{SyncErrorInfo, SyncErrorKind};

    fn draw(app: &App) -> String {
        let Ok(mut term) = Terminal::new(TestBackend::new(100, 24));
        let _ = term.draw(|f| crate::cli::tui::view::render(app, f, &Theme::new(false)));
        term.backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect()
    }

    fn on_tab(tab: Tab) -> App {
        let mut app = App::default();
        app.tab = tab;
        app.service = Service::Up;
        app
    }

    #[test]
    fn sync_renders_pending_count_and_last_error_kind() {
        let mut app = on_tab(Tab::Sync);
        let mut s = status(true, 7, true);
        s.last_error = Some(SyncErrorInfo {
            kind: SyncErrorKind::Unreachable,
            status: None,
            at_ms: 1_773_482_400_000,
        });
        app.sync = Some(s);
        let t = draw(&app);
        assert!(t.contains("Pending changes (offline queue): 7"));
        assert!(t.contains("Last error: unreachable"));
        assert!(t.contains("State: halted"));
        assert!(t.contains("s sync now"));
    }

    #[test]
    fn settings_renders_values_and_never_a_token_outside_overlay() {
        let mut app = on_tab(Tab::Settings);
        app.panels.settings.data = Load::Ready(config(true));
        let t = draw(&app);
        assert!(t.contains("Europe/Madrid"));
        assert!(t.contains("Local auth  on"));
        assert!(t.contains("127.0.0.1:7473"));
        assert!(t.contains("Restart needed"));
        assert!(!t.contains("hpl_"));
        app.panels.settings.token = Some("hpl_invented".into());
        let t = draw(&app);
        assert!(t.contains("hpl_invented"));
        assert!(t.contains("Copy it now"));
        app.panels.settings.token = None;
        assert!(!draw(&app).contains("hpl_invented"));
    }

    #[test]
    fn loser_view_shows_both_texts_with_labels() {
        let mut app = on_tab(Tab::Persona);
        app.panels.persona.data = Load::Ready(losers());
        let list = draw(&app);
        assert!(list.contains("Lost version from device abcd1234, 2026-03-14 10:00 UTC"));
        app.panels.persona.viewing = true;
        let t = draw(&app);
        assert!(t.contains("Current"));
        assert!(t.contains("Invented current: likes kites."));
        assert!(t.contains("Lost version from device abcd1234, 2026-03-14 10:00 UTC"));
        assert!(t.contains("Invented lost: likes boats."));
    }

    #[test]
    fn persona_empty_state_is_text() {
        let mut app = on_tab(Tab::Persona);
        app.panels.persona.data = Load::Ready(crate::schemas::LosersView {
            v: 1,
            sections: Vec::new(),
        });
        assert!(draw(&app).contains("No persona conflicts."));
    }
}
