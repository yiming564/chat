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
    def __init__(self, device, *, prompt=False, env=None):
        self.device = device
        self.master, self.slave = pty.openpty()
        self.normal = termios.tcgetattr(self.slave)
        self.decoder = codecs.getincrementaldecoder('utf-8')('replace')
        self.resize(108, 30)
        args = device.command if prompt else device.invocation()
        self.raw = bytearray()
        self.probed = False
        self.proc = subprocess.Popen(args, stdin=self.slave,
                                     stdout=self.slave, stderr=self.slave,
                                     env=dict(env or device.env, TERM="xterm-256color"))
        self.pending = ""

    def resize(self, width, height):
        self.x = self.y = 0
        self.width, self.height = width, height
        self.cells = [[" "]*width for _ in range(height)]
        fcntl.ioctl(self.slave, termios.TIOCSWINSZ, struct.pack("HHHH", height, width, 0, 0))

    def type(self, s):
        os.write(self.master, s.encode())

    def mouse(self, x, y, button=0):
        self.type(f"\x1b[<{button};{x+1};{y+1}M")
        if button < 64:
            self.type(f"\x1b[<{button};{x+1};{y+1}m")

    def click(self, label, *, last=False):
        self.until(label)
        rows = list(enumerate(self.cells))
        for y, row in reversed(rows) if last else rows:
            for x in range(len(row)):
                if "".join(row[x:]).startswith(label):
                    self.mouse(x, y)
                    return
        raise AssertionError("missing target " + label)

    def consume(self, data):
        self.raw.extend(data)
        if not self.probed and b"\x1b[5n" in self.raw:
            self.probed = True
            self.type("\x1b[?64;4c\x1b[6;20;10t\x1b[0n")
        # Ratatui sends only changed cells. Apply the subset of ANSI cursor
        # and erase operations used by Crossterm before inspecting a frame.
        stream = self.pending + self.decoder.decode(data)
        self.pending = ""
        i = 0
        while i < len(stream):
            char = stream[i]
            if char == "\x1b":
                if stream.startswith(("\x1bP", "\x1b_", "\x1b]"), i):
                    end = stream.find("\x1b\\", i+2)
                    if end == -1:
                        self.pending = stream[i:]
                        return
                    i = end+2
                    continue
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


def onboarding(work, env, chat, url):
    from integration import run
    from pathlib import Path
    from scenarios import Device
    cn = dict(env, LC_ALL="", LC_MESSAGES="zh_CN.UTF-8", LANG="en_US.UTF-8")
    assert "用法" in run([chat, "--help"], env=cn)
    assert "Usage:" in run([chat, "--help"], env=dict(cn, LC_ALL="C"))
    assert "用法" in run([chat, "login", "--help"], env=dict(env, CHAT_LANG="zh-CN"))
    assert "Usage:" in run([chat, "--help"], env=dict(env, LC_ALL="fr_FR.UTF-8"))
    a = Device(work, env, chat, url, "interactive")
    password = a.password.read_text().strip()
    with contextlib.closing(Terminal(a, prompt=True, env=cn)) as term:
        term.click("注册")
        assert "显示名称" not in term.until("邮箱")
        term.type("firstlogin@example.test\r\r")
        screen = term.until("验证码")
        assert "显示名称" not in screen
        code = (Path(env["CHAT_TEST_INBOX"]) / "firstlogin.otp").read_text().strip()
        term.type(str((int(code) + 11) % 1000000).zfill(6) + "\r")
        term.until("验证码错误")
        term.type(code + "\r")
        term.until("显示名称")
        term.type(f"SunBird\r林晓\rLaptop\r{password}\r")
        assert password not in term.until("确认密码")
        term.type(password + "\r")
        term.until("在线")
        assert password.encode() not in term.raw
        term.type("\x1bOQ")
        term.until("选择账号")
        term.click("@SunBird")
        term.until("账号密码")
        term.type("incorrect\r")
        term.until("无法解锁")
        term.type(password + "\r")
        term.until("在线")
        term.quit()

    assert "林晓" in a("whoami")
    b = Device(work, env, chat, url, "another", a.password)
    with contextlib.closing(Terminal(b, prompt=True)) as term:
        term.until("Sign in")
        term.type("SunBird\r" + password + "\r")
        term.until("live")
        assert len(a("devices").splitlines()) == 2
        term.quit()

    c = Device(work, env, chat, url, "interactive", work / "extra.pass")
    from scenarios import secret
    secret(c.password)
    c.register("sunbird")
    a.command.extend(["--account", "SunBird"])
    c.command.extend(["--account", "sunbird"])
    # Both sessions share the root directory. Each holds a separate writer lock.
    with contextlib.closing(Terminal(a)) as one, contextlib.closing(Terminal(c)) as two:
        one.until("live")
        two.until("live")
        one.type("/dm sunbird\r")
        one.until("Waiting for acceptance")
        two.until("Private request")
        two.type("/accept\r")
        two.until("Send a message below.")
        two.type("TwoAtOnce\r")
        one.until("TwoAtOnce")
        two.quit()
        one.quit()
    print("PASS  locale precedence, Chinese registration, masked secrets, lock, password login and simultaneous accounts", flush=True)


def interactions(work, env, chat, url):
    from attachments import png
    from scenarios import Device
    a = Device(work, env, chat, url, "graphics")
    b = Device(work, env, chat, url, "viewer")
    a.register("Aster")
    b.register("Field")
    picture = work / "east bank 无后缀"
    picture.write_bytes(png())
    note = work / "small note.txt"
    note.write_bytes(b"Uploaded over terminal paste")
    room = b("dm", "Aster", "Spruce")
    local = dict(env, CHAT_IMAGES="auto", TZ="Asia/Shanghai")
    with contextlib.closing(Terminal(a, env=local)) as term:
        term.until("Private request")
        term.click("/accept")
        term.until("Spruce")
        assert term.probed
        b("send", room, "Hawthorn")
        b("send", room, "Rowan")
        term.until("Rowan")
        term.type("Moonrise")
        term.click(" Send ")
        screen = term.until("Moonrise ")
        items = screen.splitlines()
        index = next(i for i, row in enumerate(items) if "Spruce" in row)
        assert "@Field" in items[index-1]
        assert "Hawthorn" in items[index+1] and "Rowan" in items[index+2]
        assert not items[index+3].split("│")[-2].strip() and "@Aster" in items[index+4]
        assert all(re.search(r"\d\d:\d\d\s*│$", row) for row in items[index:index+3])
        term.click("Hawthorn")
        term.until("UTC+08:00")
        term.click("Close")
        term.until("Moonrise")
        term.type("/gro")
        term.until("Create a group")
        term.type("\t")
        term.until("/group ")
        term.type("LittlePark\r")
        term.until("Invite someone")
        term.click("Field @Field")
        term.until("Hawthorn")
        term.type("/inv")
        term.click("Invite to this group")
        term.until("/invite ")
        term.type("\x15")
        term.until("Type a message")
        term.type("\x1b[200~" + picture.as_uri() + "\x1b[201~")
        term.until("Send attachment?")
        term.click("Cancel")
        term.until("Type a message")
        assert "[image]" not in b("history", room)
        term.type("\x1b[200~'" + str(picture) + "' \x1b[201~")
        term.click("Confirm")
        term.until("Image PNG 96×60")
        assert re.search(rb"\x1bP[0-9;]*q.+?\x1b\\", term.raw, re.DOTALL), "no SIXEL image data emitted"
        assert "[image] PNG" in b("history", room)
        term.click("east bank")
        term.click("Save as")
        term.until("/save ")
        copy = work / "saved image"
        term.type(str(copy) + "\r")
        term.until("Saved ")
        assert copy.read_bytes() == png()
        term.type("/fi\t" + str(note) + "\r")
        term.until("Send attachment?")
        term.type("y")
        term.until("small note.txt")
        assert "[file] small note.txt" in b("history", room)
        term.type("\x1bOR")
        term.until("Message #")
        term.type("\x1b")
        term.until("Type a message")
        b("send", room, "\n".join(f"row-{i:02}" for i in range(48)))
        term.until("row-47")
        term.mouse(57, 16, 64)
        assert "row-47" not in term.until("PgDn for newer")
        term.mouse(57, 16, 65)
        term.until("row-47")
        term.quit()

    with contextlib.closing(Terminal(b, env=dict(env, CHAT_LANG="zh-CN", CHAT_IMAGES="blocks"))) as term:
        term.until("在线")
        term.type("/im")
        term.until("发送可解码的图片")
        term.type("\x15")
        term.click("F1 帮助")
        term.until("键盘与命令")
        term.click("关闭", last=True)
        term.until("输入消息")
        term.quit()
    print("PASS  compact sender groups, local timestamps, mouse, completion, URI and quoted drops, SIXEL negotiation and save", flush=True)
