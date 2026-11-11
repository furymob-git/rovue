import * as vscode from 'vscode';
import { robloxPluginsDirectory } from './installer';

export interface SetupState {
  /** The newest release, when GitHub answered. */
  latestVersion?: string;
  /** The version of the plugin already in Roblox's Plugins folder. */
  pluginVersion?: string;
}

/**
 * The view shown when no usable CLI is installed. It is the entry point for
 * installing one, instead of leaving the extension inert with an error toast.
 */
export class RovueSetupView implements vscode.TreeDataProvider<vscode.TreeItem> {
  private readonly changeEmitter = new vscode.EventEmitter<void>();
  public readonly onDidChangeTreeData = this.changeEmitter.event;
  private state: SetupState = {};

  public update(state: SetupState): void {
    this.state = state;
    this.changeEmitter.fire();
  }

  public refresh(): void {
    this.changeEmitter.fire();
  }

  public getTreeItem(element: vscode.TreeItem): vscode.TreeItem {
    return element;
  }

  public getChildren(): vscode.TreeItem[] {
    const items: vscode.TreeItem[] = [];

    const cli = new vscode.TreeItem(
      this.state.latestVersion
        ? `Install Rovue CLI v${this.state.latestVersion}`
        : 'Install Rovue CLI',
      vscode.TreeItemCollapsibleState.None
    );
    cli.iconPath = new vscode.ThemeIcon('cloud-download');
    cli.command = { command: 'rovue.installCli', title: 'Install Rovue CLI' };
    cli.tooltip = 'Download the release for this machine, verify its checksum and use it.';
    items.push(cli);

    const existing = new vscode.TreeItem(
      'Use an Existing Executable…',
      vscode.TreeItemCollapsibleState.None
    );
    existing.iconPath = new vscode.ThemeIcon('folder-opened');
    existing.command = { command: 'rovue.setExecutable', title: 'Select Executable' };
    items.push(existing);

    if (robloxPluginsDirectory()) {
      const installed = this.state.pluginVersion;
      const plugin = new vscode.TreeItem(
        installed ? `Update Roblox Studio Plugin (${installed})` : 'Install Roblox Studio Plugin',
        vscode.TreeItemCollapsibleState.None
      );
      plugin.iconPath = new vscode.ThemeIcon('extensions');
      plugin.command = { command: 'rovue.installPlugin', title: 'Install Roblox Studio plugin' };
      plugin.tooltip = 'Copy the plugin published with this release into Roblox’s Plugins folder.';
      items.push(plugin);
    }

    return items;
  }
}
