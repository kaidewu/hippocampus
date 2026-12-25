// Invented data only: served by the review server, which can listen on the LAN.
import type { ActivityFacets, ActivityPage, ConversationDetail, ConversationItem, DocumentDetail, GraphNode, GraphResponse, HistoryPage, LibraryDoc, LibraryNode, ListPage, LivingPersona, NodeDetail, NodeType, RelationDetail, SearchDoc, SearchFacets, SearchNode, SearchResponse, SettingsResponse, StoredLink, SuggestResponse, TimelineChoices, TimelineMemory, TimelinePeriods } from "../src/types/api.ts";

export type Dataset = GraphResponse;

const TYPES: NodeType[] = ["Person", "Place", "Event", "Theme", "Emotion", "Goal", "OpenThread", "Value", "Term", "Routine", "Health", "Item", "Brand"];
const HEADS = ["Vel", "Quor", "Mim", "Tasp", "Orl", "Brin", "Zeph", "Kel", "Dov", "Lurr", "Fen", "Gimb", "Har", "Ix", "Jun", "Nol", "Pell", "Rusk", "Sov", "Tww", "Ulm", "Vask", "Wren", "Xan", "Yor", "Zul", "Cobb", "Drae", "Eld", "Frim", "Glau", "Hux"];
const TAILS = ["dra", "in", "ble", "wick", "ora", "eth", "undo", "isk", "amar", "ole", "ynn", "ux", "ette", "orn", "ava", "imm", "oss", "ild", "arn", "ume", "ik", "ost", "ary", "eel", "ont", "usk", "ivi", "ane", "olt", "ezz", "umb", "ird"];
const ALPHABET = "0123456789abcdefghjkmnpqrstvwxyz";

function seeded(seed: number): (below: number) => number {
  let state = seed;
  return (below) => {
    state = (state + 0x6d2b79f5) | 0;
    let t = Math.imul(state ^ (state >>> 15), 1 | state);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return Math.floor((((t ^ (t >>> 14)) >>> 0) / 4294967296) * below);
  };
}

// An odd multiplier is a bijection modulo 2^30, so handles never collide.
const handle = (i: number) => {
  const bits = Math.imul(i + 1, 0x9e3779b1) & 0x3fffffff;
  return `n:${[25, 20, 15, 10, 5, 0].map((shift) => ALPHABET[(bits >>> shift) & 31]).join("")}`;
};

const node = (i: number, type: NodeType = TYPES[i % TYPES.length]!): GraphNode => ({
  handle: handle(i),
  name: type === "Self" ? "Self" : HEADS[i % 32]! + TAILS[(i + Math.floor(i / 32)) % 32]!,
  node_type: type,
  degree: 0,
});

function assemble(nodes: GraphNode[], pairs: [number, number][], total = nodes.length): Dataset {
  const links: StoredLink[] = pairs.map(([a, b]) => {
    nodes[a]!.degree++;
    nodes[b]!.degree++;
    return { source: nodes[a]!.handle, target: nodes[b]!.handle, relations: [{ dir: "out", edge_type: "related_to" }] };
  });
  return { nodes: [...nodes].sort((a, b) => b.degree - a.degree), links, total };
}

/** Index 0 is Self, then group hubs, then members; the last 6% stay isolated. */
export function dense(count = 1000, total = 1480): Dataset {
  const random = seeded(7);
  const nodes = Array.from({ length: count }, (_, i) => node(i, i === 0 ? "Self" : undefined));
  const groups = 12;
  const members = count - 1 - Math.round(count * 0.06);
  const seen = new Set<number>();
  const pairs: [number, number][] = [];
  const add = (a: number, b: number): boolean => {
    const id = Math.min(a, b) * count + Math.max(a, b);
    if (a === b || seen.has(id)) return false;
    seen.add(id);
    pairs.push([a, b]);
    return true;
  };
  const groupOf = (i: number) => (i - 1) % groups;
  const inGroup = (g: number) => 1 + g + groups * random(Math.floor((members - g - 1) / groups) + 1);

  for (let i = groups + 1; i <= members; i++) add(1 + groupOf(i), i);
  const visibleLinks = Math.round((count - 1) * 2.11);
  const bridges = Math.round(visibleLinks * 0.04);
  while (pairs.length < visibleLinks - bridges) {
    const g = random(groups);
    add(inGroup(g), inGroup(g));
  }
  while (pairs.length < visibleLinks) {
    const a = 1 + random(members);
    const b = 1 + random(members);
    if (groupOf(a) !== groupOf(b)) add(a, b);
  }
  const selfLinks = pairs.length + Math.round(count * 0.31);
  while (pairs.length < selfLinks) add(0, 1 + random(members));
  return assemble(nodes, pairs, total);
}

export const uncapped = (): Dataset => dense(312, 312);
export const empty = (): Dataset => assemble([], []);
export const onlySelf = (): Dataset => assemble([node(0, "Self")], []);
export const isolated = (count = 20): Dataset => assemble(Array.from({ length: count }, (_, i) => node(i + 1)), []);

export function hub(neighbors = 300): Dataset {
  const nodes = Array.from({ length: neighbors + 1 }, (_, i) => node(i + 1));
  return assemble(nodes, nodes.slice(1).map((_, i) => [0, i + 1]));
}

/** One isolated node, one pair and one node with 12 neighbors. */
export function small(): Dataset {
  const nodes = Array.from({ length: 16 }, (_, i) => node(i + 1));
  const star: [number, number][] = Array.from({ length: 12 }, (_, i) => [3, i + 4]);
  return assemble(nodes, [[1, 2], ...star]);
}

/** Path A-B-C-D-E, triangle A-F-G, pair H-I, isolated J, and K linked only to B, the one Place. */
export function chain(): Dataset {
  const nodes = [..."ABCDEFGHIJK"].map((letter, i) => ({ ...node(i + 1, letter === "B" ? "Place" : "Person"), name: `Node ${letter}` }));
  const data = assemble(nodes, [[0, 1], [1, 2], [2, 3], [3, 4], [0, 5], [5, 6], [6, 0], [7, 8], [1, 10]]);
  data.links[1]!.relations.unshift({ dir: "in", edge_type: "friend_of" });
  return data;
}

const NO_DOCUMENTS: ListPage<LibraryDoc> = { items: [], total: 0, next: null, prev: null };
const NO_HISTORY: HistoryPage = { items: [], next: null };

const doc = (handle: string, date: string, kind: SearchDoc["kind"], author: SearchDoc["author"], client: string, lang: string, excerpt: string): SearchDoc =>
  ({ handle, date, kind, author, client, lang, node_names: [], excerpt });

const DOCS: SearchDoc[] = [
  doc("d:q7m2ka", "2026-03-14", "journal", "user", "notes-app", "en", "The quorin lantern stayed lit while the orchard went quiet, and I wrote down every small sound until morning."),
  doc("d:h4t9wd", "2026-02-02", "analysis", "agent", "invented-assistant-with-a-rather-long-client-name-for-wrapping", "en", "Summary of the quorin evenings: the lantern, the orchard and the slow walk back appear together."),
  doc("d:p3x8nv", "2025-11-20", "reflection", "user", "pocket-diary", "es", "La linterna de quorin seguía encendida en el huerto."),
];

function detail(data: Dataset, found: GraphNode): NodeDetail {
  const byHandle = new Map(data.nodes.map((n) => [n.handle, n]));
  const links = data.links.flatMap((l) => {
    if (l.source !== found.handle && l.target !== found.handle) return [];
    const other = byHandle.get(l.source === found.handle ? l.target : l.source)!;
    return l.relations.map(({ dir, edge_type }) => {
      const seen = (dir === "out") === (l.source === found.handle) ? ("out" as const) : ("in" as const);
      return { dir: seen, edge_type, other_handle: other.handle, other_name: other.name, other_type: other.node_type, note: null };
    });
  });
  const { handle: id, name, node_type } = found;
  return { handle: id, name, node_type, summary: `${name} is an invented entry.`, aliases: [], links, redirected_from: null };
}

function suggest(data: Dataset, q: string): SuggestResponse {
  const wanted = q.trim().toLowerCase();
  const found = wanted ? data.nodes.filter((n) => n.name.toLowerCase().includes(wanted)).slice(0, 8) : [];
  return { pages: found.map(({ handle, name, node_type }) => ({ handle, name, node_type, alias: null })) };
}

const matches = (text: string, q: string) => text.toLowerCase().includes(q.trim().toLowerCase());

function search(data: Dataset, params: URLSearchParams): SearchResponse {
  const q = params.get("q") ?? "";
  const [type, from, to, lang, author, client] = ["type", "from", "to", "lang", "author", "client"].map((k) => params.get(k));
  const nodes = data.nodes
    .filter((n) => matches(n.name, q) && (!type || n.node_type === type))
    .map(({ handle, name, node_type }) => ({ handle, name, node_type, aliases: [], summary: `${name} is an invented entry.` }));
  const docs = DOCS.filter((d) =>
    matches(d.excerpt, q) && (!from || d.date >= from) && (!to || d.date <= to) &&
    (!lang || d.lang === lang) && (!author || d.author === author) && (!client || d.client === client));
  return { nodes, docs, beyond_caps: 0, semantic: "on" };
}

const FACETS: SearchFacets = { clients: DOCS.map((d) => d.client), langs: ["en", "es"] };

function document(key: string): DocumentDetail | undefined {
  const found = DOCS.find((d) => d.handle === `d:${key}`);
  if (!found) return memoryDocument(key);
  const { handle, date, kind, lang, author, client, excerpt } = found;
  return { handle, date, kind, lang, author, client, text: excerpt, nodes: [], original: null, occurred_at: date, saved_at: PERSONA_AT };
}

function memoryDocument(key: string): DocumentDetail | undefined {
  const found = MEMORIES.find((m) => m.handle === `d:${key}`);
  if (!found) return undefined;
  const { handle, occurred_at, saved_at, kind, lang, author, client, preview } = found;
  return { handle, date: occurred_at ?? "2026-03-14", kind, lang, author, client, text: preview, nodes: [], original: null, occurred_at, saved_at };
}

const PAGE_SIZE = 50;

function page<T>(items: T[], params: URLSearchParams): ListPage<T> {
  const after = params.get("after");
  const before = params.get("before");
  const start = before ? Math.max(0, Number(before.slice(2)) - PAGE_SIZE) : after ? Number(after.slice(2)) : 0;
  const end = start + PAGE_SIZE;
  return {
    items: items.slice(start, end),
    total: items.length,
    next: end < items.length ? `at${end}` : null,
    prev: start > 0 ? `at${start}` : null,
  };
}

const folded = (a: GraphNode, b: GraphNode) => {
  const [x, y] = [a.name.toLowerCase(), b.name.toLowerCase()];
  return x < y ? -1 : x > y ? 1 : 0;
};

function libraryNodes(data: Dataset, params: URLSearchParams): ListPage<LibraryNode> {
  const type = params.get("type");
  const sort = params.get("sort");
  const nodes = data.nodes.filter((n) => !type || n.node_type === type);
  if (!sort) nodes.sort(folded);
  if (sort === "oldest") nodes.reverse();
  return page(nodes.map(({ handle, name, node_type }) => ({ handle, name, node_type, summary: `${name} is an invented entry.` })), params);
}

// Every third page stands in for one with a nickname.
function dictionary(data: Dataset, params: URLSearchParams): ListPage<SearchNode> {
  const q = params.get("q") ?? "";
  const entries = data.nodes
    .filter((n, i) => (n.node_type === "Term" || i % 3 === 0) && matches(`Little ${n.name}`, q))
    .sort(folded)
    .map(({ handle, name, node_type }, i) => ({
      handle, name, node_type, aliases: [`Little ${name}`], summary: i % 4 === 1 ? null : `${name} is an invented word for a quiet habit.`,
    }));
  return page(entries, params);
}

function libraryDocuments(params: URLSearchParams): ListPage<LibraryDoc> {
  const [kind, author, from, to] = ["kind", "author", "from", "to"].map((k) => params.get(k));
  const docs = DOCS.filter((d) =>
    (!kind || d.kind === kind) && (!author || d.author === author) && (!from || d.date >= from) && (!to || d.date <= to));
  if (params.get("sort") === "oldest") docs.reverse();
  return page(docs.map(({ handle, date, kind, author, client, lang, excerpt }) => ({ handle, date, kind, author, client, lang, preview: excerpt })), params);
}

function activity(data: Dataset): ActivityPage {
  const at = Date.UTC(2026, 2, 14, 9, 30);
  return {
    items: data.nodes.slice(0, 3).map(({ handle, name, node_type }) =>
      ({ at, device: "dev-one", client: null, entity: "node", op: "create", forgotten: false, subject: { kind: "node", node: { handle, name, node_type } } })),
    next: null,
  };
}

const ACTIVITY_FACETS: ActivityFacets = { devices: [{ id: "dev-one", name: "Invented laptop" }], clients: ["notes-app"] };

const PERSONA_AT = Date.UTC(2026, 2, 14, 9, 30);
const PERSONA: LivingPersona = {
  sections: [
    { section: "profile", content: "I want to make a small book of the coast.\nOne photograph for every Sunday spent there.", updated_by: "cli", updated_at: PERSONA_AT },
    { section: "identity", content: "An invented printmaker learning to photograph the harbour.", updated_by: "agent-k", updated_at: PERSONA_AT },
    { section: "ideology_values", content: "Prefers slow attention to collecting places.", updated_by: null, updated_at: PERSONA_AT },
    { section: "tastes_likes", content: "First crossings, window seats and the market before the crowds arrive.", updated_by: "atlas", updated_at: null },
    { section: "dislikes_boundaries", content: null, updated_by: null, updated_at: null },
    { section: "communication_patterns", content: "Uses small names for familiar rituals.", updated_by: "atlas", updated_at: PERSONA_AT },
  ],
};

function relation(data: Dataset, params: URLSearchParams): RelationDetail | undefined {
  const [from, to] = ["from", "to"].map((end) => data.nodes.find((n) => n.handle === `n:${params.get(end)}`));
  if (!from || !to) return undefined;
  const ref = ({ handle, name, node_type }: GraphNode) => ({ handle, name, node_type });
  const { handle, kind, author, client, lang, date, excerpt } = DOCS[0]!;
  return {
    from: ref(from), to: ref(to), edge_type: params.get("type")!, note: "Met by the orchard gate.", recorded_at: PERSONA_AT,
    source: { state: "recorded", handle, kind, author, client, lang, occurred_at: date, saved_at: PERSONA_AT, excerpt, truncated: true },
  };
}

export const CONVERSATION: ConversationItem = {
  id: "0b8f1c7e-1111-4222-8333-000000000001", external_id: "session-1", title: "Invented talk about the shed",
  client: "invented-cc", project: null, started_at: null, ended_at: null, msg_count: 1,
};
const TALK: ConversationDetail = {
  ...CONVERSATION,
  transcript: {
    preamble: "",
    turns: [{ role: "user", at: "2026-03-14T09:30:00", subagent: false, blocks: [{ type: "text", text: "The invented shed has to hold two kilns." }] }],
  },
};
const SETTINGS: SettingsResponse = {
  password_managed: false,
  head: 1240,
  devices: [{ token_id: "t1", name: "Invented desk", created_at: PERSONA_AT, revoked_at: null, last_seen_at: PERSONA_AT, pull_cursor: 1240, device_id: "0193abcd-0000-7000-8000-000000000001" }],
};

const TIMELINE_DATES: (string | null)[] = [
  ...Array.from({ length: 30 }, (_, i) => `2025-03-${String(30 - i).padStart(2, "0")}`),
  "2025-03", "2025-01-09", "2025", "2024-11", null, null,
];
const MEMORIES: TimelineMemory[] = TIMELINE_DATES.map((occurred_at, i) => ({
  handle: i === 0 ? "d:q7m2ka" : `d:t${String(i).padStart(5, "0")}`,
  occurred_at,
  saved_at: PERSONA_AT,
  kind: "journal",
  author: i % 4 === 3 ? "agent" : "user",
  client: "notes-app",
  lang: "en",
  preview: i === 0 ? "The quorin lantern stayed lit while the orchard went quiet." : `Invented memory ${i} beside the harbour wall.`,
}));

const inPeriod = (date: string | null, period: string) =>
  period === "undated" ? !date : period.length === 4 ? date === period : !!date?.startsWith(period);

function timelinePeriods(year: string | null): TimelinePeriods {
  const counts = new Map<string, number>();
  for (const date of TIMELINE_DATES) {
    if (year && !date?.startsWith(year)) continue;
    const period = !date ? "undated" : year ? date.slice(0, 7) : date.slice(0, 4);
    counts.set(period, (counts.get(period) ?? 0) + 1);
  }
  return { periods: [...counts].map(([period, total]) => ({ period, total })) };
}

function timelineChoices(data: Dataset): TimelineChoices {
  return {
    pages: ["Person", "Place", "Emotion", "Theme"].flatMap((type) =>
      data.nodes.filter((n) => n.node_type === type).slice(0, 3).map(({ handle, name, node_type }) => ({ handle, name, node_type }))),
  };
}

/** The body for a GET API path, or undefined when the path does not exist. */
export function answer(data: Dataset, pathname: string, params = new URLSearchParams()): unknown {
  if (pathname === "/api/session") return { expires_in_secs: 3600 };
  if (pathname === "/api/settings") return SETTINGS;
  if (pathname === "/api/conversations") return { items: [CONVERSATION], total: 1, next: null, prev: null };
  if (pathname === `/api/conversations/${CONVERSATION.id}`) return TALK;
  if (pathname === "/api/graph") return data;
  if (pathname === "/api/persona") return PERSONA;
  if (pathname === "/api/relation") return relation(data, params);
  if (pathname === "/api/suggest") return suggest(data, params.get("q") ?? "");
  if (pathname === "/api/search") return search(data, params);
  if (pathname === "/api/search/facets") return FACETS;
  if (pathname === "/api/library/nodes") return libraryNodes(data, params);
  if (pathname === "/api/library/documents") return libraryDocuments(params);
  if (pathname === "/api/dictionary") return dictionary(data, params);
  if (pathname === "/api/activity") return activity(data);
  if (pathname === "/api/timeline/periods") return timelinePeriods(params.get("year"));
  if (pathname === "/api/timeline/memories") return page(MEMORIES.filter((m) => inPeriod(m.occurred_at, params.get("period")!)), params);
  if (pathname === "/api/timeline/choices") return timelineChoices(data);
  if (pathname === "/api/activity/facets") return ACTIVITY_FACETS;
  if (pathname.startsWith("/api/docs/")) return document(pathname.slice("/api/docs/".length));
  const match = /^\/api\/nodes\/([0-9a-z]+)(\/documents|\/history)?$/.exec(pathname);
  const found = match && data.nodes.find((n) => n.handle === `n:${match[1]}`);
  if (!found) return undefined;
  if (match[2] === "/documents") return NO_DOCUMENTS;
  return match[2] === "/history" ? NO_HISTORY : detail(data, found);
}
