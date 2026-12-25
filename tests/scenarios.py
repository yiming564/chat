"""Workflows against actual clients. No in-process access to private protocol state."""
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import secrets
import subprocess
import time

from integration import run, sql


def secret(path, value=None):
    path.write_text((value or secrets.token_urlsafe(24)) + "\n")
    path.chmod(0o600)
    return path


class Device:
    def __init__(self, work, env, binary, url, name, password=None, ca=None):
        self.env = env
        self.directory = work / name
        self.password = password or secret(work / (name + ".pass"))
        self.command = [binary, "--dir", self.directory, "--server", url]
        if ca:
            self.command.extend(["--ca", ca])

    def register(self, username, display=None, invite=None, *, email=None, success=True, wrong=False):
        email = email or (secrets.token_hex(10) + "@example.test")
        output = Path(self.env["CHAT_TEST_INBOX"]) / (email.split("@")[0].lower() + ".otp")
        args = self.invocation("register", "--email", email, "--username", username, "--otp-stdin")
        if display:
            args.extend(["--display-name", display])
        if invite:
            args.extend(["--invite-file", invite])
        with subprocess.Popen(args, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                              stderr=subprocess.PIPE, env=self.env) as p:
            for _ in range(600):
                if output.exists() or p.poll() is not None:
                    break
                time.sleep(.025)
            if not output.exists() and p.poll() is None:
                p.kill()
                raise AssertionError("test SMTP delivery timed out")
            code = output.read_text() if output.exists() else ""
            if wrong and code:
                code = str((int(code) + 1) % 1000000).zfill(6)
            stdout, stderr = p.communicate((code + "\n").encode(), timeout=60)
        if (p.returncode == 0) != success:
            raise AssertionError(f"{username} registration: {stderr.decode()[-500:]}")
        return (stdout if success else stderr).decode()

    def invocation(self, *args, password=None):
        return [*self.command, "--password-file", password or self.password, *args]

    def __call__(self, *args, password=None, **kwargs):
        try:
            return run(self.invocation(*args, password=password), env=self.env, **kwargs)
        except AssertionError as e:
            raise AssertionError(f"{self.directory.name}: {args[0]} failed\n{e}") from e


def exercise(work, env, chat, url, restart, terminal_only):
    def new(name, *args, **kwargs):
        return Device(work, env, chat, url, name, *args, **kwargs)

    def register(name, display):
        device = new(name)
        device.register(name, display)
        return device

    from terminal import terminal_check, terminal_rooms
    if terminal_only:
        terminal_rooms(register("Terry", "Terry"), register("b.ob_-1", "小波"))
        return

    a = register("Alice", "Alice 林")
    b = register("b.ob_-1", "小波")
    c = register("Carol", "Carol")
    a("sync", password=b.password, success=False)
    a("lookup", "alice", success=False)
    assert "Alice 林" in b("lookup", "Alice")
    fingerprint = a("whoami").split()[-1]
    b("verify", "Alice", "inconsistent", success=False)
    b("verify", "Alice", fingerprint)
    a("profile", "艾丽丝")
    assert "艾丽丝\tverified\t" + fingerprint in b("lookup", "Alice")
    print("PASS  email verification, local unlock, exact usernames, display names and verification", flush=True)

    marker = "hello-秘密-" + secrets.token_hex(8)
    room = a("dm", "b.ob_-1", marker)
    a("send", room, "Held back")
    assert "\trequest\t0\t" in b("rooms")
    assert b("history", room) == ""
    b("send", room, "No", success=False)
    b("accept", room)
    assert "\tactive\t2\t" in b("rooms")
    log = b("history", room)
    assert marker in log and log.endswith("Held back")
    assert "\tactive\t0\t" in b("rooms")
    assert room == b("dm", "Alice")
    b("send", room, "Received")
    assert a("history", room).endswith("Received")
    a("send", room, "Thanks")
    assert b("history", room, "--limit", "1").endswith("Thanks")
    blocked = c("dm", "b.ob_-1", "Never visible")
    b("block", blocked)
    assert not b("history", blocked)
    c("send", blocked, "No more", success=False)
    c("dm","b.ob_-1","Try again",success=False)
    print("PASS  private requests, unread counts, backlog, shared room and blocking", flush=True)

    group = a("group", "Orbit")
    a("send", group, "Before joining")
    a("invite", group, "b.ob_-1")
    b("decline", group)
    a("invite", group, "b.ob_-1")
    b("accept", group)
    b("rename", group, "Invalid", success=False)
    b("send", group, "First orbit")
    a("invite", group, "Carol")
    a("send", group, "Still awaiting approval")
    c("accept", group)
    assert not c("history", group)
    c("send", group, "Second orbit")
    assert "Before joining" not in b("history", group)
    assert a("history", group).endswith("Second orbit")
    a("remove", group, "b.ob_-1")
    c("send", group, "Between visits")
    b("send", group, "Removed", success=False)
    a("invite", group, "b.ob_-1")
    b("accept", group)
    a("transfer", group, "Carol")
    a("dissolve", group, success=False)
    c("rename", group, "星际")
    c("profile", "Captain")
    assert "@Carol\tCaptain\towner" in b("members", group)
    c("send", group, "Third orbit")
    log = b("history", group)
    assert log.endswith("Third orbit") and "Second orbit" in log and "Between visits" not in log
    a("leave", group)
    c("dissolve", group)
    assert "closed" in b("rooms")
    print("PASS  invitations, removal, rejoin, transfer, exit, dissolution and history boundaries", flush=True)

    linked = new("laptop", a.password)
    linked("login", "Alice", "--device-name", "Laptop")
    device = linked("whoami").split("Device\t")[1].splitlines()[0]
    assert device in a("devices") and "Laptop" in linked("devices")
    linked("profile", "Alice Moon")
    assert "Alice Moon @Alice" in b("rooms")
    a("sync")
    assert "Alice Moon" in a("whoami")
    assert marker in linked("history", room)
    assert "Before joining" in linked("history", group)
    linked("send", room, "Laptop online")
    assert a("history", room).endswith("Laptop online")
    b("send", room, "All devices")
    assert linked("history", room).endswith("All devices")
    with ThreadPoolExecutor(2) as pool:
        left = pool.submit(a, "send", room, "One")
        right = pool.submit(linked, "send", room, "Two")
        assert left.result() != right.result()
    log = b("history", room)
    assert "\tOne" in log and "\tTwo" in log
    a("revoke", device)
    linked("sync", success=False)
    b("send", room, "After revocation")
    assert a("history", room).endswith("After revocation")
    assert "After revocation" not in linked("history", room, "--offline")
    print("PASS  password login, encrypted archive transfer, concurrent send and revocation", flush=True)

    other = new("other", a.password)
    other("login", "Alice")
    other("sync")
    updated = secret(work / "updated.pass")
    a("password", "--new-password-file", updated, password=b.password, success=False)
    a("password", "--new-password-file", updated)
    old, a.password = a.password, updated
    a("sync", password=old, success=False)
    other("sync", success=False)
    other("sync", password=updated)
    assert marker in other("history", room, "--offline", password=updated)
    other("sync", success=False)
    assert marker in a("history", room, "--offline")
    replacement = new("replacement", updated)
    replacement("recover", "Alice", password=old, success=False)
    replacement("recover", "Alice")
    assert marker in replacement("history", room)
    assert fingerprint == replacement("whoami").split()[-1]
    a("sync", success=False)
    replacement("send", room, "After recovery")
    assert b("history", room).endswith("After recovery")
    assert "verified" in b("lookup", "Alice")
    print("PASS  verified password rewrap, recovery, archive continuity and device reset", flush=True)

    value = ("💬" * (1024 * 256)).encode()
    b("send", room, data=value + b"x", success=False)
    b("send", room, data=value)
    assert replacement("history", room, "--limit", "1").endswith(value.decode())
    assert sql(env, f"SELECT count(*) FROM messages WHERE position(convert_to('{marker}', 'UTF8') IN packet) > 0") == "0"
    password_bytes = updated.read_bytes().strip()
    for path in work.rglob("*.vault"):
        assert path.stat().st_mode & 0o077 == 0
        raw = path.read_bytes()
        assert marker.encode() not in raw and password_bytes not in raw
    assert marker not in (work / "server.log").read_text()
    print("PASS  1 MiB UTF-8 boundary, PostgreSQL ciphertext and encrypted client files", flush=True)

    terminal_check(replacement, b, room, restart)
    terminal_rooms(register("Terry", "Terry"), b)

    from delivery import delivery_checks, many_devices
    delivery_checks(work, env, chat, b)
    many_devices(work, env, chat, url, b)


def message_actions(work, env, chat, url):
    """Each account has its own inbox positions. Wire references use message IDs."""
    ada = Device(work, env, chat, url, "actions-ada")
    bo = Device(work, env, chat, url, "actions-bo")
    ada.register("ActionAda")
    bo.register("ActionBo")
    private = ada("group", "Another room")
    ada("send", private, "Unrelated")
    room = ada("dm", "ActionBo", "Original")
    bo("accept", room)
    assert bo("history", room).startswith("1\t")
    bo("send", room, "--reply-to", "1", "Answer")
    answer = ada("history", room).splitlines()[-1]
    assert "↪ #2 @ActionAda Answer" in answer
    reply_id = answer.split("\t")[0]
    ada("recall", room, reply_id, success=False)
    ada("recall", private, "2", success=False)
    original = work / "example.txt"
    original.write_text("Attachment")
    ada("send-file", room, original, "--reply-to", reply_id)
    # Hidden receipts use inbox positions, which differ between accounts.
    answer, upload = bo("history", room).splitlines()[-2:]
    bo_reply = answer.split("\t")[0]
    assert f"↪ #{bo_reply} @ActionBo" in upload
    bo_file = upload.split("\t")[0]
    bo("download", room, bo_file, work / "before-recall")
    assert (work / "before-recall").read_bytes() == original.read_bytes()
    ada("recall", room, "2")
    ada("recall", room, "2", success=False)
    ada_file = ada("history", room, "--limit", "1").split("\t")[0]
    ada("recall", room, ada_file)
    log = bo("history", room)
    assert "Original" not in log and "example.txt" not in log
    assert log.count("[recalled]") == 2 and len(log.splitlines()) == 3
    assert "↪ #1 @ActionAda Answer" in log
    bo("download", room, bo_file, work / "after-recall", success=False)
    assert not (work / "after-recall").exists()
    restored = Device(work, env, chat, url, "actions-new", bo.password)
    restored("login", "ActionBo")
    assert restored("history", room, "--offline") == log
    # A second account in the same data root must survive offline logout.
    restored("login", "ActionAda", password=ada.password)
    restored("--account", "ActionBo", "logout", data=b"no\n", success=False)
    assert "@ActionBo" in restored("accounts")
    restored("--account", "ActionBo", "logout", "--yes")
    remaining = restored("accounts")
    assert "@ActionBo" not in remaining and "@ActionAda" in remaining
    assert len(list(restored.directory.rglob("device.vault"))) == 1
    assert bo("history", room, "--offline") == log
    # A later group member gets the new reply only. The original account
    # can recall the reply from another device without exposing the old text.
    bo("profile", "Bo Lee")
    assert "Bo Lee @ActionBo" in ada("rooms")
    ada("invite", private, "ActionBo")
    bo("accept", private)
    ada("send", private, "--reply-to", "1", "After joining")
    seen = bo("history", private)
    assert "Unrelated" not in seen and "↪ [unavailable] After joining" in seen
    target = restored("history", private, "--limit", "1", password=ada.password).split("\t")[0]
    restored("recall", private, target, password=ada.password)
    assert bo("history", private).endswith("[recalled]")
    assert ada("history", private, "--limit", "1").endswith("[recalled]")
    print("PASS  reply visibility, cross-device recall, archive restore, attachment access and selective logout", flush=True)
