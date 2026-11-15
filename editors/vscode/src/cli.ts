import * as cp from 'child_process';
import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import { JsonSchemaNode, MetaSchema } from './schemaLanguage';

export interface CliErrorPayload {
  status?: string;
  error?: string;
  message?: string;
}

export interface CliOptions {
  cwd: string;
  executable?: string;
  /** The copy downloaded by the extension; never preferred over a dev build. */
  managedExecutable?: string;
}

/** One problem the CLI found, in the shape `rovue check --json` emits. */
export interface ProjectDiagnostic {
  code: string;
  severity: 'error' | 'warning' | 'info';
  message: string;
  /** File the diagnostic belongs to, relative to the project root. */
  path: string;
  /** Literal text to locate for the squiggle, when the diagnostic has one. */
  anchor?: string;
}

export interface CheckReport {
  status: 'valid' | 'invalid';
  counts: { errors: number; warnings: number; infos: number };
  diagnostics: ProjectDiagnostic[];
}

/** One property the default-value cleanup removed from a meta.yaml. */
export interface RemovedDefault {
  file: string;
  class: string;
  property: string;
}

/** The shape `rovue clean --json` emits. */
export interface CleanReport {
  status: 'success' | 'check_failed';
  captureAvailable: boolean;
  scannedFiles: number;
  changedFiles: string[];
  removedProperties: number;
  removed: RemovedDefault[];
  warnings: string[];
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

  /**
   * Validate the project. `rovue check` exits 0 even when the project is
   * invalid, precisely so the editor can read a report about a broken config
   * instead of an error message.
   */
  public async checkProject(): Promise<CheckReport> {
    const report = await this.runJson<Partial<CheckReport> & { diagnostics?: ProjectDiagnostic[] }>([
      'check'
    ]);
    return {
      status: report.status === 'invalid' ? 'invalid' : 'valid',
      counts: report.counts ?? { errors: 0, warnings: 0, infos: 0 },
      diagnostics: report.diagnostics ?? []
    };
  }

  /**
   * Remove properties that only restate their Roblox default from one
   * `meta.yaml`. The CLI refuses to touch anything unless a capture of the
   * engine's real defaults is available, so this is safe to call on every save.
   */
  public async cleanMetaFile(metaPath: string): Promise<CleanReport> {
    return this.runJson<CleanReport>(['clean', metaPath]);
  }

  /** The JSON Schema of rovue.yaml, which drives completion and validation. */
  public async configSchema(): Promise<JsonSchemaNode> {
    return this.runJson<JsonSchemaNode>(['schema', '--config']);
  }

  /**
   * The meta.yaml schema for a file, resolved from its ClassName by the CLI, so
   * the extension never reimplements reflection.
   */
  public async metaSchema(metaPath: string): Promise<MetaSchema> {
    return this.runJson<MetaSchema>(['schema', '--meta-file', metaPath]);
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
      'Could not find Rovue. Install the CLI separately, add `rovue` to PATH, or configure rovue.executablePath. For development, build it with `cargo build --release --package rovue-cli`.'
    );
  }

  private defaultCandidates(): string[] {
    const executableName = process.platform === 'win32' ? 'rovue.exe' : 'rovue';
    const home = os.homedir();
    const workspace = this.options.cwd;
    const managed = this.options.managedExecutable;
    return [
      path.join(workspace, 'bin', executableName),
      path.join(workspace, 'target', 'release', executableName),
      path.join(workspace, 'target', 'debug', executableName),
      path.join(home, '.cargo', 'bin', executableName),
      ...(managed ? [managed] : [])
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
