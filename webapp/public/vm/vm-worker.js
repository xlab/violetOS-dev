/* global WASI, ConsoleStdout, Directory, File, Fd, PreopenDirectory, wasi, TinyArmJitHost, SparseDisk, DiskInode */
/*
 * Runs VioletOS in TinyARM. This worker is the machine's core 0 and its devices;
 * each other core is a worker of its own (core-worker.js). _start() does
 * not return while the machine runs, so nothing here can receive messages then:
 * input, and the wish to stop, come through shared memory.
 */
// Every file here is of the version in this worker's address.
const VERSION = self.location.search;
importScripts(...['./browser_wasi_shim/index.js', './tinyarm-jit.js', './disk.js'].map(name => name + VERSION));

const RAM_MIB = 1024;
const WASM_PAGE = 65536;
/** RAM, and what TinyARM itself keeps: code, translated blocks, TLBs, stacks. */
const MIN_PAGES = ((RAM_MIB + 512) * 2 ** 20) / WASM_PAGE;
const ROOT_KEY = 0x49003000;
const SCREEN = {addr: 0x79450000, width: 720, height: 1600, format: 'XR24', frame_addr: 0x798b500c};

/** An image that can use a graphics chip has the random generator elsewhere: the driver of the chip owns that slot's page. */
const RNG_SLOT = {before: 16, besideGpu: 9};

const say = (type, fields) => postMessage({type, ...fields});

self.onmessage = event => {
  self.onmessage = null;
  boot(event.data).then(
    code => say('exit', {code}),
    error => say('failed', {message: error?.message || String(error), stack: error?.stack}),
  );
};

/** Bytes for the guest, written by another thread: read index, write index, data. */
class InputRing extends Fd {
  constructor(ring) {
    super();
    this.indexes = new Int32Array(ring, 0, 2);
    this.data = new Uint8Array(ring, 8);
  }
  fd_fdstat_get() {
    const fdstat = new wasi.Fdstat(wasi.FILETYPE_CHARACTER_DEVICE, 0);
    fdstat.fs_rights_base = BigInt(wasi.RIGHTS_FD_READ);
    return {ret: wasi.ERRNO_SUCCESS, fdstat};
  }
  fd_filestat_get() {
    return {ret: wasi.ERRNO_SUCCESS, filestat: new wasi.Filestat(0n, wasi.FILETYPE_CHARACTER_DEVICE, 0n)};
  }
  fd_read(size) {
    const from = Atomics.load(this.indexes, 0);
    const waiting = (Atomics.load(this.indexes, 1) - from + this.data.length) % this.data.length;
    const data = new Uint8Array(Math.min(size, waiting));
    for (let i = 0; i < data.length; i++) data[i] = this.data[(from + i) % this.data.length];
    Atomics.store(this.indexes, 0, (from + data.length) % this.data.length);
    return {ret: wasi.ERRNO_SUCCESS, data};
  }
  ready() {
    return Atomics.load(this.indexes, 0) !== Atomics.load(this.indexes, 1);
  }
}

/** A downloaded image. TinyARM reads it into RAM once, front to back; then it is let go. */
class ImageInode {
  constructor(bytes) {
    this.ino = 0x200002n;
    this.bytes = bytes;
    this.size = bytes.length;
  }
  stat() {
    return new wasi.Filestat(this.ino, wasi.FILETYPE_REGULAR_FILE, BigInt(this.size));
  }
  path_open() {
    return {ret: wasi.ERRNO_SUCCESS, fd_obj: new OpenImage(this)};
  }
}

class OpenImage extends Fd {
  constructor(inode) {
    super();
    this.inode = inode;
  }
  fd_fdstat_get() {
    return {ret: wasi.ERRNO_SUCCESS, fdstat: new wasi.Fdstat(wasi.FILETYPE_REGULAR_FILE, 0)};
  }
  fd_filestat_get() {
    return {ret: wasi.ERRNO_SUCCESS, filestat: this.inode.stat()};
  }
  fd_pread(size, offset) {
    return {ret: wasi.ERRNO_SUCCESS, data: this.inode.bytes.subarray(Number(offset), Number(offset) + size)};
  }
  fd_close() {
    this.inode.bytes = new Uint8Array(0);
    return wasi.ERRNO_SUCCESS;
  }
}

/** TinyARM's console frames on stdout: RS "MTMUX1|D|<uart>|<hex>" LF. */
class ConsoleFrames {
  constructor(onBytes) {
    this.onBytes = onBytes;
    this.partial = '';
  }
  push(chunk) {
    const lines = (this.partial + new TextDecoder().decode(chunk)).split('\n');
    this.partial = lines.pop();
    for (const line of lines) {
      const [magic, kind, uart, hex] = line.split('|');
      if (magic !== '\x1eMTMUX1' || kind !== 'D' || uart !== '0') continue;
      const bytes = new Uint8Array(hex.length / 2);
      for (let i = 0; i < bytes.length; i++) bytes[i] = parseInt(hex.substr(i * 2, 2), 16);
      this.onBytes(bytes);
    }
  }
}

async function download(files, onProgress) {
  const total = files.reduce((sum, file) => sum + file.size, 0);
  let received = 0;
  return Promise.all(
    files.map(async ({url, size}) => {
      const response = await fetch(url);
      if (!response.ok) throw new Error(`${url}: HTTP ${response.status}`);
      const bytes = new Uint8Array(size);
      let at = 0;
      const reader = response.body.getReader();
      for (;;) {
        const {done, value} = await reader.read();
        if (done) break;
        if (at + value.length > size) throw new Error(`${url} is longer than its manifest says.`);
        bytes.set(value, at);
        at += value.length;
        received += value.length;
        onProgress(received / total);
      }
      if (at !== size) throw new Error(`${url} is shorter than its manifest says.`);
      return bytes;
    }),
  );
}

function sharedMemory() {
  // The maximum is a reservation of address space, which small devices refuse.
  for (const maximum of [65536, 49152, 32768, MIN_PAGES]) {
    try {
      return new WebAssembly.Memory({initial: 512, maximum, shared: true});
    } catch {
      // try less
    }
  }
  throw new Error(`This browser cannot give the phone its ${RAM_MIB / 1024} GB of memory.`);
}

/** What of the machine depends on whether the image has a driver for a graphics chip, and the page a chip for it. */
function chipDevices({gpu_slot: slot}, gpu) {
  if (!Number.isInteger(slot)) return {rng: {slot: RNG_SLOT.before}};
  const rng = {slot: RNG_SLOT.besideGpu};
  if (!gpu) return {rng};
  // events_read, events_clear, no screens, one capset; then the page's own: the picture's size and rate, which its worker keeps right.
  const config = [...new Uint8Array(new Uint32Array([0, 0, 0, 1, SCREEN.width, SCREEN.height, 60]).buffer)];
  // VIRGL, CONTEXT_INIT, INDIRECT_DESC. The page's worker serves its queues (docs/specs/gpu.md).
  return {rng, host0: {device_id: 16, features: '0x10000011', queues: 2, config, slot}};
}

/** The page opens it while the image loads. Only a page that said so answers. */
function askForGpu() {
  return new Promise(resolve => {
    self.onmessage = ({data}) => {
      self.onmessage = null;
      resolve(data.gpu === true);
    };
    say('gpu');
  });
}

async function boot({manifestUrl, wasmUrl, words, ring, jit, maxTouchPoints, env, gpu: pageHasGpu}) {
  const manifest = await fetch(manifestUrl, {cache: 'no-cache'}).then(response => {
    if (!response.ok) throw new Error(`No VioletOS image at ${manifestUrl} (HTTP ${response.status}).`);
    return response.json();
  });
  const files = manifest.images.map(image => ({url: new URL(image.file, manifestUrl).href, size: image.size}));
  const [images, module, disk, gpu] = await Promise.all([
    download(files, fraction => say('progress', {text: 'Downloading VioletOS', fraction})),
    WebAssembly.compileStreaming(fetch(wasmUrl, {cache: 'no-cache'})),
    SparseDisk.open(message => say('unkept', {message})),
    pageHasGpu && Number.isInteger(manifest.gpu_slot) && askForGpu(),
  ]);
  say('progress', {text: 'Starting VioletOS', fraction: null});

  const config = {
    version: 1,
    machine: 'virt',
    memory_size: RAM_MIB,
    cpus: manifest.cores,
    entry: manifest.entry,
    images: [
      {file: '/phone/root-key', addr: ROOT_KEY},
      ...manifest.images.map((image, index) => ({file: `/phone/image${index}`, addr: image.addr})),
    ],
    words: words.map(([addr, value]) => ({addr, value})),
    uarts: 1,
    ...chipDevices(manifest, gpu),
    drive0: {file: '/phone/disk', readonly: false, slot: 0},
    eth0: {driver: 'none', mac: '52:54:00:56:00:01', slot: 8},
    displays: [SCREEN],
  };
  const phone = new Directory(
    new Map([
      ['config', new File(new TextEncoder().encode(JSON.stringify(config)), {readonly: true})],
      ['root-key', new File(disk.rootKey, {readonly: true})],
      ['disk', new DiskInode(disk)],
      ...images.map((bytes, index) => [`image${index}`, new ImageInode(bytes)]),
    ]),
  );
  const stdin = new InputRing(ring);
  const serial = new ConsoleFrames(bytes => say('serial', {bytes}));
  const complaints = bytes => say('stderr', {text: new TextDecoder().decode(bytes)});
  const args = ['tinyarm', '-config', '/phone/config', ...(jit ? [] : ['-no-jit'])];
  const system = new WASI(
    args,
    env,
    [
      stdin,
      new ConsoleStdout(bytes => serial.push(bytes)),
      new ConsoleStdout(complaints),
      new PreopenDirectory('/', new Map([['phone', phone]])),
    ],
    {debug: false},
  );
  system.wasiImport.poll_oneoff = (...pointers) => pollOneoff(system, stdin, ...pointers);

  const memory = sharedMemory();
  const mailbox = await startCores({module, memory, cores: manifest.cores, jit, maxTouchPoints});
  const jitHost = new TinyArmJitHost({memory, cpuIndex: 0, enabled: jit, maxTouchPoints});
  const instance = await WebAssembly.instantiate(module, {
    env: {memory},
    wasi_snapshot_preview1: system.wasiImport,
    tinyarm_host: {
      tinyarm_wasm_spawn_cpu(core, arg, stackTop) {
        const slot = core * 4;
        if (core < 1 || core >= manifest.cores) return -1;
        mailbox[slot + 1] = arg;
        mailbox[slot + 2] = stackTop;
        Atomics.store(mailbox, slot, 1);
        Atomics.notify(mailbox, slot, 1);
        return core;
      },
      ...jitHost.imports(),
    },
  });
  jitHost.bind(instance);
  say('machine', {memory, info: instance.exports.tinyarm_machine_info()});
  try {
    return system.start({exports: {...instance.exports, memory}});
  } finally {
    disk.close();
  }
}

/** Workers for cores 1 and up, ready and waiting for core 0 to start them. */
async function startCores({module, memory, cores, jit, maxTouchPoints}) {
  const mailbox = new Int32Array(new SharedArrayBuffer(cores * 16));
  const starting = [];
  for (let cpuIndex = 1; cpuIndex < cores; cpuIndex++) {
    const worker = new Worker('./core-worker.js' + VERSION);
    const {port1: page, port2: core} = new MessageChannel();
    postMessage({type: 'core', core: cpuIndex, port: page}, [page]);
    starting.push(
      new Promise((resolve, reject) => {
        worker.onmessage = ({data}) => {
          if (data.type === 'ready') resolve();
          else if (data.type === 'cpu-error') reject(new Error(`core ${cpuIndex}: ${data.detail}`));
        };
        worker.onerror = error => reject(new Error(`core ${cpuIndex}: ${error.message}`));
      }),
    );
    worker.postMessage(
      {
        type: 'init',
        module,
        memory,
        cpuIndex,
        mailboxSab: mailbox.buffer,
        jitEnabled: jit,
        jitStats: false,
        maxTouchPoints,
        baseTimeOrigin: performance.timeOrigin,
      },
      [core],
    );
  }
  await Promise.all(starting);
  return mailbox;
}

const sleeper = new Int32Array(new SharedArrayBuffer(4));

/** TinyARM asks for two things: is there input, and sleep until. */
function pollOneoff(system, stdin, subscriptions, events, count, countOut) {
  const view = new DataView(system.inst.exports.memory.buffer);
  subscriptions >>>= 0;
  events >>>= 0;
  let emitted = 0;
  for (let i = 0; i < count; i++) {
    const at = subscriptions + i * 48;
    const kind = view.getUint8(at + 8);
    if (kind === wasi.EVENTTYPE_FD_READ) {
      if (!stdin.ready()) continue;
    } else if (kind === wasi.EVENTTYPE_CLOCK) {
      const now = view.getUint32(at + 16, true) === wasi.CLOCKID_REALTIME ? Date.now() : performance.now();
      const time = Number(view.getBigUint64(at + 24, true)) / 1e6;
      const absolute = view.getUint16(at + 40, true) & wasi.SUBCLOCKFLAGS_SUBSCRIPTION_CLOCK_ABSTIME;
      const ms = absolute ? time - now : time;
      if (ms > 0) Atomics.wait(sleeper, 0, 0, ms);
    } else {
      return wasi.ERRNO_NOTSUP;
    }
    const out = events + emitted++ * 32;
    new Uint8Array(view.buffer, out, 32).fill(0);
    view.setBigUint64(out, view.getBigUint64(at, true), true);
    view.setUint8(out + 10, kind);
  }
  view.setUint32(countOut >>> 0, emitted, true);
  return wasi.ERRNO_SUCCESS;
}
