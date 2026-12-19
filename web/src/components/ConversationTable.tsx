import { Link } from "@tanstack/react-router";
import { formatWhen } from "../lib/format";
import type { ConversationItem } from "../types/api";

export function ConversationTable({ items }: { items: ConversationItem[] }) {
  return (
    <table className="data-table">
      <thead>
        <tr>
          <th scope="col">Title</th><th scope="col">Started</th><th scope="col">Messages</th>
          <th scope="col">Client</th><th scope="col">Project</th>
        </tr>
      </thead>
      <tbody>
        {items.map((c) => (
          <tr key={c.id}>
            <td><Link to="/conversations/$id" params={{ id: c.id }} className="result-title">{c.title}</Link></td>
            <td data-label="Started">{formatWhen(c.started_at)}</td>
            <td data-label="Messages">{c.msg_count ?? "—"}</td>
            <td data-label="Client">{c.client}</td>
            <td data-label="Project">{c.project ?? "—"}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}
