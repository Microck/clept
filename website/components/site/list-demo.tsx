'use client';

import { useRef, useState, type KeyboardEvent, type MouseEvent } from 'react';

/*
 * Clept's list, with made-up clips, over a note it pastes into. It follows window/src/main.rs: the
 * same sizes, colours, words and keys. Three things differ, as this is a page and not a program:
 * it does not take the keyboard until it is clicked, it stays open when the page is clicked, and
 * the settings icon leads to the docs.
 */

interface Clip {
  id: number;
  text: string;
  age: string;
  detail?: string;
  /** Two colours that stand in for a picture. */
  picture?: [string, string];
  pinned?: boolean;
  /** Has formatting that "Paste without formatting" leaves out. */
  bold?: boolean;
}

const CLIPS: Clip[] = [
  { id: 1, text: 'The train leaves at 10:42 from platform 3', age: 'now' },
  { id: 2, text: 'Image', detail: '1920 × 1080', age: '4 min', picture: ['#e9a88f', '#2d5f86'] },
  { id: 3, text: 'Total before tax: 1,284.50', age: '12 min', bold: true },
  { id: 4, text: '14 Harbour Street, second floor', age: '3 h', pinned: true },
  { id: 5, text: 'invoice-0117.pdf, receipts.xlsx', detail: '2 files', age: '5 h' },
  { id: 6, text: 'SELECT id, name FROM customers WHERE id = 42', age: '1 day' },
  { id: 7, text: 'https://en.wikipedia.org/wiki/Clipboard_(computing)', age: '2 days' },
  { id: 8, text: 'Could you send me the photos from Saturday when you have a moment?', age: '6 days' },
];

type Panel = { kind: 'keys' } | { kind: 'delete'; ids: number[] } | null;

function Icon({ name, size = 16 }: { name: string; size?: number }) {
  return <span className="ld-icon" style={{ width: size, height: size, maskImage: `url(/icons/${name}.svg)` }} />;
}

export function ListDemo() {
  const [clips, setClips] = useState(CLIPS);
  const [note, setNote] = useState<{ clip: Clip; plain: boolean }[]>([]);
  const [open, setOpen] = useState(true);
  const [query, setQuery] = useState('');
  const [picked, setPicked] = useState(0);
  const [marked, setMarked] = useState<number[]>([]);
  const [panel, setPanel] = useState<Panel>(null);
  const [pause, setPause] = useState(false);
  /** The question before a delete stays away once somebody ticked its box. */
  const [asks, setAsks] = useState(true);
  const search = useRef<HTMLInputElement>(null);
  const opener = useRef<HTMLButtonElement>(null);
  const rows = useRef<HTMLDivElement>(null);

  const words = query.toLowerCase().split(' ').filter(Boolean);
  const found = clips.filter(({ text, picture }) => {
    const searched = picture ? '' : text.toLowerCase();
    return words.every((word) => searched.includes(word));
  });
  const at = Math.min(picked, Math.max(found.length - 1, 0));
  const chosen = marked.length > 0 ? marked : found.slice(at, at + 1).map(({ id }) => id);

  const show = () => {
    setOpen(true);
    setQuery('');
    setPicked(0);
    setMarked([]);
    // The field exists only after this change.
    requestAnimationFrame(() => search.current?.focus({ preventScroll: true }));
  };

  const hide = () => {
    setOpen(false);
    setPanel(null);
    requestAnimationFrame(() => opener.current?.focus({ preventScroll: true }));
  };

  const paste = (ids: number[], plain: boolean) => {
    const picks = ids.flatMap((id) => clips.filter((clip) => clip.id === id));
    if (picks.length === 0) return;
    // Several texts are joined, which leaves out their formatting.
    setNote(picks.map((clip) => ({ clip, plain: plain || picks.length > 1 })));
    hide();
  };

  const move = (to: number) => {
    const next = Math.max(0, Math.min(to, found.length - 1));
    setPicked(next);
    // Scrolls the list alone. scrollIntoView() would move the page too.
    const list = rows.current;
    const row = list?.children[next] as HTMLElement | undefined;
    if (!list || !row) return;
    if (row.offsetTop < list.scrollTop) list.scrollTop = row.offsetTop;
    const under = row.offsetTop + row.offsetHeight - list.clientHeight;
    if (under > list.scrollTop) list.scrollTop = under;
  };

  const mark = (id: number) =>
    setMarked((ids) => (ids.includes(id) ? ids.filter((other) => other !== id) : [...ids, id]));

  const pin = (id?: number) => setClips(clips.map((clip) => (clip.id === id ? { ...clip, pinned: !clip.pinned } : clip)));

  const remove = (ids: number[]) => {
    setClips(clips.filter(({ id }) => !ids.includes(id)));
    setMarked([]);
    setPanel(null);
    search.current?.focus({ preventScroll: true });
  };

  const askToRemove = (ids: number[]) => {
    if (ids.length === 0) return;
    if (asks) setPanel({ kind: 'delete', ids });
    else remove(ids);
  };

  const onKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    const { key, shiftKey, ctrlKey } = event;
    const { selectionStart, selectionEnd } = event.currentTarget;
    if (key === 'ArrowDown') move(at + 1);
    else if (key === 'ArrowUp') move(at - 1);
    else if (key === 'Enter') paste(chosen, shiftKey);
    else if (key === 'Escape') hide();
    // Shift+Tab still leaves the field, so the keyboard is never stuck here.
    else if (key === 'Tab' && !shiftKey && found[at]) {
      mark(found[at].id);
      move(at + 1);
    } else if (ctrlKey && key.toLowerCase() === 'p') pin(found[at]?.id);
    // With part of the search selected, these keys belong to the field.
    else if (selectionStart === selectionEnd && (key === 'Delete' || (key === 'Backspace' && shiftKey))) askToRemove(chosen);
    else return;
    event.preventDefault();
  };

  const onRowClick = (event: MouseEvent, id: number) => {
    if (event.ctrlKey || event.metaKey) mark(id);
    else paste([id], event.shiftKey);
  };

  return (
    <div className="ld">
      <div className="ld-note">
        <div className="ld-note-head">
          <span>Notes</span>
          <button type="button" ref={opener} onClick={open ? hide : show} aria-expanded={open}>
            {open ? 'Close' : 'Open'} Clept
          </button>
        </div>
        <div className="ld-note-body" aria-live="polite">
          {note.map(({ clip, plain }) =>
            clip.picture ? (
              <span
                key={clip.id}
                role="img"
                aria-label="The pasted image"
                className="ld-pasted-picture"
                style={{ background: `linear-gradient(${clip.picture.join()})` }}
              />
            ) : (
              <p key={clip.id}>{clip.bold && !plain ? <b>{clip.text}</b> : clip.text}</p>
            ),
          )}
          <i className="ld-caret" aria-hidden="true" />
        </div>
      </div>

      {open ? (
        <div className="ld-list" role="group" aria-label="Clept's list, a demo">
          <div className="ld-field">
            <input
              ref={search}
              value={query}
              placeholder="Search"
              aria-label="Search the made-up clips"
              aria-description="Arrow keys choose, Enter pastes, Tab marks, Escape closes the list"
              role="combobox"
              aria-expanded="true"
              aria-controls="ld-rows"
              aria-activedescendant={found[at] ? `ld-row-${found[at].id}` : undefined}
              autoComplete="off"
              spellCheck={false}
              onChange={(event) => {
                setQuery(event.target.value);
                setPicked(0);
              }}
              onKeyDown={onKeyDown}
            />
            <button type="button" className="ld-button" title="Keyboard shortcuts" aria-label="Keyboard shortcuts" onClick={() => setPanel({ kind: 'keys' })}>
              <Icon name="keyboard" />
            </button>
            <a className="ld-button" title="Settings" aria-label="Settings, in the docs" href="/docs/settings/">
              <Icon name="settings" />
            </a>
          </div>

          <div className="ld-rows" id="ld-rows" role="listbox" aria-label="History" ref={rows}>
            {found.map((clip, index) => {
              const place = marked.indexOf(clip.id) + 1;
              return (
                <div
                  key={clip.id}
                  id={`ld-row-${clip.id}`}
                  role="option"
                  aria-selected={index === at}
                  className={`ld-row${clip.picture ? ' is-picture' : ''}${index === at ? ' is-picked' : ''}`}
                  onClick={(event) => onRowClick(event, clip.id)}
                >
                  {clip.picture ? (
                    <span className="ld-picture" style={{ background: `linear-gradient(${clip.picture.join()})` }} />
                  ) : null}
                  <span className="ld-text">{clip.text}</span>
                  {/* The icons take the place of what is beside them, while the pointer is on the row. */}
                  <span className="ld-details">
                    {clip.pinned ? <Icon name="pin" size={14} /> : null}
                    {clip.detail ? <small>{clip.detail}</small> : null}
                  </span>
                  {place > 0 ? <b className="ld-place">{place}</b> : null}
                  <time className="ld-details">{clip.age}</time>
                  {/* For the pointer only, as in the app: the keys do the same. */}
                  <span className="ld-buttons" onClick={(event) => event.stopPropagation()}>
                    {clip.picture ? null : (
                      <button type="button" tabIndex={-1} className="ld-button" title="Paste without formatting" aria-label="Paste without formatting" onClick={() => paste([clip.id], true)}>
                        <Icon name="plain-text" />
                      </button>
                    )}
                    <button type="button" tabIndex={-1} className="ld-button" title={clip.pinned ? 'Unpin' : 'Pin'} aria-label={clip.pinned ? 'Unpin' : 'Pin'} onClick={() => pin(clip.id)}>
                      <Icon name="pin" />
                    </button>
                    <button type="button" tabIndex={-1} className="ld-button" title="Delete" aria-label="Delete" onClick={() => askToRemove([clip.id])}>
                      <Icon name="delete" />
                    </button>
                  </span>
                </div>
              );
            })}
            {found.length === 0 ? <p className="ld-empty">{clips.length === 0 ? 'Nothing copied yet' : 'No matches'}</p> : null}
          </div>

          {panel ? (
            <div
              className="ld-over"
              onClick={(event) => event.target === event.currentTarget && setPanel(null)}
              onKeyDown={(event) => {
                if (event.key !== 'Escape') return;
                setPanel(null);
                search.current?.focus({ preventScroll: true });
              }}
            >
              {panel.kind === 'keys' ? (
                <div className="ld-panel" role="dialog" aria-label="Keyboard shortcuts">
                  <strong>Keyboard shortcuts</strong>
                  <dl>
                    {[
                      ['Paste', 'Enter'],
                      ['Paste without formatting', 'Shift+Enter'],
                      ['Select several', 'Tab'],
                      ['Pin', 'Ctrl+P'],
                      ['Delete', 'Del'],
                      ['Settings', 'Ctrl+,'],
                    ].map(([what, key]) => (
                      <div key={key}>
                        <dt>{what}</dt>
                        <dd>{key}</dd>
                      </div>
                    ))}
                  </dl>
                  <div className="ld-answers">
                    <button type="button" autoFocus onClick={() => setPanel(null)}>
                      Close
                    </button>
                  </div>
                </div>
              ) : (
                <div className="ld-panel" role="dialog" aria-label="Delete">
                  <strong>{panel.ids.length === 1 ? 'Delete this item?' : `Delete ${panel.ids.length} items?`}</strong>
                  <label>
                    <input type="checkbox" checked={pause} onChange={() => setPause(!pause)} />
                    Don’t ask again for 10 minutes
                  </label>
                  <div className="ld-answers">
                    <button type="button" onClick={() => setPanel(null)}>
                      Cancel
                    </button>
                    <button
                      type="button"
                      className="is-main"
                      autoFocus
                      onClick={() => {
                        setAsks(!pause);
                        remove(panel.ids);
                      }}
                    >
                      Delete
                    </button>
                  </div>
                </div>
              )}
            </div>
          ) : null}
        </div>
      ) : null}
    </div>
  );
}
