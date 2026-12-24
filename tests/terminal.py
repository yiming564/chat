"""Drive the normal chat binary through a real pseudo-terminal, without a GUI."""
import codecs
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
import unicodedata


class Terminal:
    def __init__(self, device):
        self.device = device
        self.master, self.slave = pty.openpty()
        self.normal = termios.tcgetattr(self.slave)
        self.decoder = codecs.getincrementaldecoder('utf-8')('replace')
        self.resize(108, 30)
        self.proc = subprocess.Popen(device.invocation(), stdin=self.slave,
                                     stdout=self.slave, stderr=self.slave,
                                     env=dict(device.env, TERM="xterm-256color"))
        self.pending = ""

    def resize(self, width, height):
        self.x = self.y = 0
        self.width, self.height = width, height
        self.cells = [[" "]*width for _ in range(height)]
        fcntl.ioctl(self.slave, termios.TIOCSWINSZ, struct.pack("HHHH", height, width, 0, 0))

    def type(self, s):
        os.write(self.master, s.encode())

    def consume(self, data):
        # Ratatui sends only changed cells. Apply the subset of ANSI cursor
        # and erase operations used by Crossterm before inspecting a frame.
        stream = self.pending + self.decoder.decode(data)
        self.pending = ""
        i = 0
        while i < len(stream):
            char = stream[i]
            if char == "\x1b":
                match = re.match(r"\x1b\[([0-?]*)([ -/]*)([@-~])", stream[i:])
                if not match:
                    self.pending = stream[i:]
                    return
                code = match.group(3)
                params = match.group(1)
                i += len(match.group())
                if params.startswith("?"):
                    continue
                values = [int(n or 0) for n in params.split(";")]
                count = values[0] or 1
                if code in "Hf":
                    self.y = count-1
                    self.x = (values[1] or 1)-1 if len(values)>1 else 0
                elif code == "A":
                    self.y -= count
                elif code == "B":
                    self.y += count
                elif code == "C":
                    self.x += count
                elif code == "D":
                    self.x -= count
                elif code == "G":
                    self.x = count-1
                elif code == "J" and values[0] == 2:
                    self.cells = [[" "]*self.width for _ in range(self.height)]
                elif code == "K" and 0 <= self.y < self.height:
                    for x in range(self.x, self.width):
                        self.cells[self.y][x] = " "
                continue
            i += 1
            if char == "\n":
                self.y += 1
            elif char == "\r":
                self.x = 0
            elif char.isprintable() and not unicodedata.combining(char):
                width = 2 if unicodedata.east_asian_width(char) in "WF" else 1
                if 0 <= self.x < self.width and 0 <= self.y < self.height:
                    self.cells[self.y][self.x] = char
                    if width == 2 and self.x+1 < self.width:
                        self.cells[self.y][self.x+1] = ""
                self.x += width

    def until(self, expected, timeout=12):
        deadline = time.monotonic() + timeout
        while True:
            text = "\n".join("".join(row).rstrip() for row in self.cells)
            if time.monotonic() > deadline or self.proc.poll() is not None:
                raise AssertionError(f"terminal did not show {expected!r} (exit {self.proc.poll()})\n{text}")
            # Consume a whole redraw, including lower rows that clear a modal.
            # A single read may contain the title but still show the old editor.
            ready, _, _ = select.select([self.master], [], [], .075)
            if ready:
                self.consume(os.read(self.master, 65536))
            elif expected in text:
                return text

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
            peer("send", room, "ZetaRestart")
            term.until("ZetaRestart")
        term.type("/me\r")
        term.until("fingerprint")
        term.quit()
    print("PASS  live WebSocket notification, TUI send, receive, modal, profile lock and raw mode cleanup", flush=True)


def terminal_rooms(owner, peer):
    with contextlib.closing(Terminal(owner)) as term:
        term.until("live")
        room = peer("dm", "Terry", "OpenSesame")
        assert "OpenSesame" not in term.until("Private request")
        term.type("/accept\r")
        term.until("OpenSesame")
        term.type("/group Cobalt\r")
        term.until("Invite someone")
        term.type("/invite b.ob_-1\r")
        term.until("Invited @b.ob_-1")
        invitation = next(row for row in peer("rooms").splitlines() if row.endswith("\tCobalt"))
        group = invitation.split("\t")[0]
        assert group != room
        peer("accept", group)
        peer("send", group, "RoomGreeting")
        term.until("RoomGreeting")
        term.type("/members\r")
        term.until("Room members")
        term.type("q")
        term.until("Message")
        term.type("\t")
        term.until("OpenSesame")
        term.quit()
    print("PASS  TUI request, acceptance, group creation, invitations, roster and room switching", flush=True)
