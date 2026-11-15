import * as fs from 'fs';
import * as path from 'path';
import * as vscode from 'vscode';
import { parseName, parsePort, parseRoot, parseStripDefaults, parseSyncRules, resolveSyncRoots, shouldStripOnSave } from './logic';

export interface SyncRule {
  src: string;
  target: string;
  name?: string;
}

export interface RovueConfig {
  root?: string;
  sync?: SyncRule[];
  port?: number;
}

const DISCOVERY_IGNORED = new Set([
  '.git',
  '.vscode',
  '.freebuff',
  '.gemini',
  'node_modules',
  'target',
  'dist',
  'build',
  'bin'
]);

/**
 * Find Rovue project roots in the workspace, git-style: a directory with a
 * `rovue.yaml` is a project, and its subdirectories are not scanned further.
 * This lets a workspace that contains several projects show each one as a
 * folder instead of only activating when `rovue.yaml` sits at the workspace
 * root.
 */
export function discoverRovueProjects(folder: vscode.WorkspaceFolder): string[] {
  const results: string[] = [];

  const walk = (dir: string): void => {
    let entries: fs.Dirent[];
    try {
      entries = fs.readdirSync(dir, { withFileTypes: true });
    } catch {
      return;
    }

    if (entries.some((entry) => entry.isFile() && entry.name === 'rovue.yaml')) {
      results.push(dir);
      return;
    }

    for (const entry of entries) {
      if (!entry.isDirectory() || DISCOVERY_IGNORED.has(entry.name) || entry.name.startsWith('.')) {
        continue;
      }
      walk(path.join(dir, entry.name));
    }
  };

  walk(folder.uri.fsPath);
  return results;
}

export class WorkspaceConfig {
  private readonly projectDir: string;

  public constructor(
    public readonly workspaceFolder: vscode.WorkspaceFolder,
    projectDir?: string
  ) {
    this.projectDir = projectDir ?? workspaceFolder.uri.fsPath;
  }

  public get root(): string {
    return this.projectDir;
  }

  /**
   * Display name for a project node. A `name:` declared in `rovue.yaml` wins;
   * otherwise the project is named after its directory, like the CLI.
   */
  public get name(): string {
    if (this.exists()) {
      try {
        const declared = parseName(fs.readFileSync(this.configPath, 'utf8'));
        if (declared) return declared;
      } catch {
        // Fall through to the directory name.
      }
    }
    return path.basename(this.projectDir) || this.projectDir;
  }

  public get port(): number {
    const configured = vscode.workspace.getConfiguration('rovue').get<number>('serverPort');
    if (configured && Number.isFinite(configured) && configured > 0 && configured <= 65535 && configured !== 7683) {
      return configured;
    }
    if (this.exists()) {
      try {
        const content = fs.readFileSync(this.configPath, 'utf8');
        const yamlPort = parsePort(content);
        if (yamlPort) return yamlPort;
      } catch {
        // Fallback to configured or default
      }
    }
    return configured && Number.isFinite(configured) && configured > 0 && configured <= 65535 ? configured : 7683;
  }

  public get configPath(): string {
    return path.join(this.root, 'rovue.yaml');
  }

  /**
   * Whether saving a `meta.yaml` should run the CLI's default-value cleanup.
   *
   * The VS Code setting is a tri-state: `auto` follows the project's
   * `defaults.strip` (itself defaulting to true), while `always`/`never` let a
   * user override a shared config they do not own.
   */
  public get stripDefaultsOnSave(): boolean {
    const setting = vscode.workspace
      .getConfiguration('rovue')
      .get<string>('stripDefaultsOnSave');
    let project: boolean | undefined;
    if (this.exists()) {
      try {
        project = parseStripDefaults(fs.readFileSync(this.configPath, 'utf8'));
      } catch {
        // A config that cannot be read is `rovue check`'s problem; the save
        // hook simply follows the default.
      }
    }
    return shouldStripOnSave(setting, project);
  }

  public exists(): boolean {
    return fs.existsSync(this.configPath);
  }

  public read(): RovueConfig {
    // The CLI owns YAML parsing. The extension only needs paths for the explorer,
    // so use a deliberately small parser that never turns the editor into a second config engine.
    if (!this.exists()) return { root: 'src' };
    const content = fs.readFileSync(this.configPath, 'utf8');
    const root = parseRoot(content);
    // A rule without `src` maps the project root itself (default `src`).
    const sync = parseSyncRules(content, root);
    return {
      root,
      sync: sync.length ? sync : undefined,
    };
  }

  public sourceRoots(): string[] {
    const config = this.read();
    const rules = config.sync;
    // Without explicit sync rules, the root folder (default "src") is the storage root.
    // It is hidden by the explorer, so its instance directories appear at the top level.
    if (!rules || rules.length === 0) {
      const rootFolder = config.root || 'src';
      return [path.resolve(this.root, rootFolder)];
    }

    return resolveSyncRoots(this.root, rules);
  }
}
