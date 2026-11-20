import * as path from 'path';

export interface SyncRuleData {
  src: string;
  target: string;
  name?: string;
}

export interface DirectoryEntryData {
  name: string;
  type: number;
  className?: string;
}

/** Parse the small sync portion the explorer needs without duplicating YAML semantics everywhere. */
export function parseSyncRules(text: string, defaultSrc = 'src'): SyncRuleData[] {
  const rules: SyncRuleData[] = [];
  let current: Partial<SyncRuleData> | undefined;

  const flush = (): void => {
    if (current?.target) {
      rules.push({ ...current, src: current.src || defaultSrc } as SyncRuleData);
    }
    current = undefined;
  };

  for (const line of text.split(/\r?\n/)) {
    const item = line.match(/^\s*-\s+(name|src|target):\s*(.*?)\s*$/);
    const property = line.match(/^\s+(name|src|target):\s*(.*?)\s*$/);
    const match = item || property;
    if (!match) continue;

    const key = match[1] as keyof SyncRuleData;
    const value = unquote(match[2]);
    if (item) {
      flush();
      current = { [key]: value } as Partial<SyncRuleData>;
    } else if (current) {
      current[key] = value;
    }
  }

  flush();
  return rules;
}

export function parseRoot(text: string): string {
  const match = text.match(/^\s*root:\s*(.*?)\s*$/m);
  if (!match) return 'src';
  const val = unquote(match[1]);
  return val || 'src';
}

/**
 * The project name, but only when `rovue.yaml` declares one at the top level.
 * `rovue init` leaves it out on purpose so the folder name is the fallback.
 */
export function parseName(text: string): string | undefined {
  const match = text.match(/^name:\s*(.*?)\s*$/m);
  if (!match) return undefined;
  const val = unquote(match[1]);
  return val || undefined;
}

export function parsePort(text: string): number | undefined {
  const match = text.match(/^\s*port:\s*(\d+)\s*$/m);
  if (!match) return undefined;
  const parsed = parseInt(match[1], 10);
  return Number.isFinite(parsed) && parsed > 0 && parsed <= 65535 ? parsed : undefined;
}

/**
 * `defaults.strip` from `rovue.yaml`, or undefined when the file does not say.
 *
 * Only this one boolean is read: the CLI owns the defaults policy, and the
 * editor needs to know whether a save should invoke it. Any other key under
 * `defaults:` (today `onSync`) is irrelevant here.
 */
export function parseStripDefaults(text: string): boolean | undefined {
  let inDefaults = false;
  for (const line of text.split(/\r?\n/)) {
    const trimmed = line.trim();
    if (!trimmed || trimmed.startsWith('#')) continue;

    const topLevel = line.match(/^([A-Za-z_][\w-]*):\s*(?:#.*)?$/);
    if (topLevel) {
      inDefaults = topLevel[1] === 'defaults';
      continue;
    }
    if (!inDefaults) continue;

    const strip = line.match(/^\s+strip:\s*(.*?)\s*(?:#.*)?$/);
    if (strip) {
      const value = unquote(strip[1]).toLowerCase();
      if (value === 'true') return true;
      if (value === 'false') return false;
    }
  }
  return undefined;
}

/**
 * The effective save-time cleanup policy.
 *
 * `auto` follows the project: `defaults.strip` when the file states it, and
 * `true` otherwise (the CLI default). `always` and `never` are a personal
 * override for a workspace whose config the user does not control.
 */
export function shouldStripOnSave(
  setting: string | undefined,
  project: boolean | undefined
): boolean {
  if (setting === 'always') return true;
  if (setting === 'never') return false;
  return project ?? true;
}

/**
 * Where `rovue serve` (and therefore Push/Pull) must run.
 *
 * The CLI merges every `rovue.yaml` below the directory it is started in, so a
 * workspace that holds several projects is served from its root: one server,
 * one Studio connection, one set of rules per project. Starting in the first
 * discovered project instead watched only that project's sources, and the other
 * projects never reached Studio. A workspace with a single project serves that
 * project, so a nested `rovue.yaml` keeps the directory the user opened.
 */
export function serveRootFor(workspaceRoot: string, projectDirs: readonly string[]): string {
  return projectDirs.length === 1 ? projectDirs[0] : workspaceRoot;
}

export function resolveSyncRoots(workspaceRoot: string, rules: readonly SyncRuleData[]): string[] {
  return [...new Set(rules.map((rule) => path.resolve(workspaceRoot, rule.src)))];
}

/** A sync source with metadata is an actual Roblox instance, not a technical container. */
export function shouldShowSyncRoot(hasMetadata: boolean): boolean {
  return hasMetadata;
}

/**
 * A file that describes a source root itself.
 *
 * Adding or removing one changes whether that folder is an instance or only
 * the technical place where its children live, so the explorer has to rebuild
 * the tree instead of refreshing a node.
 */
export function isRootMetadataFile(fileName: string): boolean {
  return fileName === 'meta.yaml' || fileName === 'init.luau' || fileName === 'init.lua';
}

/**
 * How Git status reaches the tree: only the instance whose own files changed,
 * or every ancestor folder like the built-in Git explorer decorations.
 */
export type GitDecorationMode = 'instance' | 'tree';

/**
 * Decide whether a changed Git path affects a decorated tree item.
 *
 * `targetPath` is the item's resource URI (its `meta.yaml`, `init.luau`, or its
 * directory when it has neither). In `tree` mode a change below the instance
 * marks it, which is what makes parent folders light up like Git. In
 * `instance` mode only the item whose own file changed is marked.
 */
export function gitDecorationMatches(
  targetPath: string,
  changedPath: string,
  mode: GitDecorationMode
): boolean {
  const target = path.resolve(targetPath);
  const changed = path.resolve(changedPath);
  const targetDir = path.extname(target) ? path.dirname(target) : target;

  if (mode === 'instance') {
    return changed === target || path.dirname(changed) === targetDir;
  }
  return changed === target
    || changed === targetDir
    || changed.startsWith(`${targetDir}${path.sep}`);
}

/**
 * True when a sync root stands for the whole project: the project declares
 * exactly one sync rule and that rule names nothing.
 */
export function isProjectOwnedRoot(ruleCount: number, ruleName: string | undefined): boolean {
  return ruleCount === 1 && !ruleName;
}

/**
 * The label of a sync root in the explorer. `projectName` is only passed when
 * the root stands for the whole project.
 */
export function resolveRootLabel(input: {
  ruleName?: string;
  metadataName?: string;
  projectName?: string;
  folderName: string;
}): string {
  if (input.ruleName) return input.ruleName;
  if (input.metadataName) return input.metadataName;
  if (input.projectName) return input.projectName;
  if (input.folderName) return input.folderName;
  return 'Rovue';
}

/** Roblox groups are the only classes that can be ungrouped. */
export function isGroupClass(className: string): boolean {
  return className === 'Model' || className === 'Folder';
}

/**
 * A sibling directory name that does not collide with the names on disk.
 * Windows paths are case-insensitive, so compare case-insensitively there.
 */
export function uniqueInstanceName(existing: readonly string[], desired: string): string {
  const taken = new Set(existing.map((name) => name.toLowerCase()));
  if (!taken.has(desired.toLowerCase())) return desired;
  let index = 2;
  while (taken.has(`${desired} ${index}`.toLowerCase())) index++;
  return `${desired} ${index}`;
}

/** Only Roblox script instances have an init.luau source file to open. */
export function shouldOpenScript(className: string, hasInitScript: boolean): boolean {
  return hasInitScript && (className === 'Script' || className === 'LocalScript' || className === 'ModuleScript');
}

/** Keep component opening restricted to files owned by an instance. */
export function isOpenableComponent(fileName: string): boolean {
  return fileName === 'meta.yaml' || fileName === 'init.luau';
}

/** Drag scripts by source first; metadata is the fallback for every other instance. */
export function componentFileForDrag(hasInitScript: boolean): 'init.luau' | 'meta.yaml' {
  return hasInitScript ? 'init.luau' : 'meta.yaml';
}

/** Parent picking cannot move an instance into itself, its descendants, or its current parent. */
export function canMoveToParent(sourcePath: string, targetPath: string): boolean {
  const source = path.resolve(sourcePath);
  const target = path.resolve(targetPath);
  const relativeTarget = path.relative(source, target);
  const isSourceOrDescendant = relativeTarget === ''
    || (!relativeTarget.startsWith(`..${path.sep}`) && relativeTarget !== '..' && !path.isAbsolute(relativeTarget));
  return !isSourceOrDescendant && path.dirname(source) !== target;
}

/**
 * Check whether an instance directory has at least one visible child
 * directory. This is also used by tests and keeps chevron logic consistent.
 */
export function hasVisibleChildDirectory(
  entries: readonly DirectoryEntryData[],
  directoryType: number,
  ignored: ReadonlySet<string>
): boolean {
  return entries.some((entry) => isDirectoryType(entry.type, directoryType) && !ignored.has(entry.name));
}

/** VS Code FileType is a bit field; Directory may be combined with SymbolicLink. */
export function isDirectoryType(type: number, directoryType: number): boolean {
  return (type & directoryType) !== 0;
}

export function visibleDirectoryNames(
  entries: readonly DirectoryEntryData[],
  directoryType: number,
  ignored: ReadonlySet<string>,
  classNames: ReadonlyMap<string, string> = new Map(),
  explorerOrders: ReadonlyMap<string, number> = new Map()
): string[] {
  return entries
    .filter((entry) => isDirectoryType(entry.type, directoryType) && !ignored.has(entry.name))
    .sort((left, right) => compareExplorerEntries(left, right, classNames, explorerOrders))
    .map((entry) => entry.name);
}

/**
 * Mirror Studio's class-priority ordering without grouping instances. Known
 * classes use ReflectionMetadata ExplorerOrder; unknown classes remain stable
 * and sort by their display name.
 */
export function compareExplorerEntries(
  left: DirectoryEntryData,
  right: DirectoryEntryData,
  classNames: ReadonlyMap<string, string>,
  explorerOrders: ReadonlyMap<string, number>
): number {
  const leftClass = left.className || classNames.get(left.name) || '';
  const rightClass = right.className || classNames.get(right.name) || '';
  const leftOrder = explorerOrders.get(leftClass) ?? Number.MAX_SAFE_INTEGER;
  const rightOrder = explorerOrders.get(rightClass) ?? Number.MAX_SAFE_INTEGER;
  return leftOrder - rightOrder
    || left.name.localeCompare(right.name)
    || leftClass.localeCompare(rightClass);
}

/**
 * Encode a list of URIs into the standard `text/uri-list` payload used by
 * drag-and-drop. URIs are separated by real CRLF (`\\r\\n`), not a literal
 * backslash sequence.
 */
export function encodeUriList(uris: readonly string[]): string {
  return uris.join('\r\n');
}

/**
 * Decode a `text/uri-list` payload back into its URIs. Comment lines (those
 * starting with `#`) and blank lines are ignored; both real CR/LF variants are
 * tolerated, including a trailing newline.
 */
export function decodeUriList(raw: string): string[] {
  return raw
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter((line) => line.length > 0 && !line.startsWith('#'));
}

function unquote(value: string): string {
  return value.trim().replace(/^['"]|['"]$/g, '');
}
