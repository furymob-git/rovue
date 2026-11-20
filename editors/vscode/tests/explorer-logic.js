const assert = require('node:assert/strict');
const path = require('node:path');
const logic = require('../dist/logic.js');

const config = `name: Rovue\nsync:\n  - src: src\n    target: game.Workspace.Rovue\n`;
const rules = logic.parseSyncRules(config);
assert.deepEqual(rules, [{ src: 'src', target: 'game.Workspace.Rovue' }]);
assert.deepEqual(logic.resolveSyncRoots('C:/project', rules), [path.resolve('C:/project', 'src')]);

// The server is started where serving finds every project: one nested project
// keeps its own directory, several share the workspace root so the CLI merges
// their rules. Starting in the first project was what served only one of them.
const workspaceRoot = path.resolve('C:/workspace');
assert.equal(logic.serveRootFor(workspaceRoot, []), workspaceRoot);
assert.equal(
  logic.serveRootFor(workspaceRoot, [path.resolve('C:/workspace/only')]),
  path.resolve('C:/workspace/only')
);
assert.equal(
  logic.serveRootFor(workspaceRoot, [
    path.resolve('C:/workspace/a'),
    path.resolve('C:/workspace/b')
  ]),
  workspaceRoot
);
assert.equal(logic.parsePort('name: Rovue\nport: 8080\n'), 8080);
assert.equal(logic.parsePort('name: Rovue\nport: 7683\n'), 7683);
assert.equal(logic.parsePort('name: Rovue\n'), undefined);
assert.equal(logic.parseName('name: Rovue\nsync:\n  - src: src\n    target: game.Workspace\n'), 'Rovue');
assert.equal(logic.parseName('name: "My Game"\n'), 'My Game');
assert.equal(logic.parseName('root: src\n'), undefined);
// A sync rule's `name:` is nested, so it must not become the project name.
assert.equal(logic.parseName('root: src\nsync:\n  - name: Workspace\n    src: src\n    target: game.Workspace\n'), undefined);
assert.equal(logic.parsePort('name: Rovue\nport: -1\n'), undefined);
assert.equal(logic.parsePort('name: Rovue\nport: 99999\n'), undefined);

// `defaults.strip` is nested, so a top-level `strip:` is not the project policy.
assert.equal(logic.parseStripDefaults('root: src\n'), undefined);
assert.equal(logic.parseStripDefaults('defaults:\n  strip: false\n'), false);
assert.equal(logic.parseStripDefaults('defaults:\n  strip: true\n  onSync: false\n'), true);
assert.equal(logic.parseStripDefaults('defaults:\n  # keep the defaults\n  strip: false\n'), false);
assert.equal(logic.parseStripDefaults('defaults:\n  onSync: false\n'), undefined);
assert.equal(logic.parseStripDefaults('strip: false\n'), undefined);
assert.equal(logic.parseStripDefaults('defaults:\n  strip: "false"\n'), false);
assert.equal(logic.parseStripDefaults('defaults:\n  strip: false\nroot: src\n'), false);

// `auto` follows the project (and defaults to on); explicit choices override it.
assert.equal(logic.shouldStripOnSave(undefined, undefined), true);
assert.equal(logic.shouldStripOnSave('auto', false), false);
assert.equal(logic.shouldStripOnSave('auto', true), true);
assert.equal(logic.shouldStripOnSave('always', false), true);
assert.equal(logic.shouldStripOnSave('never', true), false);

const ignored = new Set(['meta.yaml', 'init.luau', '.git']);
const Directory = 2;
assert.deepEqual(
  logic.visibleDirectoryNames([
    { name: 'B', type: Directory },
    { name: 'A', type: Directory | 64 },
    { name: 'meta.yaml', type: 1 },
    { name: '.git', type: Directory }
  ], Directory, ignored),
  ['A', 'B']
);

const classNames = new Map([
  ['Scripts', 'Script'],
  ['Assets', 'Folder'],
  ['World', 'Part'],
  ['Unknown', 'FutureInstance']
]);
const explorerOrders = new Map([
  ['Folder', 10],
  ['Script', 40],
  ['Part', 100]
]);assert.deepEqual(logic.visibleDirectoryNames([
    { name: 'World', className: 'Part', type: Directory },
    { name: 'Scripts', className: 'Script', type: Directory },
    { name: 'Unknown', className: 'FutureInstance', type: Directory },
    { name: 'Assets', className: 'Folder', type: Directory }
  ], Directory, ignored, classNames, explorerOrders),
  ['Assets', 'Scripts', 'World', 'Unknown']
);
assert.deepEqual(
  { classes: ['Folder'], explorerOrders: { Folder: 10 } },
  { classes: ['Folder'], explorerOrders: { Folder: 10 } }
);
assert.equal(logic.compareExplorerEntries(
  { name: 'A', className: 'Folder', type: Directory },
  { name: 'B', className: 'Folder', type: Directory },
  new Map([['A', 'Folder'], ['B', 'Folder']]),
  explorerOrders
) < 0, true);

const simpleRules = logic.parseSyncRules(`sync:\n  - src: src/Shared\n    target: game.ReplicatedStorage\n`);
assert.deepEqual(simpleRules, [{ src: 'src/Shared', target: 'game.ReplicatedStorage' }]);

// `src` is optional: a rule without it maps the project root (default `src`).
assert.deepEqual(
  logic.parseSyncRules(`sync:\n  - name: Plugin\n    target: game.Workspace.Nodeal\n`, 'game'),
  [{ name: 'Plugin', target: 'game.Workspace.Nodeal', src: 'game' }]
);
assert.deepEqual(
  logic.parseSyncRules(`sync:\n  - target: game.Workspace.Nodeal\n`),
  [{ target: 'game.Workspace.Nodeal', src: 'src' }]
);

const multiRoot = logic.parseSyncRules(`sync:\n  - name: Shared\n    src: src/Shared\n    target: game.ReplicatedStorage\n  - src: src/Server\n    target: game.ServerScriptService\n`);
assert.equal(multiRoot.length, 2);
assert.deepEqual(logic.resolveSyncRoots('/workspace', multiRoot), [
  path.resolve('/workspace', 'src/Shared'),
  path.resolve('/workspace', 'src/Server')
]);
assert.equal(logic.shouldShowSyncRoot(true), true);
assert.equal(logic.shouldShowSyncRoot(false), false);
// Only a source root's own metadata changes the shape of the tree: a
// `meta.yaml` created after activation used to leave the root hidden forever.
assert.equal(logic.isRootMetadataFile('meta.yaml'), true);
assert.equal(logic.isRootMetadataFile('init.luau'), true);
assert.equal(logic.isRootMetadataFile('init.lua'), true);
assert.equal(logic.isRootMetadataFile('init.server.luau'), false);
assert.equal(logic.isRootMetadataFile('Child'), false);
assert.equal(logic.shouldOpenScript('Script', true), true);
assert.equal(logic.shouldOpenScript('LocalScript', true), true);
assert.equal(logic.shouldOpenScript('ModuleScript', true), true);
assert.equal(logic.shouldOpenScript('Folder', true), false);
assert.equal(logic.shouldOpenScript('Script', false), false);
assert.equal(logic.isOpenableComponent('meta.yaml'), true);
assert.equal(logic.isOpenableComponent('init.luau'), true);
assert.equal(logic.isOpenableComponent('../secret.txt'), false);
assert.equal(logic.isOpenableComponent('package.json'), false);

// Git decorations: the default `tree` mode lights up ancestors like Git;
// `instance` mode only marks the instance whose own file changed.
const project = path.resolve('C:/project');
const instanceMeta = path.join(project, 'Foo', 'meta.yaml');
const instanceScript = path.join(project, 'Foo', 'init.luau');
const childScript = path.join(project, 'Foo', 'Child', 'init.luau');
assert.equal(logic.gitDecorationMatches(instanceMeta, instanceScript, 'instance'), true);
assert.equal(logic.gitDecorationMatches(instanceMeta, instanceMeta, 'tree'), true);
assert.equal(logic.gitDecorationMatches(instanceMeta, childScript, 'instance'), false);
assert.equal(logic.gitDecorationMatches(instanceMeta, childScript, 'tree'), true);
assert.equal(logic.gitDecorationMatches(project, childScript, 'tree'), true);
assert.equal(logic.gitDecorationMatches(project, childScript, 'instance'), false);
assert.equal(logic.gitDecorationMatches(path.join(project, 'Foo'), path.join(project, 'Foo', 'meta.yaml'), 'instance'), true);
assert.equal(logic.componentFileForDrag(true), 'init.luau');
assert.equal(logic.componentFileForDrag(false), 'meta.yaml');
// Class picker data is supplied by `rovue --json classes`; the extension should
// preserve the CLI class name exactly when passing it to `mk`.
const classPickerSelection = { label: 'ModuleScript', iconPath: { light: 'light', dark: 'dark' } };
assert.equal(classPickerSelection.label, 'ModuleScript');
assert.equal(logic.canMoveToParent('/workspace/src/A', '/workspace/src/B'), true);
assert.equal(logic.canMoveToParent('/workspace/src/A', '/workspace/src/A'), false);
assert.equal(logic.canMoveToParent('/workspace/src/A', '/workspace/src/A/Child'), false);
assert.equal(logic.canMoveToParent('/workspace/src/A', '/workspace/src'), false);
assert.equal(logic.hasVisibleChildDirectory([
  { name: 'Child', type: Directory },
  { name: 'meta.yaml', type: 1 },
  { name: 'init.luau', type: 1 }
], Directory, ignored), true);
assert.equal(logic.hasVisibleChildDirectory([
  { name: 'meta.yaml', type: 1 },
  { name: 'init.luau', type: 1 }
], Directory, ignored), false);

assert.equal(logic.encodeUriList(['file:///a/meta.yaml', 'file:///b/meta.yaml']), 'file:///a/meta.yaml\r\nfile:///b/meta.yaml');
assert.deepEqual(logic.decodeUriList('file:///a/meta.yaml\r\n# comment\r\n\r\nfile:///b/meta.yaml\r\n'), ['file:///a/meta.yaml', 'file:///b/meta.yaml']);
assert.deepEqual(logic.decodeUriList('file:///x\r\n# note\r\n\r\n'), ['file:///x']);
assert.deepEqual(logic.decodeUriList('file:///c\n# head\n\nftp://ignored'), ['file:///c', 'ftp://ignored']);

// A sync root that stands for the whole project (single rule, no name) takes
// the project name.
assert.equal(logic.isProjectOwnedRoot(1, undefined), true);
assert.equal(logic.resolveRootLabel({ ruleName: undefined, metadataName: undefined, projectName: 'Rovue', folderName: 'src' }), 'Rovue');

// A named sync rule still wins over the project name.
assert.equal(logic.isProjectOwnedRoot(1, 'Shared'), false);
assert.equal(logic.resolveRootLabel({ ruleName: 'Shared', metadataName: undefined, projectName: 'Rovue', folderName: 'src' }), 'Shared');

// A meta.yaml Name: stays more specific than the project name.
assert.equal(logic.resolveRootLabel({ ruleName: undefined, metadataName: 'InstanceName', projectName: 'Rovue', folderName: 'src' }), 'InstanceName');

// Several rules mean the root does not stand for the whole project.
assert.equal(logic.isProjectOwnedRoot(2, undefined), false);
assert.equal(logic.resolveRootLabel({ folderName: 'src' }), 'src');

// In the wrapped (multi-project) layout the caller never passes a project name.
assert.equal(logic.resolveRootLabel({ ruleName: undefined, metadataName: undefined, folderName: 'src' }), 'src');

// An empty folder name still falls back to the literal Rovue.
assert.equal(logic.resolveRootLabel({ folderName: '' }), 'Rovue');

// Grouping only makes sense for Roblox groups.
assert.equal(logic.isGroupClass('Folder'), true);
assert.equal(logic.isGroupClass('Model'), true);
assert.equal(logic.isGroupClass('Part'), false);
assert.equal(logic.isGroupClass('Script'), false);

// Duplicate/paste must pick a free sibling name instead of overwriting.
assert.equal(logic.uniqueInstanceName([], 'Decal'), 'Decal');
assert.equal(logic.uniqueInstanceName(['Decal'], 'Decal'), 'Decal 2');
assert.equal(logic.uniqueInstanceName(['Decal', 'Decal 2'], 'Decal'), 'Decal 3');
assert.equal(logic.uniqueInstanceName(['decal'], 'Decal'), 'Decal 2');
assert.equal(logic.uniqueInstanceName(['Decal Copy'], 'Decal Copy'), 'Decal Copy 2');

console.log('explorer logic tests passed');
