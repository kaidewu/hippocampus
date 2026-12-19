import { Link } from "@tanstack/react-router";
import { EmptyState } from "../components/EmptyState";

export function NotFoundView() {
  return (
    <main className="container page">
      <h1>Page not found</h1>
      <EmptyState
        message="Nothing lives at this address."
        action={<Link to="/search" search={{ q: "" }} className="button">Go to search</Link>}
      />
    </main>
  );
}
