import type { Metric, Platform } from './benchmarks';

/** Apart from lib/site/benchmarks.ts, so the browser does not load the results to format a number. */

export const PLATFORM_NAMES: Record<Platform, string> = {
  'windows-x64': 'Windows x64',
  'macos-arm64': 'macOS ARM64',
  'linux-x64': 'Linux x64',
  'linux-arm64': 'Linux ARM64',
};

export const METRIC_NAMES: Record<Metric, string> = {
  open_ms: 'Later presses',
  open_first_ms: 'First press',
  search_ms: 'Search',
  idle_mib: 'Idle memory',
  used_mib: 'After use',
  download_bytes: 'Download',
  installed_bytes: 'Installed',
};

export const SPEED_METRICS: Metric[] = ['open_ms', 'open_first_ms', 'search_ms'];
export const SIZE_METRICS: Metric[] = ['idle_mib', 'used_mib', 'download_bytes', 'installed_bytes'];

export function formatMetric(metric: Metric, value: number): string {
  if (metric.endsWith('_bytes')) return `${(value / 1e6).toFixed(2)} MB`;
  return `${value.toFixed(1)} ${metric.endsWith('_ms') ? 'ms' : 'MiB'}`;
}

/** The lowest value of a column. Lower is better in every metric. */
export function lowest(rows: { metrics: Record<Metric, number> }[], metric: Metric): number {
  return Math.min(...rows.map(({ metrics }) => metrics[metric]));
}
