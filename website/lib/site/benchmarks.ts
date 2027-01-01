import results from '@/public/benchmarks/benchmark-results.json';
import { PLATFORM_NAMES } from './benchmark-format';

/**
 * Server-side view of benchmark-results.json. Individual trials stay in the JSON download so
 * client bundles only receive summary metrics.
 */

export type Metric = 'open_ms' | 'open_first_ms' | 'search_ms' | 'idle_mib' | 'used_mib' | 'download_bytes' | 'installed_bytes';
export type Platform = 'windows-x64' | 'macos-arm64' | 'linux-x64' | 'linux-arm64';

export interface BenchmarkRow {
  tool: string;
  version: string;
  metrics: Record<Metric, number>;
}

export interface BenchmarkSetup {
  id: string;
  platform: Platform;
  clips: number;
  machine: string;
  /** The job that measured Clept. */
  run: string;
  rows: BenchmarkRow[];
}

export interface PlatformHeadlineStat {
  platform: Platform;
  label: string;
  open: string;
  idle: string;
  tagline: string;
}

export const RESULTS_URL = '/benchmarks/benchmark-results.json';
export const SOURCES = results.sources;
export const SUMMARY = results.summary;
export const COMMIT = results.clept.commit.slice(0, 7);

const setupOf = ({ id, platform, clips, machine, clept_run, results: rows }: (typeof results.setups)[number]): BenchmarkSetup => ({
  id,
  platform: platform as Platform,
  clips,
  machine: `${machine.system}, ${machine.processor.replace(/\(R\)|\(TM\)| \d+-Core Processor/g, '')}, ${machine.logical_processors} logical processors, ${machine.memory_gib} GiB of memory`,
  run: clept_run,
  rows: rows.map(({ tool, version, metrics }) => ({ tool, version: version ?? COMMIT, metrics })),
});

/** Setups with stored rivals from the same kind of machine. */
export const COMPARED = results.setups.filter(({ compared }) => compared).map(setupOf);
/** Clept alone on a machine without stored rivals. Never counts as a win. */
export const NOT_COMPARED = results.setups.filter(({ compared }) => !compared).map(setupOf);

/** Each setup with the metrics where a rival is lower. */
export const OUTCOMES = results.setups
  .filter(({ compared }) => compared)
  .map(({ id, platform, clips, clept_run, comparison }) => ({
    id,
    platform: platform as Platform,
    clips,
    run: clept_run,
    total: comparison.length,
    lost: comparison
      .filter(({ clept_is_lower }) => !clept_is_lower)
      .map(({ metric, clept, best_rival, rival }) => ({ metric: metric as Metric, clept, best: best_rival, rival })),
  }));

/** Headline 500-clip numbers per platform for the Overview stat bar. */
export const HEADLINE_STATS: Record<Platform, PlatformHeadlineStat> = Object.fromEntries(
  (['windows-x64', 'macos-arm64', 'linux-x64', 'linux-arm64'] as const).map((platform) => {
    const setup = COMPARED.find((one) => one.platform === platform && one.clips === 500) ?? COMPARED[0];
    const clept = setup.rows.find((row) => row.tool === 'Clept') ?? setup.rows[0];
    const open = `${clept.metrics.open_ms.toFixed(1)} ms`;
    const idle = `${clept.metrics.idle_mib.toFixed(1)} MiB`;
    const label = PLATFORM_NAMES[platform];
    return [
      platform,
      {
        platform,
        label,
        open,
        idle,
        tagline: `Opens in ${open} and idles at ${idle} on ${label}, with encrypted local storage and no accounts or network access.`,
      },
    ];
  }),
) as Record<Platform, PlatformHeadlineStat>;

export function outcomeSummaryText(): string {
  const losses = OUTCOMES.flatMap(({ lost }) => lost);
  if (losses.length === 0) {
    return `Clept has the lowest value in all ${SUMMARY.comparisons} comparisons across ${SUMMARY.setups_compared} setups.`;
  }
  const rivals = [...new Set(losses.map(({ rival }) => rival))];
  const names = rivals.length === 1 ? rivals[0] : `${rivals.slice(0, -1).join(', ')} and ${rivals[rivals.length - 1]}`;
  return `Clept has the lowest value in ${SUMMARY.clept_is_lower} of ${SUMMARY.comparisons} comparisons across ${SUMMARY.setups_compared} setups. ${names} ${rivals.length === 1 ? 'is' : 'are'} lower in the other ${losses.length}.`;
}
