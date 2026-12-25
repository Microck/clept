import { ChevronDown } from 'lucide-react';
import type { Metadata } from 'next';
import { PageHeader, Paragraphs, RelatedLinks } from '@/components/site/primitives';
import { FAQ } from '@/lib/site/copy';

export const metadata: Metadata = { title: FAQ.title, description: FAQ.description };

export default function FaqPage() {
  return (
    <article className="article">
      <PageHeader {...FAQ} />

      {FAQ.categories.map(({ id, title, items }) => (
        <section key={id} id={id}>
          <h2>{title}</h2>
          <div>
            {items.map(({ question, answer }) => (
              <details key={question} className="faq-item">
                <summary>
                  {question}
                  <ChevronDown size={15} aria-hidden="true" />
                </summary>
                <Paragraphs texts={answer} />
              </details>
            ))}
          </div>
        </section>
      ))}

      <RelatedLinks
        links={[
          { href: '/docs/troubleshooting/', label: 'Fix a problem' },
          { href: '/docs/', label: 'Read the docs' },
        ]}
      />
    </article>
  );
}
