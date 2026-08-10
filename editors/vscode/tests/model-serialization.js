const assert = require('node:assert/strict');
const { toWebviewNode } = require('../dist/model.js');

const parent = {
  id: 'parent',
  uri: 'file:///parent',
  name: 'Parent',
  className: 'Folder',
  hasChildren: true,
  childrenLoaded: true
};
const child = {
  id: 'child',
  uri: 'file:///parent/child',
  name: 'Child',
  className: 'Part',
  hasChildren: false,
  childrenLoaded: false,
  parent
};
parent.children = [child];

const serialized = toWebviewNode(child);
assert.deepEqual(serialized, {
  id: 'child',
  uri: 'file:///parent/child',
  name: 'Child',
  className: 'Part',
  runContext: undefined,
  hasChildren: false,
  parentName: 'Parent'
});
assert.doesNotThrow(() => JSON.stringify({ node: serialized }));
assert.equal(Object.prototype.hasOwnProperty.call(serialized, 'parent'), false);
assert.equal(Object.prototype.hasOwnProperty.call(serialized, 'children'), false);

const enumDescriptor = { type: 'Enum', options: ['Legacy', 'Server', 'Client'], value: 'Legacy' };
assert.deepEqual(enumDescriptor.options, ['Legacy', 'Server', 'Client']);

console.log('model serialization tests passed');
