import { useId, useState } from "react";

interface PasswordFieldProps {
  label: string;
  value: string;
  onChange: (value: string) => void;
  describedBy?: string;
  invalid?: boolean;
  autoComplete?: "current-password" | "new-password";
  minLength?: number;
}

export function PasswordField({ label, value, onChange, describedBy, invalid, autoComplete = "current-password", minLength }: PasswordFieldProps) {
  const id = useId();
  const [shown, setShown] = useState(false);
  return (
    <div className="field">
      <label htmlFor={id}>{label}</label>
      <div className="field-row">
        <input
          id={id}
          type={shown ? "text" : "password"}
          autoComplete={autoComplete}
          minLength={minLength}
          required
          value={value}
          aria-describedby={describedBy}
          aria-invalid={invalid || undefined}
          onChange={(e) => onChange(e.target.value)}
        />
        <button type="button" className="ghost" aria-pressed={shown} onClick={() => setShown((s) => !s)}>
          Show password{" "}
          <span className="visually-hidden">for {label}</span>
        </button>
      </div>
    </div>
  );
}
