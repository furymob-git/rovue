const assert = require('node:assert/strict');
const { combineSelections, selectionLabel, valueEquals } = require('../dist/selection.js');

function schema(className, properties) {
  return { ClassName: className, Properties: properties };
}
function meta(properties) {
  return { ClassName: 'x', Properties: properties };
}
function entry(className, properties, values) {
  return {
    node: { id: className, name: className, className },
    schema: schema(className, properties),
    meta: meta(values || {})
  };
}

// Deep equality is what decides between a shared value and "Mixed".
assert.equal(valueEquals({ a: [1, 2] }, { a: [1, 2] }), true);
assert.equal(valueEquals({ a: [1, 2] }, { a: [1, 3] }), false);
assert.equal(valueEquals({ a: 1 }, { a: 1, b: 2 }), false);
assert.equal(valueEquals(null, undefined), false);

const both = entry('Part', {
  Anchored: { type: 'boolean', category: 'Behavior', value: false },
  Size: { type: 'Vector3', category: 'Data', value: '1, 1, 1' }
});
const other = entry('MeshPart', {
  Anchored: { type: 'boolean', category: 'Behavior', value: false },
  Size: { type: 'Vector3', category: 'Data', value: '2, 2, 2' },
  MeshId: { type: 'ContentId', category: 'Data', value: '' }
});

// Only the intersection survives; the shared default is shown once.
const combined = combineSelections([both, other]);
assert.deepEqual(Object.keys(combined.schema.Properties).sort(), ['Anchored', 'Size']);
assert.equal(combined.schema.Properties.Anchored.value, false);
assert.equal(combined.schema.Properties.Anchored.mixed, undefined);

// A value that differs across instances is marked, never silently inherited.
assert.equal(combined.schema.Properties.Size.mixed, true);
assert.equal(combined.meta.Properties, undefined);

// An explicit meta value on one instance still counts as the shared value when
// the others fall back to the same default.
const explicit = combineSelections([
  entry('Part', { Anchored: { type: 'boolean', category: 'Behavior', value: false } }, { Anchored: true }),
  entry('Part', { Anchored: { type: 'boolean', category: 'Behavior', value: false } }, { Anchored: true })
]);
assert.equal(explicit.schema.Properties.Anchored.value, true);
assert.equal(explicit.meta.Properties.Anchored, true);

// A row one instance cannot write is read-only for the whole selection, with
// the reason that instance gave.
const locked = combineSelections([
  entry('Part', { Locked: { type: 'boolean', category: 'Data', value: false } }),
  entry('Part', {
    Locked: { type: 'boolean', category: 'Data', value: false, readOnly: true, readOnlyReason: 'Locked here' }
  })
]);
assert.equal(locked.schema.Properties.Locked.readOnly, true);
assert.equal(locked.schema.Properties.Locked.readOnlyReason, 'Locked here');

// Enums whose option lists differ cannot be edited as one group.
const enums = combineSelections([
  entry('A', { Shape: { type: 'Enum', category: 'Data', options: ['Ball', 'Block'], value: 'Ball' } }),
  entry('B', { Shape: { type: 'Enum', category: 'Data', options: ['Ball', 'Cylinder'], value: 'Ball' } })
]);
assert.equal(enums.schema.Properties.Shape.readOnly, true);

// References and class names have no single value for a group.
const references = combineSelections([
  entry('Part', { Parent: { type: 'Instance', category: 'Data', value: null } }),
  entry('Part', { Parent: { type: 'Instance', category: 'Data', value: null } })
]);
assert.equal(references.schema.Properties.Parent.mixed, true);
assert.equal(references.schema.Properties.Parent.readOnly, true);

assert.equal(selectionLabel([both, other]), 'Part, MeshPart');
assert.equal(selectionLabel([both, entry('Part', both.schema.Properties)]), 'Part × 2');

console.log('selection tests passed');
