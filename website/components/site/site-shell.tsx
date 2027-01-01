'use client';

import Link from 'next/link';
import { usePathname } from 'next/navigation';
import { useEffect, useRef, useState, type ReactNode } from 'react';
import { releaseTagUrl, repoUrl, version } from '@/lib/shared';
import { PRIMARY_NAV, RESOURCE_NAV, type NavItem, type TocItem } from '@/lib/site/nav';
import { BrandMark } from './primitives';

function normalizePath(path: string): string {
  if (!path || path === '/') return '/';
  return path.endsWith('/') ? path : `${path}/`;
}

function GitHubIcon() {
  return (
    <svg width="13" height="13" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
      <path d="M12 1.27a11 11 0 0 0-3.48 21.46c.55.09.73-.28.73-.55v-1.84c-3.03.64-3.67-1.46-3.67-1.46-.55-1.29-1.28-1.65-1.28-1.65-.92-.65.1-.65.1-.65 1.1 0 1.73 1.1 1.73 1.1.92 1.65 2.57 1.2 3.21.92a2.16 2.16 0 0 1 .64-1.47c-2.47-.27-5.04-1.19-5.04-5.5 0-1.1.46-2.1 1.2-2.84a3.76 3.76 0 0 1 0-2.93s.91-.28 3.11 1.1c1.8-.49 3.7-.49 5.5 0 2.1-1.38 3.02-1.1 3.02-1.1a3.76 3.76 0 0 1 0 2.93c.83.74 1.2 1.74 1.2 2.94 0 4.21-2.57 5.13-5.04 5.4.45.37.82.92.82 2.02v3.03c0 .27.1.64.73.55A11 11 0 0 0 12 1.27Z" />
    </svg>
  );
}

/** Tracks the visible section heading on the open page and slides the 1.5px rail indicator. */
function NestedToc({ items }: { items: TocItem[] }) {
  const [activeId, setActiveId] = useState(items[0]?.id ?? '');
  const listRef = useRef<HTMLUListElement | null>(null);
  const linkRefs = useRef<Record<string, HTMLAnchorElement | null>>({});
  const [indicator, setIndicator] = useState({ top: 4, height: 16 });

  useEffect(() => {
    const elements = items
      .map((item) => document.getElementById(item.id))
      .filter((el): el is HTMLElement => el !== null);
    if (elements.length === 0) return;

    const visible = new Set<string>();
    const observer = new IntersectionObserver(
      (entries) => {
        for (const entry of entries) {
          if (entry.isIntersecting) visible.add(entry.target.id);
          else visible.delete(entry.target.id);
        }
        const firstVisible = items.find((item) => visible.has(item.id));
        if (firstVisible) setActiveId(firstVisible.id);
      },
      { rootMargin: '-12% 0px -68% 0px', threshold: 0 },
    );

    elements.forEach((el) => observer.observe(el));
    return () => observer.disconnect();
  }, [items]);

  useEffect(() => {
    const activeLink = linkRefs.current[activeId];
    const listEl = listRef.current;
    if (!activeLink || !listEl) return;
    const listRect = listEl.getBoundingClientRect();
    const linkRect = activeLink.getBoundingClientRect();
    setIndicator({
      top: Math.max(4, Math.round(linkRect.top - listRect.top)),
      height: Math.max(14, Math.round(linkRect.height)),
    });
  }, [activeId, items]);

  return (
    <aside className="nav-toc" aria-label="On this page">
      <ul ref={listRef} className="toc-list">
        <span
          className="toc-indicator"
          aria-hidden="true"
          style={{
            transform: `translateY(${indicator.top}px)`,
            height: `${indicator.height}px`,
          }}
        />
        {items.map((item) => (
          <li key={item.id}>
            <a
              ref={(el) => {
                linkRefs.current[item.id] = el;
              }}
              href={`#${item.id}`}
              aria-current={activeId === item.id ? 'location' : undefined}
              onClick={() => setActiveId(item.id)}
            >
              {item.label}
            </a>
          </li>
        ))}
      </ul>
    </aside>
  );
}

function SidebarLink({ item, pathname }: { item: NavItem; pathname: string }) {
  const isDocsLink = item.href === '/docs/';
  const isActive = !isDocsLink && normalizePath(pathname) === normalizePath(item.href);

  return (
    <div className="nav-item-wrapper">
      {isDocsLink ? (
        <a className="nav-link" href={item.href}>
          <span>{item.label}</span>
          <span className="nav-external-arrow" aria-hidden="true">
            ↗
          </span>
        </a>
      ) : (
        <Link
          className={`nav-link${isActive ? ' active' : ''}`}
          aria-current={isActive ? 'page' : undefined}
          href={item.href}
        >
          <span>{item.label}</span>
        </Link>
      )}
      {isActive && item.toc && item.toc.length > 0 ? <NestedToc items={item.toc} /> : null}
    </div>
  );
}

export function SiteShell({ children }: { children: ReactNode }) {
  const pathname = usePathname() || '/';
  const [mobileOpen, setMobileOpen] = useState(false);

  const allNav = [...PRIMARY_NAV, ...RESOURCE_NAV];

  return (
    <>
      <a className="skip-link" href="#main-content">
        Skip to content
      </a>

      <nav className="mobile-nav" aria-label="Main navigation">
        <div className="mobile-nav-header">
          <Link
            href="/"
            className="brand-link"
            aria-label="clept home"
            onClick={() => setMobileOpen(false)}
          >
            <BrandMark size={18} />
            <span>clept</span>
          </Link>
          <button
            type="button"
            className={`mobile-nav-toggle${mobileOpen ? ' open' : ''}`}
            aria-label="Toggle navigation"
            aria-expanded={mobileOpen}
            aria-controls="mobile-nav-menu"
            onClick={() => setMobileOpen((open) => !open)}
          >
            <span className="mobile-nav-icon" aria-hidden="true">
              <span />
              <span />
            </span>
          </button>
        </div>

        <div id="mobile-nav-menu" className={`mobile-nav-links${mobileOpen ? ' open' : ''}`}>
          <div className="mobile-nav-links-inner">
            {allNav.map((item) => {
              const isDocsLink = item.href === '/docs/';
              const isActive = !isDocsLink && normalizePath(pathname) === normalizePath(item.href);
              if (isDocsLink) {
                return (
                  <a
                    key={item.href}
                    className="mobile-nav-link"
                    href={item.href}
                    tabIndex={mobileOpen ? 0 : -1}
                  >
                    <span>{item.label}</span>
                    <span aria-hidden="true">↗</span>
                  </a>
                );
              }
              return (
                <Link
                  key={item.href}
                  className={`mobile-nav-link${isActive ? ' active' : ''}`}
                  aria-current={isActive ? 'page' : undefined}
                  href={item.href}
                  tabIndex={mobileOpen ? 0 : -1}
                  onClick={() => setMobileOpen(false)}
                >
                  <span>{item.label}</span>
                </Link>
              );
            })}
          </div>
        </div>
      </nav>

      <nav className="side-nav" aria-label="Main navigation">
        <div className="side-nav-logo">
          <Link href="/" className="brand-link" aria-label="clept home">
            <BrandMark size={18} />
            <span>clept</span>
          </Link>
        </div>

        <div className="side-nav-scroll">
          <div className="nav-links">
            {PRIMARY_NAV.map((item) => (
              <SidebarLink key={item.href} item={item} pathname={pathname} />
            ))}

            <div className="nav-section">Resources</div>

            {RESOURCE_NAV.map((item) => (
              <SidebarLink key={item.href} item={item} pathname={pathname} />
            ))}
          </div>

          <div className="nav-meta">
            <a href={releaseTagUrl} target="_blank" rel="noopener noreferrer" className="nav-version">
              v{version}
            </a>
            <span className="nav-dot" aria-hidden="true">
              ·
            </span>
            <a
              href={repoUrl}
              target="_blank"
              rel="noopener noreferrer"
              className="nav-github"
              aria-label="clept on GitHub"
            >
              <GitHubIcon />
            </a>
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
            </a>{' '}
            ·{' '}
            <a href={`${repoUrl}/blob/main/LICENSE`} target="_blank" rel="noopener noreferrer">
              AGPL-3.0 license
            </a>
          </span>
          <span className="footer-links">
            <a href="/docs/">Documentation</a>
            <Link href="/privacy/">Privacy</Link>
            <a href={repoUrl} target="_blank" rel="noopener noreferrer">
              GitHub
            </a>
          </span>
        </footer>
      </main>
    </>
  );
}
