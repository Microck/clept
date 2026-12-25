import { fileURLToPath } from 'node:url';
import { createMDX } from 'fumadocs-mdx/next';

const withMDX = createMDX();

/** @type {import('next').NextConfig} */
const config = {
  reactStrictMode: true,
  // Plain files, for any static host.
  output: 'export',
  trailingSlash: true,
  // The whole repository, as the docs include docs/building.md.
  turbopack: { root: fileURLToPath(new URL('..', import.meta.url)) },
  images: { unoptimized: true },
  // Two root layouts, so the 404 page needs a file of its own: app/global-not-found.tsx.
  experimental: { globalNotFound: true },
};

export default withMDX(config);
