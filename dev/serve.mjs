// Servidor só de desenvolvimento: serve ui/ com a CSP do app e injeta o mock. Uso: node dev/serve.mjs [porta]
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { extname, join, resolve, sep } from 'node:path';
import { fileURLToPath } from 'node:url';

const dev = fileURLToPath(new URL('.', import.meta.url));
const ui = resolve(dev, '../ui');
const port = Number(process.argv[2] ?? 4173);
const CSP = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' http://cover.localhost; "
  + "connect-src ipc: http://ipc.localhost; base-uri 'none'; form-action 'none'";
const TYPES = { '.html': 'text/html', '.css': 'text/css', '.js': 'text/javascript', '.svg': 'image/svg+xml' };

createServer(async (req, res) => {
  try {
    const path = decodeURIComponent(new URL(req.url, 'http://x').pathname);
    let body;
    let type = TYPES[extname(path)] ?? 'text/html';
    if (path === '/__mock.js') {
      // a CSP bloqueia fetch, então a fixture vai embutida no próprio script
      const fixture = await readFile(join(dev, 'fixture.json'), 'utf8');
      body = `window.__FIXTURE__ = ${fixture};\n${await readFile(join(dev, 'mock.js'), 'utf8')}`;
      type = 'text/javascript';
    } else {
      const file = resolve(ui, `.${path === '/' ? '/index.html' : path}`);
      if (!file.startsWith(ui + sep)) throw new Error('fora de ui/');
      body = await readFile(file);
      if (file.endsWith('index.html')) {
        body = body.toString().replace('<script type="module"', '<script src="/__mock.js"></script>\n  <script type="module"');
      }
    }
    res.writeHead(200, { 'Content-Type': `${type}; charset=utf-8`, 'Content-Security-Policy': CSP, 'Cache-Control': 'no-store' });
    res.end(body);
  } catch {
    res.writeHead(404).end('nao encontrado');
  }
}).listen(port, '127.0.0.1', () => console.log(`http://127.0.0.1:${port}/`));
