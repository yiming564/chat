"""Drive the normal chat binary through a real pseudo-terminal, without a GUI."""
import contextlib
import fcntl
import os
import pty
import re
import select
import struct
import subprocess
import termios
import time


class Terminal:
    def __init__(self, device):
        self.device = device
        self.master, self.slave = pty.openpty()
        self.normal = termios.tcgetattr(self.slave)
        self.resize(108, 30)
        self.proc = subprocess.Popen(device.invocation(), stdin=self.slave,
                                     stdout=self.slave, stderr=self.slave,
                                     env=dict(device.env, TERM="xterm-256color"))
        self.output = b""

    def resize(self, width, height):
        fcntl.ioctl(self.slave, termios.TIOCSWINSZ, struct.pack("HHHH", height, width, 0, 0))

    def type(self, s):
        os.write(self.master, s.encode())

    def until(self, expected, timeout=12):
        # Only inspect text that was written after the previous assertion.
        deadline = time.monotonic() + timeout
        while True:
            text = re.sub(r"\x1b\[[0-?]*[ -/]*[@-~]", "", self.output.decode(errors="replace"))
            if expected in text:
                self.output = b""
                return
            if time.monotonic() > deadline or self.proc.poll() is not None:
                raise AssertionError(f"terminal did not show {expected!r} (exit {self.proc.poll()})\n{text[-1200:]}")
            ready, _, _ = select.select([self.master], [], [], .1)
            if ready:
                self.output += os.read(self.master, 65536)

    def close(self):
        if self.proc.poll() is None:
            self.proc.kill()
        self.proc.wait()
        os.close(self.master)
        os.close(self.slave)

    def quit(self):
        self.type("\x03")
        self.proc.wait(5)
        assert self.proc.returncode == 0
        assert termios.tcgetattr(self.slave) == self.normal, "raw mode leaked into the shell"


def terminal_check(owner, peer, room, restart=None):
    with contextlib.closing(Terminal(owner)) as term:
        term.until("live")
        owner("sync", success=False)
        term.type("/help\r")
        term.until("Keyboard")
        term.type("\x1b")
        term.until("Message")
        term.type("HelloTerminal\r")
        for _ in range(12):
            if peer("history", room, "--limit", "1").endswith("HelloTerminal"):
                break
            time.sleep(.1)
        else:
            raise AssertionError("terminal message was not delivered")
        peer("send", room, "AsyncIncoming")
        term.until("AsyncIncoming", 8)
        if restart:
            restart()
            peer("send", room, "AfterRestart")
            term.until("AfterRestart")
        term.type("/me\r")
        term.until("fingerprint")
        term.quit()
    print("PASS  live WebSocket notification, TUI send, receive, modal, profile lock and raw mode cleanup", flush=True)
