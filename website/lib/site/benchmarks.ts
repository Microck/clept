import results from '@/public/benchmarks/benchmark-results.json';

/**
 * What the benchmark pages show. The downloadable file also has every trial, so only server components
 * import this module, and the browser gets the few numbers it draws.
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

/** The setups with stored rivals from the same kind of machine. */
export const COMPARED = results.setups.filter(({ compared }) => compared).map(setupOf);
/** Clept alone, on a machine without stored rivals. It never counts as a win. */
export const NOT_COMPARED = results.setups.filter(({ compared }) => !compared).map(setupOf);

/** Each setup with the metrics in which a rival is better. */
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
