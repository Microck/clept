import type { Metadata } from 'next';
import { FaqAccordion } from '@/components/site/client-primitives';
import { PageHeader, RelatedLinks } from '@/components/site/primitives';
import { FAQ } from '@/lib/site/copy';

export const metadata: Metadata = { title: FAQ.title, description: FAQ.description };

export default function FaqPage() {
  return (
    <article className="article">
      <PageHeader {...FAQ} />

      <FaqAccordion categories={FAQ.categories} />

      <RelatedLinks
        links={[
          { href: '/install/', label: 'Install Clept on Windows, macOS, or Linux' },
          { href: '/benchmarks/', label: 'Inspect benchmark methodology and numbers' },
          { href: '/docs/', label: 'Browse the full documentation' },
        ]}
      />
    </article>
  );
}
