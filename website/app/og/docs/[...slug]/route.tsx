import { notFound } from 'next/navigation';
import { generateOGImage } from 'fumadocs-ui/og';
import { BrandMark } from '@/components/site/primitives';
import { appName, getPageImageUrl } from '@/lib/shared';
import { source } from '@/lib/source';

export const revalidate = false;

export async function GET(_req: Request, { params }: { params: Promise<{ slug: string[] }> }) {
  const { slug } = await params;
  const page = source.getPage(slug.slice(0, -1));
  if (!page) notFound();

  return generateOGImage({
    title: page.data.title,
    description: page.data.description,
    site: appName,
    icon: <BrandMark size={56} color="#5dcbd1" />,
    primaryColor: 'rgba(2, 120, 125, 0.45)',
    primaryTextColor: '#5dcbd1',
  });
}

export function generateStaticParams() {
  return source.getPages().map((page) => ({ slug: getPageImageUrl(page).segments }));
}
