import './site.css';
import type { Metadata, Viewport } from 'next';
import { Inter } from 'next/font/google';
import type { ReactNode } from 'react';
import { SiteShell } from '@/components/site/site-shell';
import { appName, siteUrl } from '@/lib/shared';
import { HOME } from '@/lib/site/copy';

// Not 'optional': a font that misses its first 100 ms would then stay out for the whole visit.
const inter = Inter({ subsets: ['latin'], variable: '--font-inter', display: 'swap' });

export const viewport: Viewport = { themeColor: '#131315', colorScheme: 'dark' };

export const metadata: Metadata = {
  metadataBase: new URL(siteUrl),
  title: { default: `${appName}: ${HOME.title}`, template: `%s | ${appName}` },
  description: HOME.description,
  openGraph: { type: 'website', siteName: appName },
  twitter: { card: 'summary_large_image' },
};

export default function Layout({ children }: { children: ReactNode }) {
  return (
    <html lang="en" className={inter.variable}>
      <body>
        <SiteShell>{children}</SiteShell>
      </body>
    </html>
  );
}
