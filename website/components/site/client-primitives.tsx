'use client';

import Link from 'next/link';
import { useRef, useState, useSyncExternalStore } from 'react';
import { ArrowDownToLine, Check, ChevronDown, Copy, X } from 'lucide-react';
import { version } from '@/lib/shared';
import type { Platform, PlatformHeadlineStat } from '@/lib/site/benchmarks';
import type { FaqCategory } from '@/lib/site/copy';
import { Rich } from './primitives';

function detectPlatform(): Platform {
  const agent = navigator.userAgent;
  if (agent.includes('Macintosh')) return 'macos-arm64';
  if (agent.includes('Linux') && !agent.includes('Android')) {
    return /aarch64|arm/i.test(agent) ? 'linux-arm64' : 'linux-x64';
  }
  return 'windows-x64';
}

export function OverviewPlatformHeader({
  heading,
  commit,
  stats,
}: {
  heading: string;
  commit: string;
  stats: Record<Platform, PlatformHeadlineStat>;
}) {
  const platform = useSyncExternalStore<Platform>(() => () => {}, detectPlatform, () => 'windows-x64');
  const stat = stats[platform];

  return (
    <>
      <div className="docs-install-stats">
        <Link href="/benchmarks/" className="stat-summary-link">
          <span>{stat.open}</span>
          <span className="stat-muted">open</span>
          <span className="stat-muted" aria-hidden="true">
            ·
          </span>
          <span>{stat.idle}</span>
          <span className="stat-muted">{`idle (${stat.label}, ${commit})`}</span>
        </Link>

        <div className="stat-cta-group">
          <Link href="/install/" className="stat-download-link">
            <ArrowDownToLine size={13} aria-hidden="true" />
            <span>Download v{version}</span>
          </Link>
        </div>
      </div>

      <header className="docs-header">
        <h1>{heading}</h1>
        <p className="tagline">{stat.tagline}</p>
      </header>
    </>
  );
}

export function CopyCommand({
  command,
  label = 'Copy command',
}: {
  command: string;
  label?: string;
}) {
  const [copyState, setCopyState] = useState<'idle' | 'copied' | 'failed'>('idle');
  const timerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  const scheduleReset = (ms: number) => {
    if (timerRef.current) clearTimeout(timerRef.current);
    timerRef.current = setTimeout(() => setCopyState('idle'), ms);
  };

  const handleCopy = async () => {
    if (typeof navigator === 'undefined' || !navigator.clipboard?.writeText) {
      setCopyState('failed');
      scheduleReset(2600);
      return;
    }

    try {
      await navigator.clipboard.writeText(command);
      setCopyState('copied');
      scheduleReset(1600);
    } catch {
      setCopyState('failed');
      scheduleReset(2600);
    }
  };

  const buttonLabel =
    copyState === 'copied'
      ? 'Copied'
      : copyState === 'failed'
        ? 'Copy failed, select the command manually'
        : label;

  const liveAnnouncement =
    copyState === 'copied'
      ? 'Copied'
      : copyState === 'failed'
        ? 'Copy failed. Select the command manually.'
        : '';

  return (
    <div className="docs-code">
      <pre className="code-block">
        <code>{command}</code>
      </pre>
      <button
        type="button"
        className={`docs-copy docs-code-copy${copyState === 'failed' ? ' is-failed' : ''}`}
        onClick={handleCopy}
        aria-label={buttonLabel}
        title={buttonLabel}
      >
        {copyState === 'copied' ? (
          <Check size={14} aria-hidden="true" />
        ) : copyState === 'failed' ? (
          <X size={14} aria-hidden="true" />
        ) : (
          <Copy size={14} aria-hidden="true" />
        )}
        <span className="docs-sr-only" role="status" aria-live="polite">
          {liveAnnouncement}
        </span>
      </button>
    </div>
  );
}

export function FaqAccordion({ categories }: { categories: FaqCategory[] }) {
  const [openKey, setOpenKey] = useState<string | null>('basics-0');

  return (
    <>
      {categories.map((category) => (
        <section key={category.id} id={category.id} className="faq-category">
          <h2>{category.title}</h2>
          <div>
            {category.items.map((item, idx) => {
              const key = `${category.id}-${idx}`;
              const isOpen = openKey === key;
              return (
                <div key={key} className="faq-item">
                  <button
                    type="button"
                    className="faq-question"
                    aria-expanded={isOpen}
                    onClick={() => setOpenKey(isOpen ? null : key)}
                  >
                    <span>{item.question}</span>
                    <ChevronDown
                      size={15}
                      className={`faq-icon${isOpen ? ' open' : ''}`}
                      aria-hidden="true"
                    />
                  </button>
                  <div className={`faq-answer${isOpen ? ' open' : ''}`}>
                    <div className="faq-answer-inner">
                      {item.answer.map((paragraph, pIdx) => (
                        <p key={pIdx}>
                          <Rich>{paragraph}</Rich>
                        </p>
                      ))}
                    </div>
                  </div>
                </div>
              );
            })}
          </div>
        </section>
      ))}
    </>
  );
}
