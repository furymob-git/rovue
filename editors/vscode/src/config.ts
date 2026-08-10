import * as fs from 'fs';
import * as path from 'path';
import * as vscode from 'vscode';
import { parseSyncRules, resolveSyncRoots } from './logic';

export interface SyncRule {
  src: string;
  target: string;
  name?: string;
}

export interface RovueConfig {
  sync?: SyncRule[];
}

export class WorkspaceConfig {
  public constructor(public readonly workspaceFolder: vscode.WorkspaceFolder) {}

  public get root(): string {
    return this.workspaceFolder.uri.fsPath;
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
    if (!this.exists()) return {};
    const sync = parseSyncRules(fs.readFileSync(this.configPath, 'utf8'));
    return sync.length ? { sync } : {};
  }

  public sourceRoots(): string[] {
    const rules = this.read().sync;
    // Match the CLI's default project configuration: without explicit sync
    // rules, the workspace itself is the storage root. It is hidden by the
    // explorer, so its instance directories still appear at the top level.
    if (!rules || rules.length === 0) return [this.root];

    return resolveSyncRoots(this.root, rules);
  }
}
