import {useId, useLayoutEffect, useRef, type FormEvent, type ReactNode} from 'react';

interface DialogProps {
  title: string;
  action: string;
  danger?: boolean;
  onDone(): void;
  onCancel(): void;
  children: ReactNode;
}

/** A question over the page. Return answers it, Escape cancels, and the focus goes back. */
export function Dialog({title, action, danger, onDone, onCancel, children}: DialogProps) {
  const element = useRef<HTMLDialogElement>(null);
  const heading = useId();
  useLayoutEffect(() => {
    const dialog = element.current!;
    dialog.showModal();
    return () => dialog.close();
  }, []);
  const submit = (event: FormEvent) => {
    event.preventDefault();
    onDone();
  };
  return (
    <dialog
      ref={element}
      className="app-dialog"
      aria-labelledby={heading}
      onCancel={event => {
        event.preventDefault();
        onCancel();
      }}
      onKeyDown={event => event.stopPropagation()}
      onPointerDown={event => event.target === element.current && onCancel()}
    >
      <form onSubmit={submit}>
        <h2 id={heading}>{title}</h2>
        {children}
        <div className="app-dialog-keys">
          <button type="button" className="app-pill" onClick={onCancel}>
            Cancel
          </button>
          <button type="submit" className={`app-pill ${danger ? 'danger' : 'dark'}`}>
            {action}
          </button>
        </div>
      </form>
    </dialog>
  );
}
