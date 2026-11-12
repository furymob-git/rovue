// Receives the Studio catalogue snapshot on 127.0.0.1:8799.
//
// Studio's command bar cannot write to disk, so `capture.luau` POSTs the rows
// here. Run this next to the capture and stop it once the console says the
// class count has stopped growing.

const http = require('http');
const fs = require('fs');
const path = require('path');

const out = path.join(__dirname, 'catalog.jsonl');
fs.writeFileSync(out, '');
let bytes = 0;

const server = http.createServer((req, res) => {
  const chunks = [];
  req.on('data', (chunk) => chunks.push(chunk));
  req.on('end', () => {
    const body = Buffer.concat(chunks);
    fs.appendFileSync(out, body.toString('utf8') + '\n');
    bytes += body.length;
    console.log(`received ${body.length} bytes (${bytes} total)`);
    res.writeHead(200, { 'content-type': 'text/plain' });
    res.end(`ok ${bytes}`);
  });
});

server.listen(8799, '127.0.0.1', () => {
  console.log(`listening on http://127.0.0.1:8799, writing ${out}`);
  console.log('leave this running, then paste scripts/studio-catalog/capture.luau into Studio');
});
