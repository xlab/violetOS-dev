import {ArrowUpRight} from 'lucide-react';
import type {ReactNode} from 'react';

/** A link to another site, in a tab of its own: the phone keeps running here. */
export function OutLink({href, className, children}: {href: string; className?: string; children: ReactNode}) {
  return (
    <a href={href} className={className} target="_blank" rel="noreferrer">
      {children}
      <ArrowUpRight aria-hidden="true" />
    </a>
  );
}
