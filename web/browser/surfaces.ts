// Every place that shows personal content. `surfaces.test.ts` fails when one is missing here.
import { CONVERSATION, dense } from "./fixture.ts";

const first = dense().nodes[0]!;
const key = first.handle.slice(2);
const indexed = dense().nodes.map((n) => n.name).sort((a, b) => (a.toLowerCase() < b.toLowerCase() ? -1 : 1))[0]!;

/** One invented address per route path, with a text that must disappear. */
export const SURFACES: Record<string, { url: string; text: string }> = {
  "/": { url: "/", text: "Search pages and memories" },
  "/login": { url: "/login", text: "Admin password" },
  "/search": { url: "/search?q=quorin", text: "quorin lantern" },
  "/library": { url: "/library", text: indexed },
  "/nodes/$key": { url: `/nodes/${key}`, text: `${first.name} is an invented entry.` },
  "/docs/$key": { url: "/docs/q7m2ka", text: "quorin lantern" },
  "/timeline": { url: "/timeline?period=2025-03", text: "quorin lantern" },
  "/graph": { url: "/graph?hide=Theme", text: "Graph" },
  "/persona": { url: "/persona", text: "invented printmaker" },
  "/dictionary": { url: "/dictionary?q=Little", text: "invented word for a quiet habit" },
  "/conversations": { url: "/conversations", text: CONVERSATION.title },
  "/conversations/$id": { url: `/conversations/${CONVERSATION.id}`, text: "two kilns" },
  "/activity": { url: "/activity", text: "Invented laptop" },
  "/settings": { url: "/settings", text: "Invented desk" },
};

/** Components that draw over a page. */
export const OVERLAYS = ["ConfirmDialog", "SourceInspector", "LocalMap", "WikiNav", "LinkPreview", "PrivacyScreen"];
