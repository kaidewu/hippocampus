export interface ErrorBody {
  error: string;
  retry_after_secs?: number;
}

export interface SessionInfo {
  expires_in_secs: number;
}

export interface LoginRequest {
  password: string;
}

export type NodeType =
  | "Self"
  | "Person"
  | "Place"
  | "Event"
  | "Theme"
  | "Emotion"
  | "Goal"
  | "OpenThread"
  | "Value"
  | "Term"
  | "Routine"
  | "Health"
  | "Item"
  | "Brand";

export type DocKind = "reflection" | "journal" | "analysis";
export type Author = "user" | "agent";
export type SemanticState = "on" | "pending" | "off";

export interface SearchParams {
  q: string;
  type?: NodeType;
  from?: string;
  to?: string;
  lang?: string;
  client?: string;
  author?: Author;
}

export interface SearchNode {
  handle: string;
  name: string;
  node_type: NodeType;
  aliases: string[];
  summary: string | null;
}

export interface SearchDoc {
  handle: string;
  date: string;
  kind: DocKind;
  author: Author;
  client: string;
  lang: string;
  node_names: string[];
  excerpt: string;
}

export interface SearchResponse {
  nodes: SearchNode[];
  docs: SearchDoc[];
  beyond_caps: number;
  semantic: SemanticState;
}

export interface SearchFacets {
  clients: string[];
  langs: string[];
}

export interface ListPage<T> {
  items: T[];
  total: number;
  next: string | null;
  prev: string | null;
}

export interface DictionaryParams extends CursorParams {
  q?: string;
  entry?: string;
}

export interface TimelineParams extends CursorParams {
  node?: string;
  person?: string;
  place?: string;
  emotion?: string;
  theme?: string;
  year?: string;
  period?: string;
}

export interface TimelinePeriods {
  periods: { period: string; total: number }[];
}

export interface TimelineMemory {
  handle: string;
  occurred_at: string | null;
  saved_at: number;
  kind: DocKind;
  author: Author;
  client: string;
  lang: string;
  preview: string;
}

export interface TimelineChoices {
  pages: EntityRef[];
}

export interface LibraryNode {
  handle: string;
  name: string;
  node_type: NodeType;
  summary: string | null;
}

export interface LibraryDoc {
  handle: string;
  date: string;
  kind: DocKind;
  author: Author;
  client: string;
  lang: string;
  preview: string;
}

export type NodeSort = "name" | "newest" | "oldest";
export type DateSort = "newest" | "oldest";

export interface CursorParams {
  after?: string;
  before?: string;
}

export interface LibraryParams extends CursorParams {
  view?: "documents";
  type?: NodeType;
  kind?: DocKind;
  author?: Author;
  from?: string;
  to?: string;
  sort?: NodeSort | DateSort;
}

export interface ConversationItem {
  id: string;
  external_id: string;
  title: string;
  client: string;
  project: string | null;
  started_at: number | null;
  ended_at: number | null;
  msg_count: number | null;
}

export type TurnRole = "user" | "assistant" | "system" | "tool";

export type TurnBlock =
  | { type: "text"; text: string }
  | { type: "tool_call"; name: string; input: string }
  | { type: "tool_result"; output: string }
  | { type: "thinking"; text: string };

export interface Turn {
  role: TurnRole;
  at: string | null;
  subagent: boolean;
  blocks: TurnBlock[];
}

export interface ParsedTranscript {
  preamble: string;
  turns: Turn[];
}

export interface ConversationDetail extends ConversationItem {
  transcript: ParsedTranscript;
}

export type LinkDir = "out" | "in";
export type OriginalField = "name" | "summary" | "note" | "note_merged" | "text";

export interface EntityRef {
  handle: string;
  name: string;
  node_type: NodeType;
}

/** A relationship in its stored direction. */
export interface Relationship {
  from: EntityRef;
  edge_type: string;
  to: EntityRef;
}

export interface SourceExcerpt {
  handle: string;
  kind: DocKind;
  lang: string;
  author: Author;
  client: string;
  occurred_at: string | null;
  saved_at: number;
  excerpt: string;
  truncated: boolean;
}

export type RelationSource = ({ state: "recorded" } & SourceExcerpt) | { state: "none" } | { state: "forgotten" };

export interface RelationDetail extends Relationship {
  note: string | null;
  recorded_at: number;
  source: RelationSource;
}

export interface DocumentRef {
  handle: string;
  date: string;
  kind: DocKind;
}

export interface CardEdge {
  dir: LinkDir;
  edge_type: string;
  other_handle: string;
  other_name: string;
  other_type: NodeType;
  note: string | null;
}

export interface NodeDetail {
  handle: string;
  name: string;
  node_type: NodeType;
  summary: string | null;
  closed_on?: string;
  aliases: string[];
  links: CardEdge[];
  redirected_from: string | null;
}

export type HistoryEvent =
  | { kind: "created"; name: string; node_type: NodeType; summary: string | null; created_at: number }
  | { kind: "summary_set"; summary: string }
  | { kind: "alias_added"; alias: string }
  | { kind: "merged" }
  | { kind: "document_linked"; document: DocumentRef | null }
  | { kind: "link_created"; dir: LinkDir; edge_type: string; other: EntityRef | null; note: string | null }
  | { kind: "link_note_set"; note: string }
  | { kind: "original_set"; field: OriginalField; lang: string }
  | { kind: "attachment_added" }
  | { kind: "closed" }
  | { kind: "reopened" };

export type HistoryEntry = HistoryEvent & { at: number; device: string; merged: boolean };

export interface HistoryPage {
  items: HistoryEntry[];
  next: string | null;
}

export interface DocOriginal {
  lang: string;
  text: string;
}

export interface DocumentDetail {
  handle: string;
  date: string;
  kind: DocKind;
  lang: string;
  author: Author;
  client: string;
  text: string;
  occurred_at: string | null;
  saved_at: number;
  nodes: EntityRef[];
  original: DocOriginal | null;
}

export interface GraphNode {
  handle: string;
  name: string;
  node_type: NodeType;
  degree: number;
}

export interface GraphLink {
  source: string;
  target: string;
}

export interface GraphRelation {
  dir: LinkDir;
  edge_type: string;
}

export interface StoredLink extends GraphLink {
  relations: GraphRelation[];
}

export interface GraphResponse {
  nodes: GraphNode[];
  links: StoredLink[];
  total: number;
}

export interface GraphParams {
  hide?: string;
  self?: "show";
  unlinked?: "hide";
}

export type PersonaSection =
  | "profile"
  | "identity"
  | "ideology_values"
  | "tastes_likes"
  | "dislikes_boundaries"
  | "communication_patterns";

export interface LivingSection {
  section: PersonaSection;
  content: string | null;
  updated_by: string | null;
  updated_at: number | null;
}

export interface LivingPersona {
  sections: LivingSection[];
}

export type ActivitySubject =
  | { kind: "node"; node: EntityRef }
  | { kind: "document"; document: DocumentRef }
  | { kind: "link"; edge_type: string; src: EntityRef | null; dst: EntityRef | null }
  | { kind: "persona"; section: PersonaSection }
  | { kind: "conversation"; id: string };

export interface ActivityEntry {
  at: number;
  device: string;
  client: string | null;
  entity: string;
  op: string;
  forgotten: boolean;
  subject: ActivitySubject | null;
}

export interface ActivityPage {
  items: ActivityEntry[];
  next: string | null;
}

export interface ActivityDevice {
  id: string;
  name: string | null;
}

export interface ActivityFacets {
  devices: ActivityDevice[];
  clients: string[];
}

export interface ActivityParams {
  from?: string;
  to?: string;
  entity?: string;
  op?: string;
  device?: string;
  client?: string;
}

export interface DeviceStatus {
  token_id: string;
  name: string;
  created_at: number;
  revoked_at: number | null;
  last_seen_at: number | null;
  pull_cursor: number | null;
  device_id: string | null;
}

export interface SettingsResponse {
  password_managed: boolean;
  head: number;
  devices: DeviceStatus[];
}

export interface PasswordChange {
  current: string;
  new: string;
}

export interface SuggestedPage {
  handle: string;
  name: string;
  node_type: NodeType;
  alias: string | null;
}

export interface SuggestResponse {
  pages: SuggestedPage[];
}
