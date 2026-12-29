export interface NavItem {
  href: string;
  label: string;
  /** The sections of the page, which the rail shows while the page is open. */
  toc?: { id: string; label: string }[];
}

export const NAV: NavItem[] = [
  {
    href: '/',
    label: 'Overview',
    toc: [
      { id: 'how-it-works', label: 'How it works' },
      { id: 'features', label: 'What it does' },
      { id: 'speed', label: 'Speed' },
      { id: 'light', label: 'Why it stays light' },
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
  {
    href: '/install/',
    label: 'Install',
    toc: [
      { id: 'downloads', label: 'Downloads' },
      { id: 'windows', label: 'Windows' },
      { id: 'macos', label: 'macOS' },
      { id: 'linux', label: 'Linux' },
      { id: 'remove', label: 'Remove it' },
      { id: 'source', label: 'Build from source' },
    ],
  },
  { href: '/faq/', label: 'FAQ' },
  { href: '/docs/', label: 'Docs' },
];
