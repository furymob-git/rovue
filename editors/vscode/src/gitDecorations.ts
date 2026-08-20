import * as path from 'path';
import * as vscode from 'vscode';

export class RovueGitDecorationProvider implements vscode.FileDecorationProvider, vscode.Disposable {
  private readonly _onDidChangeFileDecorations = new vscode.EventEmitter<vscode.Uri | vscode.Uri[] | undefined>();
  public readonly onDidChangeFileDecorations = this._onDidChangeFileDecorations.event;
  private readonly disposables: vscode.Disposable[] = [];
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  private gitApi: any;

  public constructor() {
    this.disposables.push(this._onDidChangeFileDecorations);
    this.initGitApi();
    this.disposables.push(
      vscode.workspace.onDidChangeConfiguration((e) => {
        if (e.affectsConfiguration('rovue.gitDecorations')) {
          this._onDidChangeFileDecorations.fire(undefined);
        }
      })
    );
  }

  public dispose(): void {
    for (const disposable of this.disposables) {
      disposable.dispose();
    }
  }

  private initGitApi(): void {
    try {
      const gitExtension = vscode.extensions.getExtension('vscode.git');
      if (gitExtension) {
        const exports = gitExtension.exports;
        if (exports && typeof exports.getAPI === 'function') {
          this.gitApi = exports.getAPI(1);
          if (this.gitApi) {
            this.bindGitEvents();
          }
        }
      }
    } catch (err) {
      console.warn('[Rovue] Failed to initialize Git extension API for decorations:', err);
    }
  }

  private bindGitEvents(): void {
    if (!this.gitApi) return;
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    const bindRepo = (repo: any) => {
      if (repo && repo.state && repo.state.onDidChange) {
        this.disposables.push(
          repo.state.onDidChange(() => {
            this._onDidChangeFileDecorations.fire(undefined);
          })
        );
      }
    };

    for (const repo of this.gitApi.repositories || []) {
      bindRepo(repo);
    }

    if (this.gitApi.onDidOpenRepository) {
      this.disposables.push(
        // eslint-disable-next-line @typescript-eslint/no-explicit-any
        this.gitApi.onDidOpenRepository((repo: any) => {
          bindRepo(repo);
          this._onDidChangeFileDecorations.fire(undefined);
        })
      );
    }
  }

  public provideFileDecoration(uri: vscode.Uri, _token: vscode.CancellationToken): vscode.ProviderResult<vscode.FileDecoration> {
    const isEnabled = vscode.workspace.getConfiguration('rovue').get<boolean>('gitDecorations', true);
    if (!isEnabled || !this.gitApi || uri.scheme !== 'file') {
      return undefined;
    }

    const targetFsPath = path.normalize(uri.fsPath).toLowerCase();
    const targetDir = (path.extname(targetFsPath) ? path.dirname(targetFsPath) : targetFsPath).toLowerCase();
    const targetDirPrefix = targetDir.endsWith(path.sep) ? targetDir : targetDir + path.sep;

    let hasConflict = false;
    let hasModified = false;
    let hasAdded = false;
    let hasUntracked = false;
    let hasDeleted = false;

    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    const matchesTarget = (changeUri: vscode.Uri | undefined): boolean => {
      if (!changeUri || changeUri.scheme !== 'file') return false;
      const changeFsPath = path.normalize(changeUri.fsPath).toLowerCase();
      const changePrefix = changeFsPath.endsWith(path.sep) ? changeFsPath : changeFsPath + path.sep;
      return (
        changeFsPath === targetFsPath ||
        changeFsPath === targetDir ||
        changeFsPath.startsWith(targetDirPrefix) ||
        targetFsPath.startsWith(changePrefix) ||
        targetDir.startsWith(changePrefix)
      );
    };

    for (const repo of this.gitApi.repositories || []) {
      const state = repo.state;
      if (!state) continue;

      if (state.mergeChanges) {
        // eslint-disable-next-line @typescript-eslint/no-explicit-any
        for (const change of state.mergeChanges as any[]) {
          if (matchesTarget(change.uri)) {
            hasConflict = true;
            break;
          }
        }
      }

      if (hasConflict) break;

      if (state.workingTreeChanges) {
        // eslint-disable-next-line @typescript-eslint/no-explicit-any
        for (const change of state.workingTreeChanges as any[]) {
          if (matchesTarget(change.uri)) {
            // Status: 6 = DELETED
            if (change.status === 6) {
              hasDeleted = true;
            } else {
              hasModified = true;
            }
          }
        }
      }

      if (state.indexChanges) {
        // eslint-disable-next-line @typescript-eslint/no-explicit-any
        for (const change of state.indexChanges as any[]) {
          if (matchesTarget(change.uri)) {
            // Status: 1 = INDEX_ADDED
            if (change.status === 1) {
              hasAdded = true;
            } else if (change.status === 2) {
              hasDeleted = true;
            } else {
              hasModified = true;
            }
          }
        }
      }

      if (state.untrackedChanges) {
        // eslint-disable-next-line @typescript-eslint/no-explicit-any
        for (const change of state.untrackedChanges as any[]) {
          if (matchesTarget(change.uri)) {
            hasUntracked = true;
          }
        }
      }
    }

    if (hasConflict) {
      return {
        badge: '!',
        color: new vscode.ThemeColor('gitDecoration.conflictingResourceForeground'),
        tooltip: 'Conflict (Git)',
        propagate: true
      };
    }

    if (hasModified) {
      return {
        badge: 'M',
        color: new vscode.ThemeColor('gitDecoration.modifiedResourceForeground'),
        tooltip: 'Modified (Git)',
        propagate: true
      };
    }

    if (hasAdded) {
      return {
        badge: 'A',
        color: new vscode.ThemeColor('gitDecoration.addedResourceForeground'),
        tooltip: 'Added (Git)',
        propagate: true
      };
    }

    if (hasUntracked) {
      return {
        badge: 'U',
        color: new vscode.ThemeColor('gitDecoration.untrackedResourceForeground'),
        tooltip: 'Untracked (Git)',
        propagate: true
      };
    }

    if (hasDeleted) {
      return {
        badge: 'D',
        color: new vscode.ThemeColor('gitDecoration.deletedResourceForeground'),
        tooltip: 'Deleted (Git)',
        propagate: true
      };
    }

    return undefined;
  }
}
