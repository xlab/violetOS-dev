/* global Fd, wasi */
/*
 * The phone's disk: 1 GiB the guest sees, of which only the parts it wrote
 * exist. Two OPFS files:
 *
 *   disk.data   64 KiB extents, in the order they were first written
 *   disk.map    'VMAP', version, the 64-byte root key, then one u32 per
 *               extent of the disk: 0 = never written, n = extent n-1 of disk.data
 *
 * The guest encrypts what it stores with a key wrapped by the root key, so the
 * two are made, kept and erased together.
 *
 * A write reaches disk.data before the map names its extent, so a worker that is
 * terminated leaves what a power cut would.
 */
const DISK_BYTES = 2 ** 30;
const EXTENT = 65536;
const MAP_MAGIC = 0x50414d56;
const MAP_HEADER = 128;
const DISK_DIR = 'violetos-disk';

async function makeRootKey() {
  const key = new Uint8Array(64);
  key.set([0x56, 0x52, 0x4b, 0x31, 1]); // 'VRK1', version 1
  crypto.getRandomValues(key.subarray(8, 40));
  key.set(new Uint8Array(await crypto.subtle.digest('SHA-256', key.slice(0, 40))).subarray(0, 24), 40);
  return key;
}

/** All of `bytes`, or an error: a full disk can also take only a part. */
function put(file, bytes, at) {
  const written = file.write(bytes, {at});
  if (written !== bytes.length) throw new DOMException(`${written} of ${bytes.length} bytes written`, 'QuotaExceededError');
}

/** Where bytes live. OPFS access handles have the same methods. */
class MemoryFile {
  constructor() {
    this.bytes = new Uint8Array(0);
    this.size = 0;
  }
  getSize() {
    return this.size;
  }
  read(into, {at}) {
    const part = this.bytes.subarray(at, Math.min(this.size, at + into.length));
    into.set(part);
    return part.length;
  }
  write(from, {at}) {
    const end = at + from.length;
    if (end > this.bytes.length) {
      const grown = new Uint8Array(Math.max(end, this.bytes.length * 2, 1 << 20));
      grown.set(this.bytes);
      this.bytes = grown;
    }
    this.bytes.set(from, at);
    this.size = Math.max(this.size, end);
    return from.length;
  }
  flush() {}
  close() {}
}

/** Another page holds the file. Safari has its own name for that. */
function isHeldElsewhere(error) {
  return error?.name === 'NoModificationAllowedError' || error?.name === 'InvalidStateError';
}

class SparseDisk {
  /** Opens the kept disk, or one in memory when the browser has no place for it. */
  static async open(onUnkept) {
    let files;
    try {
      files = await SparseDisk.openFiles();
    } catch (error) {
      if (isHeldElsewhere(error)) throw new Error('VioletOS already runs in another tab.');
      onUnkept(`The phone's data is not kept: ${error.message}`);
      files = {data: new MemoryFile(), map: new MemoryFile()};
    }
    const disk = new SparseDisk(files, onUnkept);
    await disk.load();
    return disk;
  }

  static async openFiles() {
    const root = await navigator.storage.getDirectory();
    const dir = await root.getDirectoryHandle(DISK_DIR, {create: true});
    const open = async name => {
      const handle = await dir.getFileHandle(name, {create: true});
      // A worker that was just stopped lets go of its handles a little later.
      for (let attempt = 0; ; attempt++) {
        try {
          return await handle.createSyncAccessHandle();
        } catch (error) {
          if (!isHeldElsewhere(error) || attempt === 100) throw error;
          await new Promise(resolve => setTimeout(resolve, 50));
        }
      }
    };
    const map = await open('disk.map');
    return {map, data: await open('disk.data')};
  }

  constructor({data, map}, onUnkept) {
    this.onUnkept = onUnkept;
    this.data = data;
    this.file = map;
    this.map = new Uint32Array(DISK_BYTES / EXTENT);
    this.used = 0;
    this.rootKey = null;
  }

  async load() {
    const header = new Uint32Array(MAP_HEADER / 4);
    this.file.read(new Uint8Array(header.buffer), {at: 0});
    if (header[0] === MAP_MAGIC && header[1] === 1) {
      this.rootKey = new Uint8Array(header.buffer, 8, 64).slice();
      this.file.read(new Uint8Array(this.map.buffer), {at: MAP_HEADER});
      for (const extent of this.map) if (extent > this.used) this.used = extent;
      return;
    }
    this.rootKey = await makeRootKey();
    this.file.write(new Uint8Array(this.map.buffer), {at: MAP_HEADER});
    header[0] = MAP_MAGIC;
    header[1] = 1;
    new Uint8Array(header.buffer).set(this.rootKey, 8);
    this.file.write(new Uint8Array(header.buffer), {at: 0});
    this.flush();
  }

  /** Calls run(extent, offset in it, offset in the buffer, length) piece by piece. */
  static pieces(offset, length, run) {
    for (let done = 0; done < length; ) {
      const at = offset + done;
      const inside = at % EXTENT;
      const take = Math.min(EXTENT - inside, length - done);
      run((at - inside) / EXTENT, inside, done, take);
      done += take;
    }
  }

  read(offset, length) {
    const out = new Uint8Array(Math.max(0, Math.min(length, DISK_BYTES - offset)));
    SparseDisk.pieces(offset, out.length, (extent, inside, at, take) => {
      const place = this.map[extent];
      if (place) this.data.read(out.subarray(at, at + take), {at: (place - 1) * EXTENT + inside});
    });
    return out;
  }

  write(offset, bytes) {
    const length = Math.max(0, Math.min(bytes.length, DISK_BYTES - offset));
    SparseDisk.pieces(offset, length, (extent, inside, at, take) => {
      const piece = bytes.subarray(at, at + take);
      if (this.map[extent]) {
        put(this.data, piece, (this.map[extent] - 1) * EXTENT + inside);
        return;
      }
      const whole = new Uint8Array(EXTENT);
      whole.set(piece, inside);
      put(this.data, whole, this.used * EXTENT);
      put(this.file, new Uint8Array(Uint32Array.of(this.used + 1).buffer), MAP_HEADER + extent * 4);
      this.map[extent] = ++this.used;
    });
    return length;
  }

  flush() {
    this.data.flush();
    this.file.flush();
  }

  /** The phone's storage writes nothing more after an error, until its next start. */
  lost(error) {
    this.onUnkept?.(`The phone's data is not kept any more: ${error.message}`);
    this.onUnkept = null;
  }

  /** Writes everything and lets the next worker have the files. */
  close() {
    this.flush();
    this.data.close();
    this.file.close();
  }
}

/** The disk as a WASI file. */
class DiskInode {
  constructor(disk) {
    this.ino = 0x200001n;
    this.disk = disk;
  }
  stat() {
    return new wasi.Filestat(this.ino, wasi.FILETYPE_REGULAR_FILE, BigInt(DISK_BYTES));
  }
  path_open() {
    return {ret: wasi.ERRNO_SUCCESS, fd_obj: new OpenDisk(this)};
  }
}

class OpenDisk extends Fd {
  constructor(inode) {
    super();
    this.inode = inode;
  }
  attempt(run, failed, keeps = false) {
    try {
      return {ret: wasi.ERRNO_SUCCESS, ...run()};
    } catch (error) {
      console.error('disk:', error);
      if (keeps) this.inode.disk.lost(error);
      return {ret: error.name === 'QuotaExceededError' ? wasi.ERRNO_NOSPC : wasi.ERRNO_IO, ...failed};
    }
  }
  fd_fdstat_get() {
    const fdstat = new wasi.Fdstat(wasi.FILETYPE_REGULAR_FILE, 0);
    fdstat.fs_rights_base = 0x1fffffffn;
    return {ret: wasi.ERRNO_SUCCESS, fdstat};
  }
  fd_filestat_get() {
    return {ret: wasi.ERRNO_SUCCESS, filestat: this.inode.stat()};
  }
  fd_pread(size, offset) {
    return this.attempt(() => ({data: this.inode.disk.read(Number(offset), size)}), {data: new Uint8Array(0)});
  }
  fd_pwrite(data, offset) {
    return this.attempt(() => ({nwritten: this.inode.disk.write(Number(offset), data)}), {nwritten: 0}, true);
  }
  fd_sync() {
    return this.attempt(() => this.inode.disk.flush(), {}, true).ret;
  }
  fd_datasync() {
    return this.fd_sync();
  }
}
