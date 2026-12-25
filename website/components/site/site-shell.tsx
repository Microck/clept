'use client';

import Link from 'next/link';
import { usePathname } from 'next/navigation';
import { useEffect, useState, type ReactNode } from 'react';
import { repoUrl, version } from '@/lib/shared';
import { NAV, type NavItem } from '@/lib/site/nav';
import { BrandMark, SmartLink } from './primitives';

/** The sections of the open page. A bar marks the one in view. */
function Sections({ toc }: { toc: NonNullable<NavItem['toc']> }) {
  const [active, setActive] = useState(toc[0].id);

  useEffect(() => {
    const inView = new Set<string>();
    const observer = new IntersectionObserver(
      (entries) => {
        for (const { isIntersecting, target } of entries) {
          if (isIntersecting) inView.add(target.id);
          else inView.delete(target.id);
        }
        const first = toc.find(({ id }) => inView.has(id));
        if (first) setActive(first.id);
      },
      { rootMargin: '-12% 0px -68% 0px' },
    );
    for (const { id } of toc) {
      const section = document.getElementById(id);
      if (section) observer.observe(section);
    }
    return () => observer.disconnect();
  }, [toc]);

  return (
    <ul className="toc-list">
      {toc.map(({ id, label }) => (
        <li key={id}>
          <a href={`#${id}`} aria-current={active === id ? 'location' : undefined} onClick={() => setActive(id)}>
            {label}
          </a>
        </li>
      ))}
    </ul>
  );
}

function Brand({ onClick }: { onClick?: () => void }) {
  return (
    <Link href="/" className="brand-link" aria-label="Clept home" onClick={onClick}>
      <BrandMark />
      <span>clept</span>
    </Link>
  );
}

export function SiteShell({ children }: { children: ReactNode }) {
  const path = usePathname();
  const [open, setOpen] = useState(false);

  return (
    <>
      <a className="skip-link" href="#main-content">
        Skip to content
      </a>

      <nav className="mobile-nav" aria-label="Main">
        <div className="mobile-nav-header">
          <Brand onClick={() => setOpen(false)} />
          <button
            type="button"
            className={`mobile-nav-toggle${open ? ' open' : ''}`}
            aria-label="Menu"
            aria-expanded={open}
            aria-controls="mobile-nav-menu"
            onClick={() => setOpen(!open)}
          >
            <span className="mobile-nav-icon" aria-hidden="true">
              <span />
              <span />
            </span>
          </button>
        </div>
        <div id="mobile-nav-menu" className="mobile-nav-links" hidden={!open} onClick={() => setOpen(false)}>
          {NAV.map(({ href, label }) => (
            <SmartLink key={href} href={href} className={`mobile-nav-link${path === href ? ' active' : ''}`}>
              {label}
            </SmartLink>
          ))}
        </div>
      </nav>

      <nav className="side-nav" aria-label="Main">
        <div className="side-nav-logo">
          <Brand />
        </div>
        <div className="side-nav-scroll">
          <div className="nav-links">
            {NAV.map(({ href, label, toc }) => (
              <div key={href} className="nav-item-wrapper">
                <SmartLink href={href} className={`nav-link${path === href ? ' active' : ''}`}>
                  {label}
                </SmartLink>
                {path === href && toc ? <Sections toc={toc} /> : null}
              </div>
            ))}
          </div>
          <div className="nav-meta">
            <a href={repoUrl} target="_blank" rel="noopener noreferrer">
              GitHub
            </a>
            <span className="nav-version">{version}</span>
          </div>
        </div>
      </nav>

      <main id="main-content">
        {children}
        <footer className="footer">
          <span>
            Made by{' '}
            <a href="https://github.com/Microck" target="_blank" rel="noopener noreferrer">
              Microck
            </a>
          </span>
          <span className="footer-links">
            <a href={`${repoUrl}/blob/main/LICENSE`} target="_blank" rel="noopener noreferrer">
              AGPL-3.0 license
            </a>
            <a href="/docs/">Docs</a>
            <a href={repoUrl} target="_blank" rel="noopener noreferrer">
              GitHub
            </a>
          </span>
        </footer>
      </main>
    </>
  );
}
