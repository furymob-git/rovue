import * as fs from 'fs';
import * as path from 'path';
import * as vscode from 'vscode';
import { RovueCli } from './cli';
import { WorkspaceConfig } from './config';
import { RovueNode } from './model';
import { RobloxIconManager } from './iconManager';
import { canMoveToParent, compareExplorerEntries, componentFileForDrag, decodeUriList, encodeUriList, isDirectoryType, isProjectOwnedRoot, resolveRootLabel, shouldOpenScript, shouldShowSyncRoot, visibleDirectoryNames } from './logic';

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
      // Multiple projects are grouped under one folder node each, like Git
      // repositories in a workspace.
      for (const config of configs) {
        this.roots.push(this.makeProjectRoot(config));
      }
    }
  }

  public dispose(): void {
    this.changeEmitter.dispose();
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
    item.contextValue = node.isProjectRoot ? 'rovue.project' : node.isRoot ? 'rovue.root' : 'rovue.instance';
    const showClassNames = vscode.workspace.getConfiguration('rovue').get<boolean>('showClassNames', false);
    item.description = !node.isRoot && showClassNames ? node.className : undefined;
    item.iconPath = this.icons.getIcon(node.isRoot ? 'GeneratedFolder' : node.className, node.runContext);
    item.command = {
      command: 'rovue.selectNode',
      title: shouldOpenScript(node.className, node.hasInitScript === true) ? 'Open Script' : 'Select Instance',
      arguments: [node]
    };
    return item;
  }

  public async getChildren(node?: RovueNode): Promise<RovueNode[]> {
    if (!node) {
      const visibleRoots = this.roots.filter((root) => !root.hidden);
      const hiddenRoots = this.roots.filter((root) => root.hidden);
      const hiddenChildren = (await Promise.all(hiddenRoots.map((root) => this.loadChildren(root)))).flat();
      return [...hiddenChildren, ...visibleRoots];
    }
    // Project group nodes own precomputed source roots, not a directory listing.
    if (node.isProjectRoot) {
      return node.children || [];
    }
    return this.loadChildren(node);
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
    this.refresh(node.parent);
    this.refresh();
  }

  public async deleteInstance(node: RovueNode): Promise<void> {
    const answer = await vscode.window.showWarningMessage(`Delete ${node.name}?`, { modal: true }, 'Delete');
    if (answer !== 'Delete') return;
    try {
      await this.cliForNode(node).runJson(['rm', this.fsPath(node), '--force']);
    } catch (error) {
      void vscode.window.showErrorMessage(`Rovue: ${error instanceof Error ? error.message : String(error)}`);
      return;
    }
    if (node.parent) {
      node.parent.hasChildren = await this.countDirectories(vscode.Uri.parse(node.parent.uri)) > 0;
    }
    this.refresh(node.parent);
  }

  public fsPath(node: RovueNode): string {
    return vscode.Uri.parse(node.uri).fsPath;
  }

  public workspaceRelativePath(node: RovueNode): string {
    const config = this.configFor(node);
    const relative = path.relative(path.resolve(config.root), path.resolve(this.fsPath(node)));
    return (relative || '.').split(path.sep).join('/');
  }

  /** The project that owns a node, so CLI operations run in the right cwd. */
  private configFor(node: RovueNode): WorkspaceConfig {
    const target = path.resolve(this.fsPath(node));
    for (const config of this.configs) {
      const projectRoot = path.resolve(config.root);
      if (target === projectRoot || target.startsWith(`${projectRoot}${path.sep}`)) {
        return config;
      }
    }
    return this.configs[0];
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
    project.children = config.sourceRoots().map((sourceRoot) => this.makeRoot(sourceRoot, config, false));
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

  private makeRoot(rootPath: string, config: WorkspaceConfig, topLevel = false): RovueNode {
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
    const hidden = !shouldShowSyncRoot(hasMetadata);
    console.info(`[Rovue] Sync root: ${rootPath} (exists=${fs.existsSync(rootPath)}, metadata=${hasMetadata}, hidden=${hidden})`);
    return {
      id: vscode.Uri.file(rootPath).toString(),
      uri: vscode.Uri.file(rootPath).toString(),
      isRoot: true,
      // A source folder that owns meta.yaml is itself a synced Roblox instance
      // and must be rendered. A plain workspace/source container stays hidden.
      hidden,
      name,
      className: metadata.className,
      runContext: metadata.runContext,
      hasInitScript: fs.existsSync(path.join(rootPath, SCRIPT_FILE)),
      hasChildren: true,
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
