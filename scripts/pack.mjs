#!/usr/bin/env node
/** Makes packs/violetos, what the web app and scripts/native.py boot, from the
 *  phone's image and the shell scripts/build-vsh.sh built. tinyarm64.bin stays
 *  as it is; the shell goes into initfs.cpio.
 *
 *    node scripts/pack.mjs
 */
import {createHash} from 'node:crypto';
import {copyFileSync, existsSync, linkSync, mkdirSync, readFileSync, readdirSync, renameSync, rmSync, writeFileSync} from 'node:fs';
import {join, dirname} from 'node:path';
import {fileURLToPath} from 'node:url';

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..');
/** The image scripts/build-image.sh built or, without one, the copy that
 *  `make source` took out of Violet Agent for Mac. image/finish.py wrote both. */
const SOURCES = ['built', 'app-bundle'].map(name => join(ROOT, 'packs/source', name));
export const SOURCE = SOURCES.find(folder => existsSync(join(folder, 'source.json'))) ?? SOURCES[0];
/** The licenses of what is in the image. The app's copy has none. */
const NOTICES = 'THIRD_PARTY_NOTICES.txt';
export const SHELL = join(ROOT, 'phone/vsh/target/aarch64-unknown-linux-musl/release/vsh');
const OUT = join(ROOT, 'packs/violetos');

/** The phone maps this much from INITFS_ADDR. */
export const INITFS_WINDOW = 0x0600_0000;
const INITFS_ADDR = 0x4a00_0000;
/** Two megabytes are far more than the shell needs, and a sign of a debug build. */
const SHELL_LIMIT = 2 << 20;

/** Entries of a "newc" cpio archive: {name, mode, head, start, end}, offsets in `bytes`. */
export function* entries(bytes) {
  const text = (from, to) => bytes.toString('latin1', from, to);
  for (let at = 0; text(at, at + 6) === '070701'; ) {
    const field = i => parseInt(text(at + 6 + i * 8, at + 14 + i * 8), 16);
    const nameEnd = at + 110 + field(11);
    const start = (nameEnd + 3) & ~3;
    const end = start + field(6);
    const name = bytes.toString('utf8', at + 110, nameEnd - 1);
    yield {name, mode: field(1), head: at, start, end};
    if (name === 'TRAILER!!!') return;
    at = (end + 3) & ~3;
  }
  throw new Error('the archive has no trailer');
}

function entry(name, mode, data) {
  const named = Buffer.from(`${name}\0`);
  const fields = [0, mode, 0, 0, 1, 0, data.length, 0, 0, 0, 0, named.length, 0];
  const header = Buffer.from(`070701${fields.map(field => field.toString(16).padStart(8, '0')).join('')}`);
  const pad = length => Buffer.alloc(-length & 3);
  return Buffer.concat([header, named, pad(header.length + named.length), data, pad(data.length)]);
}

/** The archive with /apps/vsh and its manifest. A later entry of the same name
 *  replaces an earlier one on the phone, so the old archive stays as it is up
 *  to its trailer. */
export function addShell(initfs, shell) {
  let manifests;
  let trailer;
  for (const {name, head, start, end} of entries(initfs)) {
    if (name === 'apps/vsh') throw new Error('the archive already has a shell');
    if (name === 'apps/.manifests') manifests = initfs.toString('utf8', start, end);
    if (name === 'TRAILER!!!') trailer = head;
  }
  if (manifests === undefined) throw new Error('not a VioletOS archive: no apps/.manifests');
  const packed = Buffer.concat([
    initfs.subarray(0, trailer),
    entry('apps/.manifests', 0o100644, Buffer.from(`${manifests.trimEnd()}\n@vsh\ncaps: net audio-out system\n`)),
    entry('apps/vsh', 0o100755, shell),
    entry('TRAILER!!!', 0, Buffer.alloc(0)),
  ]);
  if (packed.length > INITFS_WINDOW) throw new Error(`initfs.cpio is ${packed.length} bytes: over the phone's ${INITFS_WINDOW}`);
  return packed;
}

const PAGE = 0x1_0000;

/** What the phone's loader asks of a program. It would answer a wrong one with a
 *  bare "Exec format error", so it is refused here. */
export function checkProgram(program) {
  const refuse = what => {
    throw new Error(`the shell ${what}`);
  };
  const {length} = program;
  if (length < 64 || program.toString('latin1', 0, 4) !== '\x7fELF' || program[4] !== 2 || program[5] !== 1) refuse('is not a 64-bit ELF file');
  if (program.readUInt16LE(18) !== 183) refuse('is not for AArch64');
  if (![2, 3].includes(program.readUInt16LE(16))) refuse('is not a program');
  const table = Number(program.readBigUInt64LE(32));
  const used = new Map();
  for (let i = 0; i < program.readUInt16LE(56); i++) {
    const at = table + i * program.readUInt16LE(54);
    const type = program.readUInt32LE(at);
    if (type === 3) refuse('needs a dynamic linker, and the phone has none');
    if (type !== 1) continue;
    const access = program.readUInt32LE(at + 4) & 7;
    const start = Number(program.readBigUInt64LE(at + 16));
    const end = start + Number(program.readBigUInt64LE(at + 40));
    if ((access & 3) === 3) refuse('has memory that can be both written and run');
    for (let page = Math.floor(start / PAGE); page * PAGE < end; page++) {
      if ((used.get(page) ?? access) !== access) refuse('has code and data less than 64 KiB apart');
      used.set(page, access);
    }
  }
  if (!used.size) refuse('has nothing to load');
}

const sha256 = bytes => createHash('sha256').update(bytes).digest('hex');

function readShell() {
  let shell;
  try {
    shell = readFileSync(SHELL);
  } catch {
    throw new Error(`no shell at ${SHELL}: run scripts/build-vsh.sh`);
  }
  if (shell.length > SHELL_LIMIT) throw new Error(`the shell is ${shell.length} bytes: not a release build`);
  checkProgram(shell);
  return shell;
}

function pack() {
  if (!existsSync(join(SOURCE, 'source.json'))) throw new Error('no image in packs/source: run make image (or make source)');
  const json = name => JSON.parse(readFileSync(join(SOURCE, name), 'utf8'));
  const plan = json('tinyarm64.json');
  const {name, version, commit, arch, board, sha256: sums} = json('source.json');
  const [kernel, initfs] = [plan.image, 'initfs.cpio'].map(file => {
    const bytes = readFileSync(join(SOURCE, file));
    if (sha256(bytes) !== sums[file]) throw new Error(`${join(SOURCE, file)} is not the file source.json names`);
    return bytes;
  });
  const packed = addShell(initfs, readShell());

  const image = (file, addr, bytes) => ({file, addr, size: bytes.length, sha256: sha256(bytes)});
  const manifest = {
    version: 1,
    os: {name, version, commit, arch, board},
    cores: plan.cores,
    entry: plan.entry,
    images: [image(plan.image, plan.load, kernel), image('initfs.cpio', INITFS_ADDR, packed)],
    shell: true,
    ...(existsSync(join(SOURCE, NOTICES)) && {notices: NOTICES}),
  };

  // Built beside the old pack and renamed, so that nothing reads half a file.
  mkdirSync(OUT, {recursive: true});
  const old = new Set(readdirSync(OUT));
  const put = (name, write) => {
    const fresh = join(OUT, `.${name}.${process.pid}`);
    rmSync(fresh, {force: true});
    write(fresh);
    renameSync(fresh, join(OUT, name));
    // Renaming one link of a file onto another does nothing: both stay.
    rmSync(fresh, {force: true});
    old.delete(name);
  };
  put(plan.image, path => linkSync(join(SOURCE, plan.image), path));
  put('initfs.cpio', path => writeFileSync(path, packed));
  if (manifest.notices) put(NOTICES, path => copyFileSync(join(SOURCE, NOTICES), path));
  put('manifest.json', path => writeFileSync(path, `${JSON.stringify(manifest, null, 2)}\n`));
  for (const name of old) rmSync(join(OUT, name), {force: true});
  return manifest;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  try {
    const manifest = pack();
    for (const {file, size, sha256: sum} of manifest.images) console.log(`${file}  ${size}  ${sum}`);
    console.log(`packed ${OUT}: ${manifest.os.version} from ${SOURCE}`);
  } catch (error) {
    console.error(`pack: ${error.message}`);
    process.exit(1);
  }
}
