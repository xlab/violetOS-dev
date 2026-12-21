import {useId, useLayoutEffect, useRef, type ReactNode} from 'react';

interface DialogProps {
  title: string;
  className?: string;
  onClose(): void;
  children: ReactNode;
}

/** The browser's modal dialog: it keeps the focus inside and gives it back. */
export function Dialog({title, className = '', onClose, children}: DialogProps) {
  const ref = useRef<HTMLDialogElement>(null);
  const titleId = useId();
  useLayoutEffect(() => {
    const dialog = ref.current!;
    dialog.showModal();
    return () => dialog.close();
  }, []);
  return (
    <dialog
      ref={ref}
      className={`phone-dialog ${className}`}
      aria-labelledby={titleId}
      onCancel={event => {
        event.preventDefault();
        onClose();
      }}
      onPointerDown={event => {
        if (event.target === event.currentTarget) onClose();
      }}
    >
      <div className="phone-dialog-page">
        <h2 id={titleId}>{title}</h2>
        {children}
      </div>
    </dialog>
  );
}
