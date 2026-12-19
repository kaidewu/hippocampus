import { useState, type FormEvent } from "react";

interface SearchFormProps {
  query: string;
  onSubmit: (q: string) => void;
}

export function SearchForm({ query, onSubmit }: SearchFormProps) {
  const [text, setText] = useState(query);

  const submit = (event: FormEvent) => {
    event.preventDefault();
    onSubmit(text.trim());
  };

  return (
    <form role="search" className="search-form" onSubmit={submit}>
      <div className="field">
        <label htmlFor="search-q">Search your memory</label>
        <div className="field-row">
          <input id="search-q" type="search" name="q" maxLength={1000} autoFocus value={text} onChange={(e) => setText(e.target.value)} />
          <button type="submit" className="primary">Search</button>
        </div>
      </div>
    </form>
  );
}
