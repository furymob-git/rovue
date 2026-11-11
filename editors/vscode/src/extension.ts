import * as vscode from 'vscode';
import { RovueCli } from './cli';
import { discoverRovueProjects, WorkspaceConfig } from './config';
import { RovueExplorer } from './explorer';
import { RovuePropertyEditor } from './propertyEditor';
import { RovueNode } from './model';
import { shouldOpenScript } from './logic';
import { RovueGitDecorationProvider } from './gitDecorations';
import { RovueServerManager } from './serverManager';
import { RovueLanguageFeatures } from './languageFeatures';

let activeDisposables: vscode.Disposable[] = [];
let activeExplorer: RovueExplorer | undefined;
let activePropertyEditor: RovuePropertyEditor | undefined;
let activeServerManager: RovueServerManager | undefined;

export function activate(context: vscode.ExtensionContext): void {
  const workspace = vscode.workspace.workspaceFolders?.[0];
  if (!workspace) {
    registerStandaloneCommands(context);
    return;
  }

  const gitDecorations = new RovueGitDecorationProvider();
  context.subscriptions.push(
    gitDecorations,
    vscode.window.registerFileDecorationProvider(gitDecorations)
  );

  registerStandaloneCommands(context);
  const activateProject = () => {
    // Discover projects anywhere in the workspace, not only at its root, so a
    // folder that contains several Rovue projects still activates.
    const projectDirs = discoverRovueProjects(workspace);
    if (projectDirs.length === 0) {
      deactivateProject();
      void vscode.commands.executeCommand('setContext', 'rovue.active', false);
      return;
    }
    activateRovueProject(context, projectDirs.map((dir) => new WorkspaceConfig(workspace, dir)));
  };

  activateProject();
  const configWatcher = vscode.workspace.createFileSystemWatcher(new vscode.RelativePattern(workspace, '**/rovue.yaml'));
  let configActivationScheduled = false;
  const scheduleProjectActivation = () => {
    if (configActivationScheduled) return;
    configActivationScheduled = true;
    setTimeout(() => {
      configActivationScheduled = false;
      activateProject();
    }, 150);
  };
  context.subscriptions.push(
    configWatcher,
    configWatcher.onDidCreate(scheduleProjectActivation),
    configWatcher.onDidChange(scheduleProjectActivation),
    configWatcher.onDidDelete(() => deactivateProject())
  );
}

export function deactivate(): void {
  deactivateProject();
}

function registerStandaloneCommands(context: vscode.ExtensionContext): void {
  context.subscriptions.push(
    vscode.commands.registerCommand('rovue.init', async () => {
      const workspace = vscode.workspace.workspaceFolders?.[0];
      if (!workspace) {
        void vscode.window.showWarningMessage('Open a folder before initializing a Rovue project.');
        return;
      }
      const executable = new RovueCli({ cwd: workspace.uri.fsPath, executable: configuredExecutable() });
      try {
        await executable.runJson(['init']);
        void vscode.window.showInformationMessage('Rovue project initialized.');
      } catch (error) {
        void vscode.window.showErrorMessage(`Rovue: ${error instanceof Error ? error.message : String(error)}`);
      }
    }),
    vscode.commands.registerCommand('rovue.setExecutable', async () => {
      const selected = await vscode.window.showOpenDialog({
        canSelectFiles: true,
        canSelectFolders: false,
        canSelectMany: false,
        openLabel: 'Use Rovue executable',
        filters: process.platform === 'win32' ? { Executable: ['exe'] } : undefined
      });
      if (!selected?.[0]) return;
      await vscode.workspace.getConfiguration('rovue').update('executablePath', selected[0].fsPath, vscode.ConfigurationTarget.Workspace);
      void vscode.window.showInformationMessage(`Rovue executable set to ${selected[0].fsPath}`);
    }),
    vscode.commands.registerCommand('rovue.refresh', () => activeExplorer?.refresh()),
    vscode.commands.registerCommand('rovue.help', () =>
      vscode.env.openExternal(vscode.Uri.parse('https://github.com/furymob-git/rovue#readme'))
    ),
    vscode.commands.registerCommand('rovue.selectNode', async (node: RovueNode) => {
      if (activePropertyEditor?.isPickingInstance()) {
        const applied = await activePropertyEditor.applyPickedInstance(node);
        if (applied) return;
      }
      if (activeExplorer?.isPickingParent()) {
        const moved = await activeExplorer.movePickedNode(node);
        if (moved) {
          activeExplorer.select(moved);
          activePropertyEditor?.setNode(moved);
        } else {
          activePropertyEditor?.refresh();
        }
        return;
      }
      activeExplorer?.select(node);
      activePropertyEditor?.setNode(node);
      if (shouldOpenScript(node.className, node.hasInitScript === true)) {
        await vscode.commands.executeCommand('vscode.open', vscode.Uri.joinPath(vscode.Uri.parse(node.uri), 'init.luau'));
      }
    })
  );
}

function activateRovueProject(context: vscode.ExtensionContext, configs: WorkspaceConfig[]): void {
  deactivateProject();
  const primary = configs[0];
  const cli = new RovueCli({ cwd: primary.root, executable: configuredExecutable() });
  void initializeRovueProject(context, configs, cli);
}

async function initializeRovueProject(
  context: vscode.ExtensionContext,
  configs: WorkspaceConfig[],
  cli: RovueCli
): Promise<void> {
  const config = configs[0];
  let info: { classes: string[]; explorerOrders: ReadonlyMap<string, number> };
  try {
    const editorInfo = await cli.getEditorInfo();
    info = {
      classes: editorInfo.classes,
      explorerOrders: new Map(Object.entries(editorInfo.explorerOrders))
    };
  } catch (error) {
    void vscode.window.showErrorMessage(
      `Rovue: Could not load editor metadata. ${error instanceof Error ? error.message : String(error)}`
    );
    void vscode.commands.executeCommand('setContext', 'rovue.active', false);
    return;
  }

  const explorer = new RovueExplorer(
    configs,
    (cwd) => new RovueCli({ cwd, executable: configuredExecutable() }),
    info
  );
  const propertyEditor = new RovuePropertyEditor(
    (cwd) => new RovueCli({ cwd, executable: configuredExecutable() }),
    explorer,
    context.extensionUri
  );
  const serverManager = new RovueServerManager(config, cli, () => explorer.refresh());
  const treeView = vscode.window.createTreeView('rovueExplorer', {
    treeDataProvider: explorer,
    dragAndDropController: explorer,
    canSelectMany: true
  });
  explorer.attachTreeView(treeView);
  activeExplorer = explorer;
  activePropertyEditor = propertyEditor;
  activeServerManager = serverManager;

  // `rovue.yaml`/`meta.yaml` completion and diagnostics exist only inside an
  // active project: registering them here is what keeps them out of a folder
  // that is not a Rovue project at all.
  const languageFeatures = new RovueLanguageFeatures(
    configs,
    (cwd) => new RovueCli({ cwd, executable: configuredExecutable() })
  );

  const projectDisposables: vscode.Disposable[] = [
    serverManager,
    explorer,
    languageFeatures,
    treeView,
    vscode.window.registerWebviewViewProvider('rovuePropertyEditor', propertyEditor, {
      webviewOptions: { retainContextWhenHidden: true }
    }),
    vscode.commands.registerCommand('rovue.startServer', () => serverManager.startServer()),
    vscode.commands.registerCommand('rovue.stopServer', () => serverManager.stopServer()),
    vscode.commands.registerCommand('rovue.restartServer', () => serverManager.restartServer()),
    vscode.commands.registerCommand('rovue.push', () => serverManager.syncToStudio()),
    vscode.commands.registerCommand('rovue.pull', () => serverManager.syncToDisk()),
    vscode.commands.registerCommand('rovue.syncToStudio', () => serverManager.syncToStudio()),
    vscode.commands.registerCommand('rovue.syncToDisk', () => serverManager.syncToDisk()),
    vscode.commands.registerCommand('rovue.showServerMenu', () => serverManager.showServerMenu()),
    vscode.commands.registerCommand('rovue.showServerLogs', () => serverManager.showLogs()),
    vscode.commands.registerCommand('rovue.createInstance', (node?: RovueNode) => explorer.createInstance(node || explorer.getSelectedNode())),
    vscode.commands.registerCommand('rovue.renameInstance', (node?: RovueNode) => node && explorer.renameInstance(node)),
    vscode.commands.registerCommand('rovue.moveInstance', (node?: RovueNode) => node && explorer.moveInstance(node)),
    vscode.commands.registerCommand('rovue.deleteInstance', (node?: RovueNode) => node && explorer.deleteInstance(node)),
    vscode.commands.registerCommand('rovue.cutInstance', (node?: RovueNode) => node && explorer.cutInstance(node)),
    vscode.commands.registerCommand('rovue.copyInstance', (node?: RovueNode) => node && explorer.copyInstance(node)),
    vscode.commands.registerCommand('rovue.pasteInto', (node?: RovueNode) => node && explorer.pasteInto(node)),
    vscode.commands.registerCommand('rovue.duplicateInstance', (node?: RovueNode) => node && explorer.duplicateInstance(node)),
    vscode.commands.registerCommand('rovue.copyRelativePath', (node?: RovueNode) => node && explorer.copyPath(node, false)),
    vscode.commands.registerCommand('rovue.copyAbsolutePath', (node?: RovueNode) => node && explorer.copyPath(node, true)),
    vscode.commands.registerCommand('rovue.groupAsModel', (node?: RovueNode) => node && explorer.groupSelection(node, 'Model')),
    vscode.commands.registerCommand('rovue.groupAsFolder', (node?: RovueNode) => node && explorer.groupSelection(node, 'Folder')),
    vscode.commands.registerCommand('rovue.ungroupInstance', (node?: RovueNode) => node && explorer.ungroupInstance(node)),
    vscode.commands.registerCommand('rovue.exportModel', (node?: RovueNode) => node && explorer.exportInstance(node, false)),
    vscode.commands.registerCommand('rovue.exportModelXml', (node?: RovueNode) => node && explorer.exportInstance(node, true)),
    explorer.onDidChangeTreeData(() => propertyEditor.refresh()),
    vscode.workspace.onDidChangeConfiguration((event) => {
      if (event.affectsConfiguration('rovue.showClassNames')) explorer.refresh();
      if (event.affectsConfiguration('rovue.serverPort')) {
        serverManager.updateStatusBar();
        void serverManager.checkHealth();
      }
    })
  ];
  projectDisposables.push(...explorer.watch());
  activeDisposables = projectDisposables;
  context.subscriptions.push(...projectDisposables);
  void vscode.commands.executeCommand('setContext', 'rovue.active', true);
}

function deactivateProject(): void {
  for (const disposable of activeDisposables.splice(0)) disposable.dispose();
  activeExplorer = undefined;
  activePropertyEditor = undefined;
  activeServerManager = undefined;
  void vscode.commands.executeCommand('setContext', 'rovue.active', false);
}

function configuredExecutable(): string | undefined {
  const value = vscode.workspace.getConfiguration('rovue').get<string>('executablePath');
  return value?.trim() || undefined;
}
