export interface DocSearch {
  view?: "alternate";
}

export const normalizeDocSearch = (raw: Record<string, unknown>): DocSearch =>
  raw.view === "alternate" ? { view: "alternate" } : {};
