import * as vscode from 'vscode';
import * as fs from 'fs';
import * as path from 'path';
import * as crypto from 'crypto';
import { RovueCli } from './cli';
import { MetaResponse, RovueNode, SchemaResponse, toWebviewNode } from './model';
import { combineSelections, MAX_SHARED_SELECTION, SelectionEntry, selectionLabel } from './selection';
import { RovueExplorer } from './explorer';
import { isOpenableComponent } from './logic';

export class RovuePropertyEditor implements vscode.WebviewViewProvider {
  private view?: vscode.WebviewView;
  private nodes: RovueNode[] = [];
  private instancePick?: { node: RovueNode; key: string };
  private propertyUpdateQueue: Promise<void> = Promise.resolve();

  private singleNode(): RovueNode | undefined {
    return this.nodes.length === 1 ? this.nodes[0] : undefined;
  }

  public constructor(
    private readonly cliFor: (cwd: string) => RovueCli,
    private readonly explorer: RovueExplorer,
    private readonly extensionUri?: vscode.Uri
  ) {}

  private cliForNode(node: RovueNode): RovueCli {
    return this.cliFor(this.explorer.projectRootFor(node));
  }

  public resolveWebviewView(view: vscode.WebviewView): void {
    this.view = view;
    const resourcesRoot = this.extensionUri
      ? vscode.Uri.joinPath(this.extensionUri, 'resources')
      : vscode.Uri.file(path.join(__dirname, '..', 'resources'));

    view.webview.options = {
      enableScripts: true,
      localResourceRoots: [resourcesRoot],
    };
    view.webview.html = this.html(view.webview);
    view.webview.onDidReceiveMessage(async (message: {
      type: string;
      key?: string;
      value?: unknown;
      file?: string;
      tags?: string[];
      attributes?: Record<string, unknown>;
      name?: string;
    }) => {
      if (message.type === 'ready') await this.render();
      if (message.type === 'pickInstance' && this.singleNode() && message.key) {
        if (message.key === 'Parent') {
          this.explorer.startParentPick(this.singleNode()!);
        } else {
          this.startInstancePropertyPick(message.key);
        }
        return;
      }
      if (message.type === 'cancelInstancePick') {
        this.cancelInstancePick();
        await this.render();
        return;
      }
      if (message.type === 'openComponent' && this.singleNode() && typeof message.file === 'string' && isOpenableComponent(message.file)) {
        const filePath = path.join(this.explorer.fsPath(this.singleNode()!), message.file);
        if (fs.existsSync(filePath)) {
          await vscode.commands.executeCommand('vscode.open', vscode.Uri.file(filePath));
        }
      }
      if (message.type === 'set' && message.key && this.nodes.length > 0) {
        await this.updateProperties(this.nodes.slice(), message.key, serializeValue(message.value));
      }
      if (message.type === 'updateTags' && this.singleNode() && Array.isArray(message.tags)) {
        await this.updateProperties([this.singleNode()!], 'Tags', JSON.stringify(message.tags));
      }
      if (message.type === 'updateAttributes' && this.singleNode() && message.attributes) {
        await this.updateProperties([this.singleNode()!], 'Attributes', JSON.stringify(message.attributes));
      }
      if (message.type === 'setAttribute' && this.singleNode() && message.name) {
        await this.setAttribute(this.singleNode()!, message.name, serializeValue(message.value));
      }
      if (message.type === 'deleteAttribute' && this.singleNode() && message.name) {
        await this.deleteAttribute(this.singleNode()!, message.name);
      }
    });
    void this.render();
  }

  private async setAttribute(node: RovueNode, name: string, value: string): Promise<void> {
    this.propertyUpdateQueue = this.propertyUpdateQueue
      .catch(() => undefined)
      .then(async () => {
        await this.cliForNode(node).runJson(['set', this.explorer.fsPath(node), '-a', name, value]);
        this.explorer.refresh(node.parent || node);
        if (this.selectionIs([node])) await this.render();
      })
      .catch((error) => {
        void vscode.window.showErrorMessage(`Rovue: ${error instanceof Error ? error.message : String(error)}`);
      });
    await this.propertyUpdateQueue;
  }

  private async deleteAttribute(node: RovueNode, name: string): Promise<void> {
    this.propertyUpdateQueue = this.propertyUpdateQueue
      .catch(() => undefined)
      .then(async () => {
        await this.cliForNode(node).runJson(['reset', this.explorer.fsPath(node), '-a', name]);
        this.explorer.refresh(node.parent || node);
        if (this.selectionIs([node])) await this.render();
      })
      .catch((error) => {
        void vscode.window.showErrorMessage(`Rovue: ${error instanceof Error ? error.message : String(error)}`);
      });
    await this.propertyUpdateQueue;
  }

  public setNodes(nodes?: RovueNode[]): void {
    this.nodes = nodes ?? [];
    void this.render();
  }

  public setNode(node?: RovueNode): void {
    this.setNodes(node ? [node] : []);
  }

  public refresh(): void {
    void this.render();
  }

  public startInstancePropertyPick(key: string): void {
    const node = this.singleNode();
    if (!node) return;
    this.instancePick = { node, key };
    void vscode.window.showInformationMessage(`Select an instance for ${key} in the Rovue Explorer.`);
  }

  public isPickingInstance(): boolean {
    return this.instancePick !== undefined;
  }

  public cancelInstancePick(): void {
    this.instancePick = undefined;
    this.explorer.cancelParentPick();
  }

  public async applyPickedInstance(target: RovueNode): Promise<boolean> {
    const pick = this.instancePick;
    this.instancePick = undefined;
    if (!pick) return false;

    await this.updateProperties([pick.node], pick.key, this.explorer.workspaceRelativePath(target));
    return true;
  }

  /**
   * Write one property to every selected instance. The queue keeps rapid edits
   * from interleaving their CLI runs, and the first instance that rejects the
   * value stops the loop so the panel never reports a partial success.
   */
  private async updateProperties(nodes: RovueNode[], key: string, value: string): Promise<void> {
    this.propertyUpdateQueue = this.propertyUpdateQueue
      .catch(() => undefined)
      .then(async () => {
        for (const node of nodes) {
          await this.cliForNode(node).runJson(['set', this.explorer.fsPath(node), `--${key}`, value]);
          // A `Name` edit can renumber duplicate sibling folders, so the parent
          // list — not only this item — is what has to be re-read from disk.
          this.explorer.refresh(node.parent || node);
        }
        if (this.selectionIs(nodes)) await this.render();
      })
      .catch((error) => {
        void vscode.window.showErrorMessage(`Rovue: ${error instanceof Error ? error.message : String(error)}`);
      });
    await this.propertyUpdateQueue;
  }

  /** True when `nodes` is still what the explorer has selected. */
  private selectionIs(nodes: RovueNode[]): boolean {
    return (
      this.nodes.length === nodes.length &&
      this.nodes.every((node, index) => node.id === nodes[index].id)
    );
  }

  private async render(): Promise<void> {
    if (!this.view) return;
    const nodes = this.nodes;
    if (nodes.length === 0) {
      await this.view.webview.postMessage({ type: 'empty' });
      return;
    }
    if (nodes.length > MAX_SHARED_SELECTION) {
      await this.view.webview.postMessage({
        type: 'empty',
        message: `Select ${MAX_SHARED_SELECTION} instances or fewer to compare their properties.`
      });
      return;
    }

    try {
      const settings = {
        // The panel follows the same rule as Studio's General tab: a read-only
        // row with nothing in it (Mass, ExtentsSize, ...) is noise, not
        // information. The schema still lists those rows, so the decision is
        // made here where the setting lives.
        hideEmptyLockedProperties: vscode.workspace
          .getConfiguration('rovue')
          .get<boolean>('hideEmptyLockedProperties', true),
        // Studio's General tab omits rows it considers hidden (`FormFactor`).
        // Rovue stores them so a push stays lossless, but the panel hides them
        // too unless the user asks to see them.
        showHiddenProperties: vscode.workspace
          .getConfiguration('rovue')
          .get<boolean>('showHiddenProperties', false)
      };
      if (nodes.length === 1) {
        const node = nodes[0];
        const nodePath = this.explorer.fsPath(node);
        const cli = this.cliForNode(node);
        const schema = await cli.runJson<SchemaResponse>(['get', nodePath, '--schema']);
        const meta = await cli.runJson<MetaResponse>(['get', nodePath, '--all']);
        const components = ['meta.yaml', 'init.luau']
          .filter((fileName) => fs.existsSync(path.join(nodePath, fileName)));
        // The selection can change while the CLI is running; never overwrite a
        // newer selection's panel with this older answer.
        if (!this.selectionIs(nodes)) return;
        await this.view.webview.postMessage({ type: 'data', node: toWebviewNode(node), schema, meta, components, settings });
        return;
      }

      const entries = await Promise.all(
        nodes.map(async (node): Promise<SelectionEntry> => {
          const nodePath = this.explorer.fsPath(node);
          const cli = this.cliForNode(node);
          const [schema, meta] = await Promise.all([
            cli.runJson<SchemaResponse>(['get', nodePath, '--schema']),
            cli.runJson<MetaResponse>(['get', nodePath, '--all'])
          ]);
          return { node, schema, meta };
        })
      );
      if (!this.selectionIs(nodes)) return;
      const combined = combineSelections(entries);
      await this.view.webview.postMessage({
        type: 'data',
        node: toWebviewNode(nodes[0]),
        selectionCount: nodes.length,
        selectionLabel: selectionLabel(entries),
        schema: combined.schema,
        meta: combined.meta,
        components: [],
        settings
      });
    } catch (error) {
      await this.view.webview.postMessage({ type: 'error', message: error instanceof Error ? error.message : String(error) });
    }
  }

  private html(webview: vscode.Webview): string {
    const candidates = [
      this.extensionUri ? path.join(this.extensionUri.fsPath, 'resources', 'property-editor') : '',
      path.join(__dirname, '..', 'resources', 'property-editor'),
      path.join(__dirname, 'resources', 'property-editor'),
    ].filter(Boolean);

    for (const dir of candidates) {
      const indexPath = path.join(dir, 'index.html');
      const stylePath = path.join(dir, 'styles.css');
      const scriptPath = path.join(dir, 'script.js');

      if (fs.existsSync(indexPath) && fs.existsSync(stylePath) && fs.existsSync(scriptPath)) {
        const styleUri = webview.asWebviewUri(vscode.Uri.file(stylePath));
        const scriptUri = webview.asWebviewUri(vscode.Uri.file(scriptPath));
        const nonce = crypto.randomBytes(16).toString('base64').replace(/[^A-Za-z0-9+/]/g, '');
        const csp = `<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src ${webview.cspSource}; script-src 'nonce-${nonce}'; img-src ${webview.cspSource}; font-src ${webview.cspSource};">`;
        const content = fs.readFileSync(indexPath, 'utf-8');
        return content
          .replace('{{STYLE_URI}}', styleUri.toString())
          .replace('{{SCRIPT_URI}}', `${scriptUri.toString()}" nonce="${nonce}`)
          .replace('</head>', `${csp}</head>`);
      }
    }
    return `<!doctype html><html><body><p>Error: resources/property-editor files not found.</p></body></html>`;
  }
}

function serializeValue(value: unknown): string {
  if (typeof value === 'string') return value;
  if (typeof value === 'boolean') return value ? 'true' : 'false';
  if (typeof value === 'number') return String(value);
  return JSON.stringify(value);
}
