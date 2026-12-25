#!/usr/bin/env node
/** Makes packs/violetos, what the web app and scripts/native.py boot, from the
 *  phone's image, the shell scripts/build-vsh.sh built and the tools
 *  scripts/build-tools.sh built. tinyarm64.bin stays as it is; the programs go
 *  into initfs.cpio.
 *
 *    node scripts/pack.mjs
 */
import {createHash} from 'node:crypto';
import {existsSync, linkSync, mkdirSync, readFileSync, readdirSync, renameSync, rmSync, writeFileSync} from 'node:fs';
import {basename, dirname, join} from 'node:path';
import {fileURLToPath} from 'node:url';

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..');
/** The image scripts/build-image.sh built or, without one, the copy that
 *  `make source` took out of Violet Agent for Mac. image/finish.py wrote both. */
const SOURCES = ['built', 'app-bundle'].map(name => join(ROOT, 'packs/source', name));
export const SOURCE = SOURCES.find(folder => existsSync(join(folder, 'source.json'))) ?? SOURCES[0];
/** The licenses of what is in the image. The app's copy has none. */
const NOTICES = 'THIRD_PARTY_NOTICES.txt';
/** Where scripts/publish-pack.mjs puts the sources that a licence asks to offer. */
const SOURCES_URL = process.env.SOURCES_URL || 'https://cdn.violetos.dev/sources';
const GPL = /GNU GENERAL PUBLIC LICENSE\s+Version [23]/;
export const SHELL = join(ROOT, 'phone/vsh/target/aarch64-unknown-linux-musl/release/vsh');
const RECIPES = join(ROOT, 'phone/tools');
const TOOLS = join(ROOT, 'packs/tools');
const OUT = join(ROOT, 'packs/violetos');

/** The phone maps this much from INITFS_ADDR. */
export const INITFS_WINDOW = 0x0600_0000;
const INITFS_ADDR = 0x4a00_0000;
/** Two megabytes are far more than the shell needs, and a sign of a debug build. */
const SHELL_LIMIT = 2 << 20;
/** The phone's loader reads no larger program. */
const PROGRAM_LIMIT = 16 << 20;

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

const PROGRAM = 0o100755;
const FILE = 0o100644;
/** Programs that look for a shell find this one: it answers as bash does. */
const AS_SCRIPT = Buffer.from('#!/apps/vsh/main\n');
/** Programs that have a web page to show run this one with its address. With a word behind it the shell runs the file;
 *  alone, as above, it would be the shell itself. */
const XDG_OPEN = Buffer.from('#!/apps/vsh/main sh\nopen "$@"\n');
/** Every app has user 0. */
const PASSWD = Buffer.from('root:x:0:0:root:/data/vsh:/bin/bash\n');

/** The archive with the shell as the app /apps/vsh, the tools beside it
 *  ({name, data}), and what makes it the phone's /bin/sh. Only programs under
 *  /apps/vsh have the permissions of its manifest. Then the apps of their own
 *  ({name, title, caps, data}), which Home shows and which have the permissions
 *  that `caps` names. A later entry of the same name replaces an earlier one on
 *  the phone, so the old archive stays as it is up to its trailer. */
export function addPrograms(initfs, shell, tools = [], apps = []) {
  const added = new Set(['apps/vsh', 'bin/sh', 'bin/bash', 'etc/passwd', ...apps.map(({name}) => `apps/${name}`)]);
  let manifests;
  let titles;
  let trailer;
  for (const {name, head, start, end} of entries(initfs)) {
    if (added.has(name)) throw new Error(`the archive already has ${name}`);
    if (name === 'apps/.manifests') manifests = initfs.toString('utf8', start, end);
    if (name === 'apps/.home') titles = initfs.toString('utf8', start, end);
    if (name === 'TRAILER!!!') trailer = head;
  }
  if (manifests === undefined || titles === undefined) throw new Error('not a VioletOS archive: no apps/.manifests or no apps/.home');
  const lists = [{name: 'vsh', caps: 'net audio-out system'}, ...apps].map(({name, caps}) => `@${name}\ncaps: ${caps}\n`);
  const packed = Buffer.concat([
    initfs.subarray(0, trailer),
    entry('apps/.manifests', FILE, Buffer.from(`${manifests.trimEnd()}\n${lists.join('')}`)),
    entry('apps/.home', FILE, Buffer.from(`${titles.trimEnd()}\n${apps.map(({name, title}) => `${name}\t${title}\n`).join('')}`)),
    ...apps.flatMap(({name, data}) => [entry(`apps/${name}`, 0o040755, Buffer.alloc(0)), entry(`apps/${name}/main`, PROGRAM, data)]),
    entry('apps/vsh', 0o040755, Buffer.alloc(0)),
    entry('apps/vsh/main', PROGRAM, shell),
    entry('apps/vsh/xdg-open', PROGRAM, XDG_OPEN),
    ...tools.map(({name, data}) => entry(`apps/vsh/${name}`, PROGRAM, data)),
    entry('bin/sh', PROGRAM, AS_SCRIPT),
    entry('bin/bash', PROGRAM, AS_SCRIPT),
    entry('etc/passwd', FILE, PASSWD),
    entry('TRAILER!!!', 0, Buffer.alloc(0)),
  ]);
  if (packed.length > INITFS_WINDOW) throw new Error(`initfs.cpio is ${packed.length} bytes: over the phone's ${INITFS_WINDOW}`);
  return packed;
}

const PAGE = 0x1_0000;

/** What the phone's loader asks of a program. It would answer a wrong one with a
 *  bare "Exec format error", so it is refused here. */
export function checkProgram(program, name = 'the shell') {
  const refuse = what => {
    throw new Error(`${name} ${what}`);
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
  if (length > PROGRAM_LIMIT) refuse(`is ${length} bytes, more than the phone loads`);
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

const archives = folder => (existsSync(folder) ? readdirSync(folder) : []).filter(name => name.endsWith('.tar.gz')).sort().map(name => join(folder, name));

/** The sentence that goes before the licences, for the archives with the sources. */
export const offer = names => `The seL4 kernel, and GNU bash and htop where they are listed, are under the GNU General Public License.
The complete source of what is in this image, with the changes made to it and the scripts that build it:

${names.map(name => `  ${SOURCES_URL}/${name}\n`).join('')}`;

export function checkSource(tool, notice, sources) {
  if (GPL.test(notice) && !sources.length) throw new Error(`${tool} is under the GPL: its tool.json needs "publish_source": true`);
}

/** What scripts/build-tools.sh built: {programs: [{name, data}], apps: [{name, title, caps, data}], notices, sources: paths} */
function readTools() {
  const programs = [];
  const apps = [];
  const notices = [];
  const sources = [];
  for (const tool of existsSync(RECIPES) ? readdirSync(RECIPES).sort() : []) {
    const built = join(TOOLS, tool);
    if (!existsSync(join(built, 'recipe'))) {
      console.error(`pack: without ${tool}, which is not built: make tools`);
      continue;
    }
    const {app} = JSON.parse(readFileSync(join(RECIPES, tool, 'tool.json'), 'utf8'));
    for (const name of app ? [tool] : readdirSync(join(built, 'bin')).sort()) {
      const data = readFileSync(join(built, 'bin', name));
      if (data.toString('latin1', 0, 2) !== '#!') checkProgram(data, name);
      if (app) apps.push({name, ...app, data});
      else programs.push({name, data});
    }
    const notice = readFileSync(join(built, 'NOTICE'), 'utf8');
    const source = archives(join(built, 'source'));
    checkSource(tool, notice, source);
    notices.push(notice);
    sources.push(...source);
  }
  return {programs, apps, notices, sources};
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
  const tools = readTools();
  const packed = addPrograms(initfs, readShell(), tools.programs, tools.apps);
  const notices = [join(SOURCE, NOTICES)].filter(existsSync).map(path => readFileSync(path, 'utf8')).concat(tools.notices);

  const sources = notices.length ? [...archives(SOURCE), ...tools.sources] : [];
  if (sources.length) notices.unshift(offer(sources.map(path => basename(path))));

  const image = (file, addr, bytes) => ({file, addr, size: bytes.length, sha256: sha256(bytes)});
  const manifest = {
    version: 1,
    os: {name, version, commit, arch, board},
    cores: plan.cores,
    entry: plan.entry,
    images: [image(plan.image, plan.load, kernel), image('initfs.cpio', INITFS_ADDR, packed)],
    shell: true,
    ...(notices.length && {notices: NOTICES}),
    ...(sources.length && {sources: sources.map(path => basename(path))}),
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
  if (manifest.notices) put(NOTICES, path => writeFileSync(path, notices.join(`\n${'='.repeat(78)}\n\n`)));
  for (const path of sources) put(basename(path), to => linkSync(path, to));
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
