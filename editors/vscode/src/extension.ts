import * as path from 'path';
import * as vscode from 'vscode';
import { RovueCli } from './cli';
import { discoverRovueProjects, WorkspaceConfig } from './config';
import { RovueExplorer } from './explorer';
import { RovuePropertyEditor } from './propertyEditor';
import { RovueNode } from './model';
import { serveRootFor, shouldOpenScript } from './logic';
import { RovueGitDecorationProvider } from './gitDecorations';
import { RovueServerManager } from './serverManager';
import { RovueLanguageFeatures } from './languageFeatures';
import {
  fetchLatestManifest,
  installCli,
  installPlugin,
  isNewerVersion,
  managedCliPath,
  probeCliVersion,
  readManagedCli,
  readManagedPlugin,
  ReleaseManifest,
  robloxPluginsDirectory,
  uninstallCli
} from './installer';
import { RovueSetupView } from './setupView';

let activeDisposables: vscode.Disposable[] = [];
let activeExplorer: RovueExplorer | undefined;
let activePropertyEditor: RovuePropertyEditor | undefined;
let activeServerManager: RovueServerManager | undefined;
let setupView: RovueSetupView | undefined;
let reactivateProject: (() => Promise<void>) | undefined;
let activationGeneration = 0;

export function activate(context: vscode.ExtensionContext): void {
  void vscode.commands.executeCommand('setContext', 'rovue.active', false);
  void vscode.commands.executeCommand('setContext', 'rovue.setupVisible', false);
  void vscode.commands.executeCommand('setContext', 'rovue.cliAvailable', false);
  void vscode.commands.executeCommand('setContext', 'rovue.cliManaged', false);
  void vscode.commands.executeCommand('setContext', 'rovue.cliUpdateAvailable', false);
  void vscode.commands.executeCommand('setContext', 'rovue.pluginUpdateAvailable', false);

  setupView = new RovueSetupView();
  context.subscriptions.push(vscode.window.registerTreeDataProvider('rovueSetup', setupView));

  const workspace = vscode.workspace.workspaceFolders?.[0];
  const gitDecorations = new RovueGitDecorationProvider();
  context.subscriptions.push(
    gitDecorations,
    vscode.window.registerFileDecorationProvider(gitDecorations)
  );

  registerStandaloneCommands(context);

  if (!workspace) {
    return;
  }

  const refresh = () => refreshProject(context);
  reactivateProject = refresh;
  void refresh();

  const configWatcher = vscode.workspace.createFileSystemWatcher(
    new vscode.RelativePattern(workspace, '**/rovue.yaml')
  );
  let configActivationScheduled = false;
  const scheduleProjectActivation = () => {
    if (configActivationScheduled) return;
    configActivationScheduled = true;
    setTimeout(() => {
      configActivationScheduled = false;
      void refresh();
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

async function refreshProject(context: vscode.ExtensionContext): Promise<void> {
  const generation = ++activationGeneration;
  const workspace = vscode.workspace.workspaceFolders?.[0];
  if (!workspace) {
    deactivateProject();
    return;
  }

  // Discover projects anywhere in the workspace, not only at its root, so a
  // folder that contains several Rovue projects still activates.
  const projectDirs = discoverRovueProjects(workspace);
  if (projectDirs.length === 0) {
    deactivateProject();
    return;
  }

  const configs = projectDirs.map((dir) => new WorkspaceConfig(workspace, dir));
  deactivateProject();

  // Several projects below one folder are served together: the CLI merges
  // every `rovue.yaml` under the directory it runs in. Starting the server in
  // the first discovered project served only that one, so the other projects
  // never synced and Push/Pull touched a single project.
  const serveConfig = new WorkspaceConfig(workspace, serveRootFor(workspace.uri.fsPath, projectDirs));

  const cli = makeCli(configs[0].root, context);
  let resolved: string | undefined;
  try {
    resolved = await cli.resolveExecutable();
  } catch {
    resolved = undefined;
  }
  if (generation !== activationGeneration) return;

  // The release check must never delay opening the project: GitHub is slow or
  // unreachable often enough that awaiting it here left the explorer empty for
  // the length of a network timeout. The project opens with what is local, and
  // the update commands appear when the manifest arrives.
  const manifestPromise = fetchLatestManifest();
  const managed = readManagedCli(context);
  const plugin = readManagedPlugin(context);

  if (!resolved) {
    await publishCliContext(context, undefined, {
      available: false,
      managed: false,
      updateAvailable: false
    });
    await vscode.commands.executeCommand('setContext', 'rovue.setupVisible', true);
    setupView?.update({ pluginVersion: plugin?.version });
    void manifestPromise.then((manifest) => {
      if (!manifest || generation !== activationGeneration) return;
      setupView?.update({ latestVersion: manifest.version, pluginVersion: plugin?.version });
      void publishCliContext(context, manifest, {
        available: false,
        managed: false,
        updateAvailable: false
      });
    });
    return;
  }

  const version = await probeCliVersion(resolved);
  if (generation !== activationGeneration) return;

  const isManaged = samePath(resolved, managedCliPath(context));
  await publishCliContext(context, undefined, {
    available: true,
    managed: isManaged,
    updateAvailable: false
  });
  await vscode.commands.executeCommand('setContext', 'rovue.setupVisible', false);
  setupView?.update({ pluginVersion: plugin?.version });

  void manifestPromise.then((manifest) => {
    if (!manifest || generation !== activationGeneration) return;
    setupView?.update({ latestVersion: manifest.version, pluginVersion: plugin?.version });
    void publishCliContext(context, manifest, {
      available: true,
      managed: isManaged,
      updateAvailable:
        isManaged && isNewerVersion(manifest.version, managed?.version ?? version ?? '0.0.0')
    });
  });

  await initializeRovueProject(context, configs, serveConfig, (cwd) => makeCli(cwd, context));
}

async function publishCliContext(
  context: vscode.ExtensionContext,
  manifest: ReleaseManifest | undefined,
  status: { available: boolean; managed: boolean; updateAvailable: boolean }
): Promise<void> {
  await vscode.commands.executeCommand('setContext', 'rovue.cliAvailable', status.available);
  await vscode.commands.executeCommand('setContext', 'rovue.cliManaged', status.managed);
  await vscode.commands.executeCommand(
    'setContext',
    'rovue.cliUpdateAvailable',
    status.updateAvailable
  );

  const plugin = readManagedPlugin(context);
  const pluginUpdate =
    !!plugin && !!manifest && isNewerVersion(manifest.version, plugin.version);
  await vscode.commands.executeCommand('setContext', 'rovue.pluginUpdateAvailable', pluginUpdate);
}

function registerStandaloneCommands(context: vscode.ExtensionContext): void {
  context.subscriptions.push(
    vscode.commands.registerCommand('rovue.init', async () => {
      const workspace = vscode.workspace.workspaceFolders?.[0];
      if (!workspace) {
        void vscode.window.showWarningMessage('Open a folder before initializing a Rovue project.');
        return;
      }
      const executable = makeCli(workspace.uri.fsPath, context);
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
      await reactivateProject?.();
    }),
    vscode.commands.registerCommand('rovue.installCli', () => installManagedCli(context)),
    vscode.commands.registerCommand('rovue.updateCli', () => installManagedCli(context)),
    vscode.commands.registerCommand('rovue.uninstallCli', () => uninstallManagedCli(context)),
    vscode.commands.registerCommand('rovue.installPlugin', () => installStudioPlugin(context)),
    vscode.commands.registerCommand('rovue.refresh', () => activeExplorer?.refresh()),
    vscode.commands.registerCommand('rovue.help', () =>
      vscode.env.openExternal(vscode.Uri.parse('https://github.com/furymob-git/rovue#readme'))
    ),
    vscode.commands.registerCommand('rovue.selectNode', async (node: RovueNode) => {
      if (activeExplorer?.isPickingPasteTarget()) {
        await activeExplorer.pastePickedNode(node);
        return;
      }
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

async function installManagedCli(context: vscode.ExtensionContext): Promise<void> {
  const manifest = await vscode.window.withProgress(
    {
      location: vscode.ProgressLocation.Notification,
      title: 'Rovue: Checking the latest release',
      cancellable: false
    },
    () => fetchLatestManifest()
  );
  if (!manifest) {
    void vscode.window.showErrorMessage(
      'Rovue: Could not read the latest release. Check your connection, or set rovue.githubToken for a private repository.'
    );
    return;
  }

  try {
    const installed = await vscode.window.withProgress(
      {
        location: vscode.ProgressLocation.Notification,
        title: 'Rovue: Installing CLI',
        cancellable: false
      },
      (progress) =>
        installCli(context, manifest, (message) => progress.report({ message }))
    );
    void vscode.window.showInformationMessage(`✓ Rovue CLI ${installed.version} installed.`);
    await reactivateProject?.();
  } catch (error) {
    void vscode.window.showErrorMessage(
      `Rovue: ${error instanceof Error ? error.message : String(error)}`
    );
  }
}

async function uninstallManagedCli(context: vscode.ExtensionContext): Promise<void> {
  const answer = await vscode.window.showWarningMessage(
    'Remove the Rovue CLI installed by this extension? A custom executable is left untouched.',
    { modal: true },
    'Remove'
  );
  if (answer !== 'Remove') return;

  try {
    await uninstallCli(context);
    void vscode.window.showInformationMessage('Rovue CLI removed.');
  } catch (error) {
    void vscode.window.showErrorMessage(
      `Rovue: ${error instanceof Error ? error.message : String(error)}`
    );
  }
  await reactivateProject?.();
}

async function installStudioPlugin(context: vscode.ExtensionContext): Promise<void> {
  const directory = robloxPluginsDirectory();
  if (!directory) {
    void vscode.window.showErrorMessage(
      'Rovue: The Roblox plugin folder is not known on this platform. Download the .rbxm from the release page.'
    );
    return;
  }

  const manifest = await vscode.window.withProgress(
    {
      location: vscode.ProgressLocation.Notification,
      title: 'Rovue: Checking the latest release',
      cancellable: false
    },
    () => fetchLatestManifest()
  );
  if (!manifest) {
    void vscode.window.showErrorMessage(
      'Rovue: Could not read the latest release. Check your connection, or set rovue.githubToken for a private repository.'
    );
    return;
  }

  try {
    const installed = await vscode.window.withProgress(
      {
        location: vscode.ProgressLocation.Notification,
        title: 'Rovue: Installing the Roblox Studio plugin',
        cancellable: false
      },
      (progress) =>
        installPlugin(context, manifest, (message) => progress.report({ message }))
    );
    void vscode.window.showInformationMessage(
      `✓ Rovue plugin ${installed.version} installed in ${path.dirname(installed.path)}. Restart Roblox Studio to load it.`
    );
    await reactivateProject?.();
  } catch (error) {
    void vscode.window.showErrorMessage(
      `Rovue: ${error instanceof Error ? error.message : String(error)}`
    );
  }
}

function makeCli(cwd: string, context: vscode.ExtensionContext): RovueCli {
  return new RovueCli({
    cwd,
    executable: configuredExecutable(),
    managedExecutable: managedCliPath(context)
  });
}

async function initializeRovueProject(
  context: vscode.ExtensionContext,
  configs: WorkspaceConfig[],
  serveConfig: WorkspaceConfig,
  cliFor: (cwd: string) => RovueCli
): Promise<void> {
  const cli = cliFor(configs[0].root);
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

  const explorer = new RovueExplorer(configs, cliFor, info);
  const propertyEditor = new RovuePropertyEditor(cliFor, explorer, context.extensionUri);
  // The server and the Push/Pull commands run where the projects live: the
  // merged workspace root for several projects, the project itself for one.
  const serverManager = new RovueServerManager(
    serveConfig,
    cliFor(serveConfig.root),
    () => explorer.refresh()
  );
  const treeView = vscode.window.createTreeView('rovueExplorer', {
    treeDataProvider: explorer,
    dragAndDropController: explorer,
    canSelectMany: true,
    showCollapseAll: true
  });
  explorer.attachTreeView(treeView);
  const commandTarget = (node?: RovueNode): RovueNode | undefined =>
    node ?? treeView.selection[0] ?? explorer.getSelectedNode();
  activeExplorer = explorer;
  activePropertyEditor = propertyEditor;
  activeServerManager = serverManager;

  // `rovue.yaml`/`meta.yaml` completion and diagnostics exist only inside an
  // active project: registering them here is what keeps them out of a folder
  // that is not a Rovue project at all.
  const languageFeatures = new RovueLanguageFeatures(configs, cliFor);

  const projectDisposables: vscode.Disposable[] = [
    serverManager,
    explorer,
    languageFeatures,
    treeView,
    vscode.window.registerWebviewViewProvider('rovuePropertyEditor', propertyEditor, {
      webviewOptions: { retainContextWhenHidden: true }
    }),
    treeView.onDidChangeSelection((event) => {
      // Project roots are containers, not instances, and have no schema of
      // their own; a multi-selection of instances compares what they share.
      const nodes = event.selection.filter((node) => !node.isProjectRoot);
      explorer.select(nodes[0]);
      propertyEditor.setNodes(nodes);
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
    vscode.commands.registerCommand('rovue.createInstance', (node?: RovueNode) =>
      explorer.createInstance(node ?? treeView.selection[0])
    ),
    vscode.commands.registerCommand('rovue.insertModel', (node?: RovueNode) =>
      explorer.insertModel(node ?? treeView.selection[0])
    ),
    vscode.commands.registerCommand('rovue.renameInstance', (node?: RovueNode) => {
      const target = commandTarget(node);
      if (target) void explorer.renameInstance(target);
    }),
    vscode.commands.registerCommand('rovue.moveInstance', (node?: RovueNode) => {
      const target = commandTarget(node);
      if (target) void explorer.moveInstance(target);
    }),
    vscode.commands.registerCommand('rovue.deleteInstance', (node?: RovueNode) => {
      const target = commandTarget(node);
      if (target) void explorer.deleteInstance(target);
    }),
    vscode.commands.registerCommand('rovue.cutInstance', (node?: RovueNode) => {
      const target = commandTarget(node);
      if (target) explorer.cutInstance(target);
    }),
    vscode.commands.registerCommand('rovue.copyInstance', (node?: RovueNode) => {
      const target = commandTarget(node);
      if (target) explorer.copyInstance(target);
    }),
    vscode.commands.registerCommand('rovue.pasteInto', (node?: RovueNode) => {
      const target = commandTarget(node);
      if (target) void explorer.pasteInto(target);
    }),
    vscode.commands.registerCommand('rovue.pasteIntoPick', () => explorer.startPastePick()),
    vscode.commands.registerCommand('rovue.duplicateInstance', (node?: RovueNode) => {
      const target = commandTarget(node);
      if (target) void explorer.duplicateInstance(target);
    }),
    vscode.commands.registerCommand('rovue.copyRelativePath', (node?: RovueNode) => {
      const target = commandTarget(node);
      if (target) explorer.copyPath(target, false);
    }),
    vscode.commands.registerCommand('rovue.copyAbsolutePath', (node?: RovueNode) => {
      const target = commandTarget(node);
      if (target) explorer.copyPath(target, true);
    }),
    vscode.commands.registerCommand('rovue.groupAsModel', (node?: RovueNode) => {
      const target = commandTarget(node);
      if (target) void explorer.groupSelection(target, 'Model');
    }),
    vscode.commands.registerCommand('rovue.groupAsFolder', (node?: RovueNode) => {
      const target = commandTarget(node);
      if (target) void explorer.groupSelection(target, 'Folder');
    }),
    vscode.commands.registerCommand('rovue.ungroupInstance', (node?: RovueNode) => {
      const target = commandTarget(node);
      if (target) void explorer.ungroupInstance(target);
    }),
    vscode.commands.registerCommand('rovue.exportModel', (node?: RovueNode) => {
      const target = commandTarget(node);
      if (target) void explorer.exportInstance(target, false);
    }),
    vscode.commands.registerCommand('rovue.exportModelXml', (node?: RovueNode) => {
      const target = commandTarget(node);
      if (target) void explorer.exportInstance(target, true);
    }),
    vscode.commands.registerCommand('rovue.revealInExplorer', (node?: RovueNode) => {
      const target = commandTarget(node);
      if (target) explorer.reveal(target, false);
    }),
    vscode.commands.registerCommand('rovue.revealInOSExplorer', (node?: RovueNode) => {
      const target = commandTarget(node);
      if (target) explorer.reveal(target, true);
    }),
    vscode.commands.registerCommand('rovue.selectParent', (node?: RovueNode) => {
      const target = commandTarget(node);
      if (target) void explorer.selectParent(target);
    }),
    vscode.commands.registerCommand('rovue.selectChildren', (node?: RovueNode) => {
      const target = commandTarget(node);
      if (target) void explorer.selectChildren(target);
    }),
    vscode.commands.registerCommand('rovue.expandAll', () => explorer.expandAll()),
    vscode.commands.registerCommand('rovue.collapseAll', () => explorer.collapseAll()),
    explorer.onDidChangeTreeData(() => propertyEditor.refresh()),
    vscode.workspace.onDidChangeConfiguration((event) => {
      if (event.affectsConfiguration('rovue.showClassNames')) explorer.refresh();
      if (event.affectsConfiguration('rovue.hideEmptyLockedProperties')) propertyEditor.refresh();
      if (event.affectsConfiguration('rovue.showHiddenProperties')) propertyEditor.refresh();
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
  void vscode.commands.executeCommand('setContext', 'rovue.setupVisible', false);
}

function configuredExecutable(): string | undefined {
  const value = vscode.workspace.getConfiguration('rovue').get<string>('executablePath');
  return value?.trim() || undefined;
}

function samePath(left: string, right: string): boolean {
  const normalize = (value: string): string =>
    process.platform === 'win32' || process.platform === 'darwin'
      ? path.resolve(value).toLowerCase()
      : path.resolve(value);
  return normalize(left) === normalize(right);
}
