'use client';

import { RootProvider } from 'fumadocs-ui/provider/next';
import type { ReactNode } from 'react';
import SearchDialog from '@/components/search';

/** Dark first, like the landing pages, which have no light version. */
export function Provider({ children }: { children: ReactNode }) {
  return (
    <RootProvider theme={{ defaultTheme: 'dark', enableSystem: false }} search={{ SearchDialog }}>
      {children}
    </RootProvider>
  );
}
