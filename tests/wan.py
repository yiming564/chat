"""Measure real TUI delivery through isolated, rate-limited loopback links."""
from collections import Counter
from contextlib import ExitStack, closing, contextmanager
import heapq
import os
import select
import socket
from socketserver import BaseRequestHandler, ThreadingTCPServer
from statistics import median
from threading import Event, Lock, Thread
from time import monotonic

from scenarios import Device
from terminal import Terminal


class Lane:
    """One shared serialization budget per direction, including WebSocket traffic."""

    def __init__(self, mbps):
        self.lock = Lock()
        self.rate = mbps * 1_000_000 / 8
        self.free = 0

    def due(self, size, delay):
        with self.lock:
            self.free = max(monotonic(), self.free) + size / self.rate
            return self.free + delay


class Link:
    def __init__(self, options):
        self.delay = options.rtt_ms / 2000
        self.up = Lane(options.up_mbps)
        self.down = Lane(options.down_mbps)
        self.active = False
        self.calls = Counter()
        self.acks = []
        self.gates = {}

    @contextmanager
    def hold(self, *ops):
        """Delay just the chosen response, leaving the rest of the link live."""
        hit, release = Event(), Event()
        for op in ops:
            self.gates[op] = hit, release
        try:
            yield hit
        finally:
            for op in ops:
                self.gates.pop(op, None)
            release.set()

    def serve(self, client, upstream):
        # Only record RPC numbers and times. Never log credentials or message bytes.
        client.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        upstream.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        pending = []
        prefix = b""
        op = None
        while True:
            now = monotonic()
            while pending and pending[0][0] <= now:
                _, dst, data, ack = heapq.heappop(pending)
                dst.sendall(data)
                if ack:
                    self.acks.append(monotonic())
            wait = max(0, pending[0][0] - now) if pending else None
            ready, _, _ = select.select([upstream, client], [], [], wait)
            for src in ready:
                data = src.recv(16384)
                if not data:
                    return
                sending = src is client
                dst = upstream if sending else client
                lane = self.up if sending else self.down
                ack = False
                if sending and (prefix or data.startswith(b"POST ")):
                    prefix = (prefix + data)[:8192]
                    _, split, body = prefix.partition(b"\r\n\r\n")
                    if split and len(body) >= 3:
                        op = body[2] if body[1] == 24 else body[1]
                        self.calls[op] += 1
                        prefix = b""
                if not sending and data.startswith(b"HTTP/"):
                    gate = self.gates.get(op)
                    if gate:
                        hit, release = gate
                        hit.set()
                        if not release.wait(45):
                            return
                    ack = op in (20, 32) and data.startswith(b"HTTP/1.1 200")
                    op = None
                if self.active:
                    due = lane.due(len(data), self.delay)
                    heapq.heappush(pending, (due, dst, data, ack))
                else:
                    dst.sendall(data)


@contextmanager
def shaped(address, options):
    host, port = address.rsplit(":", 1)
    assert host == "127.0.0.1"
    link = Link(options)

    class Handler(BaseRequestHandler):
        def handle(self):
            try:
                with socket.create_connection((host, int(port))) as backend:
                    link.serve(self.request, backend)
            except ConnectionError:
                pass

    with ThreadingTCPServer(("127.0.0.1", 0), Handler) as server:
        server.daemon_threads = True
        runner = Thread(target=server.serve_forever, args=(.05,), daemon=True)
        runner.start()
        try:
            yield f"http://127.0.0.1:{server.server_address[1]}", link
        finally:
            server.shutdown()
            runner.join()


def timeline(term):
    # Exclude the editor and sidebar. An echo there isn't a delivered message.
    return "\n".join("".join(row[term.width // 4:]) for row in term.cells[2:-5])


def pump(terms, check, timeout=12):
    """Timestamp frame changes without Terminal.until's settling interval."""
    deadline = monotonic() + timeout
    by_fd = {t.master: t for t in terms}
    while not check():
        if monotonic() >= deadline:
            for term in terms:
                print("\n".join("".join(row).rstrip() for row in term.cells))
            raise AssertionError("timeout waiting for the TUI")
        ready, _, _ = select.select(list(by_fd), [], [], .02)
        for fd in ready:
            t = by_fd[fd]
            assert t.proc.poll() is None
            t.consume(os.read(fd, 65536))


def benchmark(work, env, chat, options):
    assert 0 < options.rtt_ms <= 500 and options.up_mbps > 0 and options.down_mbps > 0
    assert 1 <= options.samples <= 50
    print(f"Link per client: {options.rtt_ms} ms RTT, {options.up_mbps} Mbps up, "
          f"{options.down_mbps} Mbps down", flush=True)
    with ExitStack() as stack:
        def device(name):
            url, link = stack.enter_context(shaped(env["CHAT_LISTEN"], options))
            d = Device(work, env, chat, url, name)
            d.register(name)
            return d, link

        alice, tx = device("Alice")
        bob, rx = device("Bob")
        room = alice("group", "Network")
        alice("invite", room, "Bob")
        bob("accept", room)
        alice("group", "Other")
        alice("sync")
        bob("sync")
        tx.active = rx.active = True
        a, b = (stack.enter_context(closing(Terminal(d))) for d in (alice, bob))
        terms = (a, b)

        def settled():
            for term in terms:
                term.until("E2EE", timeout=30, ready_when=lambda: "live" in "".join(term.cells[0]))

        settled()
        # Keep the receiver in the background for symmetric measurements.
        # Reading is exercised separately so its traffic is counted separately.
        b.type("\x1b[O")
        samples = []
        for i in range(options.samples + 1):
            text = f"Transit-{i:03d}"
            a.type("\x1b[200~" + text + "\x1b[201~")
            pump(terms, lambda: text in "".join(a.cells[-3]))
            tx.calls.clear()
            rx.calls.clear()
            tx.acks.clear()
            start = monotonic()
            a.type("\r")
            visible = {}

            def delivered():
                now = monotonic()
                for term in terms:
                    if term not in visible and text in timeline(term):
                        visible[term] = now
                return len(visible) == 2 and tx.acks

            pump(terms, delivered, timeout=30)
            settled()
            row = [round((t - start) * 1000, 1) for t in (visible[a], tx.acks[0], visible[b])]
            row.extend([tx.calls.total(), rx.calls.total()])
            print(f"{'cold' if i == 0 else 'warm'} {i}: local {row[0]} ms, HTTP ack {row[1]} ms, "
                  f"peer {row[2]} ms, RPCs {row[3:]} {dict(tx.calls)} {dict(rx.calls)}", flush=True)
            if i:
                samples.append(row)
        print("Median warm [local ms, ack ms, peer ms, sender RPCs, recipient RPCs]:",
              [round(median(column), 1) for column in zip(*samples)], flush=True)
        if options.wan_checks:
            resilience(work, terms, tx, rx, settled)
            linked = Device(work, env, chat, f"http://{env['CHAT_LISTEN']}", "Laptop", bob.password)
            linked("login", "Bob")
            new_device(terms, tx, linked, room, settled)
        a.quit()
        b.quit()


def resilience(work, terms, tx, rx, settled):
    a, b = terms
    assert rx.calls[20] == 0 and "✓✓" not in timeline(a)
    tx.acks.clear()
    burst = [f"Burst-{n:03d}" for n in range(6)]
    with tx.hold(21, 33) as hit:
        a.type("/sync\r")
        pump(terms, hit.is_set)
        a.type("\x1b[1;3B")
        pump(terms, lambda: "Other" in "".join(a.cells[1][a.width // 4:]))
        a.type("\x1b[1;3A")
        pump(terms, lambda: "Network" in "".join(a.cells[1][a.width // 4:]))
        with tx.hold(20):
            a.type("".join(text + "\r" for text in burst))
            pump(terms, lambda: all(text in timeline(a) for text in burst))
            assert not tx.acks, "local queue waited for an acknowledgement"
        pump(terms, lambda: all(text in timeline(b) for text in burst), timeout=25)
        assert not rx.acks, "a terminal without focus published a read receipt"
        print("PASS  navigation and six queued sends while an inbox response is held", flush=True)
    settled()
    for term in terms:
        history = timeline(term)
        assert all(history.count(text) == 1 for text in burst)
        assert sorted(burst, key=history.index) == burst
    b.type("\x1b[I")
    pump(terms, lambda: sum("✓✓" in row and "Burst-" in row for row in timeline(a).splitlines()) == len(burst))
    settled()
    assert len(rx.acks) == 1 and len(tx.acks) == len(burst)
    print("PASS  focus, exact order, grouped read marker and no acknowledgement loop", flush=True)

    b.type("\x1b[O")
    path = work / "during-transfer.bin"
    path.write_bytes(os.urandom(64 * 1024))
    with tx.hold(30) as hit:
        a.type(f"/file {path}\r")
        a.until("Confirm")
        a.type("y")
        pump(terms, hit.is_set)
        a.type("OutDuringUpload\r")
        b.type("InDuringUpload\r")
        pump(terms, lambda: "OutDuringUpload" in timeline(b) and "InDuringUpload" in timeline(a))
        assert path.name not in timeline(b)
    pump(terms, lambda: path.name in timeline(b))
    settled()
    print("PASS  two-way chat while a chunk acknowledgement is held", flush=True)

    a.type("\x1b[O")
    for op in (23, 20):
        with tx.hold(op) as hit:
            outbound = f"Delayed-{op}"
            inbound = f"Live-{op}"
            a.type(outbound + "\r")
            pump(terms, hit.is_set)
            a.type("\x1b[1;3B")
            pump(terms, lambda: "Other" in "".join(a.cells[1][a.width // 4:]))
            b.type(inbound + "\r")
            a.type("\x1b[1;3A")
            pump(terms, lambda: inbound in timeline(a))
        pump(terms, lambda: outbound in timeline(b))
        settled()
        assert timeline(a).count(outbound) == 1
    print("PASS  incoming messages and navigation during held roster and Post responses", flush=True)

    with tx.hold(6) as hit:
        b.type("/profile ReaderTwo\r")
        b.until("Display name updated")
        a.type("/sync\r")
        pump(terms, hit.is_set)
        a.type("DuringDirectoryRead\r")
        pump(terms, lambda: "DuringDirectoryRead" in timeline(b))
    b.type("RefreshedContact\r")
    pump(terms, lambda: "ReaderTwo" in timeline(a) and "RefreshedContact" in timeline(a))
    settled()
    print("PASS  interrupted profile refresh resumes after an interactive send", flush=True)


def new_device(terms, tx, linked, room, settled):
    """A new peer may speak before the sender receives its prekey response."""
    a, b = terms
    with tx.hold(15) as prekeys:
        with tx.hold(6) as directory:
            a.type("AfterClaim\r")
            pump(terms, directory.is_set)
            a.type("\x1b[1;3B")
            pump(terms, lambda: "Other" in "".join(a.cells[1][a.width // 4:]))
        pump(terms, prekeys.is_set)
        a.type("\x1b[1;3A")
        pump(terms, lambda: "Network" in "".join(a.cells[1][a.width // 4:]))
        linked("send", room, "BeforeClaim")
        pump(terms, lambda: "BeforeClaim" in timeline(a))
        assert "AfterClaim" not in timeline(b)
    pump(terms, lambda: "AfterClaim" in timeline(b))
    settled()
    assert "AfterClaim" in linked("history", room, "--limit", "2")
    print("PASS  chat and navigation during new-device directory and prekey lookups", flush=True)
