/** node --test scripts/pack-shell.test.mjs */
import assert from 'node:assert/strict';
import {existsSync, readFileSync} from 'node:fs';
import {join} from 'node:path';
import {test} from 'node:test';
import {INITFS_WINDOW, SOURCE, addPrograms, checkProgram, checkSource, entries, offer} from './pack.mjs';

const archive = join(SOURCE, 'initfs.cpio');
const options = {skip: existsSync(archive) ? false : 'no image in packs/source'};
const last = (bytes, name) => {
  const found = [...entries(bytes)].findLast(entry => entry.name === name);
  return bytes.subarray(found.start, found.end);
};

test('the shell, its manifest and the tools are added, everything else stays', options, () => {
  const before = readFileSync(archive);
  // A length that is no multiple of 4, so that the padding matters.
  const shell = Buffer.from(Array.from({length: 12_345}, (_, i) => i * 7));
  const tool = {name: 'fx', data: Buffer.from('fx')};
  const after = addPrograms(before, shell, [tool]);

  const old = [...entries(before)];
  const now = [...entries(after)];
  assert.deepEqual(now.slice(0, old.length - 1), old.slice(0, -1));
  assert.equal(before.compare(after, 0, old.at(-1).head, 0, old.at(-1).head), 0);
  assert.deepEqual(now.slice(old.length - 1).map(({name, mode}) => [name, mode]), [
    ['apps/.manifests', 0o100644],
    ['apps/.home', 0o100644],
    ['apps/vsh', 0o040755],
    ['apps/vsh/main', 0o100755],
    ['apps/vsh/xdg-open', 0o100755],
    ['apps/vsh/fx', 0o100755],
    ['bin/sh', 0o100755],
    ['bin/bash', 0o100755],
    ['etc/passwd', 0o100644],
    ['TRAILER!!!', 0],
  ]);

  assert.deepEqual(last(after, 'apps/vsh/main'), shell);
  assert.deepEqual(last(after, 'apps/vsh/fx'), tool.data);
  assert.equal(
    last(after, 'apps/.manifests').toString(),
    `${last(before, 'apps/.manifests').toString().trimEnd()}\n@vsh\ncaps: net audio-out system\n`,
  );
  assert.equal(after.length % 4, 0);
  assert.ok(after.length <= INITFS_WINDOW);
  assert.throws(() => addPrograms(after, shell), /already has apps\/vsh/);
});

test('an app of its own is on Home, with only the permissions it names', options, () => {
  const before = readFileSync(archive);
  const synth = {name: 'synth', title: 'Synth', caps: 'audio-out', data: Buffer.from('synth')};
  const after = addPrograms(before, Buffer.from('shell'), [], [synth]);
  const without = addPrograms(before, Buffer.from('shell'));
  const list = (bytes, name) => last(bytes, `apps/${name}`).toString();

  assert.deepEqual(last(after, 'apps/synth/main'), synth.data);
  assert.equal([...entries(after)].find(({name}) => name === 'apps/synth').mode, 0o040755);
  assert.equal(list(after, '.home'), `${list(before, '.home')}synth\tSynth\n`);
  assert.equal(list(after, '.manifests'), `${list(without, '.manifests')}@synth\ncaps: audio-out\n`);
  assert.equal(list(without, '.home'), list(before, '.home'));
  assert.throws(() => addPrograms(before, Buffer.from('shell'), [], [{...synth, name: 'music'}]), /already has apps\/music/);
});

test('an archive that does not fit is refused', options, () => {
  assert.throws(() => addPrograms(readFileSync(archive), Buffer.alloc(INITFS_WINDOW)), /over the phone's/);
});

test('a cut archive is refused', options, () => {
  assert.throws(() => addPrograms(readFileSync(archive).subarray(0, 1 << 20), Buffer.from('x')), /no trailer/);
});

/** An ELF header and program headers {type, flags, address, size}. */
function program(machine, segments) {
  const bytes = Buffer.alloc(64 + segments.length * 56);
  bytes.write('\x7fELF\x02\x01\x01', 'latin1');
  bytes.writeUInt16LE(3, 16);
  bytes.writeUInt16LE(machine, 18);
  bytes.writeBigUInt64LE(64n, 32);
  bytes.writeUInt16LE(56, 54);
  bytes.writeUInt16LE(segments.length, 56);
  segments.forEach(({type = 1, flags, address, size}, i) => {
    const at = 64 + i * 56;
    bytes.writeUInt32LE(type, at);
    bytes.writeUInt32LE(flags, at + 4);
    bytes.writeBigUInt64LE(BigInt(address), at + 16);
    bytes.writeBigUInt64LE(BigInt(size), at + 40);
  });
  return bytes;
}

test('only a program the phone can load is packed', () => {
  const [read, run, write] = [4, 5, 6];
  const code = {flags: run, address: 0x2_0000, size: 0x1_8000};
  checkProgram(program(183, [{flags: read, address: 0, size: 0x1_0000}, code, {flags: write, address: 0x4_0000, size: 1}]));
  assert.throws(() => checkProgram(Buffer.from('#!/bin/sh\n')), /not a 64-bit ELF/);
  assert.throws(() => checkProgram(program(62, [code])), /not for AArch64/);
  assert.throws(() => checkProgram(program(183, [code, {type: 3, flags: read, address: 0, size: 20}])), /dynamic linker/);
  assert.throws(() => checkProgram(program(183, [{...code, flags: 7}])), /both written and run/);
  assert.throws(() => checkProgram(program(183, [code, {flags: write, address: 0x3_8000, size: 1}])), /64 KiB apart/);
  assert.throws(() => checkProgram(program(183, [])), /nothing to load/);
});

test('a program under the GPL needs its source beside it', () => {
  const gpl = 'htop 3.5.3\n\n\t\t    GNU GENERAL PUBLIC LICENSE\n\t\t       Version 2, June 1991\n';
  assert.throws(() => checkSource('htop', gpl, []), /publish_source/);
  checkSource('htop', gpl, ['htop-3.5.3-0123.tar.gz']);
  checkSource('toybox', 'Zero-Clause BSD', []);
  assert.match(offer(['htop-3.5.3-0123.tar.gz']), /\n {2}https:\/\/\S+\/sources\/htop-3\.5\.3-0123\.tar\.gz\n/);
});
