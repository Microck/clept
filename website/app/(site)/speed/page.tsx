import type { Metadata } from 'next';
import { PageHeader, Paragraphs, Points, RelatedLinks, Rich } from '@/components/site/primitives';
import { GithubRivalsTable, MemoryTable, TimesTable } from '@/components/site/tables';
import { SPEED } from '@/lib/site/copy';

export const metadata: Metadata = { title: SPEED.title, description: SPEED.description };

export default function SpeedPage() {
  return (
    <article className="article">
      <PageHeader {...SPEED} />

      <section id="time">
        <h2>Time to open</h2>
        <p>
          <Rich>{SPEED.times}</Rich>
        </p>
        <TimesTable />
        <Paragraphs texts={SPEED.timesNotes} className="docs-note" />
      </section>

      <section id="memory">
        <h2>Memory</h2>
        <p>
          <Rich>{SPEED.memory}</Rich>
        </p>
        <MemoryTable />
        <Paragraphs texts={SPEED.memoryNotes} className="docs-note" />
      </section>

      <section id="rivals">
        <h2>Comparison on GitHub runners (software rendering)</h2>
        <p>
          <Rich>{SPEED.rivals}</Rich>
        </p>
        <GithubRivalsTable />
        <Paragraphs texts={SPEED.rivalsNotes} className="docs-note" />
      </section>

      <section id="method">
        <h2>How it was measured</h2>
        <Points points={SPEED.method} />
      </section>

      <RelatedLinks
        links={[
          { href: '/benchmarks/', label: 'Compare Clept with other clipboard tools' },
          { href: '/install/', label: 'Install Clept' },
          { href: '/docs/troubleshooting/', label: 'What to do when something is slow or fails' },
        ]}
      />
    </article>
  );
}
