import { useQuery } from "@tanstack/react-query";
import { type Ref, useState } from "react";
import { Bell, Pin, X } from "lucide-react";
import { api, type Note, type NoteFilter, type NoteInput } from "../lib/api";
import { formatDate, today } from "../lib/dates";
import { loadReceiptNotes } from "../lib/receiptNotes";
import { useAction } from "../lib/useAction";
import { Field } from "./Fields";
import { ErrorText, Modal } from "./Modal";
import { ReminderButton } from "./Reminders";

/** Привязка заметки: одна из операции, счёта, долга или месяца бюджета. */
export type NoteLink = Pick<NoteInput, "transactionId" | "accountId" | "debtId" | "budgetId">;

export function NoteForm({ note, initial, onClose }: { note?: Note; initial?: Partial<NoteInput>; onClose: () => void }) {
  const [body, setBody] = useState(note?.body ?? "");
  const [date, setDate] = useState(note?.date ?? initial?.date ?? "");
  const link: NoteLink = note
    ? { transactionId: note.transactionId, accountId: note.accountId, debtId: note.debtId, budgetId: note.budgetId }
    : { transactionId: initial?.transactionId, accountId: initial?.accountId, debtId: initial?.debtId, budgetId: initial?.budgetId };
  const save = useAction(
    (input: NoteInput) => (note ? api.updateNote(note.id, input) : api.createNote(input)),
    onClose,
    { singleSubmit: true },
  );
  const remove = useAction(() => api.deleteNote(note!.id), onClose);
  return (
    <Modal title={note ? "Заметка" : "Новая заметка"} onClose={onClose}>
      <form
        className="form"
        onSubmit={(e) => {
          e.preventDefault();
          save.run({ body, date: date || null, ...link });
        }}
      >
        <Field label="Текст" hint="Список дел: строки «- [ ] пункт»; отмечаются галочкой прямо в списке заметок.">
          {(id) => <textarea id={id} name="noteBody" rows={4} value={body} onChange={(e) => setBody(e.target.value)} autoFocus />}
        </Field>
        <button type="button" className="link small" data-testid="note-add-check" onClick={() => setBody((b) => (b && !b.endsWith("\n") ? `${b}\n- [ ] ` : `${b}- [ ] `))}>
          + пункт списка дел
        </button>
        <Field label="Дата (необязательно)">{(id) => <input id={id} name="noteDate" type="date" value={date} onChange={(e) => setDate(e.target.value)} />}</Field>
        {note?.link && <p className="hint">Привязана: {note.link}</p>}
        <ErrorText error={save.error ?? remove.error} />
        <div className="actions">
          {note && (
            <button type="button" className="btn danger" onClick={() => remove.run()}>
              Удалить
            </button>
          )}
          <span className="spacer" />
          <button type="button" className="btn" onClick={onClose}>
            Отмена
          </button>
          <button type="submit" className="btn primary" aria-busy={save.busy} data-done={save.done || undefined} disabled={save.busy}>
            Сохранить
          </button>
        </div>
      </form>
      {note && (
        <ReminderButton
          reminderId={note.reminderId}
          preset={{ title: note.body.split("\n")[0].slice(0, 80), startAt: `${note.date ?? today()}T09:00`, noteId: note.id }}
        />
      )}
    </Modal>
  );
}

/** Строка списка дел: «- [ ] дело» или «- [x] сделано» — как в ядре (notes::check_line). */
export function checkLine(line: string): { done: boolean; text: string } | null {
  const m = /^\s*[-*] \[( |x|X)\]\s*(.*)$/.exec(line);
  return m ? { done: m[1] !== " ", text: m[2] } : null;
}

/** Р25: текст заметки, где строки списка дел — галочки. */
export function NoteBody({ note }: { note: Note }) {
  const toggle = useAction((line: number) => api.toggleNoteCheck(note.id, line));
  const lines = note.body.split("\n");
  if (!lines.some((l) => checkLine(l))) return <div className="note-body">{note.body}</div>;
  return (
    <div className="note-body">
      {lines.map((l, i) => {
        const c = checkLine(l);
        if (!c) return <div key={i}>{l || "\u00a0"}</div>;
        return (
          <label key={i} className={c.done ? "note-check done" : "note-check"} onClick={(e) => e.stopPropagation()} data-testid="note-check">
            <input type="checkbox" checked={c.done} disabled={toggle.busy} onChange={() => toggle.run(i)} />
            <span>{c.text}</span>
          </label>
        );
      })}
    </div>
  );
}

export function NoteList({ notes, onOpen, showLink = true }: { notes: Note[]; onOpen: (n: Note) => void; showLink?: boolean }) {
  const pin = useAction((n: Note) => api.setNotePinned(n.id, !n.pinned));
  return (
    <ul className="note-list" data-testid="notes">
      {notes.map((n) => (
        <li key={n.id} className={n.pinned ? "clickable pinned" : "clickable"} onClick={() => onOpen(n)} data-testid="note" data-pinned={n.pinned || undefined}>
          <button
            type="button"
            className={n.pinned ? "icon-btn note-pin on" : "icon-btn note-pin"}
            aria-label={n.pinned ? "Открепить" : "Закрепить сверху"}
            aria-pressed={n.pinned}
            title={n.pinned ? "Открепить" : "Закрепить сверху"}
            data-testid="note-pin"
            onClick={(e) => (e.stopPropagation(), pin.run(n))}
          >
            <Pin size={14} strokeWidth={1.75} aria-hidden="true" />
          </button>
          <NoteBody note={n} />
          <div className="sub">
            {n.reminderId && <Bell className="note-bell" size={13} strokeWidth={1.75} aria-label="Есть напоминание" />}
            {n.date && formatDate(n.date)}
            {showLink && n.link && <span> · {n.link}</span>}
          </div>
        </li>
      ))}
    </ul>
  );
}

/** Заметки в карточке операции, долга или дня: список, удаление и добавление на месте (без второго окна). */
export function NotesBlock({
  filter,
  initial,
  title = "Заметки",
  inputRef,
  transactionIds,
  disabled = false,
}: {
  filter: NoteFilter;
  initial: Partial<NoteInput>;
  title?: string;
  inputRef?: Ref<HTMLInputElement>;
  /** Все части редактируемого чека; обычная карточка использует только filter. */
  transactionIds?: string[];
  disabled?: boolean;
}) {
  const partIds = transactionIds ? [...new Set(transactionIds)].sort() : undefined;
  const notes = useQuery({
    queryKey: partIds ? ["notes", filter, partIds] : ["notes", filter],
    queryFn: () => partIds ? loadReceiptNotes(api.listNotes, filter, partIds) : api.listNotes(filter),
  });
  const [draft, setDraft] = useState({ body: "" });
  const add = useAction(
    async (submitted: typeof draft) => {
      await api.createNote({ ...initial, body: submitted.body, date: initial.date ?? null });
      return submitted;
    },
    // Новая редакция может даже содержать такой же текст.
    submitted => setDraft(current => current === submitted ? { body: "" } : current),
    { singleSubmit: true },
  );
  const canAdd = !disabled && !add.busy && !!draft.body.trim();
  const submit = () => { if (canAdd) add.run(draft); };
  const remove = useAction((id: string) => api.deleteNote(id));
  return (
    <div className="notes-block" data-testid="notes-block" data-own-save>
      <h3>{title}</h3>
      <ul className="note-list" data-testid="notes">
        {notes.data?.map((n) => (
          <li key={n.id} data-testid="note">
            <div className="note-body">{n.body}</div>
            <button type="button" className="link danger" title="Удалить заметку" disabled={disabled} onClick={() => remove.run(n.id)}>
              <X size={16} strokeWidth={1.75} aria-hidden="true" />
            </button>
          </li>
        ))}
      </ul>
      <div className="note-add">
        <input
          ref={inputRef}
          name="newNote"
          placeholder="Новая заметка"
          value={draft.body}
          disabled={disabled}
          onChange={(e) => setDraft({ body: e.target.value })}
          onKeyDown={(e) => {
            if (e.key === "Enter") {
              e.preventDefault();
              e.stopPropagation();
              if (!e.repeat && !e.nativeEvent.isComposing) submit();
            }
          }}
        />
        <button type="button" className="btn small" disabled={!canAdd} onClick={submit}>
          Добавить
        </button>
      </div>
      <ErrorText error={add.error ?? remove.error ?? (notes.error ? String(notes.error) : null)} />
    </div>
  );
}
