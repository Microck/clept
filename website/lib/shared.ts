import { createGetUrl } from 'fumadocs-core/source';

export const appName = 'Clept';
export const siteHost = 'clept.micr.dev';
export const siteUrl = `https://${siteHost}`;
export const repoUrl = 'https://github.com/Microck/clept';
export const version = '0.1.0';
export const latestReleaseUrl = `${repoUrl}/releases/latest`;
export const releaseTagUrl = `${repoUrl}/releases/tag/v${version}`;

export function releaseAssetUrl(file: string): string {
  return `${repoUrl}/releases/download/v${version}/${file}`;
}

const getImageUrl = createGetUrl('/og/docs');

export function getPageImageUrl(page: { slugs: string[]; locale?: string }) {
  const segments = [...page.slugs, 'image.png'];
  return { segments, url: getImageUrl(segments, page.locale) };
}
