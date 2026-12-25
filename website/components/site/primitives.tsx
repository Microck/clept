import { ArrowRight } from 'lucide-react';
import Link from 'next/link';
import type { ReactNode } from 'react';
import type { Point } from '@/lib/site/copy';

/** assets/mark-small.svg, the version of the logo for 36 px and below. */
export function BrandMark({ size = 18, color = 'currentColor' }: { size?: number; color?: string }) {
  return (
    <svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 48 48" width={size} height={size} fill={color} aria-hidden="true">
      <path
        fillRule="evenodd"
        d="M6 15H30A3 3 0 0 1 33 18V42A3 3 0 0 1 30 45H6A3 3 0 0 1 3 42V18A3 3 0 0 1 6 15ZM3 21V33H15V30H21V33H33V21H21V24H15V21Z"
      />
      <path d="M9 24H15V30H9ZM24 24H30V30H24Z" />
      <path d="M9 9H39V39H36V12H9Z" />
      <path d="M15 3H45V33H42V6H15Z" />
    </svg>
  );
}

/** A link inside the landing pages, to the docs, or to another site. */
export function SmartLink({ href, children, className }: { href: string; children: ReactNode; className?: string }) {
  if (!href.startsWith('/')) {
    return (
      <a href={href} className={className} target="_blank" rel="noopener noreferrer">
        {children}
      </a>
    );
  }
  // The docs have a root layout of their own, so getting there loads a new page.
  if (href.startsWith('/docs/')) {
    return (
      <a href={href} className={className}>
        {children}
      </a>
    );
  }
  return (
    <Link href={href} className={className}>
      {children}
    </Link>
  );
}

/** Text from lib/site/copy.ts: `code` and [links](/path/). */
export function Rich({ children }: { children: string }) {
  return children.split(/(`[^`]+`|\[[^\]]+\]\([^)]+\))/).map((part, at) => {
    if (part.startsWith('`')) return <code key={at}>{part.slice(1, -1)}</code>;
    const link = /^\[(.+)\]\((.+)\)$/.exec(part);
    if (!link) return part;
    return (
      <SmartLink key={at} href={link[2]}>
        <Rich>{link[1]}</Rich>
      </SmartLink>
    );
  });
}

export function Paragraphs({ texts, className }: { texts: string[]; className?: string }) {
  return texts.map((text) => (
    <p key={text} className={className}>
      <Rich>{text}</Rich>
    </p>
  ));
}

export function Points({ points, ordered = false }: { points: Point[]; ordered?: boolean }) {
  const List = ordered ? 'ol' : 'ul';
  return (
    <List>
      {points.map(({ title, text }) => (
        <li key={title}>
          <strong>
            <Rich>{title}</Rich>:
          </strong>{' '}
          <Rich>{text}</Rich>
        </li>
      ))}
    </List>
  );
}

export function PageHeader({ heading, tagline }: { heading: string; tagline: string }) {
  return (
    <header className="docs-header">
      <h1>{heading}</h1>
      <p className="tagline">
        <Rich>{tagline}</Rich>
      </p>
    </header>
  );
}

export function RelatedLinks({ links }: { links: { href: string; label: string }[] }) {
  return (
    <nav className="quickstart-links" aria-label="Related pages">
      <div className="docs-links">
        {links.map(({ href, label }) => (
          <SmartLink key={href} href={href}>
            <span>{label}</span>
            <ArrowRight size={14} aria-hidden="true" />
          </SmartLink>
        ))}
      </div>
    </nav>
  );
}
