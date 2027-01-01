import {readFileSync} from 'node:fs';
import {runInNewContext} from 'node:vm';
import {expect, test, vi} from 'vitest';

/** public/vm/disk.js is a worker's script: it shares globals with the others there. */
interface Disk {
  rootKey: Uint8Array;
  load(): Promise<void>;
  read(offset: number, length: number): Uint8Array;
}
interface OpenDisk {
  fd_pwrite(data: Uint8Array, offset: bigint): {ret: number; nwritten: number};
  fd_sync(): number;
}
const errors = {ERRNO_SUCCESS: 0, ERRNO_NOSPC: 51, ERRNO_IO: 29};
/** The site's own folder in the browser: `openFile` says what a file answers. */
let openFile: (name: string) => Promise<Handle> = async () => {
  throw new Error('unexpected file');
};
const folder = {
  getDirectoryHandle: async () => folder,
  getFileHandle: async (name: string) => ({createSyncAccessHandle: () => openFile(name)}),
};
const {SparseDisk, DiskInode} = runInNewContext(`${readFileSync('public/vm/disk.js', 'utf8')}; ({SparseDisk, DiskInode})`, {
  Fd: class {},
  wasi: {...errors, Filestat: class {}},
  console: {error() {}},
  crypto,
  DOMException,
  Uint8Array,
  Uint32Array,
  setTimeout: (then: () => void) => setTimeout(then, 0),
  navigator: {storage: {getDirectory: async () => folder}},
}) as {
  SparseDisk: {
    open(onUnkept: (why: string) => void): Promise<Disk>;
    new (files: {data: Handle; map: Handle}, onUnkept: (why: string) => void): Disk;
  };
  DiskInode: new (disk: Disk) => {path_open(): {fd_obj: OpenDisk}};
};

/** An OPFS access handle on a disk with `room` bytes left. */
class Handle {
  bytes = new Uint8Array(0);
  room = Infinity;
  read(into: Uint8Array, {at}: {at: number}): number {
    const part = this.bytes.subarray(at, at + into.length);
    into.set(part);
    return part.length;
  }
  write(from: Uint8Array, {at}: {at: number}): number {
    const length = Math.min(from.length, this.room);
    this.room -= length;
    const grown = new Uint8Array(Math.max(this.bytes.length, at + length));
    grown.set(this.bytes);
    grown.set(from.subarray(0, length), at);
    this.bytes = grown;
    return length;
  }
  flush(): void {}
}

async function open(files: {data: Handle; map: Handle}, onUnkept = vi.fn<(why: string) => void>()) {
  const disk = new SparseDisk(files, onUnkept);
  await disk.load();
  return {disk, file: new DiskInode(disk).path_open().fd_obj, onUnkept};
}

test('keeps what was written, and the key it belongs to', async () => {
  const files = {data: new Handle(), map: new Handle()};
  const {disk, file} = await open(files);
  expect(file.fd_pwrite(new Uint8Array(100_000).fill(7), 65_000n)).toMatchObject({ret: 0, nwritten: 100_000});
  const {disk: later, onUnkept} = await open(files);
  expect(later.rootKey).toEqual(disk.rootKey);
  expect(later.read(64_999, 3)).toEqual(Uint8Array.of(0, 7, 7));
  expect(later.read(164_999, 2)).toEqual(Uint8Array.of(7, 0));
  expect(onUnkept).not.toHaveBeenCalled();
});

test.each(['data', 'map'] as const)('says once that disk.%s is full, and never that such a write went well', async name => {
  const files = {data: new Handle(), map: new Handle()};
  const {disk, file, onUnkept} = await open(files);
  files[name].room = 2;
  const block = new Uint8Array(4096).fill(9);
  expect(file.fd_pwrite(block, 0n)).toMatchObject({ret: errors.ERRNO_NOSPC, nwritten: 0});
  expect(file.fd_pwrite(block, 0n).ret).toBe(errors.ERRNO_NOSPC);
  expect(disk.read(0, 1)).toEqual(Uint8Array.of(0));
  expect(onUnkept).toHaveBeenCalledTimes(1);
  files[name].room = Infinity;
  expect(file.fd_pwrite(block, 0n).ret).toBe(0);
  expect((await open(files)).disk.read(0, 1)).toEqual(Uint8Array.of(9));
});

// Chrome's name for a file that another page holds, and Safari's
test.each(['NoModificationAllowedError', 'InvalidStateError'])('a second page waits for the first to let go, and says so when it does not (%s)', async name => {
  const held = () => {
    throw new DOMException('held', name);
  };
  const unkept = vi.fn();
  let tries = 0;
  openFile = async () => (++tries < 20 ? held() : new Handle());
  await SparseDisk.open(unkept);
  expect(tries).toBeGreaterThanOrEqual(20);

  openFile = async () => held();
  await expect(SparseDisk.open(unkept)).rejects.toThrow('already runs in another tab');
  expect(unkept).not.toHaveBeenCalled();
});
