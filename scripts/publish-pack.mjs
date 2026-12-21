#!/usr/bin/env node
/** Puts packs/violetos where a site can load it from: an R2 bucket with a public
 *  domain. A file's folder is named by its hash, so browsers keep it for good and an
 *  unchanged one is not loaded again. The manifest goes last: a page that loads in
 *  between gets the old phone, never half of each.
 *
 *    node scripts/publish-pack.mjs             writes packs/published
 *    node scripts/publish-pack.mjs --upload    and puts it into R2_BUCKET
 *
 *  wrangler takes the account from CLOUDFLARE_API_TOKEN and CLOUDFLARE_ACCOUNT_ID, or
 *  from the login WRANGLER_PROFILE names.
 */
import {spawnSync} from 'node:child_process';
import {existsSync, mkdirSync, readFileSync, renameSync, writeFileSync} from 'node:fs';
import {dirname, join} from 'node:path';
import {fileURLToPath} from 'node:url';
import {promisify} from 'node:util';
import {brotliCompress, constants} from 'node:zlib';

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..');
const PACK = 'violetos';
const FROM = join(ROOT, 'packs', PACK);
const TO = join(ROOT, 'packs/published', PACK);
const BUCKET = process.env.R2_BUCKET || 'violetos-images';

const FOR_GOOD = ['--content-type', 'application/octet-stream', '--content-encoding', 'br', '--cache-control', 'public, max-age=31536000, immutable'];
const FOR_A_MINUTE = ['--content-type', 'application/json; charset=utf-8', '--cache-control', 'public, max-age=60'];

async function prepare(image) {
  const file = `${image.sha256.slice(0, 16)}/${image.file}`;
  const path = join(TO, file);
  if (!existsSync(path)) {
    const bytes = readFileSync(join(FROM, image.file));
    const small = await promisify(brotliCompress)(bytes, {
      params: {[constants.BROTLI_PARAM_QUALITY]: 11, [constants.BROTLI_PARAM_LGWIN]: 24, [constants.BROTLI_PARAM_SIZE_HINT]: bytes.length},
    });
    mkdirSync(dirname(path), {recursive: true});
    writeFileSync(`${path}.part`, small);
    renameSync(`${path}.part`, path);
    console.log(`${file}  ${bytes.length} -> ${small.length}`);
  }
  return {...image, file};
}

function put(file, headers) {
  const profile = process.env.WRANGLER_PROFILE ? ['--profile', process.env.WRANGLER_PROFILE] : [];
  const command = ['--yes', 'wrangler@4', 'r2', 'object', 'put', `${BUCKET}/packs/${PACK}/${file}`, '--remote', '--file', join(TO, file), ...headers, ...profile];
  console.log(`put ${BUCKET}/packs/${PACK}/${file}`);
  const {status} = spawnSync('npx', command, {stdio: ['ignore', 'ignore', 'inherit']});
  if (status !== 0) process.exit(1);
}

const manifest = JSON.parse(readFileSync(join(FROM, 'manifest.json'), 'utf8'));
manifest.images = await Promise.all(manifest.images.map(prepare));
writeFileSync(join(TO, 'manifest.json'), `${JSON.stringify(manifest, null, 2)}\n`);
if (process.argv.includes('--upload')) {
  for (const {file} of manifest.images) put(file, FOR_GOOD);
  put('manifest.json', FOR_A_MINUTE);
}
