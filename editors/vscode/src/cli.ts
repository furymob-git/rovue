import * as cp from 'child_process';
import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import * as vscode from 'vscode';

export interface CliErrorPayload {
  status?: string;
  error?: string;
  message?: string;
}

export interface CliOptions {
  cwd: string;
  executable?: string;
}

export class RovueCli {
  private readonly configuredExecutable: string;

  public constructor(private readonly options: CliOptions) {
    this.configuredExecutable = options.executable || '';
  }

  public async runJson<T>(args: readonly string[]): Promise<T> {
    const executable = await this.resolveExecutable();
    const result = await this.exec(executable, ['--json', ...args], this.options.cwd);

    let parsed: unknown;
    try {
      parsed = JSON.parse(result.stdout.trim());
    } catch {
      throw new Error(
        `Rovue returned invalid JSON for "${args.join(' ')}".${result.stderr ? ` ${result.stderr.trim()}` : ''}`
      );
    }

    if (this.isErrorPayload(parsed)) {
      throw new Error(parsed.error || parsed.message || 'Rovue command failed.');
    }

    return parsed as T;
  }

  public async getEditorInfo(): Promise<{ classes: string[]; explorerOrders: Record<string, number> }> {
    const info = await this.runJson<{
      classes?: string[];
      explorerOrders?: Record<string, number>;
    }>(['info', '--classes', '--explorer-orders']);
    return {
      classes: info.classes || [],
      explorerOrders: info.explorerOrders || {}
    };
  }

  public async resolveExecutable(): Promise<string> {
    const configured = this.configuredExecutable.trim();
    if (configured) {
      if (!fs.existsSync(configured)) {
        throw new Error(`The configured Rovue executable does not exist: ${configured}`);
      }
      return configured;
    }

    const candidates = this.defaultCandidates();
    for (const candidate of candidates) {
      if (fs.existsSync(candidate) && fs.statSync(candidate).isFile()) {
        return candidate;
      }
    }

    const command = process.platform === 'win32' ? 'where.exe' : 'which';
    const located = await this.findOnPath(command);
    if (located) return located;

    throw new Error(
      'Could not find Rovue. Build it with `cargo build --release --package rovue-cli`, add it to PATH, or configure rovue.executablePath.'
    );
  }

  private defaultCandidates(): string[] {
    const executableName = process.platform === 'win32' ? 'rovue.exe' : 'rovue';
    const home = os.homedir();
    const workspace = this.options.cwd;
    const extensionRoot = vscode.extensions.getExtension('furymob-git.rovue-vscode')?.extensionPath;
    const bundledRoot = extensionRoot || path.resolve(__dirname, '..');

    return [
      path.join(workspace, 'bin', executableName),
      path.join(workspace, 'target', 'release', executableName),
      path.join(workspace, 'target', 'debug', executableName),
      path.join(home, '.cargo', 'bin', executableName),
      path.join(bundledRoot, 'bin', executableName)
    ];
  }

  private findOnPath(command: string): Promise<string | undefined> {
    return new Promise((resolve) => {
      cp.execFile(command, ['rovue'], { windowsHide: true }, (error, stdout) => {
        if (error) {
          resolve(undefined);
          return;
        }
        const first = stdout.split(/\r?\n/).map((line) => line.trim()).find(Boolean);
        resolve(first);
      });
    });
  }

  private exec(executable: string, args: readonly string[], cwd: string): Promise<{ stdout: string; stderr: string }> {
    return new Promise((resolve, reject) => {
      cp.execFile(executable, [...args], { cwd, windowsHide: true, maxBuffer: 8 * 1024 * 1024 }, (error, stdout, stderr) => {
        if (error) {
          const detail = stderr.trim() || stdout.trim() || error.message;
          reject(new Error(detail));
          return;
        }
        resolve({ stdout, stderr });
      });
    });
  }

  private isErrorPayload(value: unknown): value is CliErrorPayload {
    return typeof value === 'object' && value !== null && ((value as CliErrorPayload).status === 'error');
  }
}
