"""Drive the normal chat binary through a real pseudo-terminal, without a GUI."""
import base64
import codecs
import contextlib
import fcntl
import os
import pty
import re
import select
import signal
import struct
import subprocess
import termios
import time
import unicodedata


class Terminal:
    def __init__(self, device, *, prompt=False, env=None,
                 capabilities="\x1b[?64;4c\x1b[6;20;10t\x1b[0n"):
        self.device = device
        self.master, self.slave = pty.openpty()
        self.normal = termios.tcgetattr(self.slave)
        self.decoder = codecs.getincrementaldecoder('utf-8')('replace')
        self.resize(108, 30)
        args = device.command if prompt else device.invocation()
        self.raw = bytearray()
        self.probed = False
        self.capabilities = capabilities
        self.proc = subprocess.Popen(args, stdin=self.slave,
                                     stdout=self.slave, stderr=self.slave,
                                     env=dict(env or device.env, TERM="xterm-256color"))
        self.pending = ""

    def resize(self, width, height):
        self.x = self.y = 0
        self.width, self.height = width, height
        self.cells = [[" "]*width for _ in range(height)]
        fcntl.ioctl(self.slave, termios.TIOCSWINSZ, struct.pack("HHHH", height, width, 0, 0))
        if hasattr(self, 'proc'):
            self.proc.send_signal(signal.SIGWINCH)

    def type(self, s):
        os.write(self.master, s.encode())

    def mouse(self, x, y, button=0):
        self.type(f"\x1b[<{button};{x+1};{y+1}M")
        if button < 64:
            self.type(f"\x1b[<{button};{x+1};{y+1}m")

    def target(self, label, *, last=False, start=0):
        self.until(label, ready_when=lambda: any(label in "".join(r[start:]) for r in self.cells))
        rows = list(enumerate(self.cells))
        for y, row in reversed(rows) if last else rows:
            for x in range(start, len(row)):
                if "".join(row[x:]).startswith(label):
                    return x, y
        raise AssertionError("missing target " + label)

    def click(self, label, *, last=False, button=0):
        self.mouse(*self.target(label, last=last), button)

    def message(self, label):
        # Skip room summaries that can contain the same excerpt.
        return self.target(label, last=True, start=self.width // 4)

    def preview(self, label):
        self.mouse(*self.message(label))
        assert "Attachment #" not in self.until("Ctrl+C")
        self.mouse(*self.message(label))

    def consume(self, data):
        self.raw.extend(data)
        if not self.probed and b"\x1b[5n" in self.raw:
            self.probed = True
            self.type(self.capabilities)
        # Ratatui sends only changed cells. Apply the subset of ANSI cursor
        # and erase operations used by Crossterm before inspecting a frame.
        stream = self.pending + self.decoder.decode(data)
        self.pending = ""
        i = 0
        while i < len(stream):
            char = stream[i]
            if char == "\x1b":
                if stream.startswith(("\x1bP", "\x1b_", "\x1b]"), i):
                    osc = stream.startswith("\x1b]", i)
                    end = stream.find("\x07" if osc else "\x1b\\", i+2)
                    if end == -1:
                        self.pending = stream[i:]
                        return
                    i = end+(1 if osc else 2)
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

    def until(self, expected, timeout=12, ready_when=None):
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
            elif expected in text and (ready_when is None or ready_when()):
                return text

    def close(self):
        if self.proc.poll() is None:
            self.proc.kill()
        self.proc.wait()
        os.close(self.master)
        os.close(self.slave)

    def quit(self):
        self.type("\x04")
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
        term.type("/inv\t")
        term.until("/invite @")
        term.type("b.ob\t")
        term.until("/invite @b.ob_-1")
        term.type("\r")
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
        term.type("\t\x1b[Z")
        term.message("RoomGreeting")
        term.type("\x1b[A")
        term.message("OpenSesame")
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
        term.until("o o o")
        term.resize(32, 12)
        assert "o o o" not in term.until("注册")
        term.resize(108, 30)
        term.until("o o o")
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
        term.until("chat / 选择账号")
        term.click("@SunBird")
        term.until("在线")
        term.type("/lock\r")
        term.until("chat / 选择账号")
        term.click("@SunBird")
        term.until("账号密码")
        term.type("incorrect\r")
        term.until("无法解锁")
        term.type(password + "\r")
        term.until("在线")
        term.quit()

    assert "林晓" in a("whoami")
    with contextlib.closing(Terminal(a, prompt=True)) as term:
        term.until("live")
        assert b"Resuming session" in term.raw and b"Account password" not in term.raw
        term.type("/accounts\r")
        term.until("Choose an account")
        term.click(" Lock ")
        term.click("@SunBird")
        term.until("Account password")
        term.quit()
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
        one.until("Use @username")
        one.type("\x15/dm @sunbird\r")
        one.until("Waiting for acceptance")
        two.until("Private request")
        two.type("/accept\r")
        two.until("Send a message below.")
        two.type("TwoAtOnce\r")
        one.until("TwoAtOnce")
        two.quit()
        one.type("/logout\r")
        one.until("Log out @SunBird?")
        one.type("y")
        assert "@SunBird" not in one.until("Choose an account")
        one.click("@sunbird", button=2)
        one.until("Log out locally?")
        one.type("\x1b")
        one.until("Choose an account")
        one.type("\x1b[3~")
        one.click("Y Log out")
        one.until("Sign in")
        one.quit()
    assert not list(a.directory.rglob("device.vault"))
    assert len(b("devices").splitlines()) == 2
    print("PASS  locale, registration, masked login, lock, simultaneous accounts and both logout paths", flush=True)


def message_actions(term, peer, room):
    x, y = term.message("Hawthorn")
    term.mouse(x, y)
    term.until("UTC+08:00")
    term.mouse(x, y)
    assert " Close " not in term.until("Ctrl+C copy")
    # A selection crosses two compact rows, with a partial word at either end.
    end_x, end_y = term.message("Rowan")
    term.type(f"\x1b[<0;{x+4};{y+1}M")
    term.type(f"\x1b[<32;{end_x+3};{end_y+1}M\x1b[<0;{end_x+3};{end_y+1}m")
    term.type("\x03")
    term.until("Copied")
    assert b"\x1b]52;c;" + base64.b64encode(b"thorn\nRow") + b"\x07" in term.raw
    term.type("\x19")
    term.until("thorn↵Row")
    term.type("\x15")
    term.mouse(x, y, 2)
    assert "Recall" not in term.until("Reply")
    term.click(" Reply")
    term.until("Reply #")
    term.type("Thanks @Fi\tfor the note\r")
    screen = term.until("Thanks Field @Field for the note")
    assert "@Field · Hawthorn" in screen
    assert "↪ #" in peer("history", room, "--limit", "1")
    term.mouse(*term.message("Thanks Field"), 2)
    term.click(" Recall")
    term.until("Y to recall")
    term.click("Confirm")
    assert "Thanks Field" not in term.until("[recalled]")
    assert peer("history", room, "--limit", "1").endswith("[recalled]")
    print("PASS  select, drag, copy, reply, mention completion and own recall", flush=True)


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
    local = dict(env, CHAT_IMAGES="auto", TZ="Asia/Shanghai", TERM_PROGRAM="", LC_TERMINAL="")
    local.pop("TMUX", None)
    with contextlib.closing(Terminal(a, env=local)) as term:
        term.until("Private request")
        term.click("/accept")
        term.until("Spruce")
        # Drag the right border, release at a different column and reset.
        def grip():
            return next(row.index("↔") for row in term.cells if "↔" in row)
        assert grip() == 26
        term.type("\x1b[<0;27;15M\x1b[<32;39;16M")
        term.until("Rooms · 39 · Alt+0 reset")
        assert grip() == 38
        term.type("\x1b[<0;33;15m")
        term.until("F1 help")
        assert grip() == 32
        term.type("\x1b[1;3D")
        term.until("F1 help")
        assert grip() == 30
        term.type("\x1b0")
        term.until("F1 help")
        assert grip() == 26
        # The left border of the timeline is also part of the divider.
        term.type("\x1b[<0;28;15M\x1b[<32;9;16M")
        term.until("Rooms · 16 · Alt+0 reset")
        assert grip() == 15
        term.type("\x1b[<0;9;15m\x1b0")
        term.until("F1 help")
        assert grip() == 26
        assert term.probed
        term.type("\x1b[200~" + r'"C:\Users\Lin Yu\From home.png"' + "\x1b[201~")
        term.until("Path unavailable here")
        term.type("\r")
        assert "From home.png" not in b("history", room)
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
        message_actions(term, b, room)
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
        term.preview("east bank")
        term.click("Save as")
        term.until("/save ")
        copy = work / "saved image"
        term.type(str(copy) + "\r")
        term.until("Saved ")
        assert copy.read_bytes() == png()
        term.type("/fi\t" + str(note) + "\r")
        term.until("Send attachment?")
        term.type("y")
        term.until("small note.txt · File · ")
        assert "[file] small note.txt" in b("history", room)
        term.type("\x1bOR")
        term.until("Attachment #")
        term.until("Uploaded over terminal paste")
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
        term.type("/image " + str(note) + "\r")
        term.until("发送附件")
        term.type("y")
        term.until("图片格式不支持")
        a("send-file", room, note)
        term.preview("small note.txt · 文件")
        term.until("纯文本 · UTF-8")
        assert "另存为" in term.until("Uploaded over terminal paste")
        term.click("关闭")
        term.until("输入消息")
        term.quit()
    graphics_check(a, b, room, picture)
    reader_check(a, b, room, work)
    print("PASS  compact sender groups, local timestamps, mouse, completion, URI and quoted drops, SIXEL negotiation and save", flush=True)


def graphics_check(a, b, room, picture):
    b("send-image", room, picture)
    env = dict(a.env, CHAT_IMAGES="auto")
    for key in ["TMUX", "TERM_PROGRAM", "LC_TERMINAL", "KONSOLE_VERSION", "WT_SESSION",
                "VSCODE_INJECTION", "VSCODE_SHELL_INTEGRATION", "VSCODE_IPC_HOOK_CLI"]:
        env.pop(key, None)
    # Neither a basic Kitty reply nor a Kitty-compatible VS Code session
    # proves support for virtual placements. SSH may strip TERM_PROGRAM.
    partial = "\x1b_Gi=31;OK\x1b\\\x1b[?64;4c\x1b[6;20;10t\x1b[0n"
    for hints, reply, iterm in [
        (dict(TERM_PROGRAM="vscode"), partial, True),
        ({}, partial, False),
        ({}, "\x1b[?64;4c\x1b[0n", False),
    ]:
        with contextlib.closing(Terminal(a, env=dict(env, **hints), capabilities=reply)) as term:
            term.until("Image PNG 96×60")
            term.until("live")
            assert b"a=T," not in term.raw and chr(0x10EEEE).encode() not in term.raw
            if iterm:
                assert b"1337;File=inline=1" in term.raw
                term.click("F4 images")
                term.until("Image previews · Sixel")
            assert re.search(rb"\x1bP[0-9;]*q.+?\x1b\\", term.raw, re.DOTALL)
            term.type("\x1bOS")
            term.until("Image previews · Unicode blocks")
            term.quit()
    # Respond to the multiplexed query in a different order from priority.
    all_protocols = ("\x1b[?64;4c\x1b]1337;ReportCellSize=20;10;1\x07"
                     "\x1b_Gi=31;OK\x1b\\\x1b_Gi=34,e=T,U=1;OK\x1b\\"
                     "\x1b[6;20;10t\x1b[0n")
    with contextlib.closing(Terminal(a, env=env, capabilities=all_protocols)) as term:
        term.until("Image PNG 96×60")
        term.until("live")
        assert b"a=T,U=1,f=32" in term.raw and b"1337;File=" not in term.raw
        chunks = re.findall(rb"\x1b_Gq=2,[^;]+;([a-zA-Z0-9+/=]+)\x1b\\", term.raw)
        pixels = base64.b64decode(b"".join(chunks))
        assert len(pixels) == 100 * 60 * 4
        assert pixels[:4] == bytes([20, 180, 130, 255])
        assert chr(0x10EEEE).encode() in term.raw
        term.click("F4 images")
        term.until("Image previews · iTerm2")
        match = re.search(rb"\x1b]1337;File=inline=1;[^:]+:([a-zA-Z0-9+/=]+)\x07",term.raw)
        assert match and base64.b64decode(match[1]).startswith(b"\x89PNG\r\n\x1a\n")
        term.type("\x1bOS")
        term.until("Image previews · Sixel")
        assert re.search(rb"\x1bP[0-9;]*q.+?\x1b\\", term.raw, re.DOTALL)
        term.type("/images\r")
        term.until("Image previews · Unicode blocks")
        term.type("\x1bOS")
        screen = term.until("Image previews · off")
        assert "Image PNG 96×60" in screen and not any(s in screen for s in "▀▄")
        term.type("\x1bOS")
        term.until("Image previews · Kitty")
        term.quit()
    with contextlib.closing(Terminal(a, env=env, capabilities="\x1b[0n")) as term:
        term.until("Image PNG 96×60")
        assert b"a=T," not in term.raw and b"1337;File=" not in term.raw
        assert any(s.encode() in term.raw for s in "▀▄")
        term.quit()
    print("PASS  simultaneous protocol replies, Kitty RGBA and virtual placement, iTerm2 PNG, Sixel, blocks and text-only fallback", flush=True)


def reader_check(a, b, room, work):
    from attachments import png
    code = work / "main.rs"
    code.write_text('fn main() {\n    println!("Magnolia");\n}\n' +
                    "".join(f"// step {i:02}\n" for i in range(60)), encoding="utf-8")
    md = work / "midnight.md"
    md.write_text("# Route notes\n\n**Platform** 4 · 月台\n\n- [x] Tickets\n- item\n\n"
                  "| Stop | Time |\n| --- | --- |\n| Kent | 12:10 |\n| Lake | 12:18 |\n\n"
                  "```rust\nfn board() {}\n```\n\n"
                  "![park](https://example.invalid/never-load.png)\n\n"
                  "&#27;]52;blocked\x07\n", encoding="utf-8")
    original = work / "large-view.dat"
    original.write_bytes(png(960, 600))
    for path in [code, md, original]:
        b("send-file", room, path)

    with contextlib.closing(Terminal(a, env=dict(a.env, CHAT_IMAGES="kitty"))) as term:
        header = rb"a=T,U=1,f=32,t=d,s=(\d+),v=(\d+),c=(\d+),r=(\d+),"
        def dimensions(start):
            found = re.findall(header, term.raw[start:])
            return tuple(map(int, found[-1])) if found else ()

        term.until("Image PNG 960×600")
        term.until("live")
        w, h, cols, rows = dimensions(0)
        assert w <= 320 and h <= 200
        start = len(term.raw)
        # Click the rendered graphic, below its caption.
        _, y = term.message("large-view.dat")
        term.mouse(31, y+1)
        term.until("Ctrl+C copy")
        assert not dimensions(start) or dimensions(start)[0] <= 320
        term.mouse(31, y+1)
        term.until("PNG 960×600 · Kitty", ready_when=lambda: dimensions(start))
        wide, high, cols, rows = dimensions(start)
        assert wide > 320 and high > 200 and wide == cols * 10 and high == rows * 20
        assert abs(wide - high * 1.6) <= 20
        start = len(term.raw)
        term.resize(58, 17)
        term.until("PNG 960×600 · Kitty", ready_when=lambda: dimensions(start))
        small, short, cols, rows = dimensions(start)
        assert small < wide and short < high and cols <= 54 and rows <= 13
        assert abs(small - short * 1.6) <= 20
        term.click("F4 images")
        term.until("Unicode blocks")
        term.resize(108, 30)
        term.until("Save as")
        term.type("\x1b[D")
        screen = term.until("fn board()")
        assert "Route notes" in screen and "# Route notes" not in screen
        assert "Platform 4" in screen and "**Platform**" not in screen
        assert "☑ Tickets" in screen and "• item" in screen
        assert "┃ Kent " in screen and "┃ Lake " in screen
        assert all(glyph in screen for glyph in "┏┯┓┣┿┫┠┼┨┗┷┛")
        assert b"\x1b]52;blocked" not in term.raw
        term.click("R source")
        term.until("# Route notes")
        term.type("r")
        term.until("R source")
        term.click("←")
        screen = term.until("Magnolia")
        assert "Rust" in screen and "1 │ fn main()" in screen
        term.type("\x1b[F")
        term.until("step 59")
        term.type("\x1b[H")
        term.until("Magnolia")
        term.mouse(28, 6, 65)
        assert "Magnolia" not in term.until("step 05")
        term.click("Close")
        term.until("Type a message")
        term.preview("large-view.dat")
        term.until("PNG 960×600 · Unicode blocks")
        term.type("\x1b[D\x1b[D")
        term.until("Magnolia")
        term.type("\x1b[C\x1b[C")
        term.until("PNG 960×600 · Unicode blocks")
        # Recall the open image from the sender. Its placeholder must occupy
        # the final text row, without a cached thumbnail beneath it.
        pos = b("history", room, "--limit", "1").split("\t")[0]
        b("recall", room, pos)
        assert "large-view.dat" not in term.until("Type a message")
        assert term.message("[recalled]")[1] == term.height - 6
        term.quit()
    print("PASS  original image resizes, code and Markdown styling, source toggle, adjacent messages, cancellation and scrolling", flush=True)


def avatars(work, env, chat, url):
    from attachments import png
    from integration import sql
    from scenarios import Device
    a = Device(work, env, chat, url, "avatar-author")
    b = Device(work, env, chat, url, "avatar-reader")
    a.register("Birch", "faye")
    b.register("Willow")
    room = a("group", "Garden")
    a("invite", room, "Willow")
    b("accept", room)
    a("send", room, "Poppies")
    a("send", room, "Tulips")
    photo = work / "me with no suffix"
    photo.write_bytes(png(128, 64) + b"test-metadata-private")
    fake = work / "avatar.png"
    fake.write_text("invalid image")
    a("avatar", fake, success=False)
    with contextlib.closing(Terminal(b, env=dict(env, CHAT_IMAGES="blocks"))) as term:
        term.until("Tulips")
        initial = term.until("F faye @Birch")
        assert initial.count("@Birch") == 2  # sender block and group owner
        with contextlib.closing(Terminal(a)) as author:
            author.until("Poppies")
            author.type('/avatar "' + str(photo) + '"\r')
            author.until("Publish avatar?")
            author.type("y")
            author.until("Public avatar updated")
            author.quit()
        # No DM and no new message. The profile notification alone must
        # repaint exactly two cells on the existing compact sender row.
        def changed(name):
            return any(re.search("[▀▄]{2} " + name + " @Birch", "".join(row)) for row in term.cells)
        term.until("faye @Birch", ready_when=lambda: changed("faye"))
        a("profile", "River")
        term.until("River @Birch", ready_when=lambda: changed("River"))
        term.quit()
    assert sql(env, """SELECT position(convert_to('test-metadata-private','UTF8') IN profile)=0
                          AND position(convert_to('me with no suffix','UTF8') IN profile)=0
                          FROM accounts WHERE username='Birch'""") == "t"
    local = dict(env, CHAT_IMAGES="kitty", TERM_PROGRAM="terminal")
    local.pop("TMUX", None)
    with contextlib.closing(Terminal(b, env=local)) as term:
        term.until("River @Birch")
        chunks = re.findall(rb"\x1b_Gq=2,[^;]+;([a-zA-Z0-9+/=]+)\x1b\\", term.raw)
        assert any(len(base64.b64decode(chunk)) == 20 * 20 * 4 for chunk in chunks)
        term.quit()
    a("avatar", "--clear")
    with contextlib.closing(Terminal(b, env=dict(env, CHAT_IMAGES="blocks"))) as term:
        assert "Tulips" in term.until("R River @Birch")
        term.quit()
    print("PASS  public avatar signing and removal, group updates, compact two-cell fallback and Kitty pixels", flush=True)
