import { useId, useState, type FormEvent } from "react";

interface Item {
  id: number;
  text: string;
  done: boolean;
}

export function TodoList() {
  const inputId = useId();
  const [items, setItems] = useState<Item[]>([]);
  const [draft, setDraft] = useState("");
  const [nextId, setNextId] = useState(1);

  function submit(event: FormEvent) {
    event.preventDefault();
    const text = draft.trim();
    if (text === "") return;
    setItems((current) => [...current, { id: nextId, text, done: false }]);
    setNextId((id) => id + 1);
    setDraft("");
  }

  function toggle(id: number) {
    setItems((current) => current.map((item) => (item.id === id ? { ...item, done: !item.done } : item)));
  }

  return (
    <div>
      <form onSubmit={submit}>
        <label htmlFor={inputId}>Новая задача</label>
        <input
          id={inputId}
          value={draft}
          onChange={(event) => {
            setDraft(event.target.value);
          }}
        />
        <button type="submit">Добавить</button>
      </form>
      <ul>
        {items.map((item) => (
          <li key={item.id}>
            <label>
              <input
                type="checkbox"
                checked={item.done}
                onChange={() => {
                  toggle(item.id);
                }}
              />
              {item.text}
            </label>
          </li>
        ))}
      </ul>
      <p>Осталось: {items.filter((item) => !item.done).length}</p>
    </div>
  );
}
