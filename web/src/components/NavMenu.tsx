import { Link } from "@tanstack/react-router";

export const NAV_ITEMS = [
  { to: "/search", label: "Search" },
  { to: "/library", label: "Library" },
  { to: "/graph", label: "Graph" },
  { to: "/conversations", label: "Conversations" },
  { to: "/activity", label: "Activity" },
  { to: "/settings", label: "Settings" },
] as const;

export function NavMenu({ id, open, onNavigate }: { id: string; open: boolean; onNavigate: () => void }) {
  return (
    <nav id={id} aria-label="Primary" className="nav-menu" data-open={open}>
      <ul>
        {NAV_ITEMS.map((item) => (
          <li key={item.to}>
            <Link to={item.to} activeProps={{ "aria-current": "page" }} onClick={onNavigate}>
              {item.label}
            </Link>
          </li>
        ))}
      </ul>
    </nav>
  );
}
