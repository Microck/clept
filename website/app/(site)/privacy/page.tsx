import type { Metadata } from 'next';
import { PageHeader, Paragraphs, Points, RelatedLinks } from '@/components/site/primitives';
import { PRIVACY } from '@/lib/site/copy';

export const metadata: Metadata = { title: PRIVACY.title, description: PRIVACY.description };

export default function PrivacyPage() {
  return (
    <article className="article">
      <PageHeader {...PRIVACY} />

      <section id="local">
        <h2>On your computer</h2>
        <Paragraphs texts={PRIVACY.local} />
      </section>

      <section id="encryption">
        <h2>Encryption</h2>
        <Paragraphs texts={PRIVACY.encryption} />
      </section>

      <section id="private-copies">
        <h2>Private copies</h2>
        <Paragraphs texts={PRIVACY.privateCopies} />
      </section>

      <section id="permissions">
        <h2>System permissions</h2>
        <Points points={PRIVACY.permissions} />
      </section>

      <section id="control">
        <h2>What you control</h2>
        <Points points={PRIVACY.control} />
      </section>

      <RelatedLinks
        links={[
          { href: '/docs/private-copies/', label: 'Keep copies out of the history' },
          { href: '/docs/your-data/', label: 'Where the files are and how to remove them' },
        ]}
      />
    </article>
  );
}
