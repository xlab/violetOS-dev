#!/usr/bin/env python3
"""Boot VioletOS in the native tinyarm, for iterating without a browser.

  scripts/native.py [--state DIR] [--seconds N] [--shot FILE.png] [--script "..."]
                    [--shell PORT [--shell-run "ls /apps; uname -a"]...]

The machine is the one the web app builds in the browser: same config, same
memory words. Guest RAM is a shared file (tinyarm -ram-file), so this script
reads the framebuffer and speaks the memory protocols from outside, as the page
does through the shared WebAssembly memory (docs/specs/phone-controller.md).

--script runs steps once Home is up, separated by ';':
  wait S | tap X Y | drag X0 Y0 X1 Y1 [MS] | home | launch NAME | apps | power |
  sys LINE | shot FILE | log

--shell PORT serves the phone's network (net_relay.py of a VioletOS checkout,
VIOLETOS_TREE), starts /apps/vsh and answers it on 127.0.0.1:PORT (0: any port).
--shell-run runs a command line in a pane of its own, after --script, and prints
what it printed; the script ends with the status of the last one. A line may have
up to 4074 bytes.

Without --seconds it runs until the steps are done, or 30 s if there are none.
"""
import argparse, binascii, hashlib, importlib.util, json, mmap, os, struct, subprocess, sys, threading, time, zlib
from pathlib import Path

sys.dont_write_bytecode = True
from native_shell import LONGEST_LINE, Shell  # noqa: E402

ROOT = Path(__file__).resolve().parent.parent
RAM = 0x4000_0000
FB, WIDTH, HEIGHT = 0x7945_0000, 720, 1600
FRAME = FB + WIDTH * HEIGHT * 4
DIRTY = 0x5452_4944
LOG = 0x4922_0000
POWER = 0x4900_2000
CLOCK = 0x4910_0f00
NETWORKS = [("VIOLET LAB", None), ("GUEST WIFI", None), ("VIOLET HOME", "violet-home")]

VSHM = 0x4d48_5356
TOUCH_HEADER, TOUCH_RING, DISPLAY_ACK = 0x4912_0000, 0x4912_1000, 0x4912_2000
COMMAND_HEADER, GUEST_HEADER, EVENTS = 0x4912_4000, 0x4912_8000, 0x4912_9000
LARGE, COMMANDS = 0x4913_8000, 0x4914_0000
OP = {"launch": 5, "home": 6, "apps": 7, "power": 15, "set": 18, "sys": 19}
DOWN, MOVE, UP = 1, 2, 3
HOME_RUNS = 256


def clock_words():
    """The wall clock and 32 bytes of entropy ("RSM1")."""
    block = struct.pack("<IIQ", 0x314d_5352, 1, time.time_ns()) + os.urandom(32)
    block += struct.pack("<I", binascii.crc32(block))
    return [(CLOCK + at, struct.unpack_from("<I", block, at)[0]) for at in range(0, len(block), 4)]


def words(session):
    """(address, value) of every boot word (VioletOS tools/run.py, phone-controller.md 1 and 4.6)."""
    out = []
    for i, (name, password) in enumerate(NETWORKS):
        record = (binascii.crc32(name.encode()) or 2).to_bytes(4, "little") + name.encode().ljust(16, b"\0")
        out += [(0x4900_1100 + i * 20 + o, int.from_bytes(record[o:o + 4], "little")) for o in range(0, 20, 4)]
        if password:
            pmk = hashlib.pbkdf2_hmac("sha1", password.encode(), name.encode(), 4096, 32)
            key = (1).to_bytes(4, "little") + pmk
            out += [(0x4900_1200 + i * 36 + o, int.from_bytes(key[o:o + 4], "little")) for o in range(0, 36, 4)]
    for header in (TOUCH_HEADER, COMMAND_HEADER):
        out += [(header, VSHM), (header + 4, 1), (header + 8, session)]
    return out + clock_words() + [(0x4900_1000, 1), (POWER, 85), (0x4900_0000, 0), (0x4900_0010, 0),
                                  (0x4900_003c, 0x4442_4c31), (0x4900_5000, 0)]


def plan(bundle: Path):
    """(cores, entry, [(file, address)]) of a pack made by pack.mjs, or of the source bundle."""
    if (bundle / "manifest.json").exists():
        pack = json.loads((bundle / "manifest.json").read_text())
        return pack["cores"], pack["entry"], [(bundle / image["file"], image["addr"]) for image in pack["images"]]
    source = json.loads((bundle / "tinyarm64.json").read_text())
    return source["cores"], source["entry"], [(bundle / source["image"], source["load"]), (bundle / "initfs.cpio", 0x4a00_0000)]


def prepare(state: Path, bundle: Path, session):
    state.mkdir(parents=True, exist_ok=True)
    for name, size in (("emulator.disk", 1 << 30), ("emulator.disk.packages", 4 << 20)):
        if not (state / name).exists():
            with (state / name).open("wb") as stream:
                stream.truncate(size)
    key = state / "emulator.disk.rootkey"
    if not key.exists():
        head = b"VRK1" + (1).to_bytes(4, "little") + os.urandom(32)
        key.touch(0o600)
        key.write_bytes(head + hashlib.sha256(head).digest()[:24])
    cores, entry, images = plan(bundle)
    config = {
        "version": 1, "machine": "virt", "memory_size": 1024, "cpus": cores, "entry": entry,
        "images": [{"file": str(file), "addr": addr} for file, addr in [(key, 0x4900_3000), *images]],
        "words": [{"addr": a, "value": v} for a, v in words(session)],
        "uarts": 1,
        "rng": {"slot": 16},
        "drive0": {"file": str(state / "emulator.disk"), "readonly": False, "slot": 0},
        "drive1": {"file": str(state / "emulator.disk.packages"), "readonly": False, "slot": 24},
        "eth0": {"driver": "none", "mac": "52:54:00:56:00:01", "slot": 8},
        "displays": [{"addr": FB, "width": WIDTH, "height": HEIGHT, "format": "XR24", "frame_addr": FRAME}],
    }
    (state / "config").write_text(json.dumps(config, indent=1))
    return state / "config"


def png(path, width, height, xrgb):
    rows = bytearray()
    for y in range(height):
        row = xrgb[y * width * 4:(y + 1) * width * 4]
        rgb = bytearray(width * 3)
        rgb[0::3], rgb[1::3], rgb[2::3] = row[2::4], row[1::4], row[0::4]
        rows += b"\0" + rgb
    chunk = lambda kind, data: struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    Path(path).write_bytes(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0))
                           + chunk(b"IDAT", zlib.compress(bytes(rows), 3)) + chunk(b"IEND", b""))


def start_relay(ram: Path, hosts):
    """The phone's network, from the VioletOS checkout, which is only read."""
    tree = Path(os.environ.get("VIOLETOS_TREE") or ROOT / "VioletOS")
    spec = importlib.util.spec_from_file_location("net_relay", tree / "tools/net_relay.py")
    if not Path(spec.origin).exists():
        raise SystemExit(f"--shell needs {spec.origin} (set VIOLETOS_TREE)")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    # It would send the phone's traffic through a Violet Agent running on this Mac.
    module.local_companion = lambda: None
    # The caller's own names stay: a stand-in for some server, for one.
    os.environ["VIOLET_NET_HOSTS"] = json.dumps({**json.loads(os.environ.get("VIOLET_NET_HOSTS") or "{}"), **hosts})

    class Relay(module.Relay):
        def put(self, slot, i, value):
            # One store. Its own struct.pack_into clears the word first, and a head that the phone reads as 0 looks like
            # a full ring: it takes in 16 KiB that nobody sent.
            memoryview(self.mem).cast("I")[(module.HEADERS + slot * module.HEADER) // 4 + i] = value & 0xffff_ffff

    relay = Relay(ram)
    relay.start()
    return relay


class Machine:
    def __init__(self, state, bundle, tinyarm, tinyarm_args=(), quiet=False, shell_port=None):
        self.start = time.monotonic()
        self.quiet = quiet
        self.session = int.from_bytes(os.urandom(4), "little") or 1
        # The web addresses that the shell asked to open.
        self.pages = []
        # First: when the port is taken nothing has been started yet.
        self.shell = None if shell_port is None else Shell(shell_port, self.note, self.host_request)
        state = Path(state)
        config = prepare(state, Path(bundle), self.session)
        ram = state / "ram"
        ram.unlink(missing_ok=True)
        command = [tinyarm, "-config", str(config), "-ram-file", str(ram), *tinyarm_args]
        self.process = subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        while not ram.exists() or ram.stat().st_size != 1 << 30:
            if self.process.poll() is not None:
                raise SystemExit(f"tinyarm exited with {self.process.returncode}")
            time.sleep(0.01)
        with ram.open("r+b") as stream:
            self.ram = mmap.mmap(stream.fileno(), 0)
        self.words = memoryview(self.ram).cast("I")
        self.relay = None
        if self.shell:
            self.relay = start_relay(ram, {"shell.violet": f"127.0.0.1:{self.shell.port}"})
        self.log_seen, self.log_text, self.log_lines = 0, b"", []
        self.first_frame = None
        self.fingers = {}
        self.touch_seq = self.command_head = self.events_seen = 0
        self.command_lock = threading.Lock()
        threading.Thread(target=self.console, daemon=True).start()
        threading.Thread(target=self.watch, daemon=True).start()

    def note(self, text):
        # Not print: threads write here until the process ends, and Python aborts when one holds sys.stderr then.
        os.write(2, f"[{time.monotonic() - self.start:7.2f}] {text}\n".encode())

    def running(self):
        return self.process.poll() is None

    def stop(self):
        if self.running():
            self.process.terminate()
        self.process.wait()
        if self.relay:
            self.relay.stop()
        self.note(f"tinyarm: {self.process.returncode}, first frame: {self.first_frame}")

    # ------------------------------------------------------------ memory, serial

    def word(self, addr):
        return struct.unpack_from("<I", self.ram, addr - RAM)[0]

    def store(self, addr, value):
        # One store: struct.pack_into clears the word first, and the phone may read it then.
        self.words[(addr - RAM) // 4] = value & 0xffff_ffff

    def read(self, addr, size):
        return self.ram[addr - RAM:addr - RAM + size]

    def write(self, addr, data):
        self.ram[addr - RAM:addr - RAM + len(data)] = data

    def uart(self, data):
        self.process.stdin.write(b"\x1eMTMUX1|I|0|" + data.hex().encode() + b"\n")
        self.process.stdin.flush()

    def console(self):
        line = b""
        for frame in self.process.stdout:
            parts = frame.rstrip(b"\n").split(b"|")
            if len(parts) != 4 or parts[2] != b"0":
                continue
            line += bytes.fromhex(parts[3].decode())
            *done, line = line.split(b"\n")
            for text in done:
                if not self.quiet:
                    self.note("serial: " + text.decode(errors="replace").rstrip("\r"))
        if line:
            self.note("serial: " + line.decode(errors="replace"))

    def watch(self):
        while self.running():
            if self.first_frame is None and self.word(FRAME) == DIRTY:
                self.first_frame = time.monotonic() - self.start
                self.note("first frame")
            for line in self.log():
                self.log_lines.append(line)
                if not self.quiet:
                    self.note("log: " + line)
            time.sleep(0.02)

    def log(self):
        """New whole lines of the Open Runtime's log ring (0x49220000: "OLOG",
        bytes ever written, then a 4088-byte ring)."""
        if self.word(LOG) != 0x474f_4c4f:
            return []
        total, size = self.word(LOG + 4), 4088
        start = max(self.log_seen, total - size)
        self.log_seen = total
        data = self.read(LOG + 8, size)
        self.log_text += bytes(data[at % size] for at in range(start, total))
        *done, self.log_text = self.log_text.split(b"\n")
        return [line.decode(errors="replace") for line in done]

    def shot(self, path):
        png(path, WIDTH, HEIGHT, self.read(FB, WIDTH * HEIGHT * 4))
        self.note(f"wrote {path}")

    def wait_for(self, what, test, seconds):
        end = time.monotonic() + seconds
        while not (value := test()):
            if not self.running():
                raise SystemExit(f"tinyarm exited with {self.process.returncode} while waiting for {what}")
            if time.monotonic() > end:
                raise SystemExit(f"no {what} within {seconds} s")
            time.sleep(0.01)
        return value

    # ------------------------------------------------------------ touch

    def touch(self, x, y, state, slot=0):
        x, y = min(max(int(x), 0), WIDTH - 1), min(max(int(y), 0), HEIGHT - 1)
        self.wait_for("touch", lambda: self.word(DISPLAY_ACK) == VSHM and self.word(DISPLAY_ACK + 8) == self.session, 30)
        self.fingers[slot] = (x, y)
        contacts = [(*at, s, state if s == slot else MOVE) for s, at in self.fingers.items()]
        if state == UP:
            del self.fingers[slot]
        self.touch_seq += 1
        frame = struct.pack("<IHHQ", self.touch_seq, len(contacts), (not self.fingers) | (len(contacts) > 1) << 1, 0)
        frame += b"".join(struct.pack("<HHBBH", cx, cy, s, st, 0) for cx, cy, s, st in contacts)
        self.write(TOUCH_RING + (self.touch_seq - 1) % 64 * 64, frame.ljust(64, b"\0"))
        self.store(TOUCH_HEADER + 0x14, self.touch_seq)
        self.store(TOUCH_HEADER + 0x10, self.touch_seq)
        self.uart(b"\x5a\x5a")

    def tap(self, x, y):
        self.touch(x, y, DOWN)
        time.sleep(0.06)
        self.touch(x, y, UP)

    def drag(self, x0, y0, x1, y1, ms=300):
        steps = min(max(int(ms / 25), 4), 24)
        self.touch(x0, y0, DOWN)
        for i in range(1, steps + 1):
            time.sleep(ms / steps / 1000)
            self.touch(x0 + (x1 - x0) * i / steps, y0 + (y1 - y0) * i / steps, MOVE)
        time.sleep(0.025)
        self.touch(x1, y1, UP)

    # ------------------------------------------------------------ commands to the Open Runtime

    def telemetry(self):
        """(flags, name of the app in front, frames presented), or None before the runtime runs."""
        if self.word(GUEST_HEADER) != VSHM or self.word(GUEST_HEADER + 8) != self.session:
            return None
        for _ in range(100):
            before = self.word(GUEST_HEADER + 0x80)
            flags, presents = self.word(GUEST_HEADER + 0x84), self.word(GUEST_HEADER + 0x94)
            name = self.read(GUEST_HEADER + 0xa0, 32).split(b"\0")[0].decode(errors="replace")
            if before % 2 == 0 and before == self.word(GUEST_HEADER + 0x80):
                return flags, name, presents
        return None

    def home_runs(self):
        seen = self.telemetry()
        return bool(seen and seen[0] & HOME_RUNS and seen[2])

    def wait_home(self):
        # The phone first collects random numbers from the jitter of its timer:
        # 5 to 30 s, and minutes when this Mac is very busy.
        self.wait_for("Home", self.home_runs, 300)
        self.note("Home runs")
        time.sleep(1)

    def command(self, *requests, seconds=15):
        """Queues [(name, payload, flags, arg0)] as one batch; the answers as [(status, bytes)]."""
        with self.command_lock:
            first = self.command_head + 1
            for name, payload, flags, arg0 in requests:
                self.command_head += 1
                body = payload.encode()
                slot = struct.pack("<IHHIIQHH", self.command_head, OP[name], flags, arg0, 0, 0, len(body), 0) + body
                self.write(COMMANDS + (self.command_head - 1) % 128 * 512, slot.ljust(512, b"\0"))
            self.store(COMMAND_HEADER + 0x10, self.command_head)
            self.store(COMMAND_HEADER + 0x14, self.command_head)
            self.uart(b"\xa5\xa5")
            answers = {}
            self.wait_for("answer from the phone", lambda: self.events(answers) or len(answers) == len(requests), seconds)
            return [answers[first + i] for i in range(len(requests))]

    def events(self, answers):
        head = self.word(GUEST_HEADER + 0x1c)
        while self.events_seen != head:
            at = EVENTS + self.events_seen % 64 * 256
            self.events_seen += 1
            _, kind, flags, request, status, arg0, arg1, _, size, _ = struct.unpack("<IHHIiIIQHH", self.read(at, 36))
            if kind != 1:
                continue
            body = self.read(at + 36, min(size, 220))
            if flags & 1:
                body = self.read(LARGE, min(arg0, 32768)) if self.word(GUEST_HEADER + 0x34) == arg1 else b""
            answers[request] = (status, body)

    def ask(self, name, payload="", arg0=0):
        [(status, body)] = self.command((name, payload, 0, arg0))
        if status < 0:
            raise SystemExit(f"{name} {payload}: the phone answered {status}")
        return body.decode(errors="replace")

    # ------------------------------------------------------------ shell

    def host_request(self, text):
        """What the phone refuses to an app in the background and a shell asked for."""
        verb, _, what = text.partition(" ")
        if what.startswith(("https://", "http://")):
            self.pages.append(what)
            return "ok"
        try:
            self.ask(*(("home",) if verb == "home" else ("launch", what)))
            return "ok"
        except SystemExit as refusal:
            return str(refusal)

    def start_shell(self):
        """vsh dials out once it runs; launching it puts it in front, so Home follows in the same batch."""
        if self.shell.connected.is_set():
            return
        front = self.telemetry()[1]
        back = ("launch", front, 1, 0) if front not in ("", "home", "apps") else ("home", "", 1, 0)
        [(status, body), _] = self.command(("launch", "vsh", 1, 0), back)
        if status < 0:
            raise SystemExit(f"the phone cannot start /apps/vsh: {status}")
        self.note(f"vsh: {body.decode(errors='replace')}")
        self.wait_for("connection from vsh", self.shell.connected.is_set, 20)

    def step(self, line):
        name, _, rest = line.strip().partition(" ")
        args = rest.split()
        if name == "wait":
            time.sleep(float(args[0]))
        elif name == "tap":
            self.tap(*map(float, args))
        elif name == "drag":
            self.drag(*map(float, args))
        elif name == "home":
            self.ask("home")
        elif name == "launch":
            self.note(self.ask("launch", args[0]))
        elif name == "apps":
            for app in json.loads(self.ask("apps"))["apps"]:
                self.note(f"app: {json.dumps(app)}")
        elif name == "power":
            self.ask("power", arg0=2)
        elif name == "sys":
            self.note(f"sys {rest}: {self.ask('sys', rest).rstrip()}")
        elif name == "shot":
            self.shot(rest)
        elif name == "log":
            print("\n".join(self.log_lines))
        else:
            raise SystemExit(f"no such step: {line}")


def arguments(description=__doc__):
    """The options every script that boots the phone has."""
    folders = [ROOT / "packs" / name for name in ("violetos", "source/built", "source/app-bundle")]
    parser = argparse.ArgumentParser(description=description, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--state", default=str(ROOT / "packs/native"))
    parser.add_argument("--bundle", default=str(next((f for f in folders if (f / "initfs.cpio").exists()), folders[0])))
    checkout = Path(os.environ.get("TINYARM_DIR") or ROOT / "vendor/tinyarm")
    parser.add_argument("--tinyarm", default=str(checkout / "zig-out/bin/tinyarm"))
    parser.add_argument("--tinyarm-arg", action="append", default=[])
    parser.add_argument("--quiet", action="store_true", help="do not print the phone's serial output and log")
    return parser


def main():
    parser = arguments()
    parser.add_argument("--seconds", type=float)
    parser.add_argument("--shot")
    parser.add_argument("--script", default="")
    parser.add_argument("--shell", type=int, metavar="PORT")
    parser.add_argument("--shell-run", action="append", default=[], metavar="LINE")
    args = parser.parse_args()
    if args.shell_run and args.shell is None:
        parser.error("--shell-run needs --shell PORT")
    for line in args.shell_run:
        if (size := len(line.encode())) > LONGEST_LINE:
            parser.error(f"--shell-run {line[:40]!r}...: this line has {size} bytes, and the phone's shell takes it in one frame, "
                         f"which has room for {LONGEST_LINE}; write a longer one into a file on the phone first, in parts")
    steps = [step for step in args.script.split(";") if step.strip()]
    busy = steps or args.shell is not None
    seconds = args.seconds if args.seconds is not None else 0 if busy else 30
    machine = Machine(args.state, args.bundle, args.tinyarm, args.tinyarm_arg, args.quiet, args.shell)
    status = 0
    try:
        if busy:
            machine.wait_home()
        for step in steps:
            machine.step(step)
        if machine.shell:
            machine.start_shell()
        for line in args.shell_run:
            status, output = machine.shell.run(line)
            sys.stdout.buffer.write(output)
            sys.stdout.flush()
            machine.note(f"{line!r}: exit status {status}")
        while time.monotonic() - machine.start < seconds and machine.running():
            time.sleep(0.02)
        if args.shot:
            machine.shot(args.shot)
    finally:
        machine.stop()
    sys.exit(status)


if __name__ == "__main__":
    main()
