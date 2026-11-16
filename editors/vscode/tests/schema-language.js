const assert = require('node:assert/strict');
const language = require('../dist/schemaLanguage.js');

// --- schemaCompletions ------------------------------------------------------
const configSchema = {
  type: 'object',
  properties: {
    schemaVersion: { type: 'integer', default: 1, description: 'Schema version of this file.' },
    mode: {
      type: 'string',
      enum: ['bidirectional', 'toStudio', 'toDisk', 'manual'],
      description: 'Default sync direction.'
    },
    tree: {
      type: 'array',
      items: {
        type: 'object',
        properties: {
          src: { type: 'string', description: 'Disk directory.' },
          target: { type: 'string' },
          mode: { type: 'string', enum: ['bidirectional', 'toStudio', 'toDisk', 'manual'] }
        }
      }
    },
    watch: {
      type: 'object',
      properties: { debounce: { type: ['string', 'integer'], default: '120ms' } }
    }
  }
};

const topLevel = language.schemaCompletions(configSchema, []);
assert.deepEqual(
  topLevel.map((item) => item.label),
  ['schemaVersion', 'mode', 'tree', 'watch']
);
assert.equal(topLevel[0].detail, 'default: 1');
assert.equal(topLevel[0].insertText, 'schemaVersion:');
assert.equal(topLevel[0].kind, 'key');

// A key the schema marks deprecated is still accepted, but it is not offered:
// completing it would tell the user to write what Rovue stopped writing.
const withDeprecated = {
  type: 'object',
  properties: {
    name: { type: 'string' },
    schemaVersion: { type: 'integer', deprecated: true }
  }
};
assert.deepEqual(
  language.schemaCompletions(withDeprecated, []).map((item) => item.label),
  ['name']
);

// A blank line inside `tree:` completes the entry keys, not the array itself.
const entryKeys = language.schemaCompletions(configSchema, ['tree']).map((item) => item.label);
assert.deepEqual(entryKeys, ['src', 'target', 'mode']);

// `mode:` inside an entry is an enum: values, not keys.
const modeValues = language.schemaCompletions(configSchema, ['tree', 'mode']);
assert.deepEqual(
  modeValues.map((item) => item.label),
  ['bidirectional', 'toStudio', 'toDisk', 'manual']
);
assert.equal(modeValues[0].kind, 'value');

// A key already written is not offered again.
const nestedContext = language.schemaCompletions(configSchema, ['watch']);
assert.deepEqual(nestedContext.map((item) => item.label), ['debounce']);

// Unknown context never throws.
assert.deepEqual(language.schemaCompletions(configSchema, ['nope']), []);

// --- $ref / union resolution ------------------------------------------------
// The real CLI schema puts each rule in `definitions` and references it from a
// `oneOf`, so `tree:` and `rules:` entries only complete when `$ref` is
// followed. This is the shape that used to leave the list empty.
const ruleSchema = {
  type: 'object',
  properties: {
    tree: {
      oneOf: [
        { type: 'array', items: { $ref: '#/definitions/treeRule' } },
        { $ref: '#/definitions/treeRule' }
      ]
    },
    rules: {
      oneOf: [
        { type: 'array', items: { $ref: '#/definitions/pathRule' } },
        { $ref: '#/definitions/pathRule' }
      ]
    },
    models: {
      oneOf: [
        { type: 'boolean' },
        { type: 'string', enum: ['rbxm', 'rbxmx'] },
        {
          type: 'object',
          properties: {
            format: { $ref: '#/definitions/modelFormat' },
            write: { $ref: '#/definitions/modelWrite' }
          }
        }
      ]
    }
  },
  definitions: {
    depth: { oneOf: [{ type: 'integer' }, { type: 'string', enum: ['all'] }] },
    priority: { type: 'string', enum: ['ask', 'disk', 'studio'] },
    modelFormat: { type: 'string', enum: ['rbxm', 'rbxmx'], default: 'rbxm' },
    modelWrite: { type: 'string', enum: ['live', 'onPull', 'never'] },
    treeRule: {
      type: 'object',
      properties: {
        src: { type: 'string' },
        target: { type: 'string' },
        depth: { $ref: '#/definitions/depth' },
        models: { type: 'object', properties: { format: { type: 'string' }, write: { type: 'string' } } },
        priority: { $ref: '#/definitions/priority' }
      }
    },
    pathRule: {
      type: 'object',
      properties: {
        match: { type: 'string' },
        depth: { $ref: '#/definitions/depth' },
        priority: { $ref: '#/definitions/priority' }
      }
    }
  }
};

assert.deepEqual(
  language.schemaCompletions(ruleSchema, ['tree']).map((item) => item.label),
  ['src', 'target', 'depth', 'models', 'priority']
);
assert.deepEqual(
  language.schemaCompletions(ruleSchema, ['rules']).map((item) => item.label),
  ['match', 'depth', 'priority']
);
assert.deepEqual(
  language.schemaCompletions(ruleSchema, ['tree', 'priority']).map((item) => item.label),
  ['ask', 'disk', 'studio']
);
assert.deepEqual(
  language.schemaCompletions(ruleSchema, ['models']).map((item) => item.label),
  ['true', 'false', 'rbxm', 'rbxmx', 'format', 'write'],
  'a union offers its boolean, enum and object branch keys'
);
assert.deepEqual(
  language.schemaCompletions(ruleSchema, ['tree', 'depth']).map((item) => item.label),
  ['all'],
  'the string branch of a union contributes its enum'
);

// A bounded integer and a boolean have closed values even without an enum.
const valueSchema = {
  type: 'object',
  properties: {
    depth: {
      oneOf: [
        { type: 'integer', minimum: 0, examples: [0, 1] },
        { type: 'string', enum: ['all'] }
      ]
    },
    reconcile: { type: 'boolean' },
    models: { oneOf: [{ type: 'boolean' }, { type: 'string', enum: ['rbxm', 'rbxmx'] }] }
  }
};
assert.deepEqual(
  language.schemaCompletions(valueSchema, ['depth']).map((item) => item.label),
  ['0', '1', 'all'],
  'examples complete a bounded integer branch'
);
assert.deepEqual(
  language.schemaCompletions(valueSchema, ['reconcile']).map((item) => item.label),
  ['true', 'false'],
  'a boolean completes its two literal values'
);
assert.deepEqual(
  language.schemaCompletions(ruleSchema, ['models'], [], { valuePosition: true }).map((item) => item.label),
  ['true', 'false', 'rbxm', 'rbxmx'],
  'on the value of models:, object keys are not offered on the same line'
);
assert.deepEqual(
  language.schemaCompletions(ruleSchema, ['models']).map((item) => item.label),
  ['true', 'false', 'rbxm', 'rbxmx', 'format', 'write'],
  'a fresh line below models: keeps the block keys'
);
assert.deepEqual(
  language.schemaCompletions(ruleSchema, ['models', 'format']).map((item) => item.label),
  ['rbxm', 'rbxmx'],
  'a $ref reaches the enum values too'
);

// --- contextKeysForLines ----------------------------------------------------
const lines = [
  '# a comment',
  'name: Game',
  'tree:',
  '  - src: src',
  '    target: game.Workspace.Rovue',
  '    mode: bidirectional',
  'watch:',
  '  ignore:',
  '    - "**/*.tmp"'
];
assert.deepEqual(language.contextKeysForLines(lines, 2), ['tree']);
assert.deepEqual(language.contextKeysForLines(lines, 3), ['tree']);
assert.deepEqual(language.contextKeysForLines(lines, 4), ['tree', 'target']);
assert.deepEqual(language.contextKeysForLines(lines, 6), ['watch']);
assert.deepEqual(language.contextKeysForLines(lines, 7), ['watch', 'ignore']);
assert.deepEqual(language.contextKeysForLines([''], 0), []);

// A blank, auto-indented line inside a list entry stays at the entry level
// instead of inheriting the sibling above it (`target` is not an ancestor).
const entryBlank = [...lines];
entryBlank.splice(4, 0, '    ');
assert.deepEqual(
  language.contextKeysForLines(entryBlank, 4),
  ['tree'],
  'an indented blank line between src/target completes the entry keys'
);
assert.deepEqual(language.writtenKeysForLines(entryBlank, 4), ['src', 'target', 'mode']);

// A new line dedented to column 0 after a tree block is top level, not another
// entry key: this is where adding `models:` used to offer only depth/models/...
const afterTree = ['tree:', '  - src: src', '    target: game.X', '  '];
assert.deepEqual(language.contextKeysForLines(afterTree, 3), ['tree']);
const topAfterTree = [...afterTree.slice(0, 3), ''];
assert.deepEqual(
  language.contextKeysForLines(topAfterTree, 3),
  [],
  'a dedented line after tree: completes top-level keys'
);

// The cursor position separates a key from the value after its colon.
assert.deepEqual(language.contextKeysForLines(['root: src'], 0, 0), [], 'on the key');
assert.deepEqual(language.contextKeysForLines(['root: src'], 0, 4), [], 'at the colon');
assert.deepEqual(language.contextKeysForLines(['root: src'], 0, 6), ['root'], 'in the value');
assert.deepEqual(
  language.contextKeysForLines(['tree:', '  - name: One'], 1, 4),
  ['tree'],
  'before the colon a sequence entry completes the entry keys'
);
assert.deepEqual(
  language.contextKeysForLines(['tree:', '  - name: One'], 1, 10),
  ['tree', 'name'],
  'after the colon a sequence entry key completes its own value'
);
assert.deepEqual(
  language.contextKeysForLines(['tree:', '  - depth: '], 1, 12),
  ['tree', 'depth'],
  'depth inside a sequence entry reaches its values'
);
assert.deepEqual(
  language.contextKeysForLines(['tree:', '  - name: One'], 1),
  ['tree'],
  'without a character the line stays the entry itself'
);
assert.equal(language.isValuePosition('root: src', 0), false);
assert.equal(language.isValuePosition('root: src', 4), false);
assert.equal(language.isValuePosition('root: src', 5), true);
assert.equal(language.isValuePosition('  mode: bidirectional', 8), true);
assert.equal(language.isValuePosition('  mode', 6), false);

// Only keys of the cursor's own block count as written; ancestors do not.
assert.deepEqual(language.writtenKeysForLines(lines, 2), ['name', 'watch']);

// The `- src:` sequence marker still names the entry key, at the entry column.
const sequenceWritten = language.writtenKeysForLines(lines, 4);
assert.equal(sequenceWritten.includes('mode'), true);
assert.equal(sequenceWritten.includes('src'), true);

// --- positionForOffset / rangeForAnchor -------------------------------------
// A CRLF document still puts the squiggle on the right column.
const crlf = 'name: Game\r\nport: 7683\r\n';
const anchored = language.rangeForAnchor(crlf, 'port');
assert.deepEqual(anchored, { start: 12, end: 16 });
assert.deepEqual(language.positionForOffset(crlf, 12), { line: 1, character: 0 });
assert.deepEqual(language.positionForOffset(crlf, 16), { line: 1, character: 4 });
assert.equal(language.rangeForAnchor(crlf, 'missing'), undefined);
assert.equal(language.rangeForAnchor(crlf, undefined), undefined);
// Out-of-range offsets clamp instead of throwing.
assert.deepEqual(language.positionForOffset('a', 99), { line: 0, character: 1 });

// --- parseMetaDocument ------------------------------------------------------
const metaText = [
  'ClassName: Part',
  'Properties:',
  '  Anchored: true',
  '  Size: [4, 1, 2]',
  'Attributes:',
  '  HitPoints: 100',
  'Tags:',
  '  - Damageable'
].join('\n');

const metaDocument = language.parseMetaDocument(metaText);
assert.equal(metaDocument.classAnchor, 'Part');
assert.deepEqual(
  metaDocument.properties.map((property) => property.name),
  ['Anchored', 'Size']
);
assert.deepEqual(metaDocument.attributes.map((attribute) => attribute.name), ['HitPoints']);
assert.deepEqual(metaDocument.tags.map((tag) => tag.name), ['Damageable']);
assert.equal(metaText.slice(metaDocument.properties[0].offset, metaDocument.properties[0].offset + 8), 'Anchored');

// --- metaCompletions --------------------------------------------------------
const metaSchema = {
  className: 'Part',
  classes: ['Part', 'Folder', 'Script'],
  properties: {
    Anchored: { type: 'boolean', value: true },
    Locked: { type: 'boolean', value: false, readOnly: true },
    Shape: { type: 'Enum', options: ['Ball', 'Block', 'Cylinder'] },
    Size: { type: 'Vector3' },
    // Hidden and deprecated properties are read but never suggested.
    Hidden: { type: 'boolean', hidden: true },
    Legacy: { type: 'string', deprecated: true }
  }
};

assert.deepEqual(
  language.metaCompletions(metaDocument, metaSchema, []).map((item) => item.label),
  ['ClassName', 'Name', 'Properties', 'Attributes', 'Tags']
);
assert.deepEqual(
  language.metaCompletions(metaDocument, metaSchema, ['ClassName']).map((item) => item.label),
  ['Part', 'Folder', 'Script']
);

// Already written properties (Anchored, Size) are not offered again, and the
// hidden/deprecated ones never are. The read-only entry is offered and says so.
const propertyItems = language.metaCompletions(metaDocument, metaSchema, ['Properties']);
assert.deepEqual(
  propertyItems.map((item) => item.label),
  ['Locked', 'Shape']
);
const lockedItem = propertyItems.find((item) => item.label === 'Locked');
assert.equal(lockedItem.detail.includes('read-only in Studio'), true);
assert.equal(lockedItem.documentation.includes('read-only in Studio'), true);
assert.equal(propertyItems.some((item) => item.label === 'Hidden'), false);
assert.equal(propertyItems.some((item) => item.label === 'Legacy'), false);

// With nothing written yet, every valid property is offered with its type.
const emptyDocument = language.parseMetaDocument('ClassName: Part\n');
const freshItems = language.metaCompletions(emptyDocument, metaSchema, ['Properties']);
assert.deepEqual(
  freshItems.map((item) => item.label),
  ['Anchored', 'Locked', 'Shape', 'Size']
);
assert.equal(freshItems.find((item) => item.label === 'Size').detail, 'Vector3');
assert.equal(freshItems[0].kind, 'key');

// A cursor in the value of an enum property completes only that enum's items.
const shapeValues = language.metaCompletions(emptyDocument, metaSchema, ['Properties', 'Shape'], 'Shape');
assert.deepEqual(
  shapeValues.map((item) => item.label),
  ['Ball', 'Block', 'Cylinder']
);
assert.equal(shapeValues[0].kind, 'value');
assert.equal(shapeValues[0].detail, 'allowed value');

// A boolean has no options, so the provider's true/false fallback applies.
const anchoredValues = language.metaCompletions(emptyDocument, metaSchema, ['Properties', 'Anchored'], 'Anchored');
assert.deepEqual(anchoredValues.map((item) => item.label), ['true', 'false']);

// An unknown or non-enumerated property never invents values.
assert.deepEqual(language.metaCompletions(emptyDocument, metaSchema, ['Properties', 'Size'], 'Size'), []);
assert.deepEqual(language.metaCompletions(emptyDocument, metaSchema, ['Properties', 'Nope'], 'Nope'), []);

// The value list follows whichever class schema was resolved from ClassName.
const scriptSchema = {
  className: 'Script',
  classes: ['Script'],
  properties: { Source: { type: 'ProtectedString' }, Enabled: { type: 'boolean', value: true } }
};
const scriptItems = language.metaCompletions(emptyDocument, scriptSchema, ['Properties']);
assert.deepEqual(scriptItems.map((item) => item.label), ['Enabled', 'Source']);
assert.equal(language.metaCompletions(emptyDocument, scriptSchema, ['ClassName'])[0].detail, 'current');
assert.equal(language.metaCompletions(emptyDocument, scriptSchema, ['Properties']).some((item) => item.label === 'Anchored'), false);

// --- propertyValueAtCursor --------------------------------------------------
assert.equal(language.propertyValueAtCursor('  Shape: ', 9), 'Shape');
assert.equal(language.propertyValueAtCursor('  Shape: Ball', 13), 'Shape');
assert.equal(language.propertyValueAtCursor('  Shape:', 7), undefined);
assert.equal(language.propertyValueAtCursor('  Shape', 7), undefined);
assert.equal(language.propertyValueAtCursor('', 0), undefined);
assert.equal(language.propertyValueAtCursor('  - Damageable', 14), undefined);

// --- owningProjectRoot ------------------------------------------------------
assert.equal(language.owningProjectRoot(['C:\\proj'], 'C:\\proj\\src\\Part\\meta.yaml'), 'C:\\proj');
assert.equal(language.owningProjectRoot(['/home/u/proj'], '/home/u/proj/src/meta.yaml'), '/home/u/proj');
// A file outside every project root gets nothing, which is the instance scope gate.
assert.equal(language.owningProjectRoot(['C:\\proj'], 'C:\\other\\meta.yaml'), undefined);
assert.equal(language.owningProjectRoot(['C:\\proj'], 'C:\\projects\\meta.yaml'), undefined);
// The project root itself is not an instance file.
assert.equal(language.owningProjectRoot(['C:\\proj'], 'C:\\proj'), undefined);
assert.equal(language.owningProjectRoot([], 'C:\\proj\\a\\meta.yaml'), undefined);

console.log('schema language tests passed');
