/** Measured on 2026-12-24, 120 presses for each row of TIMES. docs/build-record.md has the details. */

export const PCS = {
  desktop: 'Ryzen 5 5600X, Windows 10',
  laptop: 'Core i7-1355U laptop, Windows 11',
};

/** Milliseconds from the key press until the list is drawn. */
export const TIMES = [
  { pc: PCS.laptop, items: '500', typical: 33, most: 47, slowest: 50 },
  { pc: PCS.laptop, items: '9,128', typical: 47, most: 50, slowest: 65 },
  { pc: PCS.desktop, items: '500', typical: 33, most: 37, slowest: 491 },
  { pc: PCS.desktop, items: '9,128', typical: 46, most: 52, slowest: 271 },
];

/** Megabytes of both processes together. */
export const MEMORY = [
  { pc: PCS.laptop, start: '9 to 10', few: '14.2', many: '15.2', idle: '1.3' },
  { pc: PCS.desktop, start: '8 to 9', few: '14.7', many: '16.7', idle: '7.8' },
];

export interface GithubRivalRow {
  tool: string;
  version: string;
  firstMs: string;
  laterMs: string;
  searchMs: string;
  idleMiB: string;
  usedMiB: string;
  downloadMB: string;
  installedMB: string;
}

/**
 * 500-clip automated comparison on GitHub Actions `windows-2025` (AMD EPYC 9V45 96-Core Processor,
 * 4 logical cores, 16 GiB RAM, Windows Server 2025 Datacenter 10.0.26100.34034, software-rendered
 * via Microsoft Basic Render Driver with no GPU).
 *
 * Rivals are medians across two machines of this processor from bench/windows/baseline.json.gz
 * (run 51890926259, 2026-12-26). Clept is from a matching machine (run 51890925986, commit 7add79a).
 * Download sizes are decimal MB (bytes / 1e6) of the package measured by bench/windows/measure.ps1;
 * memory is private working set in MiB across all processes of each tool.
 */
export const GITHUB_RIVALS: GithubRivalRow[] = [
  {
    tool: 'Clept',
    version: '7add79a (zip)',
    firstMs: '54.4',
    laterMs: '44.1',
    searchMs: '20.7',
    idleMiB: '3.0',
    usedMiB: '12.6',
    downloadMB: '10.12',
    installedMB: '20.24',
  },
  {
    tool: 'Ropy',
    version: '0.8.1 (zip)',
    firstMs: '37.9',
    laterMs: '19.4',
    searchMs: '30.7',
    idleMiB: '1.9',
    usedMiB: '11.6',
    downloadMB: '8.78',
    installedMB: '20.29',
  },
  {
    tool: 'Ditto',
    version: '3.25.113.0',
    firstMs: '531.9',
    laterMs: '39.5',
    searchMs: '282.9',
    idleMiB: '1.8',
    usedMiB: '3.6',
    downloadMB: '5.77',
    installedMB: '17.15',
  },
  {
    tool: 'EcoPaste',
    version: '2.3.0',
    firstMs: '209.4',
    laterMs: '26.0',
    searchMs: '142.0',
    idleMiB: '10.3',
    usedMiB: '46.9',
    downloadMB: '14.78',
    installedMB: '27.65',
  },
  {
    tool: 'CopyQ',
    version: '17.0.0',
    firstMs: '383.3',
    laterMs: '71.9',
    searchMs: '220.4',
    idleMiB: '4.8',
    usedMiB: '31.1',
    downloadMB: '19.21',
    installedMB: '71.70',
  },
  {
    tool: 'ClipboardX',
    version: '0.8.24',
    firstMs: '210.6',
    laterMs: '192.6',
    searchMs: '90.8',
    idleMiB: '2.6',
    usedMiB: '17.7',
    downloadMB: '11.22',
    installedMB: '44.67',
  },
];
