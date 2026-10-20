import * as fs from 'fs';
import * as path from 'path';
import * as vscode from 'vscode';
import { CheckReport, ProjectDiagnostic, RovueCli } from './cli';
import { WorkspaceConfig } from './config';
import {
  CompletionSpec,
  MetaSchema,
  contextKeysForLines,
  metaCompletions,
  owningProjectRoot,
  parseMetaDocument,
  positionForOffset,
  propertyValueAtCursor,
  rangeForAnchor,
  schemaCompletions,
  JsonSchemaNode
} from './schemaLanguage';

const ROVUE_YAML = 'rovue.yaml';
const META_YAML = 'meta.yaml';

const CONFIG_SELECTOR: vscode.DocumentSelector = [
  { scheme: 'file', pattern: `**/${ROVUE_YAML}` },
  { scheme: 'file', pattern: `**/${META_YAML}` }
];

/**
 * Language support for `rovue.yaml` and `meta.yaml`.
 *
 * Everything here is registered by `activateRovueProject`, which only runs when
 * a `rovue.yaml` was found and the CLI resolves. A folder that is not a Rovue
 * project therefore never gets a squiggle, a completion list or a status bar
 * item: the gate is the activation itself, not a check buried in a provider.
 */
export class RovueLanguageFeatures implements vscode.Disposable {
  private readonly diagnostics = vscode.languages.createDiagnosticCollection('rovue');
  private readonly status: vscode.StatusBarItem;
  private readonly disposables: vscode.Disposable[] = [];
  private readonly schemaCache = new Map<string, JsonSchemaNode>();
  private readonly metaSchemaCache = new Map<string, MetaSchema>();
  private refreshTimer: NodeJS.Timeout | undefined;
  private lastReport: CheckReport | undefined;

  public constructor(
    private readonly configs: readonly WorkspaceConfig[],
    private readonly cliFor: (cwd: string) => RovueCli
  ) {
    this.status = vscode.window.createStatusBarItem(vscode.StatusBarAlignment.Left, 100);
    this.status.command = 'workbench.actions.view.problems';
    this.status.name = 'Rovue';

    this.disposables.push(
      this.status,
      this.diagnostics,
      vscode.languages.registerCompletionItemProvider(CONFIG_SELECTOR, this.completionProvider()),
      vscode.workspace.onDidOpenTextDocument((document) => this.scheduleRefresh(document)),
      vscode.workspace.onDidSaveTextDocument((document) => this.scheduleRefresh(document)),
      vscode.workspace.onDidCloseTextDocument((document) => {
        if (isConfigDocument(document)) this.scheduleRefresh();
      }),
      vscode.workspace.onDidChangeConfiguration((event) => {
        if (event.affectsConfiguration('rovue')) {
          this.schemaCache.clear();
          this.metaSchemaCache.clear();
          this.scheduleRefresh();
        }
      })
    );

    void this.refresh();
  }

  public dispose(): void {
    if (this.refreshTimer) clearTimeout(this.refreshTimer);
    // The collection and the status item are inside `disposables` already.
    for (const disposable of this.disposables.splice(0)) disposable.dispose();
  }

  /** Re-validate after rapid edits settle; a save triggers this immediately. */
  private scheduleRefresh(document?: vscode.TextDocument): void {
    if (document && !isConfigDocument(document)) return;
    if (this.refreshTimer) clearTimeout(this.refreshTimer);
    this.refreshTimer = setTimeout(() => {
      this.refreshTimer = undefined;
      void this.refresh();
    }, 250);
  }

  public async refresh(): Promise<void> {
    this.diagnostics.clear();
    const collected = new Map<string, vscode.Diagnostic[]>();

    for (const config of this.configs) {
      let report: CheckReport;
      try {
        report = await this.cliFor(config.root).checkProject();
      } catch {
        // A missing or broken CLI is reported by the server manager, not here.
        continue;
      }
      this.lastReport = report;

      for (const diagnostic of report.diagnostics) {
        const absolute = path.resolve(config.root, diagnostic.path);
        const list = collected.get(absolute) ?? [];
        list.push(toVscodeDiagnostic(diagnostic, absolute));
        collected.set(absolute, list);
      }
    }

    for (const [file, list] of collected) {
      this.diagnostics.set(vscode.Uri.file(file), list);
    }

    this.updateStatus();
  }

  private updateStatus(): void {
    const report = this.lastReport;
    if (!report) {
      this.status.hide();
      return;
    }

    const { errors, warnings } = report.counts;
    if (errors > 0) {
      this.status.text = `$(error) rovue: ${errors} error${errors === 1 ? '' : 's'}`;
      this.status.backgroundColor = new vscode.ThemeColor('statusBarItem.errorBackground');
    } else if (warnings > 0) {
      this.status.text = `$(warning) rovue: ${warnings} warning${warnings === 1 ? '' : 's'}`;
      this.status.backgroundColor = new vscode.ThemeColor('statusBarItem.warningBackground');
    } else {
      this.status.text = '$(check) rovue: valid';
      this.status.backgroundColor = undefined;
    }

    const schema = `schemaVersion ${report.schemaVersion}`;
    this.status.tooltip = `rovue check: ${errors} error(s), ${warnings} warning(s) · ${schema}\nClick to open Problems`;
    this.status.show();
  }

  private completionProvider(): vscode.CompletionItemProvider {
    return {
      provideCompletionItems: async (document, position) => {
        const config = this.configFor(document.uri);
        if (!config) return undefined;

        const fileName = path.basename(document.uri.fsPath);
        const lines = document.getText().split('\n');
        const contextKeys = contextKeysForLines(lines, position.line);

        if (fileName === ROVUE_YAML) {
          const schema = await this.schemaFor(config);
          return toCompletionItems(schemaCompletions(schema, contextKeys));
        }

        if (fileName === META_YAML) {
          const schema = await this.metaSchemaFor(document, config);
          const parsed = parseMetaDocument(document.getText());
          // A cursor in the value of a property inside `Properties:` completes
          // that property's enum items, never another key. Attributes are
          // free-form and ClassName keeps its own class list.
          const valueProperty =
            contextKeys[0] === 'Properties'
              ? propertyValueAtCursor(lines[position.line] ?? '', position.character)
              : undefined;
          return toCompletionItems(metaCompletions(parsed, schema, contextKeys, valueProperty));
        }

        return undefined;
      }
    };
  }

  private configFor(uri: vscode.Uri): WorkspaceConfig | undefined {
    // The owning project is resolved at request time, so a file that is not
    // inside any discovered root (or is the root itself) gets nothing.
    return this.configs.find(
      (config) => owningProjectRoot([config.root], uri.fsPath) === config.root
    );
  }

  private async schemaFor(config: WorkspaceConfig): Promise<JsonSchemaNode> {
    const cached = this.schemaCache.get(config.root);
    if (cached) return cached;
    const schema = await this.cliFor(config.root).configSchema();
    this.schemaCache.set(config.root, schema);
    return schema;
  }

  private async metaSchemaFor(
    document: vscode.TextDocument,
    config: WorkspaceConfig
  ): Promise<MetaSchema> {
    const className = parseMetaDocument(document.getText()).classAnchor ?? 'Folder';
    const cached = this.metaSchemaCache.get(className);
    if (cached) return cached;
    const schema = await this.cliFor(config.root).metaSchema(document.uri.fsPath);
    this.metaSchemaCache.set(className, schema);
    return schema;
  }
}

function isConfigDocument(document: vscode.TextDocument): boolean {
  const fileName = path.basename(document.uri.fsPath);
  return fileName === ROVUE_YAML || fileName === META_YAML;
}

function toCompletionItems(specs: readonly CompletionSpec[]): vscode.CompletionItem[] {
  return specs.map((spec) => {
    const item = new vscode.CompletionItem(
      spec.label,
      spec.kind === 'value' ? vscode.CompletionItemKind.EnumMember : vscode.CompletionItemKind.Property
    );
    if (spec.insertText) item.insertText = spec.insertText;
    if (spec.detail) item.detail = spec.detail;
    if (spec.documentation) item.documentation = new vscode.MarkdownString(spec.documentation);
    return item;
  });
}

/**
 * The CLI reports a literal anchor rather than a line number, because the file
 * it validated is not necessarily the file the editor has open. Locating that
 * anchor keeps the squiggle tight without a second YAML parser.
 */
function toVscodeDiagnostic(diagnostic: ProjectDiagnostic, absolutePath: string): vscode.Diagnostic {
  const severity =
    diagnostic.severity === 'error'
      ? vscode.DiagnosticSeverity.Error
      : diagnostic.severity === 'warning'
        ? vscode.DiagnosticSeverity.Warning
        : vscode.DiagnosticSeverity.Information;

  let range = new vscode.Range(0, 0, 0, 0);
  const text = readFile(absolutePath) ?? '';
  const anchored = rangeForAnchor(text, diagnostic.anchor);
  if (anchored) {
    range = new vscode.Range(
      toPosition(positionForOffset(text, anchored.start)),
      toPosition(positionForOffset(text, anchored.end))
    );
  }

  const result = new vscode.Diagnostic(range, `${diagnostic.message} (${diagnostic.code})`, severity);
  result.source = 'rovue';
  result.code = diagnostic.code;
  if (diagnostic.severity === 'info') result.tags = [vscode.DiagnosticTag.Unnecessary];
  return result;
}

function toPosition(position: { line: number; character: number }): vscode.Position {
  return new vscode.Position(position.line, position.character);
}

function readFile(filePath: string): string | undefined {
  try {
    return fs.readFileSync(filePath, 'utf8');
  } catch {
    return undefined;
  }
}
