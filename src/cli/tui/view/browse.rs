use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, List, ListItem, ListState, Paragraph};

use crate::cli::tui::app::{App, Tab};
use crate::cli::tui::browse::{Detail, Load, node_type_label};
use crate::cli::tui::client::Sort;
use crate::cli::tui::theme::Theme;
use crate::schemas::{DocumentPage, LinkDir, NodeCard, ReadOutput};

const TAIL: &str = "? help  q quit";
const WRAP: usize = 80;

pub fn clip(s: &str, max: usize) -> String {
    let flat: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max {
        return flat;
    }
    let keep = max.saturating_sub(1);
    let mut out: String = flat.chars().take(keep).collect();
    out.push('…');
    out
}

pub fn wrap_text(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut out = Vec::new();
    for src in text.lines() {
        let mut line = String::new();
        for word in src.split_whitespace() {
            let mut word: Vec<char> = word.chars().collect();
            while word.len() > width {
                if !line.is_empty() {
                    out.push(std::mem::take(&mut line));
                }
                out.push(word.drain(..width).collect());
            }
            let word: String = word.into_iter().collect();
            let need = line.chars().count() + word.chars().count() + usize::from(!line.is_empty());
            if need > width {
                out.push(std::mem::take(&mut line));
            }
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(&word);
        }
        out.push(line);
    }
    out
}

pub fn hints(app: &App) -> Option<String> {
    let b = &app.browse;
    let list = match app.tab {
        Tab::Search | Tab::Nodes | Tab::Documents => true,
        _ => return None,
    };
    let head = if let Some(d) = b.stack.last() {
        match &d.load {
            Load::Ready(ReadOutput::Node(_)) => "↑↓ select  Enter follow  Esc back".to_owned(),
            Load::Ready(ReadOutput::Document(p)) => {
                let mut h = String::from("↑↓ PgUp PgDn scroll");
                if p.next_offset.is_some() {
                    h.push_str("  ] next page");
                }
                h.push_str("  [ prev page  Esc back");
                h
            }
            _ => "r retry  Esc back".to_owned(),
        }
    } else if app.typing {
        "Enter search  Esc stop typing".to_owned()
    } else {
        match app.tab {
            Tab::Search => "/ search  ↑↓ move  Enter open".to_owned(),
            Tab::Nodes => format!(
                "↑↓ move  Enter open  t type  s sort{}",
                paging(&b.nodes.data)
            ),
            _ => format!("↑↓ move  Enter open  s sort{}", paging(&b.docs.data)),
        }
    };
    list.then(|| format!(" {head}  Tab next tab  {TAIL}"))
}

fn paging<T>(data: &Load<crate::schemas::ListPage<T>>) -> String {
    let Load::Ready(p) = data else {
        return String::new();
    };
    let mut s = String::new();
    if p.next.is_some() {
        s.push_str("  n next page");
    }
    if p.prev.is_some() {
        s.push_str("  p prev page");
    }
    s
}

pub fn render(app: &App, frame: &mut Frame, theme: &Theme, area: Rect) {
    let b = &app.browse;
    if let Some(d) = b.stack.last() {
        return render_detail(d, frame, theme, area);
    }
    let inner = area.width.saturating_sub(4) as usize;
    match app.tab {
        Tab::Search => {
            let s = &b.search;
            let title = if app.typing {
                format!(" Search: {}▏ ", s.input)
            } else if s.submitted.is_empty() {
                " Search ".to_owned()
            } else {
                format!(" Search: {} ", clip(&s.submitted, inner.saturating_sub(12)))
            };
            let (items, sel) = match &s.data {
                Load::Ready(r) => search_items(r, inner, s.row),
                other => (
                    state_items(other, "Press / to type, Enter to search."),
                    None,
                ),
            };
            render_list(frame, theme, area, title, items, sel);
        }
        Tab::Nodes => {
            let n = &b.nodes;
            let sort = sort_label(n.query.sort);
            let title = format!(
                " Nodes  type: {}  sort: {sort} ",
                node_type_label(n.type_idx)
            );
            let (items, sel) = match &n.data {
                Load::Ready(p) if p.items.is_empty() => {
                    (vec![plain("No nodes match this filter.")], None)
                }
                Load::Ready(p) => (
                    p.items
                        .iter()
                        .map(|i| node_row(i.node_type.as_str(), &i.name, &i.handle, inner))
                        .collect(),
                    Some(n.row),
                ),
                other => (state_items(other, ""), None),
            };
            render_list(frame, theme, area, title, items, sel);
        }
        _ => {
            let d = &b.docs;
            let title = format!(" Documents  sort: {} ", sort_label(d.query.sort));
            let (items, sel) = match &d.data {
                Load::Ready(p) if p.items.is_empty() => (vec![plain("No documents yet.")], None),
                Load::Ready(p) => (
                    p.items
                        .iter()
                        .map(|i| {
                            doc_row(
                                &i.date,
                                i.kind.as_str(),
                                &i.lang,
                                &i.handle,
                                &i.preview,
                                inner,
                            )
                        })
                        .collect(),
                    Some(d.row),
                ),
                other => (state_items(other, ""), None),
            };
            render_list(frame, theme, area, title, items, sel);
        }
    }
}

fn sort_label(sort: Sort) -> &'static str {
    match sort {
        Sort::Name => "name",
        Sort::Newest => "newest",
        Sort::Oldest => "oldest",
    }
}

fn plain(text: &str) -> ListItem<'static> {
    ListItem::new(Line::raw(format!("  {text}")))
}

fn state_items<T>(load: &Load<T>, idle: &str) -> Vec<ListItem<'static>> {
    match load {
        Load::Idle => vec![plain(idle)],
        Load::Loading => vec![plain("Loading…")],
        Load::Failed(m) => vec![plain(&format!("Error: {m}"))],
        Load::Ready(_) => Vec::new(),
    }
}

fn render_list(
    frame: &mut Frame,
    theme: &Theme,
    area: Rect,
    title: String,
    items: Vec<ListItem<'static>>,
    sel: Option<usize>,
) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(theme.focus())
        .title(title);
    let list = List::new(items)
        .block(block)
        .highlight_symbol("> ")
        .highlight_style(theme.selected());
    let mut state = ListState::default().with_selected(sel);
    frame.render_stateful_widget(list, area, &mut state);
}

fn node_row(kind: &str, name: &str, handle: &str, inner: usize) -> ListItem<'static> {
    let fixed = kind.chars().count() + handle.chars().count() + 8;
    let name = clip(name, inner.saturating_sub(fixed).max(8));
    ListItem::new(Line::raw(format!("[{kind}]  {name}  {handle}")))
}

fn doc_row(
    date: &str,
    kind: &str,
    lang: &str,
    handle: &str,
    text: &str,
    inner: usize,
) -> ListItem<'static> {
    let head = format!("{date}  {kind}  {lang}  {handle}  ");
    let room = inner.saturating_sub(head.chars().count());
    ListItem::new(Line::raw(format!("{head}{}", clip(text, room))))
}

fn header(text: String) -> ListItem<'static> {
    ListItem::new(Line::from(Span::raw(format!("  {text}"))))
}

fn search_items(
    r: &crate::schemas::SearchResponse,
    inner: usize,
    row: usize,
) -> (Vec<ListItem<'static>>, Option<usize>) {
    if r.nodes.is_empty() && r.docs.is_empty() {
        return (
            vec![plain("No results for this query. Try fewer words.")],
            None,
        );
    }
    let mut items = Vec::new();
    let mut at = Vec::new();
    if !r.nodes.is_empty() {
        items.push(header(format!("Nodes ({})", r.nodes.len())));
    }
    for n in &r.nodes {
        at.push(items.len());
        items.push(node_row(n.node_type.as_str(), &n.name, &n.handle, inner));
    }
    if !r.docs.is_empty() {
        items.push(header(format!("Documents ({})", r.docs.len())));
    }
    for d in &r.docs {
        at.push(items.len());
        items.push(doc_row(
            &d.date,
            d.kind.as_str(),
            &d.lang,
            &d.handle,
            &d.excerpt,
            inner,
        ));
    }
    (items, at.get(row).copied())
}

fn render_detail(d: &Detail, frame: &mut Frame, theme: &Theme, area: Rect) {
    let inner = area.width.saturating_sub(4) as usize;
    match &d.load {
        Load::Ready(ReadOutput::Node(card)) => {
            let title = format!(" {} ", clip(&card.name, inner.saturating_sub(4)));
            let (items, sel) = card_items(card, d, inner);
            render_list(frame, theme, area, title, items, sel);
        }
        Load::Ready(ReadOutput::Document(page)) => render_page(page, d, frame, theme, area),
        other => {
            let items = state_items(other, "");
            let items = if matches!(other, Load::Ready(_)) {
                vec![plain("This item cannot be shown here.")]
            } else {
                items
            };
            render_list(frame, theme, area, " Detail ".to_owned(), items, None);
        }
    }
}

fn card_items(
    card: &NodeCard,
    d: &Detail,
    inner: usize,
) -> (Vec<ListItem<'static>>, Option<usize>) {
    let mark = card
        .closed_on
        .as_ref()
        .map(|day| format!("Closed {day}  "))
        .unwrap_or_default();
    // A closed row also gives back the list's "> " gutter, so that the handle stays whole.
    let fixed = match mark.chars().count() {
        0 => 24,
        n => 26 + n,
    };
    let mut items = vec![header(format!(
        "[{}]  {mark}{}  {}",
        card.node_type.as_str(),
        clip(&card.name, inner.saturating_sub(fixed).max(8)),
        card.handle
    ))];
    if !card.aliases.is_empty() {
        items.push(header(format!(
            "Aliases: {}",
            clip(&card.aliases.join(", "), inner.saturating_sub(12))
        )));
    }
    if let Some(s) = &card.summary {
        items.push(header(clip(s, inner)));
    }
    let mut at = Vec::new();
    items.push(header(format!("Links ({})", card.edges.len())));
    for e in &card.edges {
        at.push(items.len());
        let arrow = if e.dir == LinkDir::Out { "->" } else { "<-" };
        let tail = format!(
            "{arrow} {}  [{}]  {}  ",
            e.edge_type,
            e.other_type.as_str(),
            e.other_handle
        );
        let room = inner.saturating_sub(tail.chars().count()).max(8);
        items.push(ListItem::new(Line::raw(format!(
            "{tail}{}",
            clip(&e.other_name, room)
        ))));
    }
    items.push(header(format!("Documents ({})", card.docs.len())));
    for c in &card.docs {
        at.push(items.len());
        items.push(doc_row(
            &c.date,
            c.kind.as_str(),
            "",
            &c.handle,
            &c.first_line,
            inner,
        ));
    }
    (items, at.get(d.sel).copied())
}

fn render_page(page: &DocumentPage, d: &Detail, frame: &mut Frame, theme: &Theme, area: Rect) {
    let inner = area.width.saturating_sub(2) as usize;
    let mut lines = vec![
        format!(
            "{}  {}  {}  {}  {}",
            page.handle,
            page.date,
            page.kind.as_str(),
            page.lang.as_str(),
            page.client
        ),
        format!("chars {}-{} of {}", page.start, page.end, page.total),
    ];
    if !page.nodes.is_empty() {
        let names: Vec<&str> = page.nodes.iter().map(|n| n.name.as_str()).collect();
        lines.push(format!("Nodes: {}", names.join(", ")));
    }
    lines.push(String::new());
    let width = inner.min(WRAP);
    let mut body: Vec<String> = lines.iter().flat_map(|l| wrap_text(l, width)).collect();
    body.extend(wrap_text(&page.text, width));
    let height = area.height.saturating_sub(2) as usize;
    let top = (d.scroll as usize).min(body.len().saturating_sub(height.max(1)));
    let shown: Vec<Line> = body
        .into_iter()
        .skip(top)
        .take(height)
        .map(Line::raw)
        .collect();
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(theme.focus())
        .title(format!(" Document {} ", page.handle));
    frame.render_widget(Paragraph::new(shown).block(block), area);
}

#[cfg(test)]
mod tests {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    use super::*;
    use crate::cli::tui::app::{Effect, Msg, Payload, Service, update};
    use crate::cli::tui::browse::fixtures::*;
    use crate::cli::tui::client::{ClientError, Rejection};

    fn rows(app: &App, w: u16, h: u16) -> Vec<String> {
        let Ok(mut term) = Terminal::new(TestBackend::new(w, h));
        let _ = term.draw(|f| crate::cli::tui::view::render(app, f, &Theme::new(false)));
        let buf = term.backend().buffer().clone();
        (0..h)
            .map(|y| (0..w).map(|x| buf[(x, y)].symbol()).collect())
            .collect()
    }

    fn all(app: &App, w: u16, h: u16) -> String {
        rows(app, w, h).join("\n")
    }

    fn key(app: &mut App, code: KeyCode) -> u64 {
        let mut fx = update(app, Msg::Key(KeyEvent::new(code, KeyModifiers::NONE)));
        match fx.pop() {
            Some(Effect::Call { seq, .. }) => seq,
            Some(Effect::EditProfile) | None => 0,
        }
    }

    fn reply(app: &mut App, seq: u64, payload: Payload) {
        update(
            app,
            Msg::Done {
                seq,
                result: Ok(payload),
            },
        );
    }

    fn app_on(c: char) -> (App, u64) {
        let mut app = App::new("127.0.0.1:7473".into());
        app.service = Service::Up;
        let seq = key(&mut app, KeyCode::Char(c));
        (app, seq)
    }

    fn with_search() -> App {
        let mut app = App::new("127.0.0.1:7473".into());
        app.service = Service::Up;
        key(&mut app, KeyCode::Char('/'));
        key(&mut app, KeyCode::Char('k'));
        let seq = key(&mut app, KeyCode::Enter);
        reply(&mut app, seq, Payload::Search(search()));
        app
    }

    fn open_detail(payload: ReadOutput) -> App {
        let (mut app, seq) = app_on('2');
        reply(&mut app, seq, Payload::Nodes(node_page(None)));
        let seq = key(&mut app, KeyCode::Enter);
        reply(&mut app, seq, Payload::Read(payload));
        app
    }

    #[test]
    fn search_results_render_type_as_text() {
        let t = all(&with_search(), 80, 24);
        assert!(t.contains("[Theme]") && t.contains("[Person]"));
        assert!(t.contains("Nodes (2)") && t.contains("Documents (1)"));
    }

    #[test]
    fn selected_row_has_marker() {
        let mut app = with_search();
        let r = rows(&app, 80, 24);
        assert!(
            r.iter()
                .any(|l| l.contains("> ") && l.contains("Invented Kite Club"))
        );
        key(&mut app, KeyCode::Down);
        let r = rows(&app, 80, 24);
        assert!(r.iter().any(|l| l.contains("> ") && l.contains("Pia Lund")));
    }

    #[test]
    fn node_card_shows_aliases_links_docs() {
        let t = all(&open_detail(ReadOutput::Node(card())), 100, 24);
        assert!(t.contains("Aliases: kite, cometa"));
        assert!(t.contains("Links (1)") && t.contains("-> member  [Person]  n:bbbbbb  Pia Lund"));
        assert!(t.contains("Documents (1)") && t.contains("d:cccccc"));
        assert!(t.contains("Enter follow  Esc back"));
    }

    #[test]
    fn closed_thread_card_shows_its_date_at_any_width() {
        let mut thread = card();
        thread.node_type = crate::domain::NodeType::OpenThread;
        thread.name = "Invented ".to_owned() + &"extraordinarily-long-name".repeat(8);
        let row = |c: &NodeCard, w| {
            rows(&open_detail(ReadOutput::Node(c.clone())), w, 24)
                .into_iter()
                .find(|l| l.contains("[OpenThread]"))
                .unwrap_or_default()
        };
        let open = row(&thread, 60);
        assert!(!open.contains("Closed"), "{open}");
        // The open row is as before, where the list gutter cuts two characters off the handle.
        let wide = format!(
            "[OpenThread]  {}  n:aaaa│",
            clip(&thread.name, 100 - 4 - 24)
        );
        assert!(row(&thread, 100).contains(&wide));
        thread.closed_on = Some("2026-12-31".into());
        for w in [60, 100] {
            let line = row(&thread, w);
            assert!(
                line.contains("[OpenThread]  Closed 2026-12-31  Invented"),
                "{line}"
            );
            assert!(line.contains("n:aaaaaa") && line.contains('…'), "{line}");
        }
    }

    #[test]
    fn document_page_wraps_at_80() {
        let text = "invented kite words ".repeat(30);
        let app = open_detail(ReadOutput::Document(page(Some(100), &text)));
        let body: Vec<String> = rows(&app, 120, 24)
            .iter()
            .skip(2)
            .take(19)
            .map(|l| l.trim_matches(|c| c == '│' || c == ' ').to_owned())
            .collect();
        assert!(body.iter().any(|l| l.contains("invented kite")));
        assert!(body.iter().all(|l| l.chars().count() <= 80));
        assert!(all(&app, 120, 24).contains("] next page"));
    }

    #[test]
    fn loading_empty_error_states_render() {
        let (app, _) = app_on('2');
        assert!(all(&app, 80, 24).contains("Loading…"));
        let (mut app, seq) = app_on('2');
        let mut empty = node_page(None);
        empty.items.clear();
        reply(&mut app, seq, Payload::Nodes(empty));
        assert!(all(&app, 80, 24).contains("No nodes match this filter."));
        let (mut app, seq) = app_on('3');
        let err = ClientError::Rejected(Rejection {
            status: 503,
            code: "unavailable".into(),
        });
        update(
            &mut app,
            Msg::Done {
                seq,
                result: Err(err),
            },
        );
        assert!(all(&app, 80, 24).contains("Error: the service storage is unavailable"));
        let mut app = with_search();
        key(&mut app, KeyCode::Char('/'));
        let seq = key(&mut app, KeyCode::Enter);
        let mut none = search();
        none.nodes.clear();
        none.docs.clear();
        reply(&mut app, seq, Payload::Search(none));
        assert!(all(&app, 80, 24).contains("No results for this query. Try fewer words."));
    }

    #[test]
    fn long_name_clipped_with_ellipsis() {
        let mut page = node_page(None);
        page.items[0].name = "Invented ".to_owned() + &"extraordinarily-long-name".repeat(8);
        let (mut app, seq) = app_on('2');
        reply(&mut app, seq, Payload::Nodes(page));
        let r = rows(&app, 80, 24);
        let line = r
            .iter()
            .find(|l| l.contains("[Theme]"))
            .cloned()
            .unwrap_or_default();
        assert!(line.contains('…') && line.contains("n:aaaaaa"));
        assert_eq!(clip("abcdef", 4), "abc…");
        assert_eq!(clip("abc", 4), "abc");
    }
}
