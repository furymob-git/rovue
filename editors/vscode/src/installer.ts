import * as cp from 'child_process';
import * as crypto from 'crypto';
import * as fs from 'fs';
import * as https from 'https';
import * as os from 'os';
import * as path from 'path';
import * as vscode from 'vscode';

/** GitHub repository publishing the CLI, the plugin and the extension. */
export const RELEASE_REPOSITORY = 'furymob-git/rovue';

const MANIFEST_URL = `https://github.com/${RELEASE_REPOSITORY}/releases/latest/download/rovue-manifest.json`;
const USER_AGENT = 'rovue-vscode';
const MAX_REDIRECTS = 5;

/**
 * A private repository does not serve release assets anonymously. The token is
 * only sent to GitHub itself; the signed redirect to the asset host is fetched
 * without it.
 */
function githubToken(): string | undefined {
  const configured = vscode.workspace
    .getConfiguration('rovue')
    .get<string>('githubToken')
    ?.trim();
  const fromEnvironment = process.env.ROVUE_GITHUB_TOKEN?.trim();
  return configured || fromEnvironment || undefined;
}

function requestHeaders(url: string, accept?: string): Record<string, string> {
  const headers: Record<string, string> = { 'User-Agent': USER_AGENT };
  const token = githubToken();
  const host = new URL(url).host;
  if (token && (host === 'github.com' || host === 'api.github.com')) {
    headers.Authorization = `Bearer ${token}`;
  }
  // An API asset URL returns JSON metadata unless the binary form is asked
  // for; JSON endpoints pass their own type explicitly.
  headers.Accept = accept ?? (host === 'api.github.com' ? 'application/octet-stream' : '*/*');
  return headers;
}

export interface ReleaseAsset {
  name: string;
  sha256: string;
  size?: number;
  /** GitHub API asset URL, used when the release needs authentication. */
  url?: string;
}

interface GitHubRelease {
  tag_name?: string;
  assets?: { name?: string; url?: string; size?: number }[];
}

export interface ReleaseManifest {
  tag: string;
  version: string;
  assets: ReleaseAsset[];
}

export interface ManagedCli {
  version: string;
  executable: string;
  installedAt: string;
}

export interface ManagedPlugin {
  version: string;
  path: string;
  installedAt: string;
}

type Progress = (message: string) => void;

/**
 * The release platform slug for this machine, matching the names
 * `.github/workflows/release.yml` publishes.
 */
export function cliPlatform(): string | undefined {
  if (process.platform === 'win32' && process.arch === 'x64') return 'windows-x64';
  if (process.platform === 'linux' && process.arch === 'x64') return 'linux-x64';
  if (process.platform === 'darwin') {
    return process.arch === 'arm64' ? 'macos-arm64' : 'macos-x64';
  }
  return undefined;
}

export function managedCliPath(context: vscode.ExtensionContext): string {
  return path.join(
    context.globalStorageUri.fsPath,
    'bin',
    process.platform === 'win32' ? 'rovue.exe' : 'rovue'
  );
}

export function managedCliStatePath(context: vscode.ExtensionContext): string {
  return path.join(context.globalStorageUri.fsPath, 'cli.json');
}

export function managedPluginStatePath(context: vscode.ExtensionContext): string {
  return path.join(context.globalStorageUri.fsPath, 'plugin.json');
}

/**
 * The folder Roblox Studio loads local plugins from. Linux is deliberately
 * unsupported instead of guessed: Studio on Linux runs under several
 * incompatible prefixes, and writing into the wrong one would install a
 * plugin the editor never sees.
 */
export function robloxPluginsDirectory(): string | undefined {
  if (process.platform === 'win32') {
    const localAppData = process.env.LOCALAPPDATA || path.join(os.homedir(), 'AppData', 'Local');
    return path.join(localAppData, 'Roblox', 'Plugins');
  }
  if (process.platform === 'darwin') {
    return path.join(os.homedir(), 'Documents', 'Roblox', 'Plugins');
  }
  return undefined;
}

export function readManagedCli(context: vscode.ExtensionContext): ManagedCli | undefined {
  return readJson<ManagedCli>(managedCliStatePath(context));
}

export function readManagedPlugin(context: vscode.ExtensionContext): ManagedPlugin | undefined {
  const state = readJson<ManagedPlugin>(managedPluginStatePath(context));
  if (!state) return undefined;
  return fs.existsSync(state.path) ? state : undefined;
}

/** True when `candidate` is strictly newer than `current`. */
export function isNewerVersion(candidate: string, current: string): boolean {
  return compareVersions(candidate, current) > 0;
}

/**
 * The version the CLI reports, or undefined when the binary cannot run. Newer
 * CLIs answer `info --json --version`; older ones only have `--version`, which
 * is parsed as a fallback.
 */
export async function probeCliVersion(executable: string): Promise<string | undefined> {
  const info = await exec(executable, ['info', '--json', '--version']);
  if (info !== undefined) {
    try {
      const parsed = JSON.parse(info) as { version?: unknown };
      if (typeof parsed.version === 'string' && parsed.version.trim()) {
        return parsed.version.trim();
      }
    } catch {
      // Fall through to the plain flag: an older CLI rejects `info`.
    }
  }

  const plain = await exec(executable, ['--version']);
  const match = plain?.match(/\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.-]+)?/);
  return match?.[0];
}

/** The newest published release, or undefined when GitHub cannot be reached. */
export async function fetchLatestManifest(): Promise<ReleaseManifest | undefined> {
  try {
    // A public repository serves the release assets anonymously. A private one
    // answers its web download URLs with 404, so the API — with a token — is
    // the only route to the same manifest.
    if (!githubToken()) {
      return parseManifest(await downloadText(MANIFEST_URL));
    }

    const release = await fetchJson<GitHubRelease>(
      `https://api.github.com/repos/${RELEASE_REPOSITORY}/releases/latest`
    );
    const manifestAsset = release.assets?.find((asset) => asset.name === 'rovue-manifest.json');
    if (!manifestAsset?.url) return undefined;

    const manifest = parseManifest(
      await downloadText(manifestAsset.url, 0, 'application/octet-stream')
    );
    if (!manifest) return undefined;
    return {
      ...manifest,
      assets: manifest.assets.map((asset) => ({
        ...asset,
        url: release.assets?.find((candidate) => candidate.name === asset.name)?.url
      }))
    };
  } catch {
    return undefined;
  }
}

function parseManifest(text: string): ReleaseManifest | undefined {
  const parsed = JSON.parse(text) as Partial<ReleaseManifest>;
  if (
    typeof parsed.version !== 'string' ||
    typeof parsed.tag !== 'string' ||
    !Array.isArray(parsed.assets)
  ) {
    return undefined;
  }
  return parsed as ReleaseManifest;
}

async function fetchJson<T>(url: string): Promise<T> {
  return JSON.parse(await downloadText(url, 0, 'application/vnd.github+json')) as T;
}

/**
 * Download, verify and install the CLI owned by the extension. This never
 * touches a configured `rovue.executablePath` or a development build: only
 * the managed copy under global storage is replaced.
 */
export async function installCli(
  context: vscode.ExtensionContext,
  manifest: ReleaseManifest,
  progress?: Progress
): Promise<ManagedCli> {
  const platform = cliPlatform();
  if (!platform) {
    throw new Error(
      `No Rovue CLI is published for ${process.platform}/${process.arch}. Install it from the release page.`
    );
  }

  const extension = process.platform === 'win32' ? '.exe' : '';
  const name = `rovue-${manifest.tag}-cli-${platform}${extension}`;
  const asset = findAsset(manifest, name);
  if (!asset) {
    throw new Error(`Release ${manifest.tag} does not contain ${name}.`);
  }

  const executable = managedCliPath(context);
  await fs.promises.mkdir(path.dirname(executable), { recursive: true });
  const temporary = `${executable}.download`;
  await removeIfPresent(temporary);

  progress?.('Downloading the Rovue CLI…');
  await downloadFile(assetUrl(manifest, asset), temporary);
  progress?.('Verifying the download…');
  const digest = await sha256File(temporary);
  if (digest.toLowerCase() !== asset.sha256.toLowerCase()) {
    await removeIfPresent(temporary);
    throw new Error('The downloaded CLI did not match the published checksum.');
  }

  if (process.platform !== 'win32') {
    await fs.promises.chmod(temporary, 0o755);
  }

  await replaceFile(temporary, executable);
  const installed: ManagedCli = {
    version: manifest.version,
    executable,
    installedAt: new Date().toISOString()
  };
  await writeJson(managedCliStatePath(context), installed);
  return installed;
}

/** Remove the extension-managed CLI. A user-provided executable is untouched. */
export async function uninstallCli(context: vscode.ExtensionContext): Promise<void> {
  const executable = managedCliPath(context);
  try {
    await removeIfPresent(executable);
  } catch (error) {
    throw new Error(
      `Could not remove ${executable}. Stop the Rovue server and retry. ${error instanceof Error ? error.message : String(error)}`
    );
  }
  await removeIfPresent(managedCliStatePath(context));
}

/**
 * Install the Studio plugin next to any local plugin Roblox already loads.
 * Roblox keeps `.rbxm` files in its Plugins folder, so the release asset is
 * copied there as `Rovue.rbxm` rather than being converted.
 */
export async function installPlugin(
  context: vscode.ExtensionContext,
  manifest: ReleaseManifest,
  progress?: Progress
): Promise<ManagedPlugin> {
  const directory = robloxPluginsDirectory();
  if (!directory) {
    throw new Error(
      'The Roblox plugin folder is not known on this platform. Download the .rbxm from the release page and put it in Roblox Studio’s Plugins folder.'
    );
  }

  const asset = manifest.assets.find((candidate) => candidate.name.endsWith('-plugin-roblox.rbxm'));
  if (!asset) {
    throw new Error(`Release ${manifest.tag} does not contain the Roblox plugin.`);
  }

  await fs.promises.mkdir(directory, { recursive: true });
  const destination = path.join(directory, 'Rovue.rbxm');
  const temporary = `${destination}.download`;
  await removeIfPresent(temporary);

  progress?.('Downloading the Roblox Studio plugin…');
  await downloadFile(assetUrl(manifest, asset), temporary);
  progress?.('Verifying the download…');
  const digest = await sha256File(temporary);
  if (digest.toLowerCase() !== asset.sha256.toLowerCase()) {
    await removeIfPresent(temporary);
    throw new Error('The downloaded plugin did not match the published checksum.');
  }

  try {
    await replaceFile(temporary, destination);
  } catch (error) {
    throw new Error(
      `Could not write ${destination}. Close Roblox Studio and retry. ${error instanceof Error ? error.message : String(error)}`
    );
  }

  const installed: ManagedPlugin = {
    version: manifest.version,
    path: destination,
    installedAt: new Date().toISOString()
  };
  await writeJson(managedPluginStatePath(context), installed);
  return installed;
}

function findAsset(manifest: ReleaseManifest, name: string): ReleaseAsset | undefined {
  return manifest.assets.find((asset) => asset.name === name);
}

function assetUrl(manifest: ReleaseManifest, asset: ReleaseAsset): string {
  return (
    asset.url ??
    `https://github.com/${RELEASE_REPOSITORY}/releases/download/${manifest.tag}/${asset.name}`
  );
}

function compareVersions(left: string, right: string): number {
  const parse = (value: string): number[] | undefined => {
    const core = value.trim().replace(/^v/, '').split(/[-+]/)[0];
    const parts = core.split('.').map((part) => Number(part));
    return parts.length > 0 && parts.every((part) => Number.isFinite(part)) ? parts : undefined;
  };

  const a = parse(left);
  const b = parse(right);
  if (!a || !b) return 0;
  const length = Math.max(a.length, b.length);
  for (let index = 0; index < length; index += 1) {
    const diff = (a[index] ?? 0) - (b[index] ?? 0);
    if (diff !== 0) return diff;
  }
  return 0;
}

function exec(executable: string, args: readonly string[]): Promise<string | undefined> {
  return new Promise((resolve) => {
    cp.execFile(
      executable,
      [...args],
      { windowsHide: true, timeout: 15_000, maxBuffer: 1024 * 1024 },
      (error, stdout) => {
        resolve(error ? undefined : stdout.trim());
      }
    );
  });
}

function readJson<T>(filePath: string): T | undefined {
  try {
    return JSON.parse(fs.readFileSync(filePath, 'utf8')) as T;
  } catch {
    return undefined;
  }
}

async function writeJson(filePath: string, value: unknown): Promise<void> {
  await fs.promises.mkdir(path.dirname(filePath), { recursive: true });
  await fs.promises.writeFile(filePath, `${JSON.stringify(value, null, 2)}\n`, 'utf8');
}

async function removeIfPresent(filePath: string): Promise<void> {
  try {
    await fs.promises.rm(filePath, { force: true });
  } catch {
    // A missing file is the expected case; a locked one is reported by the
    // caller when the following replace fails.
  }
}

/** `rename` is atomic on one volume, but Windows refuses to replace a file in place. */
async function replaceFile(source: string, destination: string): Promise<void> {
  try {
    await fs.promises.rename(source, destination);
  } catch (error) {
    const code = (error as NodeJS.ErrnoException).code;
    if (code !== 'EEXIST' && code !== 'EPERM' && code !== 'EACCES') throw error;
    await removeIfPresent(destination);
    await fs.promises.rename(source, destination);
  }
}

function sha256File(filePath: string): Promise<string> {
  return new Promise((resolve, reject) => {
    const hash = crypto.createHash('sha256');
    const stream = fs.createReadStream(filePath);
    stream.on('error', reject);
    stream.on('data', (chunk) => hash.update(chunk));
    stream.on('end', () => resolve(hash.digest('hex')));
  });
}

function downloadText(url: string, redirects = 0, accept?: string): Promise<string> {
  return new Promise((resolve, reject) => {
    const request = https.get(url, { headers: requestHeaders(url, accept) }, (response) => {
      const status = response.statusCode ?? 0;
      const location = response.headers.location;
      if (status >= 300 && status < 400 && location) {
        response.resume();
        if (redirects >= MAX_REDIRECTS) {
          reject(new Error('Too many redirects from GitHub.'));
          return;
        }
        downloadText(new URL(location, url).toString(), redirects + 1, accept).then(
          resolve,
          reject
        );
        return;
      }
      if (status !== 200) {
        response.resume();
        reject(new Error(`GitHub returned HTTP ${status}.`));
        return;
      }
      let body = '';
      response.setEncoding('utf8');
      response.on('data', (chunk: string) => {
        body += chunk;
      });
      response.on('end', () => resolve(body));
      response.on('error', reject);
    });
    request.on('error', reject);
    request.setTimeout(20_000, () => request.destroy(new Error('GitHub did not answer in time.')));
  });
}

function downloadFile(
  url: string,
  destination: string,
  redirects = 0,
  accept?: string
): Promise<void> {
  return new Promise((resolve, reject) => {
    const request = https.get(url, { headers: requestHeaders(url, accept) }, (response) => {
      const status = response.statusCode ?? 0;
      const location = response.headers.location;
      if (status >= 300 && status < 400 && location) {
        response.resume();
        if (redirects >= MAX_REDIRECTS) {
          reject(new Error('Too many redirects from GitHub.'));
          return;
        }
        downloadFile(
          new URL(location, url).toString(),
          destination,
          redirects + 1,
          accept
        ).then(resolve, reject);
        return;
      }
      if (status !== 200) {
        response.resume();
        reject(new Error(`GitHub returned HTTP ${status} for ${url}.`));
        return;
      }
      const file = fs.createWriteStream(destination);
      response.pipe(file);
      file.on('finish', () => file.close(() => resolve()));
      file.on('error', reject);
    });
    request.on('error', reject);
    request.setTimeout(120_000, () => request.destroy(new Error('The download timed out.')));
  });
}
