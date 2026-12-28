import {createHash} from 'node:crypto';
import fs from 'node:fs';
import type {IncomingMessage, ServerResponse} from 'node:http';
import path from 'node:path';
import {fileURLToPath} from 'node:url';
import react from '@vitejs/plugin-react';
import type {Plugin} from 'vite';
import {defineConfig} from 'vitest/config';

const rootDir = fileURLToPath(new URL('.', import.meta.url));
const packsDir = path.resolve(process.env.PACKS_DIR || path.resolve(rootDir, '../packs'));
const port = Number(process.env.DEV_PORT || 7780);

/** The VM needs SharedArrayBuffer, which browsers give only to isolated pages. */
const ISOLATION: Record<string, string> = {
  'Cross-Origin-Opener-Policy': 'same-origin',
  'Cross-Origin-Embedder-Policy': 'require-corp',
  'Cross-Origin-Resource-Policy': 'same-origin',
};

/** TinyARM and its workers only run together, and the CDN lets browsers keep scripts for hours. */
function vmVersion(): string {
  const dir = path.join(rootDir, 'public/vm');
  const hash = createHash('sha256');
  if (fs.existsSync(dir)) for (const name of fs.readdirSync(dir).sort()) if (/\.(js|wasm)$/.test(name)) hash.update(fs.readFileSync(path.join(dir, name)));
  return hash.digest('hex').slice(0, 10);
}

/** Serves ../packs/<name>/... at /packs/<name>/... (scripts/pack.mjs writes them). */
function localPacks(): Plugin {
  const serve = (req: IncomingMessage, res: ServerResponse, next: () => void) => {
    const {pathname} = new URL(req.url || '/', 'http://local');
    if (!pathname.startsWith('/packs/')) return next();
    for (const [key, value] of Object.entries(ISOLATION)) res.setHeader(key, value);
    const file = path.resolve(packsDir, decodeURIComponent(pathname.slice('/packs/'.length)));
    const stat = file.startsWith(packsDir + path.sep) ? fs.statSync(file, {throwIfNoEntry: false}) : undefined;
    if (!stat?.isFile()) {
      res.statusCode = 404;
      res.end('No such pack file. Run `make pack`.\n');
      return;
    }
    const json = file.endsWith('.json');
    res.setHeader('Content-Type', json ? 'application/json; charset=utf-8' : file.endsWith('.txt') ? 'text/plain; charset=utf-8' : 'application/octet-stream');
    res.setHeader('Cache-Control', json ? 'no-store' : 'no-cache');
    res.setHeader('ETag', `"${stat.size.toString(16)}-${stat.mtimeMs.toString(16)}"`);
    if (req.headers['if-none-match'] === res.getHeader('ETag')) {
      res.statusCode = 304;
      res.end();
      return;
    }
    res.setHeader('Content-Length', String(stat.size));
    if (req.method === 'HEAD') return void res.end();
    fs.createReadStream(file, {highWaterMark: 1 << 20}).pipe(res);
  };
  return {
    name: 'violetos-local-packs',
    configureServer(server) {
      server.middlewares.use(serve);
    },
    configurePreviewServer(server) {
      server.middlewares.use(serve);
    },
  };
}

/** WraithTerm's workers are threads of this page too: src/vm/collect.ts. */
function collectInTerminal(): Plugin {
  const helper = path.join(rootDir, 'src/vm/collect.ts');
  return {
    name: 'collect-in-terminal',
    buildStart() {
      const worker = path.join(rootDir, 'node_modules/wraithterm/dist/worker.js');
      if (!fs.existsSync(worker)) this.error(`${worker} is not there: which file is the terminal's worker now?`);
    },
    transform(code, id) {
      if (!/\/wraithterm\/dist\/worker\.js(\?|$)/.test(id)) return;
      return {code: `import {collectWithCores} from ${JSON.stringify(helper)};\n${code}\ncollectWithCores();\n`, map: null};
    },
  };
}

export default defineConfig({
  root: rootDir,
  define: {__VM_VERSION__: JSON.stringify(vmVersion())},
  plugins: [react(), localPacks(), collectInTerminal()],
  // wraithterm finds its Wasm and worker relative to import.meta.url, so it stays unbundled in dev.
  optimizeDeps: {exclude: ['wraithterm']},
  server: {host: '127.0.0.1', port, strictPort: true, headers: ISOLATION},
  preview: {host: '127.0.0.1', port, strictPort: true, headers: ISOLATION},
  worker: {format: 'es', plugins: () => [collectInTerminal()]},
  build: {target: 'es2022', outDir: 'dist', emptyOutDir: true},
  test: {environment: 'jsdom', include: ['src/**/*.test.ts', 'src/**/*.test.tsx']},
});
