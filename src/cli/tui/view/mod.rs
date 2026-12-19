use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph, Wrap};

mod browse;
mod panels;

use super::app::{App, Service, Status, Tab};
use super::theme::Theme;

pub const MIN_WIDTH: u16 = 60;
pub const MIN_HEIGHT: u16 = 16;
const WIDE: u16 = 100;
const HINTS: &str = "1-6 tabs  Tab next tab  r refresh  ? help  q quit";
const HELP: &[&str] = &[
    "1-6        jump to a tab",
    "Tab        next tab",
    "Shift+Tab  previous tab",
    "r          refresh the current tab",
    "?          close or open this help",
    "Esc        back, or close an overlay",
    "q          quit",
    "Ctrl+C     quit, also while typing",
];

pub fn render(app: &App, frame: &mut Frame, theme: &Theme) {
    let area = frame.area();
    if area.width < MIN_WIDTH || area.height < MIN_HEIGHT {
        let text = format!(
            "Terminal too small: need {MIN_WIDTH}x{MIN_HEIGHT}, have {}x{}. Resize or press q.",
            area.width, area.height
        );
        frame.render_widget(Paragraph::new(text).wrap(Wrap { trim: true }), area);
        return;
    }
    let [tabs, body, status, hints] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(area);
    frame.render_widget(Paragraph::new(tab_bar(app, theme, tabs.width)), tabs);
    render_body(app, frame, theme, body);
    frame.render_widget(Paragraph::new(status_line(&app.status, theme)), status);
    let hint = browse::hints(app)
        .or_else(|| panels::hints(app))
        .unwrap_or_else(|| format!(" {HINTS}"));
    frame.render_widget(Paragraph::new(hint), hints);
    if app.help {
        render_help(frame, theme, body);
    }
}

fn service_label(service: Service) -> &'static str {
    match service {
        Service::Up => "service: up",
        Service::Down => "service: DOWN",
        Service::Unknown => "service: ?",
    }
}

fn tab_bar(app: &App, theme: &Theme, width: u16) -> Line<'static> {
    let wide = width >= WIDE;
    let mut spans = vec![Span::raw(if wide { " Hippocampus  " } else { " " })];
    for (i, tab) in Tab::ALL.iter().enumerate() {
        let label = format!("{} {}", i + 1, tab.title());
        if *tab == app.tab {
            spans.push(Span::styled(format!("[{label}]"), theme.active_tab()));
        } else if wide {
            spans.push(Span::raw(format!(" {label} ")));
        } else {
            spans.push(Span::raw(format!(" {} ", i + 1)));
        }
        spans.push(Span::raw(" "));
    }
    let used: usize = spans.iter().map(Span::width).sum();
    let label = service_label(app.service);
    let pad = (width as usize).saturating_sub(used + label.len() + 1);
    spans.push(Span::raw(" ".repeat(pad)));
    spans.push(Span::raw(label));
    Line::from(spans)
}

fn status_line(status: &Status, theme: &Theme) -> Line<'static> {
    match status {
        Status::Idle => Line::raw(""),
        Status::Loading => Line::raw(" Loading…"),
        Status::Error(m) => Line::from(Span::styled(format!(" Error: {m}"), theme.error())),
        Status::Saved(m) => Line::raw(format!(" Saved: {m}")),
        Status::Done(m) => Line::raw(format!(" Done: {m}")),
    }
}

fn render_body(app: &App, frame: &mut Frame, theme: &Theme, area: Rect) {
    if app.service != Service::Down && matches!(app.tab, Tab::Search | Tab::Nodes | Tab::Documents)
    {
        return browse::render(app, frame, theme, area);
    }
    if app.service != Service::Down && matches!(app.tab, Tab::Sync | Tab::Settings | Tab::Persona) {
        return panels::render(app, frame, theme, area);
    }
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(theme.focus())
        .title(format!(" {} ", app.tab.title()));
    let text = if app.service == Service::Down {
        format!(
            "Service not running at {}. Start it: hippocampus serve, or hippocampus service \
             install. Retrying every 5 s - r retry now, q quit.",
            app.addr
        )
    } else {
        "This screen is not available yet.".to_owned()
    };
    frame.render_widget(
        Paragraph::new(text).wrap(Wrap { trim: true }).block(block),
        area,
    );
}

fn render_help(frame: &mut Frame, theme: &Theme, body: Rect) {
    let width = 44.min(body.width);
    let height = (HELP.len() as u16 + 2).min(body.height);
    let area = Rect::new(
        body.x + (body.width - width) / 2,
        body.y + (body.height - height) / 2,
        width,
        height,
    );
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(theme.focus())
        .title(" Help ");
    frame.render_widget(Clear, area);
    frame.render_widget(Paragraph::new(HELP.join("\n")).block(block), area);
}

#[cfg(test)]
mod tests {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::buffer::Buffer;
    use ratatui::style::Color;

    use super::*;

    fn draw(app: &App, theme: Theme, w: u16, h: u16) -> Buffer {
        let Ok(mut term) = Terminal::new(TestBackend::new(w, h));
        let _ = term.draw(|f| render(app, f, &theme));
        term.backend().buffer().clone()
    }

    fn text(buf: &Buffer) -> String {
        buf.content().iter().map(|c| c.symbol()).collect()
    }

    fn up() -> App {
        let mut app = App::new("127.0.0.1:7473".into());
        app.service = Service::Up;
        app
    }

    #[test]
    fn frame_80x24_has_tabs_status_hints() {
        let t = text(&draw(&up(), Theme::new(true), 80, 24));
        assert!(t.contains("[1 Search]"));
        assert!(t.contains("service: up"));
        assert!(t.contains("? help  q quit"));
    }

    #[test]
    fn too_small_59x15_message() {
        let t = text(&draw(&up(), Theme::new(true), 59, 15));
        assert!(t.contains("Terminal too small"));
        assert!(!t.contains("[1 Search]"));
    }

    #[test]
    fn service_down_body_text() {
        let mut app = up();
        app.service = Service::Down;
        let t = text(&draw(&app, Theme::new(true), 100, 24));
        assert!(t.contains("service: DOWN"));
        assert!(t.contains("Service not running at 127.0.0.1:7473"));
    }

    #[test]
    fn no_color_theme_sets_no_fg_bg() {
        let mut app = up();
        app.status = Status::Error("boom".into());
        app.help = true;
        let buf = draw(&app, Theme::new(false), 80, 24);
        assert!(
            buf.content()
                .iter()
                .all(|c| c.fg == Color::Reset && c.bg == Color::Reset)
        );
    }

    #[test]
    fn color_theme_sets_a_color() {
        let buf = draw(&up(), Theme::new(true), 80, 24);
        assert!(buf.content().iter().any(|c| c.fg == Color::Cyan));
    }

    #[test]
    fn active_tab_has_text_marker_without_color() {
        let mut app = up();
        app.tab = Tab::Sync;
        let t = text(&draw(&app, Theme::new(false), 80, 24));
        assert!(t.contains("[4 Sync]"));
        assert!(!t.contains("[1 Search]"));
    }

    #[test]
    fn help_overlay_lists_bindings() {
        let mut app = up();
        app.help = true;
        let t = text(&draw(&app, Theme::new(true), 80, 24));
        assert!(t.contains("Ctrl+C     quit, also while typing"));
    }
}
