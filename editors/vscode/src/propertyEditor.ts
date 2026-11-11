import * as vscode from 'vscode';
import * as fs from 'fs';
import * as path from 'path';
import * as crypto from 'crypto';
import { RovueCli } from './cli';
import { MetaResponse, RovueNode, SchemaResponse, toWebviewNode } from './model';
import { RovueExplorer } from './explorer';
import { isOpenableComponent } from './logic';

export class RovuePropertyEditor implements vscode.WebviewViewProvider {
  private view?: vscode.WebviewView;
  private node?: RovueNode;
  private instancePick?: { node: RovueNode; key: string };
  private propertyUpdateQueue: Promise<void> = Promise.resolve();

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
      if (message.type === 'pickInstance' && this.node && message.key) {
        if (message.key === 'Parent') {
          this.explorer.startParentPick(this.node);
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
      if (message.type === 'openComponent' && this.node && typeof message.file === 'string' && isOpenableComponent(message.file)) {
        const filePath = path.join(this.explorer.fsPath(this.node), message.file);
        if (fs.existsSync(filePath)) {
          await vscode.commands.executeCommand('vscode.open', vscode.Uri.file(filePath));
        }
      }
      if (message.type === 'set' && message.key && this.node) {
        await this.updateProperty(this.node, message.key, serializeValue(message.value));
      }
      if (message.type === 'updateTags' && this.node && Array.isArray(message.tags)) {
        await this.updateProperty(this.node, 'Tags', JSON.stringify(message.tags));
      }
      if (message.type === 'updateAttributes' && this.node && message.attributes) {
        await this.updateProperty(this.node, 'Attributes', JSON.stringify(message.attributes));
      }
      if (message.type === 'setAttribute' && this.node && message.name) {
        await this.setAttribute(this.node, message.name, serializeValue(message.value));
      }
      if (message.type === 'deleteAttribute' && this.node && message.name) {
        await this.deleteAttribute(this.node, message.name);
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
        if (this.node === node) await this.render();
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
        if (this.node === node) await this.render();
      })
      .catch((error) => {
        void vscode.window.showErrorMessage(`Rovue: ${error instanceof Error ? error.message : String(error)}`);
      });
    await this.propertyUpdateQueue;
  }

  public setNode(node?: RovueNode): void {
    this.node = node;
    void this.render();
  }

  public refresh(): void {
    void this.render();
  }

  public startInstancePropertyPick(key: string): void {
    if (!this.node) return;
    this.instancePick = { node: this.node, key };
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

    await this.updateProperty(pick.node, pick.key, this.explorer.workspaceRelativePath(target));
    return true;
  }

  private async updateProperty(node: RovueNode, key: string, value: string): Promise<void> {
    this.propertyUpdateQueue = this.propertyUpdateQueue
      .catch(() => undefined)
      .then(async () => {
        await this.cliForNode(node).runJson(['set', this.explorer.fsPath(node), `--${key}`, value]);
        // A `Name` edit can renumber duplicate sibling folders, so the parent
        // list — not only this item — is what has to be re-read from disk.
        this.explorer.refresh(node.parent || node);
        if (this.node === node) await this.render();
      })
      .catch((error) => {
        void vscode.window.showErrorMessage(`Rovue: ${error instanceof Error ? error.message : String(error)}`);
      });
    await this.propertyUpdateQueue;
  }

  private async render(): Promise<void> {
    if (!this.view) return;
    if (!this.node) {
      await this.view.webview.postMessage({ type: 'empty' });
      return;
    }

    try {
      const nodePath = this.explorer.fsPath(this.node);
      const cli = this.cliForNode(this.node);
      const schema = await cli.runJson<SchemaResponse>(['get', nodePath, '--schema']);
      const meta = await cli.runJson<MetaResponse>(['get', nodePath, '--all']);
      const components = ['meta.yaml', 'init.luau']
        .filter((fileName) => fs.existsSync(path.join(nodePath, fileName)));
      await this.view.webview.postMessage({ type: 'data', node: toWebviewNode(this.node), schema, meta, components });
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
