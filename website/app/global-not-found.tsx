import type { Metadata } from 'next';
import SiteLayout from './(site)/layout';
import { PageHeader, RelatedLinks } from '@/components/site/primitives';
import { siteUrl } from '@/lib/shared';

export const metadata: Metadata = {
  metadataBase: new URL(siteUrl),
  title: 'Page not found | Clept',
};

/** There is no layout above the landing pages and the docs, so this page brings its own. */
export default function NotFound() {
  return (
    <SiteLayout>
      <article className="article">
        <PageHeader heading="Page not found" tagline="There is nothing at this address." />
        <RelatedLinks
          links={[
            { href: '/', label: 'Go to the overview' },
            { href: '/docs/', label: 'Read the docs' },
          ]}
        />
      </article>
    </SiteLayout>
  );
}
