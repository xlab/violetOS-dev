#!/usr/bin/env node
/** Puts packs/violetos where a site can load it from: an R2 bucket with a public
 *  domain. A file's folder is named by its hash, so browsers keep it for good and an
 *  unchanged one is not loaded again. The manifest goes last: a page that loads in
 *  between gets the old phone, never half of each. The sources that the GPL asks to offer
 *  go to sources/, before the image that holds the programs, and stay there.
 *
 *    node scripts/publish-pack.mjs             writes packs/published
 *    node scripts/publish-pack.mjs --upload    and puts it into R2_BUCKET
 *
 *  Takes CLOUDFLARE_ACCOUNT_ID and CLOUDFLARE_API_TOKEN, an account token that needs
 *  no more than to write objects of this one bucket. Such a token works only on R2's
 *  S3 interface, where its id is the name and its hash the password.
 */
import {spawnSync} from 'node:child_process';
import {createHash} from 'node:crypto';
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

const FOR_GOOD = {'Content-Type': 'application/octet-stream', 'Content-Encoding': 'br', 'Cache-Control': 'public, max-age=31536000, immutable'};
const SOURCE = {'Content-Type': 'application/gzip', 'Cache-Control': 'public, max-age=31536000, immutable'};
const FOR_A_MINUTE = {'Content-Type': 'application/json; charset=utf-8', 'Cache-Control': 'public, max-age=60'};

/** Writes a compressed copy and returns its place in the bucket. */
async function prepare(name) {
  const bytes = readFileSync(join(FROM, name));
  const file = `${createHash('sha256').update(bytes).digest('hex').slice(0, 16)}/${name}`;
  const path = join(TO, file);
  if (!existsSync(path)) {
    const small = await promisify(brotliCompress)(bytes, {
      params: {[constants.BROTLI_PARAM_QUALITY]: 11, [constants.BROTLI_PARAM_LGWIN]: 24, [constants.BROTLI_PARAM_SIZE_HINT]: bytes.length},
    });
    mkdirSync(dirname(path), {recursive: true});
    writeFileSync(`${path}.part`, small);
    renameSync(`${path}.part`, path);
    console.log(`${file}  ${bytes.length} -> ${small.length}`);
  }
  return file;
}

async function login() {
  const {CLOUDFLARE_ACCOUNT_ID: account, CLOUDFLARE_API_TOKEN: token} = process.env;
  if (!account || !token) throw new Error('--upload needs CLOUDFLARE_ACCOUNT_ID and CLOUDFLARE_API_TOKEN');
  const response = await fetch(`https://api.cloudflare.com/client/v4/accounts/${account}/tokens/verify`, {headers: {Authorization: `Bearer ${token}`}});
  const {result} = await response.json();
  if (result?.status !== 'active') throw new Error('Cloudflare does not accept the token');
  return {store: `https://${account}.r2.cloudflarestorage.com/${BUCKET}`, user: `${result.id}:${createHash('sha256').update(token).digest('hex')}`};
}

/** curl signs the request. It gets the password through its input, where no list of processes shows it. */
function put({store, user}, file, headers, key = `packs/${PACK}/${file}`, path = join(TO, file)) {
  const options = [
    ['url', `${store}/${key}`],
    ['upload-file', path],
    ['aws-sigv4', 'aws:amz:auto:s3'],
    ['user', user],
    ['retry', '3'],
    ...Object.entries(headers).map(([name, value]) => ['header', `${name}: ${value}`]),
  ];
  const input = options.map(([name, value]) => `${name} = "${value}"\n`).join('');
  const {status} = spawnSync('curl', ['-sS', '--fail-with-body', '-K', '-'], {input, stdio: ['pipe', 'inherit', 'inherit']});
  if (status !== 0) throw new Error(`${key} was not stored`);
  console.log(`stored ${BUCKET}/${key}`);
}

const manifest = JSON.parse(readFileSync(join(FROM, 'manifest.json'), 'utf8'));
// Only an image built here comes with the licences of what is in it, and none goes out without.
if (!manifest.notices) throw new Error('this is the image of the Mac app: run `make image pack`');
const sources = manifest.sources ?? [];
if (!sources.some(name => name.startsWith('sel4-'))) throw new Error('the kernel\'s source is not in the pack: run `make image pack`');
manifest.images = await Promise.all(manifest.images.map(async image => ({...image, file: await prepare(image.file)})));
manifest.notices = await prepare(manifest.notices);
manifest.sources = sources.map(name => `../../sources/${name}`); // from the manifest's own address
writeFileSync(join(TO, 'manifest.json'), `${JSON.stringify(manifest, null, 2)}\n`);
if (process.argv.includes('--upload')) {
  const bucket = await login();
  for (const name of sources) put(bucket, name, SOURCE, `sources/${name}`, join(FROM, name));
  for (const {file} of manifest.images) put(bucket, file, FOR_GOOD);
  put(bucket, manifest.notices, {...FOR_GOOD, 'Content-Type': 'text/plain; charset=utf-8'});
  put(bucket, 'manifest.json', FOR_A_MINUTE);
}
