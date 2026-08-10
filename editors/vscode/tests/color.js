const assert = require('node:assert/strict');
const { normalizeColorHex } = require('../dist/color.js');

assert.equal(normalizeColorHex('#12abef'), '#12ABEF');
assert.equal(normalizeColorHex('#abc'), '#AABBCC');
assert.equal(normalizeColorHex('255, 128, 0'), '#FF8000');
assert.equal(normalizeColorHex('1, 0.5, 0'), '#FF8000');
assert.equal(normalizeColorHex('{0.25, 0.5, 1}'), '#4080FF');
assert.equal(normalizeColorHex('not-a-color'), undefined);

console.log('color normalization tests passed');
