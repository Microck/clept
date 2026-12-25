import { MEMORY, TIMES } from '@/lib/site/measurements';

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
