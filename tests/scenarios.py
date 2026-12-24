"""Workflows against actual clients. No in-process access to private protocol state."""
from concurrent.futures import ThreadPoolExecutor
import secrets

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

    def invocation(self, *args, password=None):
        return [*self.command, "--password-file", password or self.password, *args]

    def __call__(self, *args, password=None, **kwargs):
        try:
            return run(self.invocation(*args, password=password), env=self.env, **kwargs)
        except AssertionError as e:
            raise AssertionError(f"{self.directory.name}: {args[0]} failed\n{e}") from e


def exercise(work, env, server, chat, url, restart, terminal_only):
    def new(name, *args, **kwargs):
        return Device(work, env, chat, url, name, *args, **kwargs)

    def register(name, display):
        code = secret(work / (name + ".code"), run([*server, "register", name], env=env))
        device = new(name)
        device("activate", name, "--code-file", code, "--display-name", display)
        return device

    from terminal import terminal_check, terminal_rooms
    if terminal_only:
        terminal_rooms(register("Terry", "Terry"), register("b.ob_-1", "小波"))
        return

    expired = secret(work / "old.code", run([*server,"register","Expired"],env=env))
    sql(env,"UPDATE accounts SET activation_expires=now()-interval '1 minute' WHERE username='Expired'")
    new("expired")("activate","Expired","--code-file",expired,success=False)
    run([*server,"reissue","Expired"],env=env)
    new("previous")("activate","Expired","--code-file",expired,success=False)
    a = register("Alice", "Alice 林")
    run([*server,"reissue","Alice"],env=env,success=False)
    b = register("b.ob_-1", "小波")
    c = register("Carol", "Carol")
    new("reuse")("activate", "Alice", "--code-file", work / "Alice.code", success=False)
    a("sync", password=b.password, success=False)
    a("lookup", "alice", success=False)
    assert "Alice 林" in b("lookup", "Alice")
    fingerprint = a("whoami").split()[-1]
    b("verify", "Alice", "inconsistent", success=False)
    b("verify", "Alice", fingerprint)
    a("profile", "艾丽丝")
    assert "艾丽丝\tverified\t" + fingerprint in b("lookup", "Alice")
    print("PASS  activation, local unlock, exact usernames, display names and verification", flush=True)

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
    code = linked("link", "Alice", "--device-name", "Laptop")
    assert linked("pair-code") == code
    linked("sync", success=False)
    device = a("approve", code)
    a("approve", code, success=False)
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
    print("PASS  device approval, encrypted archive transfer, concurrent send and revocation", flush=True)

    other = new("other", a.password)
    a("approve", other("link", "Alice"))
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
    for path in work.rglob("*.vault"):
        assert path.stat().st_mode & 0o077 == 0
        raw = path.read_bytes()
        assert marker.encode() not in raw and updated.read_bytes().strip() not in raw
    assert marker not in (work / "server.log").read_text()
    print("PASS  1 MiB UTF-8 boundary, PostgreSQL ciphertext and encrypted client files", flush=True)

    terminal_check(replacement, b, room, restart)
    terminal_rooms(register("Terry", "Terry"), b)

    from delivery import delivery_checks, many_devices
    delivery_checks(work, env, server, chat, b)
    many_devices(work, env, server, chat, url, b)
