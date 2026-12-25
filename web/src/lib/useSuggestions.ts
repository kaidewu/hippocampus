import { useQuery } from "@tanstack/react-query";
import { useEffect, useState } from "react";
import { suggestQueryOptions } from "../api/suggest";

const PAUSE_MS = 150;
const MAX_CHARS = 200;
const NONE = -1;

export function useSuggestions() {
  const [wanted, setWanted] = useState<string | null>(null);
  const [asked, setAsked] = useState<string | null>(null);
  const [active, setActive] = useState(NONE);
  const { data } = useQuery(suggestQueryOptions(asked));
  const pages = asked === null ? [] : (data?.pages ?? []);

  useEffect(() => {
    if (wanted === null) return;
    const timer = setTimeout(() => setAsked(wanted), PAUSE_MS);
    return () => clearTimeout(timer);
  }, [wanted]);

  const ask = (text: string) => {
    const trimmed = text.trim();
    const next = trimmed && [...trimmed].length <= MAX_CHARS ? trimmed : null;
    setActive(NONE);
    if (next === wanted) return;
    setWanted(next);
    setAsked(null);
  };

  const dismiss = () => {
    setWanted(null);
    setAsked(null);
    setActive(NONE);
  };

  // The cycle includes "none", so the options plus one.
  const move = (step: 1 | -1) =>
    setActive((current) => ((current + 1 + step + pages.length + 1) % (pages.length + 1)) - 1);

  return { pages, active, ask, dismiss, move };
}
