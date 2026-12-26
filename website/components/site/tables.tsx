import { GITHUB_RIVALS, MEMORY, TIMES } from '@/lib/site/measurements';

/** The short one has only the usual time and the usual number of items. */
export function TimesTable({ short = false }: { short?: boolean }) {
  return (
    <div className="table-scroll">
      <table className="docs-reference-table">
        <thead>
          <tr>
            <th>Computer</th>
            <th className="num">Items</th>
            <th className="num">Typical</th>
            <th className="num">95 of 100 within</th>
            {short ? null : <th className="num">Slowest</th>}
          </tr>
        </thead>
        <tbody>
          {TIMES.map(({ pc, items, typical, most, slowest }) => (
            <tr key={pc + items}>
              <td>{pc}</td>
              <td className="num">{items}</td>
              <td className="num">{typical} ms</td>
              <td className="num">{most} ms</td>
              {short ? null : <td className="num">{slowest} ms</td>}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

export function MemoryTable() {
  return (
    <div className="table-scroll">
      <table className="docs-reference-table">
        <thead>
          <tr>
            <th>Computer</th>
            <th className="num">After start</th>
            <th className="num">500 items</th>
            <th className="num">9,128 items</th>
            <th className="num">After 10 idle minutes</th>
          </tr>
        </thead>
        <tbody>
          {MEMORY.map(({ pc, start, few, many, idle }) => (
            <tr key={pc}>
              <td>{pc}</td>
              <td className="num">{start} MB</td>
              <td className="num">{few} MB</td>
              <td className="num">{many} MB</td>
              <td className="num">{idle} MB</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

export function GithubRivalsTable() {
  return (
    <div className="table-scroll">
      <table className="docs-reference-table">
        <thead>
          <tr>
            <th>Tool</th>
            <th>Version</th>
            <th className="num">First press, ms</th>
            <th className="num">Later presses, ms</th>
            <th className="num">Search, ms</th>
            <th className="num">Idle, MiB</th>
            <th className="num">After use, MiB</th>
            <th className="num">Download, MB</th>
            <th className="num">Installed, MB</th>
          </tr>
        </thead>
        <tbody>
          {GITHUB_RIVALS.map((row) => (
            <tr key={row.tool}>
              <td>{row.tool === 'Clept' ? <strong>{row.tool}</strong> : row.tool}</td>
              <td>{row.version}</td>
              <td className="num">{row.firstMs}</td>
              <td className="num">{row.laterMs}</td>
              <td className="num">{row.searchMs}</td>
              <td className="num">{row.idleMiB}</td>
              <td className="num">{row.usedMiB}</td>
              <td className="num">{row.downloadMB}</td>
              <td className="num">{row.installedMB}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
