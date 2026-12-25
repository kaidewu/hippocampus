import { useRouter } from "@tanstack/react-router";
import { useEffect, useState, type FormEvent } from "react";
import { ApiError } from "../api/client";
import { getSession, login } from "../api/session";
import { PasswordField } from "../components/PasswordField";
import { Wordmark } from "../components/Wordmark";
import { safeNext } from "../lib/safeNext";
import { rotateTrailEpoch } from "../lib/trail";

const ERROR_ID = "login-error";

function messageFor(error: unknown): string {
  if (error instanceof ApiError && error.status === 401) return "Wrong password.";
  if (error instanceof ApiError && error.status === 429) {
    return `Too many attempts. Try again in ${error.body?.retry_after_secs ?? 60} s.`;
  }
  return "The cloud did not answer. Try again.";
}

export function LoginView({ next }: { next?: string }) {
  const router = useRouter();
  const [password, setPassword] = useState("");
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const destination = safeNext(next);

  useEffect(() => {
    let live = true;
    getSession().then(
      () => live && router.history.push(destination),
      () => undefined,
    );
    return () => {
      live = false;
    };
  }, [router, destination]);

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    setPending(true);
    setError(null);
    try {
      await login({ password });
      rotateTrailEpoch();
      router.history.push(destination);
    } catch (err) {
      setError(messageFor(err));
      setPending(false);
    }
  };

  return (
    <main className="wiki-login">
      <h1>
        <Wordmark />
      </h1>
      <form onSubmit={(e) => void submit(e)} aria-label="Sign in">
        <input type="text" name="username" value="admin" autoComplete="username" readOnly hidden />
        <PasswordField
          label="Admin password"
          value={password}
          onChange={setPassword}
          describedBy={error ? ERROR_ID : undefined}
          invalid={error !== null}
        />
        <div id={ERROR_ID} role="alert" className="form-error">
          {error}
        </div>
        <button type="submit" className="primary" disabled={pending}>
          {pending ? "Signing in…" : "Sign in"}
        </button>
      </form>
    </main>
  );
}
