import type { Metadata } from 'next';
import { CopyCommand } from '@/components/site/client-primitives';
import { PageHeader, Paragraphs, Points, RelatedLinks, Rich } from '@/components/site/primitives';
import { latestReleaseUrl, releaseAssetUrl, repoUrl, version } from '@/lib/shared';
import { INSTALL, PLATFORM_DOWNLOADS } from '@/lib/site/copy';

export const metadata: Metadata = { title: INSTALL.title, description: INSTALL.description };

export default function InstallPage() {
  const [win, mac, linux] = PLATFORM_DOWNLOADS;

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
                <th scope="col">Platform</th>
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
      </section>

      <section id="windows">
        <h2>Windows</h2>
        <p className="docs-note">
          <Rich>{win.summary}</Rich>
        </p>
        <div className="download-list">
          {win.packages.map((pkg) => (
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
        <h3>Scoop</h3>
        <CopyCommand
          command={`scoop bucket add microck https://github.com/Microck/scoop-bucket\nscoop install microck/clept`}
          label="Copy Scoop install commands"
        />
        <ul className="compact-notes">
          {win.notes.map((note) => (
            <li key={note}>
              <Rich>{note}</Rich>
            </li>
          ))}
        </ul>
      </section>

      <section id="macos">
        <h2>macOS</h2>
        <p className="docs-note">
          <Rich>{mac.summary}</Rich>
        </p>
        <div className="download-list">
          {mac.packages.map((pkg) => (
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
        <h3>Homebrew</h3>
        <CopyCommand
          command="brew install --cask Microck/tap/clept"
          label="Copy Homebrew install command"
        />
        <ul className="compact-notes">
          {mac.notes.map((note) => (
            <li key={note}>
              <Rich>{note}</Rich>
            </li>
          ))}
        </ul>
      </section>

      <section id="linux">
        <h2>Linux</h2>
        <p className="docs-note">
          <Rich>{linux.summary}</Rich>
        </p>
        <div className="download-list">
          {linux.packages.map((pkg) => (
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
        <h3>Archive install</h3>
        <CopyCommand
          command={`tar -xzf clept-${version}-linux-x86_64.tar.gz\ncd clept-${version}-linux-x86_64\n./install.sh`}
          label="Copy Linux install commands"
        />
        <ul className="compact-notes">
          {linux.notes.map((note) => (
            <li key={note}>
              <Rich>{note}</Rich>
            </li>
          ))}
        </ul>
      </section>

      <section id="source">
        <h2>Build from source</h2>
        <CopyCommand
          command={`git clone ${repoUrl}.git\ncd clept`}
          label="Copy clone commands"
        />
        <Paragraphs texts={INSTALL.source} className="docs-note" />
      </section>

      <section id="remove">
        <h2>Remove it</h2>
        <Points points={INSTALL.remove} />
      </section>

      <RelatedLinks
        links={[
          { href: '/docs/quick-start/', label: 'Quick start guide' },
          { href: '/benchmarks/', label: 'Compare opening latency, memory, and size' },
          { href: '/docs/settings/', label: 'All settings' },
        ]}
      />
    </article>
  );
}
