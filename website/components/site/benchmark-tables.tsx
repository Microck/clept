import { formatMetric, lowest, METRIC_NAMES, PLATFORM_NAMES, SIZE_METRICS, SPEED_METRICS } from '@/lib/site/benchmark-format';
import { SmartLink } from './primitives';
import { COMMIT, COMPARED, NOT_COMPARED, OUTCOMES, SOURCES } from '@/lib/site/benchmarks';

const METRICS = [...SPEED_METRICS, ...SIZE_METRICS];

/** For each setup, how often Clept is lower than every rival, and every metric in which it is not. */
export function OutcomeTable() {
  return (
    <div className="table-scroll" tabIndex={0} role="region" aria-label="Clept against the best rival">
      <table className="docs-reference-table outcome-table">
        <thead>
          <tr>
            <th scope="col">Clept run</th>
            <th scope="col">Clept lowest</th>
            <th scope="col">Where a rival is lower</th>
          </tr>
        </thead>
        <tbody>
          {OUTCOMES.map(({ id, platform, clips, run, total, lost }) => (
            <tr key={id}>
              <td>
                <SmartLink href={run}>
                  {PLATFORM_NAMES[platform]}, {clips.toLocaleString('en-US')} clips
                </SmartLink>
              </td>
              <td className="nowrap">
                {total - lost.length} of {total}
              </td>
              <td>
                {lost.length === 0
                  ? 'None'
                  : lost.map(({ metric, clept, best, rival }) => (
                      <div key={metric}>
                        {METRIC_NAMES[metric]}: {rival} {formatMetric(metric, best)}, Clept {formatMetric(metric, clept)}
                      </div>
                    ))}
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

/** Clept's own numbers from the machine that had no stored rivals. */
export function NotComparedTable() {
  return NOT_COMPARED.map(({ id, platform, clips, machine, run, rows: [clept] }) => (
    <div key={id}>
      <p className="docs-note">
        <SmartLink href={run}>
          {PLATFORM_NAMES[platform]}, {clips.toLocaleString('en-US')} clips
        </SmartLink>
        . {machine}.
      </p>
      <dl className="metric-list">
        {METRICS.map((metric) => (
          <div key={metric}>
            <dt>{METRIC_NAMES[metric]}</dt>
            <dd>{formatMetric(metric, clept.metrics[metric])}</dd>
          </div>
        ))}
      </dl>
    </div>
  ));
}

/** All metrics of one setup without controls, for the docs. */
export function BenchmarkTable({ id }: { id: string }) {
  const setup = COMPARED.find((one) => one.id === id);
  if (!setup) throw new Error(`no benchmark setup ${id}`);
  return (
    <>
      <p>{setup.machine}.</p>
      <div className="relative overflow-auto prose-no-margin my-6" tabIndex={0} role="region" aria-label={`${PLATFORM_NAMES[setup.platform]}, ${setup.clips.toLocaleString('en-US')} clips`}>
        <table>
          <thead>
            <tr>
              <th scope="col">Tool</th>
              {METRICS.map((metric) => (
                <th key={metric} scope="col" className="whitespace-nowrap">{METRIC_NAMES[metric]}</th>
              ))}
            </tr>
          </thead>
          <tbody>
            {setup.rows.map(({ tool, version, metrics }) => (
              <tr key={tool}>
                <td className="whitespace-nowrap">
                  {tool} {version}
                </td>
                {METRICS.map((metric) => {
                  const text = formatMetric(metric, metrics[metric]);
                  return (
                    <td key={metric} className="whitespace-nowrap tabular-nums">
                      {metrics[metric] === lowest(setup.rows, metric) ? <strong>{text}</strong> : text}
                    </td>
                  );
                })}
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </>
  );
}

/** Commit link for docs/benchmarks.mdx so it stays synced with benchmark-results.json. */
export function BenchmarkCommit() {
  return <SmartLink href={SOURCES.clept}>{COMMIT}</SmartLink>;
}

/** Baseline and harness links for docs/benchmarks.mdx. */
export function BenchmarkSources() {
  return (
    <p>
      Settings, downloads, and checksums live in{' '}
      <SmartLink href={SOURCES.windows_tools}>windows/tools.json</SmartLink> and{' '}
      <SmartLink href={SOURCES.desktop_tools}>desktop/tools.json</SmartLink>.{' '}
      <SmartLink href={SOURCES.method}>bench/README.md</SmartLink> documents the full harness.
    </p>
  );
}
