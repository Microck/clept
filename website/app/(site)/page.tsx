import { ListDemo } from '@/components/site/list-demo';
import { PageHeader, Points, RelatedLinks, Rich } from '@/components/site/primitives';
import { TimesTable } from '@/components/site/tables';
import { HOME } from '@/lib/site/copy';

export default function OverviewPage() {
  return (
    <article className="article article-home">
      <PageHeader {...HOME} />
      <p className="home-status">
        <Rich>{HOME.status}</Rich>
      </p>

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

      <section id="features">
        <h2>What it does</h2>
        <Points points={HOME.features} />
      </section>

      <section id="speed">
        <h2>Speed</h2>
        <p>
          <Rich>{HOME.speed}</Rich>
        </p>
        <TimesTable short />
      </section>

      <section id="light">
        <h2>Why it stays light</h2>
        <Points points={HOME.light} />
        <p>
          <Rich>{HOME.scope}</Rich>
        </p>
      </section>

      <RelatedLinks
        links={[
          { href: '/install/', label: 'Install Clept' },
          { href: '/benchmarks/', label: 'Compare Clept with other clipboard tools' },
          { href: '/privacy/', label: 'What happens to what you copy' },
          { href: '/docs/', label: 'Read the docs' },
        ]}
      />
    </article>
  );
}
