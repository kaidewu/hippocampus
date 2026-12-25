import { useMutation } from "@tanstack/react-query";
import { useEffect, useRef, useState, type FormEvent } from "react";
import { changePassword } from "../api/settings";
import { ApiError } from "../api/client";
import type { PasswordChange } from "../types/api";
import { PasswordField } from "./PasswordField";

const HINT_ID = "password-hint";
const MANAGED_COPY = "This password is set by the deployment secret. Change it there and restart the cloud.";

type Failure = { kind: "wrong" } | { kind: "invalid" } | { kind: "other"; message: string };

function failureFor(error: unknown): Failure {
  const code = error instanceof ApiError ? error.body?.error : undefined;
  if (code === "wrong_password") return { kind: "wrong" };
  if (code === "invalid_password") return { kind: "invalid" };
  if (error instanceof ApiError && error.status === 429) {
    return { kind: "other", message: `Too many attempts. Try again in ${error.body?.retry_after_secs ?? 60} s.` };
  }
  if (error instanceof ApiError && error.status === 409) return { kind: "other", message: MANAGED_COPY };
  return { kind: "other", message: "The cloud did not answer. Try again." };
}

export function PasswordForm({ managed }: { managed: boolean }) {
  const [current, setCurrent] = useState("");
  const [next, setNext] = useState("");
  const [failure, setFailure] = useState<Failure | null>(null);
  const [done, setDone] = useState(false);
  const form = useRef<HTMLFormElement>(null);
  const mutation = useMutation({
    mutationFn: (body: PasswordChange) => changePassword(body),
    onSuccess: () => {
      setCurrent("");
      setNext("");
      setDone(true);
    },
    onError: (error) => setFailure(failureFor(error)),
  });

  useEffect(() => {
    if (failure?.kind === "wrong") form.current?.querySelector<HTMLInputElement>("input[autocomplete=current-password]")?.focus();
  }, [failure]);

  if (managed) return <p className="notice">{MANAGED_COPY}</p>;

  const submit = (e: FormEvent) => {
    e.preventDefault();
    setFailure(null);
    setDone(false);
    mutation.mutate({ current, new: next });
  };

  return (
    <form ref={form} className="password-form" onSubmit={submit} aria-labelledby="password-title">
      <input type="text" name="username" value="admin" autoComplete="username" readOnly hidden />
      <PasswordField label="Current password" value={current} onChange={setCurrent} invalid={failure?.kind === "wrong"} />
      <PasswordField
        label="New password"
        value={next}
        onChange={setNext}
        autoComplete="new-password"
        minLength={16}
        describedBy={HINT_ID}
        invalid={failure?.kind === "invalid"}
      />
      <p id={HINT_ID} className={failure?.kind === "invalid" ? "form-error" : "hint"}>
        16 to 256 characters. Spaces and dashes are ignored.
      </p>
      <div role="alert" className="form-error">
        {failure?.kind === "wrong" && "Current password is wrong."}
        {failure?.kind === "invalid" && "New password is not valid."}
        {failure?.kind === "other" && failure.message}
      </div>
      <button type="submit" className="primary" disabled={mutation.isPending}>
        {mutation.isPending ? "Changing…" : "Change password"}
      </button>
      {done && <p role="status">Password changed. Other sessions were signed out.</p>}
    </form>
  );
}
