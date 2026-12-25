import type { BaseLayoutProps } from 'fumadocs-ui/layouts/shared';
import { BrandMark } from '@/components/site/primitives';
import { repoUrl } from './shared';

export function baseOptions(): BaseLayoutProps {
  return {
    nav: {
      url: '/',
      title: (
        <span className="inline-flex items-center gap-2 font-semibold">
          <span className="text-fd-primary">
            <BrandMark size={20} />
          </span>
          clept
        </span>
      ),
    },
    githubUrl: repoUrl,
  };
}
