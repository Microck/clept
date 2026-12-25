import type { Metadata } from 'next';
import { PageHeader, Paragraphs, Points, RelatedLinks, Rich } from '@/components/site/primitives';
import { latestReleaseUrl, releaseAssetUrl, releaseTagUrl, version } from '@/lib/shared';
import { INSTALL, PLATFORM_DOWNLOADS } from '@/lib/site/copy';

export const metadata: Metadata = { title: INSTALL.title, description: INSTALL.description };

export default function InstallPage() {
  return (
    <article className="article">
      <PageHeader {...INSTALL} />

      <p className="docs-note">
        Browse{' '}
        <a href={latestReleaseUrl} target="_blank" rel="noopener noreferrer">
          GitHub Releases
        </a>{' '}
        or verify checksums with{' '}
        <a href={releaseAssetUrl('SHA256SUMS.txt')} target="_blank" rel="noopener noreferrer">
          SHA256SUMS.txt
        </a>
        .
      </p>

      <section id="downloads">
        <h2>Downloads</h2>
        <div className="table-scroll">
          <table className="docs-reference-table">
            <thead>
              <tr>
                <th scope="col">System</th>
                <th scope="col">Requirements</th>
                <th scope="col">Default shortcut</th>
              </tr>
            </thead>
            <tbody>
              {PLATFORM_DOWNLOADS.map((platform) => (
                <tr key={platform.id}>
                  <td>
                    <a href={`#${platform.id}`}>
                      <strong>{platform.name}</strong>
                    </a>
                  </td>
                  <td>{platform.requirement}</td>
                  <td>
                    <code>{platform.shortcut}</code>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
        <p className="docs-note">
          <Rich>{INSTALL.packageManagers}</Rich>{' '}
          <a href={releaseTagUrl} target="_blank" rel="noopener noreferrer">
            Release v{version}
          </a>
        </p>
      </section>

      {PLATFORM_DOWNLOADS.map((platform) => (
        <section key={platform.id} id={platform.id}>
          <h2>{platform.name}</h2>
          <p className="docs-note">
            <Rich>{platform.summary}</Rich>
          </p>
          <div className="download-list">
            {platform.packages.map((pkg) => (
              <div key={pkg.file} className="download-row">
                <span className="download-row-main">
                  <a href={releaseAssetUrl(pkg.file)} target="_blank" rel="noopener noreferrer">
                    {pkg.label}
                  </a>
                  {pkg.note ? <span className="download-row-note">{pkg.note}</span> : null}
                </span>
                <span className="download-row-file">{pkg.file}</span>
              </div>
            ))}
          </div>
          <ul className="compact-notes">
            {platform.notes.map((note) => (
              <li key={note}>
                <Rich>{note}</Rich>
              </li>
            ))}
          </ul>
        </section>
      ))}

      <section id="remove">
        <h2>Remove it</h2>
        <Points points={INSTALL.remove} />
      </section>

      <section id="source">
        <h2>Build from source</h2>
        <Paragraphs texts={INSTALL.source} />
      </section>

      <RelatedLinks
        links={[
          { href: '/docs/quick-start/', label: 'Paste from your history for the first time' },
          { href: '/docs/settings/', label: 'All settings' },
          { href: '/docs/building/', label: 'Build from source' },
        ]}
      />
    </article>
  );
}
