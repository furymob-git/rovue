import * as fs from 'fs';
import * as path from 'path';
import * as vscode from 'vscode';
import { parsePort, parseRoot, parseSyncRules, resolveSyncRoots } from './logic';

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

export class WorkspaceConfig {
  public constructor(public readonly workspaceFolder: vscode.WorkspaceFolder) {}

  public get root(): string {
    return this.workspaceFolder.uri.fsPath;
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

  public exists(): boolean {
    return fs.existsSync(this.configPath);
  }

  public read(): RovueConfig {
    // The CLI owns YAML parsing. The extension only needs paths for the explorer,
    // so use a deliberately small parser that never turns the editor into a second config engine.
    if (!this.exists()) return { root: 'src' };
    const content = fs.readFileSync(this.configPath, 'utf8');
    const sync = parseSyncRules(content);
    const root = parseRoot(content);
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
