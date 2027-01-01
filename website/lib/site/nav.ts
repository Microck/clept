export interface TocItem {
  id: string;
  label: string;
}

export interface NavItem {
  href: string;
  label: string;
  toc?: TocItem[];
}

export const PRIMARY_NAV: NavItem[] = [
  {
    href: '/',
    label: 'Overview',
    toc: [
      { id: 'how-it-works', label: 'How it works' },
      { id: 'benchmarks', label: 'Benchmarks' },
      { id: 'features', label: 'What it does' },
      { id: 'light', label: 'Why it stays light' },
    ],
  },
  {
    href: '/install/',
    label: 'Install',
    toc: [
      { id: 'downloads', label: 'Downloads' },
      { id: 'windows', label: 'Windows' },
      { id: 'macos', label: 'macOS' },
      { id: 'linux', label: 'Linux' },
      { id: 'source', label: 'Build from source' },
      { id: 'remove', label: 'Remove it' },
    ],
  },
  {
    href: '/benchmarks/',
    label: 'Benchmarks',
    toc: [
      { id: 'race', label: 'Speed race' },
      { id: 'outcome', label: 'Against the best rival' },
      { id: 'tables', label: 'Full measurements' },
      { id: 'not-compared', label: 'Not compared' },
      { id: 'limits', label: 'Limits' },
      { id: 'methodology', label: 'Methodology' },
      { id: 'data', label: 'Data and sources' },
    ],
  },
  {
    href: '/speed/',
    label: 'Speed',
    toc: [
      { id: 'time', label: 'Time to open' },
      { id: 'memory', label: 'Memory' },
      { id: 'method', label: 'How it was measured' },
    ],
  },
  {
    href: '/privacy/',
    label: 'Privacy',
    toc: [
      { id: 'local', label: 'On your computer' },
      { id: 'encryption', label: 'Encryption' },
      { id: 'private-copies', label: 'Private copies' },
      { id: 'permissions', label: 'System permissions' },
      { id: 'control', label: 'What you control' },
    ],
  },
];

export const RESOURCE_NAV: NavItem[] = [
  { href: '/docs/', label: 'Documentation' },
  {
    href: '/faq/',
    label: 'FAQ',
    toc: [
      { id: 'basics', label: 'Basics' },
      { id: 'privacy', label: 'Privacy' },
      { id: 'problems', label: 'Common problems' },
    ],
  },
];
