'use client';

import { ArrowDown, ArrowUp, Play, RotateCcw } from 'lucide-react';
import { useEffect, useRef, useState, useSyncExternalStore } from 'react';
import { formatMetric, lowest, METRIC_NAMES, PLATFORM_NAMES, SIZE_METRICS, SPEED_METRICS } from '@/lib/site/benchmark-format';
import type { BenchmarkRow, BenchmarkSetup, Metric, Platform } from '@/lib/site/benchmarks';

const PLATFORMS = Object.keys(PLATFORM_NAMES) as Platform[];
const LOGOS: Record<string, string> = {
  ClipboardX: '/logos/clipboardx.svg',
  CopyQ: '/logos/copyq.svg',
  Ditto: '/logos/ditto.png',
  EcoPaste: '/logos/ecopaste.png',
  Ropy: '/logos/ropy.svg',
};
const isClept = (row: BenchmarkRow) => row.tool === 'Clept';
const clipsLabel = (clips: number) => `${clips.toLocaleString('en-US')} clips`;

function visitorPlatform(): Platform {
  const agent = navigator.userAgent;
  if (agent.includes('Macintosh')) return 'macos-arm64';
  if (agent.includes('Linux') && !agent.includes('Android')) return /aarch64|arm/i.test(agent) ? 'linux-arm64' : 'linux-x64';
  return 'windows-x64';
}

/** Starts at the visitor's own system. The built page has Windows, as nobody has opened it yet. */
function useSetup(setups: BenchmarkSetup[]) {
  const detected = useSyncExternalStore<Platform>(() => () => {}, visitorPlatform, () => 'windows-x64');
  const [picked, setPlatform] = useState<Platform | null>(null);
  const [clips, setClips] = useState(500);
  const platform = picked ?? detected;
  const setup = setups.find((one) => one.platform === platform && one.clips === clips)!;
  return { setup, platform, setPlatform, clips, setClips };
}

function Choice<T extends string | number>({
  label,
  options,
  value,
  onChange,
}: {
  label: string;
  options: { value: T; label: string }[];
  value: T;
  onChange: (value: T) => void;
}) {
  return (
    <div className="docs-tabs" role="group" aria-label={label}>
      {options.map((option) => (
        <button key={option.value} type="button" aria-pressed={option.value === value} onClick={() => onChange(option.value)}>
          {option.label}
        </button>
      ))}
    </div>
  );
}

function SetupChoice({ setups, selected, onChange }: { setups: BenchmarkSetup[]; selected: ReturnType<typeof useSetup>; onChange?: () => void }) {
  const lengths = [...new Set(setups.map(({ clips }) => clips))];
  return (
    <>
      <Choice
        label="System"
        options={PLATFORMS.map((value) => ({ value, label: PLATFORM_NAMES[value] }))}
        value={selected.platform}
        onChange={(platform) => {
          onChange?.();
          selected.setPlatform(platform);
        }}
      />
      <Choice
        label="Length of the history"
        options={lengths.map((value) => ({ value, label: clipsLabel(value) }))}
        value={selected.clips}
        onChange={(clips) => {
          onChange?.();
          selected.setClips(clips);
        }}
      />
    </>
  );
}

function ToolCell({ row, version = false }: { row: BenchmarkRow; version?: boolean }) {
  return (
    <span className="tool-cell">
      <img src={isClept(row) ? '/icon.svg' : LOGOS[row.tool]} alt="" width={16} height={16} />
      <span>{row.tool}</span>
      {version ? <span className="tool-version">{row.version}</span> : null}
    </span>
  );
}

/** The bars grow at the measured pace, slowed down by the chosen factor. */
export function SpeedRace({ setups }: { setups: BenchmarkSetup[] }) {
  const selected = useSetup(setups);
  const [metric, setMetric] = useState<Metric>('open_ms');
  const [slowdown, setSlowdown] = useState(4);
  // Null outside a race: every bar then has its full length.
  const [elapsed, setElapsed] = useState<number | null>(null);
  const frame = useRef(0);

  useEffect(() => () => cancelAnimationFrame(frame.current), []);

  const rows = [...selected.setup.rows].sort((a, b) => a.metrics[metric] - b.metrics[metric]);
  const slowest = Math.max(...rows.map(({ metrics }) => metrics[metric]));

  const stop = () => {
    cancelAnimationFrame(frame.current);
    setElapsed(null);
  };
  const start = () => {
    cancelAnimationFrame(frame.current);
    const began = performance.now();
    const tick = (now: number) => {
      const passed = Math.max(0, now - began) / slowdown;
      setElapsed(passed < slowest ? passed : null);
      if (passed < slowest) frame.current = requestAnimationFrame(tick);
    };
    setElapsed(0);
    frame.current = requestAnimationFrame(tick);
  };

  return (
    <>
      <div className="race-controls">
        <SetupChoice setups={setups} selected={selected} onChange={stop} />
        <Choice
          label="Measurement"
          options={SPEED_METRICS.map((value) => ({ value, label: METRIC_NAMES[value] }))}
          value={metric}
          onChange={(value) => {
            stop();
            setMetric(value);
          }}
        />
        <div className="race-actions">
          <div className="race-speed-group" role="group" aria-label="Race speed">
            {[1, 4, 8].map((factor) => (
              <button
                key={factor}
                type="button"
                className="race-speed-btn"
                aria-pressed={slowdown === factor}
                onClick={() => {
                  stop();
                  setSlowdown(factor);
                }}
              >
                {factor === 1 ? '1x' : `1/${factor}x`}
              </button>
            ))}
          </div>
          <button type="button" className="race-btn" onClick={start}>
            {elapsed === null ? <Play size={12} aria-hidden="true" /> : <RotateCcw size={12} aria-hidden="true" />}
            {elapsed === null ? 'Race them' : 'Restart'}
          </button>
        </div>
      </div>

      <ul className="race-list" aria-label={`${METRIC_NAMES[metric]}, ${PLATFORM_NAMES[selected.platform]}, ${clipsLabel(selected.clips)}`}>
        {rows.map((row) => {
          const own = row.metrics[metric];
          const shown = elapsed === null ? own : Math.min(elapsed, own);
          return (
            <li key={row.tool} className={`race-row${isClept(row) ? ' is-clept' : ''}`}>
              <ToolCell row={row} />
              <div className="race-track" aria-hidden="true">
                <div className="race-fill" style={{ transform: `scaleX(${Math.max(0.01, shown / slowest)})` }} />
              </div>
              <span className="race-ms">{formatMetric(metric, shown)}</span>
              <span className="race-idle">{formatMetric('idle_mib', row.metrics.idle_mib)} idle</span>
            </li>
          );
        })}
      </ul>
      <p className="docs-note">{selected.setup.machine}.</p>
    </>
  );
}

function ResultTable({ title, metrics, rows }: { title: string; metrics: Metric[]; rows: BenchmarkRow[] }) {
  const [column, setColumn] = useState<Metric | 'tool'>(metrics[0]);
  const [down, setDown] = useState(false);
  const sorted = [...rows].sort((a, b) => {
    const order = column === 'tool' ? a.tool.localeCompare(b.tool) : a.metrics[column] - b.metrics[column];
    return down ? -order : order;
  });
  const header = (key: Metric | 'tool', label: string) => (
    <th
      key={key}
      scope="col"
      className={key === 'tool' ? undefined : 'num'}
      aria-sort={column === key ? (down ? 'descending' : 'ascending') : undefined}
    >
      <button
        type="button"
        className="sort-btn"
        onClick={() => {
          setDown(column === key && !down);
          setColumn(key);
        }}
      >
        {label}
        {column === key ? down ? <ArrowDown size={11} aria-hidden="true" /> : <ArrowUp size={11} aria-hidden="true" /> : null}
      </button>
    </th>
  );

  return (
    <>
      <h3>{title}</h3>
      <div className="table-scroll" tabIndex={0} role="region" aria-label={title}>
        <table className="docs-reference-table">
          <thead>
            <tr>
              {header('tool', 'Tool')}
              {metrics.map((metric) => header(metric, METRIC_NAMES[metric]))}
            </tr>
          </thead>
          <tbody>
            {sorted.map((row) => (
              <tr key={row.tool} className={isClept(row) ? 'row-clept' : undefined}>
                <td>
                  <ToolCell row={row} version />
                </td>
                {metrics.map((metric) => (
                  <td key={metric} className={`num${row.metrics[metric] === lowest(rows, metric) ? ' cell-best' : ''}`}>
                    {formatMetric(metric, row.metrics[metric])}
                  </td>
                ))}
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </>
  );
}

export function MeasurementTables({ setups }: { setups: BenchmarkSetup[] }) {
  const selected = useSetup(setups);
  return (
    <>
      <div className="race-controls">
        <SetupChoice setups={setups} selected={selected} />
      </div>
      <ResultTable title="Opening and search" metrics={SPEED_METRICS} rows={selected.setup.rows} />
      <ResultTable title="Memory and size" metrics={SIZE_METRICS} rows={selected.setup.rows} />
      <p className="docs-note">{selected.setup.machine}.</p>
    </>
  );
}
