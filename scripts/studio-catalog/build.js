// Merges the chunks written by sink.js into the snapshot Rovue bundles.
//
// Usage: node scripts/studio-catalog/build.js [output]
//
// The default output is crates/rovue-core/assets/studio-api.json. Rebuild the
// CLI afterwards: the snapshot is embedded with include_str!.

const fs = require('fs');
const path = require('path');

const here = __dirname;
const input = path.join(here, 'catalog.jsonl');
const output = process.argv[2] || path.join(here, '..', '..', 'crates', 'rovue-core', 'assets', 'studio-api.json');

if (!fs.existsSync(input)) {
  console.error(`missing ${input}; run sink.js and paste capture.luau into Studio first`);
  process.exit(1);
}

const lines = fs.readFileSync(input, 'utf8').split('\n').filter((line) => line.trim().startsWith('{'));
if (lines.length === 0) {
  console.error(`${input} has no JSON chunks; did Studio reach the sink?`);
  process.exit(1);
}

let studioVersion = 'unknown';
const merged = {};
for (const line of lines) {
  const chunk = JSON.parse(line);
  if (chunk.__meta) {
    studioVersion = chunk.__meta.studioVersion || studioVersion;
    continue;
  }
  Object.assign(merged, chunk);
}

const classes = {};
for (const name of Object.keys(merged).sort()) {
  classes[name] = merged[name];
}

const snapshot = {
  studioVersion,
  generatedAt: new Date().toISOString().slice(0, 10),
  source: 'ReflectionService:GetPropertiesOfClass',
  classes,
};

let rows = 0;
let visible = 0;
let creatable = 0;
for (const entry of Object.values(classes)) {
  rows += entry.rows.length;
  visible += entry.rows.filter((row) => (row[6] & 1) !== 0).length;
  if (entry.creatable) creatable += 1;
}

if (Object.keys(classes).length < 500) {
  console.error(`only ${Object.keys(classes).length} classes captured; expected the full engine list`);
  process.exit(1);
}
if (studioVersion === 'unknown') {
  console.error('the capture did not report a Studio version; refusing to label it "unknown"');
  process.exit(1);
}

fs.writeFileSync(output, JSON.stringify(snapshot));
console.log(`wrote ${output}`);
console.log(`${Object.keys(classes).length} classes, ${rows} rows, ${visible} visible, ${creatable} creatable`);
console.log(`Studio ${studioVersion}`);
