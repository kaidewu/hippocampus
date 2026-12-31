use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::cli::tui::app::{App, Call, Effect, Pane, Payload, Tab};
use crate::cli::tui::client::{DocQuery, NodeQuery, SearchQuery, Sort};
use crate::domain::NodeType;
use crate::schemas::{LibraryDoc, LibraryNode, ListPage, ReadOutput, SearchResponse};

#[derive(Debug)]
pub enum Load<T> {
    Idle,
    Loading,
    Failed(String),
    Ready(T),
}

#[allow(clippy::derivable_impls)]
impl<T> Default for Load<T> {
    fn default() -> Self {
        Load::Idle
    }
}

#[derive(Debug, Default)]
pub struct SearchState {
    pub input: String,
    pub submitted: String,
    pub row: usize,
    pub data: Load<SearchResponse>,
}

#[derive(Debug, Default)]
pub struct NodesState {
    pub type_idx: usize,
    pub query: NodeQuery,
    pub row: usize,
    pub data: Load<ListPage<LibraryNode>>,
}

#[derive(Debug)]
pub struct DocsState {
    pub query: DocQuery,
    pub row: usize,
    pub data: Load<ListPage<LibraryDoc>>,
}

impl Default for DocsState {
    fn default() -> Self {
        Self {
            query: DocQuery {
                sort: Sort::Newest,
                ..DocQuery::default()
            },
            row: 0,
            data: Load::Idle,
        }
    }
}

#[derive(Debug)]
pub struct Detail {
    pub load: Load<ReadOutput>,
    pub handle: String,
    pub sel: usize,
    pub scroll: u16,
    cur: Option<u32>,
    hist: Vec<Option<u32>>,
}

impl Detail {
    fn new(handle: String) -> Self {
        Self {
            load: Load::Loading,
            handle,
            sel: 0,
            scroll: 0,
            cur: None,
            hist: Vec::new(),
        }
    }

    fn read(&self) -> Call {
        Call::Read {
            handle: self.handle.clone(),
            offset: self.cur,
        }
    }
}

#[derive(Debug, Default)]
pub struct Browse {
    pub search: SearchState,
    pub nodes: NodesState,
    pub docs: DocsState,
    pub stack: Vec<Detail>,
}

pub fn node_type_label(idx: usize) -> &'static str {
    match idx {
        0 => "All",
        i => NodeType::ALL[i - 1].as_str(),
    }
}

fn nav(row: &mut usize, len: usize, code: KeyCode) {
    let last = len.saturating_sub(1);
    match code {
        KeyCode::Up | KeyCode::Char('k') => *row = row.saturating_sub(1),
        KeyCode::Down | KeyCode::Char('j') => *row = (*row + 1).min(last),
        KeyCode::Home => *row = 0,
        KeyCode::End => *row = last,
        _ => {}
    }
}

pub fn on_tab_enter(app: &mut App) -> Vec<Effect> {
    match app.tab {
        Tab::Nodes if matches!(app.browse.nodes.data, Load::Idle) => load_nodes(app),
        Tab::Documents if matches!(app.browse.docs.data, Load::Idle) => load_docs(app),
        _ => Vec::new(),
    }
}

fn load_nodes(app: &mut App) -> Vec<Effect> {
    app.browse.nodes.data = Load::Loading;
    let query = app.browse.nodes.query.clone();
    vec![app.start(Call::Nodes(query))]
}

fn load_docs(app: &mut App) -> Vec<Effect> {
    app.browse.docs.data = Load::Loading;
    let query = app.browse.docs.query.clone();
    vec![app.start(Call::Docs(query))]
}

fn submit(app: &mut App) -> Vec<Effect> {
    let q = app.browse.search.input.trim().to_owned();
    if q.is_empty() {
        return Vec::new();
    }
    app.typing = false;
    app.browse.search.submitted = q.clone();
    app.browse.search.row = 0;
    app.browse.search.data = Load::Loading;
    vec![app.start(Call::Search(SearchQuery { q, node_type: None }))]
}

fn open(app: &mut App, handle: String) -> Vec<Effect> {
    let detail = Detail::new(handle);
    let call = detail.read();
    app.browse.stack.push(detail);
    vec![app.start(call)]
}

fn search_handle(r: &SearchResponse, i: usize) -> Option<String> {
    match r.nodes.get(i) {
        Some(n) => Some(n.handle.clone()),
        None => r.docs.get(i - r.nodes.len()).map(|d| d.handle.clone()),
    }
}

fn search_key(app: &mut App, key: KeyEvent) -> Vec<Effect> {
    let s = &mut app.browse.search;
    if app.typing {
        match key.code {
            KeyCode::Enter => return submit(app),
            KeyCode::Backspace => {
                s.input.pop();
            }
            KeyCode::Char(c)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                s.input.push(c)
            }
            _ => {}
        }
        return Vec::new();
    }
    let len = match &s.data {
        Load::Ready(r) => r.nodes.len() + r.docs.len(),
        _ => 0,
    };
    match key.code {
        KeyCode::Char('/' | 'i') => app.typing = true,
        KeyCode::Enter => {
            let handle = match &s.data {
                Load::Ready(r) if s.row < len => search_handle(r, s.row),
                _ => None,
            };
            if let Some(h) = handle {
                return open(app, h);
            }
        }
        code => nav(&mut s.row, len, code),
    }
    Vec::new()
}

fn nodes_key(app: &mut App, key: KeyEvent) -> Vec<Effect> {
    let n = &mut app.browse.nodes;
    let len = match &n.data {
        Load::Ready(p) => p.items.len(),
        _ => 0,
    };
    match key.code {
        KeyCode::Enter => {
            let handle = match &n.data {
                Load::Ready(p) => p.items.get(n.row).map(|i| i.handle.clone()),
                _ => None,
            };
            return handle.map_or_else(Vec::new, |h| open(app, h));
        }
        KeyCode::Char('t') => {
            n.type_idx = (n.type_idx + 1) % (NodeType::ALL.len() + 1);
            n.query.node_type = (n.type_idx > 0).then(|| node_type_label(n.type_idx).to_owned());
            return restart_nodes(app);
        }
        KeyCode::Char('s') => {
            n.query.sort = match n.query.sort {
                Sort::Name => Sort::Newest,
                Sort::Newest => Sort::Oldest,
                Sort::Oldest => Sort::Name,
            };
            return restart_nodes(app);
        }
        KeyCode::Char('n') | KeyCode::Char('p') => {
            let forward = key.code == KeyCode::Char('n');
            let Load::Ready(p) = &n.data else {
                return Vec::new();
            };
            let cursor = if forward {
                p.next.clone()
            } else {
                p.prev.clone()
            };
            let Some(cursor) = cursor else {
                return Vec::new();
            };
            (n.query.after, n.query.before) = if forward {
                (Some(cursor), None)
            } else {
                (None, Some(cursor))
            };
            n.row = 0;
            return load_nodes(app);
        }
        code => nav(&mut n.row, len, code),
    }
    Vec::new()
}

fn restart_nodes(app: &mut App) -> Vec<Effect> {
    let n = &mut app.browse.nodes;
    n.query.after = None;
    n.query.before = None;
    n.row = 0;
    load_nodes(app)
}

fn docs_key(app: &mut App, key: KeyEvent) -> Vec<Effect> {
    let d = &mut app.browse.docs;
    let len = match &d.data {
        Load::Ready(p) => p.items.len(),
        _ => 0,
    };
    match key.code {
        KeyCode::Enter => {
            let handle = match &d.data {
                Load::Ready(p) => p.items.get(d.row).map(|i| i.handle.clone()),
                _ => None,
            };
            return handle.map_or_else(Vec::new, |h| open(app, h));
        }
        KeyCode::Char('s') => {
            d.query.sort = match d.query.sort {
                Sort::Newest => Sort::Oldest,
                _ => Sort::Newest,
            };
            d.query.after = None;
            d.query.before = None;
            d.row = 0;
            return load_docs(app);
        }
        KeyCode::Char('n') | KeyCode::Char('p') => {
            let forward = key.code == KeyCode::Char('n');
            let Load::Ready(p) = &d.data else {
                return Vec::new();
            };
            let Some(cursor) = (if forward {
                p.next.clone()
            } else {
                p.prev.clone()
            }) else {
                return Vec::new();
            };
            (d.query.after, d.query.before) = if forward {
                (Some(cursor), None)
            } else {
                (None, Some(cursor))
            };
            d.row = 0;
            return load_docs(app);
        }
        code => nav(&mut d.row, len, code),
    }
    Vec::new()
}

pub fn card_handle(out: &ReadOutput, sel: usize) -> Option<String> {
    let ReadOutput::Node(card) = out else {
        return None;
    };
    match card.edges.get(sel) {
        Some(e) => Some(e.other_handle.clone()),
        None => card
            .docs
            .get(sel - card.edges.len())
            .map(|d| d.handle.clone()),
    }
}

fn detail_key(app: &mut App, key: KeyEvent) -> Vec<Effect> {
    if matches!(key.code, KeyCode::Esc | KeyCode::Backspace) {
        app.browse.stack.pop();
        return Vec::new();
    }
    let Some(d) = app.browse.stack.last_mut() else {
        return Vec::new();
    };
    let Load::Ready(out) = &d.load else {
        return Vec::new();
    };
    match out {
        ReadOutput::Node(card) => {
            let len = card.edges.len() + card.docs.len();
            if key.code == KeyCode::Enter {
                if let Some(h) = card_handle(out, d.sel).filter(|_| d.sel < len) {
                    return open(app, h);
                }
            } else {
                nav(&mut d.sel, len, key.code);
            }
        }
        ReadOutput::Document(page) => match key.code {
            KeyCode::Up | KeyCode::Char('k') => d.scroll = d.scroll.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => d.scroll = d.scroll.saturating_add(1),
            KeyCode::PageUp => d.scroll = d.scroll.saturating_sub(10),
            KeyCode::PageDown => d.scroll = d.scroll.saturating_add(10),
            KeyCode::Char(']') => {
                if let Some(next) = page.next_offset {
                    d.hist.push(d.cur);
                    d.cur = Some(next);
                    return reread(app);
                }
            }
            KeyCode::Char('[') => {
                if let Some(prev) = d.hist.pop() {
                    d.cur = prev;
                    return reread(app);
                }
            }
            _ => {}
        },
        ReadOutput::Persona(_) => {}
    }
    Vec::new()
}

fn reread(app: &mut App) -> Vec<Effect> {
    let Some(d) = app.browse.stack.last_mut() else {
        return Vec::new();
    };
    d.load = Load::Loading;
    d.scroll = 0;
    let call = d.read();
    vec![app.start(call)]
}

pub fn on_key(app: &mut App, key: KeyEvent) -> Vec<Effect> {
    if !app.browse.stack.is_empty() {
        return detail_key(app, key);
    }
    match app.tab {
        Tab::Search => search_key(app, key),
        Tab::Nodes => nodes_key(app, key),
        Tab::Documents => docs_key(app, key),
        _ => Vec::new(),
    }
}

pub fn refresh(app: &mut App) -> Vec<Effect> {
    if !app.browse.stack.is_empty() {
        return reread(app);
    }
    match app.tab {
        Tab::Search => {
            app.browse.search.input = app.browse.search.submitted.clone();
            submit(app)
        }
        Tab::Nodes => load_nodes(app),
        Tab::Documents => load_docs(app),
        _ => Vec::new(),
    }
}

pub fn on_done(app: &mut App, payload: Payload) {
    let b = &mut app.browse;
    match payload {
        Payload::Search(r) => b.search.data = Load::Ready(r),
        Payload::Nodes(p) => b.nodes.data = Load::Ready(p),
        Payload::Docs(p) => b.docs.data = Load::Ready(p),
        Payload::Read(out) => {
            if let Some(d) = b
                .stack
                .last_mut()
                .filter(|d| matches!(d.load, Load::Loading))
            {
                d.sel = 0;
                d.load = Load::Ready(out);
            }
        }
        _ => {}
    }
}

pub fn on_error(app: &mut App, pane: Pane, message: String) {
    let b = &mut app.browse;
    match pane {
        Pane::Search => b.search.data = Load::Failed(message),
        Pane::Nodes => b.nodes.data = Load::Failed(message),
        Pane::Docs => b.docs.data = Load::Failed(message),
        Pane::Detail => {
            if let Some(d) = b
                .stack
                .last_mut()
                .filter(|d| matches!(d.load, Load::Loading))
            {
                d.load = Load::Failed(message);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
pub mod fixtures {
    use crate::domain::{Author, DocKind, LangTag, NodeType};
    use crate::schemas::{
        CardDoc, CardEdge, DocumentPage, LibraryDoc, LibraryNode, LinkDir, ListPage, NodeCard,
        PageNode, SearchDoc, SearchNode, SearchResponse, SemanticState,
    };

    pub fn search() -> SearchResponse {
        SearchResponse {
            nodes: vec![
                SearchNode {
                    handle: "n:aaaaaa".into(),
                    name: "Invented Kite Club".into(),
                    node_type: NodeType::Theme,
                    aliases: vec![],
                    summary: None,
                },
                SearchNode {
                    handle: "n:bbbbbb".into(),
                    name: "Pia Lund".into(),
                    node_type: NodeType::Person,
                    aliases: vec![],
                    summary: None,
                },
            ],
            docs: vec![SearchDoc {
                handle: "d:cccccc".into(),
                date: "2026-03-14".into(),
                kind: DocKind::Journal,
                author: Author::User,
                client: "cli".into(),
                lang: "en".into(),
                node_names: vec![],
                excerpt: "Flew the red kite at the invented beach".into(),
            }],
            beyond_caps: 0,
            semantic: SemanticState::Off,
        }
    }

    pub fn node_page(next: Option<&str>) -> ListPage<LibraryNode> {
        ListPage {
            items: vec![LibraryNode {
                handle: "n:aaaaaa".into(),
                name: "Invented Kite Club".into(),
                node_type: NodeType::Theme,
                summary: None,
            }],
            total: 1,
            next: next.map(str::to_owned),
            prev: None,
        }
    }

    pub fn doc_page(next: Option<&str>) -> ListPage<LibraryDoc> {
        ListPage {
            items: vec![LibraryDoc {
                handle: "d:cccccc".into(),
                date: "2026-03-14".into(),
                kind: DocKind::Journal,
                author: Author::User,
                client: "cli".into(),
                lang: "en".into(),
                preview: "Flew the red kite".into(),
            }],
            total: 1,
            next: next.map(str::to_owned),
            prev: None,
        }
    }

    pub fn card() -> NodeCard {
        NodeCard {
            handle: "n:aaaaaa".into(),
            name: "Invented Kite Club".into(),
            node_type: NodeType::Theme,
            aliases: vec!["kite".into(), "cometa".into()],
            summary: None,
            closed_on: None,
            edges: vec![CardEdge {
                dir: LinkDir::Out,
                edge_type: "member".into(),
                other_handle: "n:bbbbbb".into(),
                other_name: "Pia Lund".into(),
                other_type: NodeType::Person,
                note: None,
            }],
            docs: vec![CardDoc {
                handle: "d:cccccc".into(),
                date: "2026-03-14".into(),
                kind: DocKind::Journal,
                first_line: "Flew the red kite".into(),
            }],
        }
    }

    pub fn page(next_offset: Option<u32>, text: &str) -> DocumentPage {
        DocumentPage {
            handle: "d:cccccc".into(),
            date: "2026-03-14".into(),
            kind: DocKind::Journal,
            lang: LangTag::und(),
            author: Author::User,
            client: "cli".into(),
            nodes: vec![PageNode {
                handle: "n:aaaaaa".into(),
                name: "Invented Kite Club".into(),
            }],
            start: 0,
            end: 100,
            total: 250,
            next_offset,
            text: text.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use ratatui::crossterm::event::KeyEvent;

    use super::fixtures::*;
    use super::*;
    use crate::cli::tui::app::{Msg, update};
    use crate::cli::tui::client::ClientError;
    use crate::cli::tui::client::Rejection;

    fn key(app: &mut App, code: KeyCode) -> Vec<Effect> {
        update(app, Msg::Key(KeyEvent::new(code, KeyModifiers::NONE)))
    }

    fn typed(app: &mut App, text: &str) {
        for c in text.chars() {
            key(app, KeyCode::Char(c));
        }
    }

    fn one(mut effects: Vec<Effect>) -> (u64, Call) {
        assert_eq!(effects.len(), 1);
        let Some(Effect::Call { seq, call }) = effects.pop() else {
            panic!("no effect");
        };
        (seq, call)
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

    fn on_tab(app: &mut App, c: char) -> Vec<Effect> {
        key(app, KeyCode::Char(c))
    }

    fn loaded_search() -> App {
        let mut app = App::default();
        key(&mut app, KeyCode::Char('/'));
        typed(&mut app, "kite");
        let (seq, _) = one(key(&mut app, KeyCode::Enter));
        reply(&mut app, seq, Payload::Search(search()));
        app
    }

    fn loaded_nodes() -> App {
        let mut app = App::default();
        let (seq, _) = one(on_tab(&mut app, '2'));
        reply(&mut app, seq, Payload::Nodes(node_page(Some("cur1"))));
        app
    }

    #[test]
    fn search_typing_and_enter_emits_call() {
        let mut app = App::default();
        key(&mut app, KeyCode::Char('/'));
        assert!(app.typing);
        typed(&mut app, "  kite club ");
        let (_, call) = one(key(&mut app, KeyCode::Enter));
        let Call::Search(q) = call else {
            panic!("not search");
        };
        assert_eq!(q.q, "kite club");
        assert!(!app.typing);
        key(&mut app, KeyCode::Char('/'));
        app.browse.search.input = "   ".into();
        assert!(key(&mut app, KeyCode::Enter).is_empty());
    }

    #[test]
    fn search_results_select_and_open_node() {
        let mut app = loaded_search();
        key(&mut app, KeyCode::Char('j'));
        key(&mut app, KeyCode::Down);
        key(&mut app, KeyCode::Up);
        let (_, call) = one(key(&mut app, KeyCode::Enter));
        assert!(matches!(call, Call::Read { ref handle, offset: None } if handle == "n:bbbbbb"));
        assert_eq!(app.browse.stack.len(), 1);
        assert!(matches!(app.browse.stack[0].load, Load::Loading));
    }

    #[test]
    fn search_empty_result_message() {
        let mut app = loaded_search();
        key(&mut app, KeyCode::Char('/'));
        let (seq, _) = one(key(&mut app, KeyCode::Enter));
        let mut empty = search();
        empty.nodes.clear();
        empty.docs.clear();
        reply(&mut app, seq, Payload::Search(empty));
        assert!(key(&mut app, KeyCode::Enter).is_empty());
        assert!(app.browse.stack.is_empty());
    }

    #[test]
    fn nodes_first_load_on_tab_enter() {
        let mut app = App::default();
        let (_, call) = one(on_tab(&mut app, '2'));
        assert!(matches!(call, Call::Nodes(_)));
        assert!(matches!(app.browse.nodes.data, Load::Loading));
        on_tab(&mut app, '1');
        assert!(on_tab(&mut app, '3').len() == 1);
    }

    #[test]
    fn nodes_type_cycle_and_sort_reset_cursor() {
        let mut app = loaded_nodes();
        let (seq, call) = one(key(&mut app, KeyCode::Char('n')));
        let Call::Nodes(q) = call else { panic!() };
        assert_eq!(q.after.as_deref(), Some("cur1"));
        reply(&mut app, seq, Payload::Nodes(node_page(Some("cur2"))));
        let (_, call) = one(key(&mut app, KeyCode::Char('t')));
        let Call::Nodes(q) = call else { panic!() };
        assert_eq!(q.node_type.as_deref(), Some("Self"));
        assert!(q.after.is_none() && q.before.is_none());
        let (seq, _) = one(key(&mut app, KeyCode::Char('s')));
        reply(&mut app, seq, Payload::Nodes(node_page(Some("cur3"))));
        let (_, call) = one(key(&mut app, KeyCode::Char('n')));
        let Call::Nodes(q) = call else { panic!() };
        assert_eq!(q.after.as_deref(), Some("cur3"));
        let (_, call) = one(key(&mut app, KeyCode::Char('s')));
        let Call::Nodes(q) = call else { panic!() };
        assert!(q.after.is_none());
        assert_eq!(q.sort, Sort::Oldest);
    }

    #[test]
    fn nodes_next_prev_use_cursors() {
        let mut app = App::default();
        let (seq, _) = one(on_tab(&mut app, '2'));
        reply(&mut app, seq, Payload::Nodes(node_page(None)));
        assert!(key(&mut app, KeyCode::Char('n')).is_empty());
        assert!(key(&mut app, KeyCode::Char('p')).is_empty());
        let mut page = node_page(None);
        page.prev = Some("back".into());
        let (seq, _) = one(key(&mut app, KeyCode::Char('r')));
        reply(&mut app, seq, Payload::Nodes(page));
        let (_, call) = one(key(&mut app, KeyCode::Char('p')));
        let Call::Nodes(q) = call else { panic!() };
        assert_eq!(q.before.as_deref(), Some("back"));
        assert!(q.after.is_none());
    }

    #[test]
    fn docs_sort_toggle() {
        let mut app = App::default();
        let (seq, call) = one(on_tab(&mut app, '3'));
        let Call::Docs(q) = call else { panic!() };
        assert_eq!(q.sort, Sort::Newest);
        reply(&mut app, seq, Payload::Docs(doc_page(Some("c1"))));
        let (_, call) = one(key(&mut app, KeyCode::Char('s')));
        let Call::Docs(q) = call else { panic!() };
        assert_eq!(q.sort, Sort::Oldest);
        assert!(q.after.is_none());
    }

    fn open_card(app: &mut App) {
        let (seq, _) = one(key(app, KeyCode::Enter));
        reply(app, seq, Payload::Read(ReadOutput::Node(card())));
    }

    #[test]
    fn node_card_follow_link_and_back() {
        let mut app = loaded_nodes();
        open_card(&mut app);
        assert_eq!(app.browse.stack.len(), 1);
        let (seq, call) = one(key(&mut app, KeyCode::Enter));
        assert!(matches!(call, Call::Read { ref handle, .. } if handle == "n:bbbbbb"));
        assert_eq!(app.browse.stack.len(), 2);
        reply(&mut app, seq, Payload::Read(ReadOutput::Node(card())));
        key(&mut app, KeyCode::Esc);
        assert_eq!(app.browse.stack.len(), 1);
        key(&mut app, KeyCode::Down);
        let (_, call) = one(key(&mut app, KeyCode::Enter));
        assert!(matches!(call, Call::Read { ref handle, .. } if handle == "d:cccccc"));
        key(&mut app, KeyCode::Backspace);
        key(&mut app, KeyCode::Esc);
        assert!(app.browse.stack.is_empty());
    }

    #[test]
    fn document_paging_next_prev_offsets() {
        let mut app = loaded_nodes();
        let (seq, _) = one(key(&mut app, KeyCode::Enter));
        reply(
            &mut app,
            seq,
            Payload::Read(ReadOutput::Document(page(Some(100), "a"))),
        );
        assert!(key(&mut app, KeyCode::Char('[')).is_empty());
        let (seq, call) = one(key(&mut app, KeyCode::Char(']')));
        assert!(matches!(
            call,
            Call::Read {
                offset: Some(100),
                ..
            }
        ));
        reply(
            &mut app,
            seq,
            Payload::Read(ReadOutput::Document(page(Some(200), "b"))),
        );
        let (seq, call) = one(key(&mut app, KeyCode::Char(']')));
        assert!(matches!(
            call,
            Call::Read {
                offset: Some(200),
                ..
            }
        ));
        reply(
            &mut app,
            seq,
            Payload::Read(ReadOutput::Document(page(None, "c"))),
        );
        assert!(key(&mut app, KeyCode::Char(']')).is_empty());
        let (seq, call) = one(key(&mut app, KeyCode::Char('[')));
        assert!(matches!(
            call,
            Call::Read {
                offset: Some(100),
                ..
            }
        ));
        reply(
            &mut app,
            seq,
            Payload::Read(ReadOutput::Document(page(Some(200), "b"))),
        );
        let (_, call) = one(key(&mut app, KeyCode::Char('[')));
        assert!(matches!(call, Call::Read { offset: None, .. }));
    }

    #[test]
    fn read_404_shows_error_not_crash() {
        let mut app = loaded_nodes();
        let (seq, _) = one(key(&mut app, KeyCode::Enter));
        let err = ClientError::Rejected(Rejection {
            status: 404,
            code: "unknown_handle".into(),
        });
        update(
            &mut app,
            Msg::Done {
                seq,
                result: Err(err),
            },
        );
        assert!(matches!(&app.browse.stack[0].load, Load::Failed(m) if m == "not found"));
        assert!(key(&mut app, KeyCode::Enter).is_empty());
        key(&mut app, KeyCode::Esc);
        assert!(app.browse.stack.is_empty());
    }
}
