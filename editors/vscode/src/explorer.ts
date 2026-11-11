import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import * as vscode from 'vscode';
import { RovueCli } from './cli';
import { WorkspaceConfig } from './config';
import { RovueNode } from './model';
import { RobloxIconManager } from './iconManager';
import { canMoveToParent, compareExplorerEntries, componentFileForDrag, decodeUriList, encodeUriList, isDirectoryType, isGroupClass, isProjectOwnedRoot, resolveRootLabel, shouldOpenScript, shouldShowSyncRoot, uniqueInstanceName, visibleDirectoryNames } from './logic';

type ClipboardMode = 'cut' | 'copy';

const META_FILE = 'meta.yaml';
const SCRIPT_FILE = 'init.luau';
const IGNORED = new Set(['.git', '.vscode', 'node_modules', 'target', META_FILE, SCRIPT_FILE, '.gitignore', 'rovue.yaml']);

export class RovueExplorer implements vscode.TreeDataProvider<RovueNode>, vscode.TreeDragAndDropController<RovueNode>, vscode.Disposable {
  private readonly changeEmitter = new vscode.EventEmitter<RovueNode | undefined | null | void>();
  public readonly onDidChangeTreeData = this.changeEmitter.event;
  public readonly dragMimeTypes = ['text/uri-list'];
  public readonly dropMimeTypes = ['text/uri-list'];
  private readonly roots: RovueNode[] = [];
  private selected?: RovueNode;
  private treeView?: vscode.TreeView<RovueNode>;
  private clipboard?: { mode: ClipboardMode; paths: string[] };
  private parentPickTarget?: RovueNode;
  private readonly explorerOrders: ReadonlyMap<string, number>;
  private readonly creatableClasses: readonly string[];
  private readonly icons = new RobloxIconManager();
  private readonly configs: readonly WorkspaceConfig[];
  private readonly cliFor: (cwd: string) => RovueCli;

  public constructor(
    configs: readonly WorkspaceConfig[],
    cliFor: (cwd: string) => RovueCli,
    editorInfo: { classes: readonly string[]; explorerOrders: ReadonlyMap<string, number> }
  ) {
    this.configs = configs;
    this.cliFor = cliFor;
    this.creatableClasses = editorInfo.classes;
    this.explorerOrders = editorInfo.explorerOrders;

    this.icons.initialize();
    if (configs.length <= 1) {
      const config = configs[0];
      if (config) {
        // A single project keeps the historical flat layout: hidden source
        // roots surface their instance directories at the top level.
        for (const sourceRoot of config.sourceRoots()) {
          this.roots.push(this.makeRoot(sourceRoot, config, true));
        }
      }
    } else {
      // Multiple projects usually get a folder node each, like Git repositories
      // in a workspace. A project whose lone source root is an instance is
      // shown as that instance directly: `NodealRuntime` is a ModuleScript,
      // not a folder containing a technical `src` child.
      for (const config of configs) {
        const roots = config.sourceRoots();
        const projectRoot = path.resolve(config.root, config.read().root || 'src');
        if (roots.length === 1 && path.resolve(roots[0]) === projectRoot) {
          const instanceRoot = this.makeRoot(roots[0], config, true);
          if (instanceRoot.isInstanceRoot) {
            instanceRoot.name = config.name;
            this.roots.push(instanceRoot);
            continue;
          }
        }
        this.roots.push(this.makeProjectRoot(config));
      }
    }
  }

  public dispose(): void {
    this.changeEmitter.dispose();
    void vscode.commands.executeCommand('setContext', 'rovue.clipboard', false);
  }

  /** Multi-select commands read the tree's current selection through this view. */
  public attachTreeView(treeView: vscode.TreeView<RovueNode>): void {
    this.treeView = treeView;
  }

  public refresh(node?: RovueNode): void {
    if (node) {
      this.invalidate(node);
    } else {
      for (const root of this.roots) {
        this.invalidate(root);
      }
    }
    // Sync roots are hidden implementation nodes. Refresh the visible tree
    // when an operation targets one of them instead of emitting an event for a
    // node VS Code cannot render.
    this.changeEmitter.fire(node?.hidden ? undefined : node);
  }

  public async refreshForUri(uri: vscode.Uri): Promise<void> {
    const affected = this.findNearestLoadedNode(uri);
    if (!affected) return;

    // Hidden sync roots are implementation details, so refreshing them must
    // refresh the visible top-level list instead of firing an event for a node
    // that is not rendered by VS Code.
    if (affected.hidden) {
      this.refresh();
      return;
    }

    // A metadata edit changes the item's label/class, so invalidate the parent
    // list rather than only invalidating the selected node's children.
    const fileName = path.basename(uri.fsPath);
    if (fileName === META_FILE || fileName === SCRIPT_FILE) {
      this.refresh(affected.parent || affected);
      return;
    }

    // Recompute this flag instead of only setting it to true. A delete event
    // for the last child must remove the TreeItem expand chevron as well.
    affected.hasChildren = await this.countDirectories(vscode.Uri.parse(affected.uri)) > 0;
    this.refresh(affected);
  }

  public handleDrag(source: readonly RovueNode[], dataTransfer: vscode.DataTransfer, _token: vscode.CancellationToken): void {
    const uris = source
      .map((node) => {
        const fileName = componentFileForDrag(node.hasInitScript === true);
        const filePath = path.join(this.fsPath(node), fileName);
        return fs.existsSync(filePath) ? vscode.Uri.file(filePath).toString() : undefined;
      })
      .filter((uri): uri is string => uri !== undefined);
    const encoded = encodeUriList(uris);
    if (encoded) dataTransfer.set('text/uri-list', new vscode.DataTransferItem(encoded));
  }

  public async handleDrop(
    target: RovueNode | undefined,
    dataTransfer: vscode.DataTransfer,
    _token: vscode.CancellationToken
  ): Promise<void> {
    if (!target) return;

    const item = dataTransfer.get('text/uri-list');
    if (!item) return;

    const rawUris = await item.asString();
    const sourceDirectories = [...new Set(
      decodeUriList(rawUris)
        .map((rawUri) => vscode.Uri.parse(rawUri))
        .filter((uri) => uri.scheme === 'file')
        .filter((uri) => [META_FILE, SCRIPT_FILE].includes(path.basename(uri.fsPath)))
        .map((uri) => path.dirname(uri.fsPath))
    )];
    const targetPath = this.fsPath(target);

    for (const sourcePath of sourceDirectories) {
      if (!canMoveToParent(sourcePath, targetPath)) {
        void vscode.window.showErrorMessage('Rovue: An instance cannot be parented to itself, its descendants, or its current parent.');
        continue;
      }

      const sourceName = path.basename(sourcePath);
      const destination = path.join(targetPath, sourceName);
      try {
        await this.cliForNode(target).runJson(['mv', sourcePath, destination]);
      } catch (error) {
        void vscode.window.showErrorMessage(`Rovue: ${error instanceof Error ? error.message : String(error)}`);
        return;
      }
    }

    target.hasChildren = true;
    this.refresh();
  }

  public startParentPick(node: RovueNode): void {
    this.parentPickTarget = node;
    void vscode.window.showInformationMessage(`Select a new parent for "${node.name}" in the Rovue Explorer.`);
  }

  public cancelParentPick(): void {
    this.parentPickTarget = undefined;
  }

  public isPickingParent(): boolean {
    return this.parentPickTarget !== undefined;
  }

  public async movePickedNode(target: RovueNode): Promise<RovueNode | undefined> {
    const source = this.parentPickTarget;
    this.parentPickTarget = undefined;
    if (!source) return undefined;

    const sourcePath = this.fsPath(source);
    const targetPath = this.fsPath(target);
    if (!canMoveToParent(sourcePath, targetPath)) {
      void vscode.window.showErrorMessage('Rovue: An instance cannot be parented to itself or one of its descendants.');
      return undefined;
    }

    const destination = path.join(targetPath, source.name);
    try {
      await this.cliForNode(source).runJson(['mv', sourcePath, destination]);
    } catch (error) {
      void vscode.window.showErrorMessage(`Rovue: ${error instanceof Error ? error.message : String(error)}`);
      return undefined;
    }

    source.parent = target;
    this.updateNodeUris(source, destination);
    target.hasChildren = true;
    this.refresh();
    return source;
  }

  public getSelectedNode(): RovueNode | undefined {
    return this.selected;
  }

  public select(node: RovueNode): void {
    this.selected = node;
  }

  public getTreeItem(node: RovueNode): vscode.TreeItem {
    const item = new vscode.TreeItem(
      node.name,
      node.hasChildren ? vscode.TreeItemCollapsibleState.Collapsed : vscode.TreeItemCollapsibleState.None
    );
    item.id = node.id;
    const fsPath = this.fsPath(node);
    const metaPath = path.join(fsPath, META_FILE);
    const scriptPath = path.join(fsPath, SCRIPT_FILE);
    let representativeUri: vscode.Uri;
    if (node.hasInitScript && fs.existsSync(scriptPath)) {
      representativeUri = vscode.Uri.file(scriptPath);
    } else if (fs.existsSync(metaPath)) {
      representativeUri = vscode.Uri.file(metaPath);
    } else {
      representativeUri = vscode.Uri.file(fsPath);
    }
    item.resourceUri = representativeUri;
    item.contextValue = node.isProjectRoot
      ? 'rovue.project'
      : node.isRoot
        ? 'rovue.root'
        : isGroupClass(node.className)
          ? 'rovue.group'
          : 'rovue.instance';
    const showClassNames = vscode.workspace.getConfiguration('rovue').get<boolean>('showClassNames', false);
    const instanceRoot = node.isRoot === true && node.isInstanceRoot === true;
    item.description = (!node.isRoot || instanceRoot) && showClassNames ? node.className : undefined;
    item.iconPath = this.icons.getIcon(node.isRoot && !instanceRoot ? 'GeneratedFolder' : node.className, node.runContext);
    item.command = {
      command: 'rovue.selectNode',
      title: shouldOpenScript(node.className, node.hasInitScript === true) ? 'Open Script' : 'Select Instance',
      arguments: [node]
    };
    return item;
  }

  public async getChildren(node?: RovueNode): Promise<RovueNode[]> {
    if (!node) {
      return this.promotedChildren(this.roots);
    }
    // Project group nodes own precomputed source roots, not a directory listing.
    if (node.isProjectRoot) {
      return this.promotedChildren(node.children || []);
    }
    return this.loadChildren(node);
  }

  /**
   * Technical source roots (the project's `src` folder, usually) are hidden:
   * their children are displayed directly under the project node, the way a
   * repository's files show under the repository in Git.
   */
  private async promotedChildren(children: readonly RovueNode[]): Promise<RovueNode[]> {
    const visible = children.filter((child) => !child.hidden);
    const hidden = children.filter((child) => child.hidden);
    if (hidden.length === 0) return visible;
    const hiddenChildren = (await Promise.all(hidden.map((child) => this.loadChildren(child)))).flat();
    return [...hiddenChildren, ...visible];
  }

  public getParent(node: RovueNode): RovueNode | undefined {
    return node.parent?.hidden ? undefined : node.parent;
  }

  public async createInstance(parent?: RovueNode): Promise<void> {
    const root = parent || this.roots[0];
    if (!root) {
      void vscode.window.showWarningMessage('No synced Rovue folder is configured.');
      return;
    }
    if (parent?.isProjectRoot || (!parent && root.isProjectRoot)) {
      void vscode.window.showInformationMessage('Rovue: Expand a project and select a folder before creating an instance.');
      return;
    }

    // The tree's last selection outlives the node it pointed at: after a
    // delete, the title-bar "+" would otherwise recreate the removed folder
    // and put the new instance inside it. A parent that is no longer on disk
    // must never become a creation target.
    if (parent && !parent.isRoot && !fs.existsSync(this.fsPath(parent))) {
      this.selected = undefined;
      this.refresh();
      void vscode.window.showWarningMessage('Rovue: The selected instance no longer exists. Select a live parent first.');
      return;
    }

    const parentPath = parent && !parent.isRoot ? this.fsPath(parent) : this.fsPath(root);

    const classNames = this.creatableClasses;
    if (classNames.length === 0) {
      void vscode.window.showWarningMessage('Rovue: No creatable Roblox classes were returned by the reflection database.');
      return;
    }

    const classPick = await vscode.window.showQuickPick(
      classNames.map((className) => ({
        label: className,
        iconPath: this.icons.getIcon(className)
      })),
      {
        placeHolder: 'Select Roblox ClassName',
        ignoreFocusOut: false
      }
    );
    if (!classPick) return;

    const name = await vscode.window.showInputBox({ prompt: 'Instance name', value: classPick.label });
    if (!name) return;
    try {
      await this.cliForNode(parent ?? root).runJson(['mk', classPick.label, parentPath, '--Name', name]);
    } catch (error) {
      void vscode.window.showErrorMessage(`Rovue: ${error instanceof Error ? error.message : String(error)}`);
      return;
    }
    this.refresh(parent);
  }

  public async renameInstance(node: RovueNode): Promise<void> {
    const name = await vscode.window.showInputBox({ prompt: `Rename ${node.name}`, value: node.name });
    if (!name || name === node.name) return;
    const destination = path.join(path.dirname(this.fsPath(node)), name);
    try {
      await this.cliForNode(node).runJson(['mv', this.fsPath(node), destination]);
    } catch (error) {
      void vscode.window.showErrorMessage(`Rovue: ${error instanceof Error ? error.message : String(error)}`);
      return;
    }
    if (this.selected && this.isSameOrDescendant(this.selected, node)) {
      this.selected = undefined;
    }
    this.refresh(node.parent);
  }

  public async moveInstance(node: RovueNode): Promise<void> {
    const target = await vscode.window.showOpenDialog({ canSelectFolders: true, canSelectFiles: false, canSelectMany: false, openLabel: 'Move here' });
    if (!target?.[0]) return;
    try {
      await this.cliForNode(node).runJson(['mv', this.fsPath(node), path.join(target[0].fsPath, node.name)]);
    } catch (error) {
      void vscode.window.showErrorMessage(`Rovue: ${error instanceof Error ? error.message : String(error)}`);
      return;
    }
    if (this.selected && this.isSameOrDescendant(this.selected, node)) {
      this.selected = undefined;
    }
    this.refresh(node.parent);
    this.refresh();
  }

  public async deleteInstance(node: RovueNode): Promise<void> {
    const paths = this.selectedInstancePaths(node);
    if (paths.length === 0) return;
    const names = paths.map((target) => path.basename(target));
    const answer = await vscode.window.showWarningMessage(
      paths.length === 1 ? `Delete ${names[0]}?` : `Delete ${paths.length} instances?`,
      { modal: true, detail: names.slice(0, 10).join(', ') + (names.length > 10 ? '…' : '') },
      'Delete'
    );
    if (answer !== 'Delete') return;

    for (const target of paths) {
      try {
        await this.cliForPath(target).runJson(['rm', target, '--force']);
      } catch (error) {
        void vscode.window.showErrorMessage(`Rovue: ${error instanceof Error ? error.message : String(error)}`);
        return;
      }
    }
    // Deleted nodes cannot stay selected: commands that use the selection
    // (create, the title-bar "+") would target their now-missing paths.
    const selected = this.selected;
    if (selected && paths.some((target) => this.isSameOrDescendantPath(this.fsPath(selected), target))) {
      this.selected = undefined;
    }
    this.refresh();
  }

  public cutInstance(node: RovueNode): void {
    const paths = this.selectedInstancePaths(node);
    if (paths.length === 0) return;
    this.setClipboard({ mode: 'cut', paths });
    void vscode.window.showInformationMessage(`Cut ${paths.length} instance${paths.length === 1 ? '' : 's'}.`);
  }

  public copyInstance(node: RovueNode): void {
    const paths = this.selectedInstancePaths(node);
    if (paths.length === 0) return;
    this.setClipboard({ mode: 'copy', paths });
    void vscode.window.showInformationMessage(`Copied ${paths.length} instance${paths.length === 1 ? '' : 's'}.`);
  }

  public async pasteInto(target: RovueNode): Promise<void> {
    const clipboard = this.clipboard;
    if (!clipboard) return;
    const targetPath = this.fsPath(target);
    if (!fs.existsSync(targetPath)) {
      void vscode.window.showWarningMessage('Rovue: The destination folder no longer exists.');
      return;
    }

    const cli = this.cliForNode(target);
    let failed = false;
    for (const sourcePath of clipboard.paths) {
      if (!fs.existsSync(sourcePath)) {
        void vscode.window.showErrorMessage(`Rovue: ${path.basename(sourcePath)} no longer exists.`);
        failed = true;
        continue;
      }
      try {
        if (clipboard.mode === 'cut') {
          // Pasting into the current parent is a no-op, not an invalid move.
          if (path.resolve(path.dirname(sourcePath)) === path.resolve(targetPath)) continue;
          if (!canMoveToParent(sourcePath, targetPath)) {
            void vscode.window.showErrorMessage('Rovue: An instance cannot be moved into itself or one of its descendants.');
            failed = true;
            continue;
          }
          await cli.runJson(['mv', sourcePath, path.join(targetPath, path.basename(sourcePath))]);
        } else {
          if (this.isSameOrDescendantPath(targetPath, sourcePath)) {
            void vscode.window.showErrorMessage('Rovue: A copy cannot be pasted into the copied instance itself.');
            failed = true;
            continue;
          }
          const name = uniqueInstanceName(this.childDirectoryNames(targetPath), path.basename(sourcePath));
          await cli.runJson(['cp', sourcePath, path.join(targetPath, name)]);
        }
      } catch (error) {
        void vscode.window.showErrorMessage(`Rovue: ${error instanceof Error ? error.message : String(error)}`);
        failed = true;
      }
    }

    if (clipboard.mode === 'cut' && !failed) this.setClipboard(undefined);
    if (clipboard.mode === 'cut') this.selected = undefined;
    this.refresh();
  }

  public async duplicateInstance(node: RovueNode): Promise<void> {
    const paths = this.selectedInstancePaths(node);
    if (paths.length === 0) return;

    for (const sourcePath of paths) {
      const parent = path.dirname(sourcePath);
      const name = uniqueInstanceName(this.childDirectoryNames(parent), `${path.basename(sourcePath)} Copy`);
      try {
        await this.cliForPath(sourcePath).runJson(['cp', sourcePath, path.join(parent, name)]);
      } catch (error) {
        void vscode.window.showErrorMessage(`Rovue: ${error instanceof Error ? error.message : String(error)}`);
        return;
      }
    }
    this.refresh();
  }

  public copyPath(node: RovueNode, absolute: boolean): void {
    const paths = this.selectedInstancePaths(node);
    if (paths.length === 0) return;
    const values = paths.map((target) => absolute ? path.resolve(target) : this.relativeDisplayPath(target));
    void vscode.env.clipboard.writeText(values.join('\n'));
    void vscode.window.showInformationMessage(`Copied ${values.length} path${values.length === 1 ? '' : 's'}.`);
  }

  public async groupSelection(node: RovueNode, className: 'Model' | 'Folder'): Promise<void> {
    const paths = this.selectedInstancePaths(node);
    if (paths.length === 0) return;
    const parentPath = path.dirname(paths[0]);
    if (paths.some((sourcePath) => path.dirname(sourcePath) !== parentPath)) {
      void vscode.window.showWarningMessage('Rovue: Select instances that share the same parent before grouping.');
      return;
    }

    const name = await vscode.window.showInputBox({
      prompt: `${className} name`,
      value: className,
      validateInput: (value) => /[\\/:*?"<>|]/.test(value) ? 'A name cannot contain path separators or reserved characters.' : undefined
    });
    if (!name?.trim()) return;
    const groupPath = path.join(parentPath, name.trim());
    if (fs.existsSync(groupPath)) {
      void vscode.window.showWarningMessage(`Rovue: ${path.basename(groupPath)} already exists.`);
      return;
    }

    const cli = this.cliForPath(parentPath);
    try {
      await cli.runJson(['mk', className, parentPath, '--Name', name.trim()]);
    } catch (error) {
      void vscode.window.showErrorMessage(`Rovue: ${error instanceof Error ? error.message : String(error)}`);
      return;
    }

    for (const sourcePath of paths) {
      try {
        await cli.runJson(['mv', sourcePath, path.join(groupPath, path.basename(sourcePath))]);
      } catch (error) {
        void vscode.window.showErrorMessage(`Rovue: ${error instanceof Error ? error.message : String(error)}`);
        break;
      }
    }
    this.selected = undefined;
    this.refresh();
  }

  public async ungroupInstance(node: RovueNode): Promise<void> {
    if (node.isRoot || !node.parent || node.parent.hidden) {
      void vscode.window.showWarningMessage('Rovue: A sync root cannot be ungrouped.');
      return;
    }
    if (!isGroupClass(node.className)) {
      void vscode.window.showWarningMessage('Rovue: Only Folder and Model instances can be ungrouped.');
      return;
    }

    const directory = this.fsPath(node);
    const parentPath = path.dirname(directory);
    const children = this.childDirectoryNames(directory);
    if (children.length === 0) {
      void vscode.window.showWarningMessage(`Rovue: ${node.name} has nothing to ungroup.`);
      return;
    }

    const collisions = children.filter((name) => fs.existsSync(path.join(parentPath, name)));
    if (collisions.length > 0) {
      void vscode.window.showErrorMessage(`Rovue: Cannot ungroup because ${collisions.join(', ')} already exist in the parent folder.`);
      return;
    }

    const cli = this.cliForPath(directory);
    try {
      for (const name of children) {
        await cli.runJson(['mv', path.join(directory, name), path.join(parentPath, name)]);
      }
      await cli.runJson(['rm', directory, '--force']);
    } catch (error) {
      void vscode.window.showErrorMessage(`Rovue: ${error instanceof Error ? error.message : String(error)}`);
      return;
    }
    this.selected = undefined;
    this.refresh();
  }

  /**
   * `rovue build` exports the children of a source folder, so an instance is
   * exported from a temporary one-child project to keep its own class and name.
   */
  public async exportInstance(node: RovueNode, xml: boolean): Promise<void> {
    const extension = xml ? 'rbxmx' : 'rbxm';
    const target = await vscode.window.showSaveDialog({
      defaultUri: vscode.Uri.file(path.join(this.configFor(node).root, `${node.name}.${extension}`)),
      filters: { 'Roblox Model': [extension] },
      saveLabel: 'Export'
    });
    if (!target) return;

    const temporary = fs.mkdtempSync(path.join(os.tmpdir(), 'rovue-export-'));
    try {
      const wrapper = path.join(temporary, 'src');
      fs.mkdirSync(wrapper, { recursive: true });
      fs.cpSync(this.fsPath(node), path.join(wrapper, node.name), { recursive: true });
      await this.cliForNode(node).runJson([
        'build', '-p', wrapper, '-t', 'model', '-o', target.fsPath, ...(xml ? ['--xml'] : [])
      ]);
      void vscode.window.showInformationMessage(`Exported ${node.name} to ${target.fsPath}.`);
    } catch (error) {
      void vscode.window.showErrorMessage(`Rovue: ${error instanceof Error ? error.message : String(error)}`);
    } finally {
      fs.rmSync(temporary, { recursive: true, force: true });
    }
  }

  public fsPath(node: RovueNode): string {
    return vscode.Uri.parse(node.uri).fsPath;
  }

  private isSameOrDescendant(node: RovueNode, ancestor: RovueNode): boolean {
    return this.isSameOrDescendantPath(this.fsPath(node), this.fsPath(ancestor));
  }

  private isSameOrDescendantPath(target: string, ancestor: string): boolean {
    const targetPath = path.resolve(target);
    const ancestorPath = path.resolve(ancestor);
    return targetPath === ancestorPath || targetPath.startsWith(`${ancestorPath}${path.sep}`);
  }

  private selectedInstancePaths(fallback?: RovueNode): string[] {
    const selected = this.treeView?.selection ?? [];
    // Only trust a multi-selection that actually contains the item the menu was
    // opened on; a stale selection must never retarget a command.
    const nodes = !fallback
      ? selected
      : selected.some((node) => node.uri === fallback.uri)
        ? selected
        : [fallback];
    const paths: string[] = [];
    for (const node of nodes) {
      if (node.isRoot || node.isProjectRoot) continue;
      const fsPath = this.fsPath(node);
      if (fs.existsSync(fsPath) && !paths.includes(fsPath)) paths.push(fsPath);
    }
    // Selecting a parent and its child must not process the child twice: after
    // moving/copying the parent its old path no longer exists.
    return paths.filter((candidate) =>
      !paths.some((other) => other !== candidate && this.isSameOrDescendantPath(candidate, other))
    );
  }

  private childDirectoryNames(directory: string): string[] {
    try {
      return fs.readdirSync(directory, { withFileTypes: true })
        .filter((entry) => entry.isDirectory() && !IGNORED.has(entry.name))
        .map((entry) => entry.name);
    } catch {
      return [];
    }
  }

  private setClipboard(clipboard: { mode: ClipboardMode; paths: string[] } | undefined): void {
    this.clipboard = clipboard;
    void vscode.commands.executeCommand('setContext', 'rovue.clipboard', clipboard !== undefined);
  }

  public workspaceRelativePath(node: RovueNode): string {
    return this.relativeDisplayPath(this.fsPath(node));
  }

  private relativeDisplayPath(target: string): string {
    const config = this.configForPath(target);
    const relative = path.relative(path.resolve(config.root), path.resolve(target));
    return (relative || '.').split(path.sep).join('/');
  }

  /** The project that owns a node, so CLI operations run in the right cwd. */
  private configFor(node: RovueNode): WorkspaceConfig {
    return this.configForPath(this.fsPath(node));
  }

  private configForPath(targetPath: string): WorkspaceConfig {
    const target = path.resolve(targetPath);
    for (const config of this.configs) {
      const projectRoot = path.resolve(config.root);
      if (target === projectRoot || target.startsWith(`${projectRoot}${path.sep}`)) {
        return config;
      }
    }
    return this.configs[0];
  }

  private cliForPath(targetPath: string): RovueCli {
    return this.cliFor(this.configForPath(targetPath).root);
  }

  private cliForNode(node: RovueNode): RovueCli {
    return this.cliFor(this.configFor(node).root);
  }

  /** The project directory that owns a node; used by the property editor. */
  public projectRootFor(node: RovueNode): string {
    return this.configFor(node).root;
  }

  private invalidate(node: RovueNode): void {
    if (node.isProjectRoot) {
      for (const child of node.children || []) {
        child.childrenLoaded = false;
        child.children = undefined;
      }
      return;
    }
    node.childrenLoaded = false;
    node.children = undefined;
  }

  private makeProjectRoot(config: WorkspaceConfig): RovueNode {
    const roots = config.sourceRoots();
    const configuredRoot = path.resolve(config.root, config.read().root || 'src');
    // A lone source root that *is* the project root is a container, not an
    // instance worth an extra level: its children belong under the project.
    const hideRoot = roots.length === 1 && path.resolve(roots[0]) === configuredRoot;
    const project: RovueNode = {
      id: vscode.Uri.file(config.root).toString(),
      uri: vscode.Uri.file(config.root).toString(),
      isRoot: true,
      isProjectRoot: true,
      hidden: false,
      name: config.name,
      className: 'Folder',
      hasInitScript: false,
      hasChildren: false,
      childrenLoaded: true,
      children: [],
      parent: undefined
    };
    project.children = roots.map((sourceRoot) => this.makeRoot(sourceRoot, config, false, hideRoot));
    for (const child of project.children) child.parent = project;
    project.hasChildren = project.children.length > 0;
    return project;
  }

  private updateNodeUris(node: RovueNode, directory: string): void {
    node.uri = vscode.Uri.file(directory).toString();
    node.id = node.uri;
    for (const child of node.children || []) {
      this.updateNodeUris(child, path.join(directory, child.name));
    }
  }

  private makeRoot(rootPath: string, config: WorkspaceConfig, topLevel = false, forceHidden = false): RovueNode {
    const rule = config.read().sync?.find((item) => path.resolve(config.root, item.src) === rootPath);
    const metadata = this.readMetadataSync(rootPath);
    const hasMetadata = fs.existsSync(path.join(rootPath, META_FILE));
    const ruleCount = config.read().sync?.length ?? 0;
    const projectOwned = topLevel && isProjectOwnedRoot(ruleCount, rule?.name);
    const name = resolveRootLabel({
      ruleName: rule?.name,
      metadataName: metadata.name,
      projectName: projectOwned ? config.name : undefined,
      folderName: path.basename(rootPath)
    });
    const hidden = forceHidden || !shouldShowSyncRoot(hasMetadata);
    console.info(`[Rovue] Sync root: ${rootPath} (exists=${fs.existsSync(rootPath)}, metadata=${hasMetadata}, hidden=${hidden})`);
    return {
      id: vscode.Uri.file(rootPath).toString(),
      uri: vscode.Uri.file(rootPath).toString(),
      isRoot: true,
      isInstanceRoot: hasMetadata,
      // A source folder that owns meta.yaml is itself a synced Roblox instance
      // and must be rendered. A plain workspace/source container stays hidden.
      hidden,
      name,
      className: metadata.className,
      runContext: metadata.runContext,
      hasInitScript: fs.existsSync(path.join(rootPath, SCRIPT_FILE)),
      hasChildren: this.childDirectoryNames(rootPath).length > 0,
      childrenLoaded: false,
      parent: undefined
    };
  }

  private readMetadataSync(directory: string): { name?: string; className: string; runContext?: string } {
    try {
      const text = fs.readFileSync(path.join(directory, META_FILE), 'utf8');
      const value = (key: string): string | undefined => {
        const match = text.match(new RegExp(`^${key}:\\s*([^\\s#]+)`, 'm'));
        return match?.[1]?.replace(/^['"]|['"]$/g, '');
      };
      return {
        name: value('Name'),
        className: value('ClassName') || (fs.existsSync(path.join(directory, SCRIPT_FILE)) ? 'Script' : 'Folder'),
        runContext: value('RunContext'),
      };
    } catch {
      return { className: fs.existsSync(path.join(directory, SCRIPT_FILE)) ? 'Script' : 'Folder' };
    }
  }

  private async loadChildren(node: RovueNode): Promise<RovueNode[]> {
    if (node.childrenLoaded) return node.children || [];
    node.children = await this.readChildren(node);
    node.childrenLoaded = true;
    return node.children;
  }

  private async readChildren(parent: RovueNode): Promise<RovueNode[]> {
    const directory = vscode.Uri.parse(parent.uri);
    let entries: [string, vscode.FileType][];
    try {
      entries = await vscode.workspace.fs.readDirectory(directory);
    } catch (error) {
      console.error(`[Rovue] Cannot read synced directory ${directory.fsPath}`, error);
      return [];
    }

    const directoryNames = visibleDirectoryNames(
      entries.map(([name, type]) => ({ name, type })),
      vscode.FileType.Directory,
      IGNORED
    );
    const unknownDirectories: string[] = [];
    for (const [name, type] of entries) {
      if (type === vscode.FileType.Unknown && !IGNORED.has(name)) {
        try {
          const stat = await vscode.workspace.fs.stat(vscode.Uri.joinPath(directory, name));
          if (isDirectoryType(stat.type, vscode.FileType.Directory)) unknownDirectories.push(name);
        } catch (error) {
          console.warn(`[Rovue] Cannot inspect synced entry ${vscode.Uri.joinPath(directory, name).fsPath}`, error);
        }
      }
    }

    const directories = [...new Set([...directoryNames, ...unknownDirectories])]
      .sort((left, right) => left.localeCompare(right));
    const children: RovueNode[] = [];
    for (const name of directories) {
      const uri = vscode.Uri.joinPath(directory, name);
      const [metadata, childCount] = await Promise.all([this.readMetadata(uri), this.countDirectories(uri)]);
      children.push({
        id: uri.toString(),
        uri: uri.toString(),
        parent,
        name,
        className: metadata.className,
        runContext: metadata.runContext,
        hasInitScript: metadata.hasInitScript,
        hasChildren: childCount > 0,
        childrenLoaded: false
      });
    }

    children.sort((left, right) => compareExplorerEntries(
      { name: left.name, className: left.className, type: vscode.FileType.Directory },
      { name: right.name, className: right.className, type: vscode.FileType.Directory },
      new Map(),
      this.explorerOrders
    ));
    return children;
  }


  private async readMetadata(directory: vscode.Uri): Promise<{ className: string; runContext?: string; hasInitScript: boolean }> {
    const scriptUri = vscode.Uri.joinPath(directory, SCRIPT_FILE);
    let hasInitScript = false;
    try {
      await vscode.workspace.fs.stat(scriptUri);
      hasInitScript = true;
    } catch {
      // The source file may not exist for non-script instances.
    }

    try {
      const bytes = await vscode.workspace.fs.readFile(vscode.Uri.joinPath(directory, META_FILE));
      const text = Buffer.from(bytes).toString('utf8');
      const classMatch = text.match(/^ClassName:\s*([^\s#]+)/m);
      const runContextMatch = text.match(/^\s*RunContext:\s*([^\s#]+)/m)
        || text.match(/^\s*RunContext:\s*['"]([^'"]+)['"]/m);
      return {
        className: classMatch?.[1]?.replace(/^['"]|['"]$/g, '') || (hasInitScript ? 'Script' : 'Folder'),
        runContext: runContextMatch?.[1]?.replace(/^['"]|['"]$/g, ''),
        hasInitScript
      };
    } catch {
      return { className: hasInitScript ? 'Script' : 'Folder', hasInitScript };
    }
  }

  private async countDirectories(directory: vscode.Uri): Promise<number> {
    try {
      const entries = await vscode.workspace.fs.readDirectory(directory);
      for (const [name, type] of entries) {
        if (IGNORED.has(name)) continue;
        if (isDirectoryType(type, vscode.FileType.Directory)) return 1;
        if (type === vscode.FileType.Unknown) {
          try {
            const stat = await vscode.workspace.fs.stat(vscode.Uri.joinPath(directory, name));
            if (isDirectoryType(stat.type, vscode.FileType.Directory)) return 1;
          } catch {
            // A disappearing entry is not a child.
          }
        }
      }
      return 0;
    } catch {
      return 0;
    }
  }

  public watch(): vscode.Disposable[] {
    // Only component files that the tree actually depends on are worth watching.
    // Instance nodes map to directories; their visible metadata/labels come from
    // `meta.yaml` and `init.luau`/`init.lua`, so unrelated saves no longer
    // trigger a refresh storm. `.git`, `node_modules`, `target`, `dist` and
    // other noisy roots are also filtered out per-event.
    const folder = this.configs[0].workspaceFolder;
    const globs = ['**/meta.yaml', '**/init.luau', '**/init.lua'];
    const watchers = globs.map((glob) => vscode.workspace.createFileSystemWatcher(new vscode.RelativePattern(folder, glob)));

    const ignored = new Set(['.git', '.vscode', 'node_modules', 'target', 'dist']);
    const isIgnoredPath = (fsPath: string): boolean => fsPath.split(path.sep).some((segment) => ignored.has(segment));

    const pending = new Set<string>();
    let timer: ReturnType<typeof setTimeout> | undefined;
    const flush = (): void => {
      timer = undefined;
      const uris = [...pending].map((value) => vscode.Uri.file(value));
      pending.clear();
      for (const uri of uris) {
        void this.refreshForUri(uri);
      }
    };
    const handle = (uri: vscode.Uri): void => {
      if (isIgnoredPath(uri.fsPath)) return;
      pending.add(uri.fsPath);
      if (timer) clearTimeout(timer);
      timer = setTimeout(flush, 75);
    };

    const disposables: vscode.Disposable[] = [];
    for (const watcher of watchers) {
      disposables.push(watcher);
      disposables.push(watcher.onDidCreate(handle));
      disposables.push(watcher.onDidChange(handle));
      disposables.push(watcher.onDidDelete(handle));
    }
    disposables.push({ dispose: () => { if (timer) clearTimeout(timer); } });
    return disposables;
  }

  private findNearestLoadedNode(uri: vscode.Uri): RovueNode | undefined {
    let candidate: RovueNode | undefined;
    for (const root of this.roots) {
      if (uri.fsPath === this.fsPath(root) || uri.fsPath.startsWith(`${this.fsPath(root)}${path.sep}`)) {
        candidate = this.deepestLoadedParent(root, uri.fsPath) || root;
      }
    }
    return candidate;
  }

  private deepestLoadedParent(node: RovueNode, target: string): RovueNode | undefined {
    let deepest: RovueNode | undefined;
    if (node.childrenLoaded && target.startsWith(`${this.fsPath(node)}${path.sep}`)) deepest = node;
    for (const child of node.children || []) {
      const nested = this.deepestLoadedParent(child, target);
      if (nested) deepest = nested;
    }
    return deepest;
  }
}
