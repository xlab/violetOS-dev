"""The host's end of the phone's shell: frames over one TCP connection that
/apps/vsh opens (docs/specs/shell.md 8.3)."""
import itertools, queue, socket, struct, threading, time

HELLO, OPEN, OPENED, DATA, RESIZE, SIGNAL, CLOSE, EXIT, PING, CREDIT, HOSTREQ = range(1, 12)
MAGIC = 0x3148_5356
# The phone hangs up at a longer frame. A command line comes in one with the pane's size and the terminal's name.
LONGEST = 4096
TERM = "xterm-256color"
LONGEST_LINE = LONGEST - 4 - 2 - len(TERM) - 2


class Pane:
    def __init__(self, shell, number):
        self.shell, self.number = shell, number
        self.output = b""
        self.status = None
        self.changed = threading.Condition()

    def type(self, data):
        self.shell.send(DATA, self.number, data if isinstance(data, bytes) else data.encode())

    def resize(self, cols, rows):
        self.shell.send(RESIZE, self.number, struct.pack("<HH", cols, rows))

    def signal(self, number):
        self.shell.send(SIGNAL, self.number, bytes([number]))

    def close(self):
        self.shell.send(CLOSE, self.number)

    def wait(self, test, seconds):
        """Waits until test(self) is true; False when it stays false or the pane ends first."""
        end = time.monotonic() + seconds
        with self.changed:
            while not test(self):
                if self.status is not None or not self.changed.wait(end - time.monotonic()):
                    return bool(test(self))
            return True

    def expect(self, text, seconds=20):
        """Takes the output up to and with `text`, and returns it."""
        text = text.encode()
        if not self.wait(lambda pane: text in pane.output, seconds):
            raise TimeoutError(f"pane {self.number}: no {text!r} in {self.output!r} (status {self.status})")
        with self.changed:
            at = self.output.index(text) + len(text)
            taken, self.output = self.output[:at], self.output[at:]
        return taken.decode(errors="replace")


def pack(kind, pane, payload):
    return struct.pack("<BBHI", kind, 0, pane, len(payload)) + payload


def frames(connection):
    stream = connection.makefile("rb")
    while head := stream.read(8):
        kind, _, pane, size = struct.unpack("<BBHI", head)
        if size > LONGEST:
            raise ValueError(f"a frame of {size} bytes")
        yield kind, pane, stream.read(size)


class Shell:
    """Listens on 127.0.0.1:port. One phone at a time: a new connection replaces the old.
    `host_request` is given what a shell asks for, and returns the answer: "ok", or why not."""

    def __init__(self, port, note, host_request):
        self.note, self.host_request = note, host_request
        self.connected = threading.Event()
        self.pings = 0
        self.panes, self.next = {}, 1
        self.connection = None
        self.lock = threading.Lock()
        self.requests = queue.Queue()
        self.listener = socket.create_server(("127.0.0.1", port))
        self.port = self.listener.getsockname()[1]
        threading.Thread(target=self.accept, daemon=True).start()
        threading.Thread(target=self.serve_requests, daemon=True).start()

    def accept(self):
        while True:
            connection, _ = self.listener.accept()
            threading.Thread(target=self.serve, args=(connection,), daemon=True).start()

    def serve(self, connection):
        try:
            received = frames(connection)
            first = next(received, None)
            if first and first[0] == HOSTREQ:
                # A shell that a program started asks once, and has no panes.
                connection.sendall(pack(HOSTREQ, 0, self.host_request(first[2].decode()).encode()))
                return connection.shutdown(socket.SHUT_RDWR)
            if self.connection:
                self.connection.close()
            self.connection = connection
            for frame in filter(None, itertools.chain([first], received)):
                self.frame(*frame)
        except (OSError, ValueError, struct.error) as error:
            self.note(f"shell: {error}")
        self.connected.clear()
        self.note("shell: the phone hung up")
        for pane in list(self.panes.values()):
            self.finish(pane, -1)

    def serve_requests(self):
        while True:
            self.host_request(self.requests.get())

    def frame(self, kind, number, payload):
        pane = self.panes.get(number)
        if kind == HELLO:
            magic, version, _, pid = struct.unpack_from("<IHHI", payload)
            if (magic, version) != (MAGIC, 1):
                raise ValueError(f"not a shell: {payload!r}")
            self.note(f"shell: pid {pid}, {payload[12:].decode(errors='replace')}")
            self.send(HELLO, 0, struct.pack("<IHHI", MAGIC, 1, 0, 0))
            self.connected.set()
        elif kind == PING:
            self.pings = struct.unpack("<Q", payload)[0]
        elif kind == HOSTREQ:
            self.requests.put(payload.decode())
        elif pane and kind == DATA:
            with pane.changed:
                pane.output += payload
                pane.changed.notify_all()
            self.send(CREDIT, number, struct.pack("<I", len(payload)))
        elif pane and kind == OPENED and struct.unpack("<I", payload)[0]:
            self.finish(pane, -struct.unpack("<I", payload)[0])
        elif pane and kind == EXIT:
            self.finish(pane, struct.unpack("<i", payload)[0])

    def finish(self, pane, status):
        del self.panes[pane.number]
        with pane.changed:
            pane.status = status
            pane.changed.notify_all()

    def send(self, kind, pane, payload=b""):
        if len(payload) > LONGEST:
            raise ValueError(f"{len(payload)} bytes do not fit into a frame, which has {LONGEST} at most")
        with self.lock:
            self.connection.sendall(pack(kind, pane, payload))

    def open(self, command="", cols=80, rows=24, term=TERM):
        pane = Pane(self, self.next)
        self.next += 1
        self.panes[pane.number] = pane
        payload = struct.pack("<HH", cols, rows)
        for text in (term, command) if command else (term,):
            payload += struct.pack("<H", len(text.encode())) + text.encode()
        self.send(OPEN, pane.number, payload)
        return pane

    def run(self, command, seconds=120):
        """(exit status, output) of one command line."""
        pane = self.open(command)
        if not pane.wait(lambda pane: pane.status is not None, seconds):
            raise SystemExit(f"{command!r} still runs after {seconds} s: {pane.output!r}")
        return pane.status, pane.output.replace(b"\r\n", b"\n")
