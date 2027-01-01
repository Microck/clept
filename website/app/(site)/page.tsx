import Link from 'next/link';
import { SpeedRace } from '@/components/site/benchmark-explorer';
import { OverviewPlatformHeader } from '@/components/site/client-primitives';
import { ListDemo } from '@/components/site/list-demo';
import { Points, RelatedLinks, Rich } from '@/components/site/primitives';
import { COMMIT, COMPARED, HEADLINE_STATS } from '@/lib/site/benchmarks';
import { HOME } from '@/lib/site/copy';

export default function OverviewPage() {
  return (
    <article className="article article-home">
      <OverviewPlatformHeader heading={HOME.heading} commit={COMMIT} stats={HEADLINE_STATS} />

      <div>
        <ListDemo />
        <p className="demo-caption">
          <Rich>{HOME.demoNote}</Rich>
        </p>
      </div>

      <section id="how-it-works">
        <h2>How it works</h2>
        <Points points={HOME.steps} ordered />
      </section>

      <section id="benchmarks">
        <h2>Benchmarks</h2>
        <SpeedRace setups={COMPARED} compact />
        <p className="docs-note">
          <Rich>{HOME.benchmarksNote}</Rich>{' '}
          <Link href="/benchmarks/">See all benchmark tables and methodology</Link>.
        </p>
      </section>

      <section id="features">
        <h2>What it does</h2>
        <Points points={HOME.features} />
      </section>

      <section id="light">
        <h2>Why it stays light</h2>
        <Points points={HOME.light} />
      </section>

      <RelatedLinks
        links={[
          { href: '/install/', label: 'Download and install for Windows, macOS, or Linux' },
          { href: '/benchmarks/', label: 'Inspect all benchmark tables and methodology' },
          { href: '/privacy/', label: 'How local storage and encryption work' },
          { href: '/docs/', label: 'Read the full documentation' },
        ]}
      />
    </article>
  );
}
