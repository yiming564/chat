"""Optional service upgrade test. The old local profile must remain untouched."""
import contextlib
import hashlib

from integration import run, start
from scenarios import Device, secret


def check(work, env, old, server, chat):
    legacy = [old / "chatd"]
    assert "0.1.0" in run([*legacy, "--version"], env=env)
    run([*legacy, "migrate"], env=env)
    with contextlib.ExitStack() as stack:
        endpoint, _ = start(work, env, legacy, stack)
        def first(user):
            token = secret(work / (user + ".code"), run([*legacy, "register", user], env=env))
            device = Device(work, env, old / "chat", endpoint, user)
            device("activate", user, "--code-file", token)
            return device
        a = first("Original")
        b = first("Correspondent")
        run([*legacy, "register", "Unused"], env=env)
        room = a("dm", "Correspondent", "Stored before the upgrade")
        b("accept", room)
        b("send", room, "Legacy reply")
        assert "Legacy reply" in a("history", room)
        identity = a("whoami").split()[-1]
        private = a.directory / "device.vault"
        original = hashlib.sha256(private.read_bytes()).digest()
    run([*server, "migrate"], env=env)
    with contextlib.ExitStack() as stack:
        endpoint, _ = start(work, env, server, stack)
        current = Device(work, env, chat, endpoint, "Original", a.password)
        assert not current("accounts")
        current("login", "Original")
        assert current("whoami").split()[-1] == identity
        assert "Stored before the upgrade" in current("history", room)
        peer = Device(work, env, chat, endpoint, "other", b.password)
        peer("login", "Correspondent")
        assert "Legacy reply" in peer("history", room)
        current("send", room, "Still here")
        assert peer("history", room).endswith("Still here")
        assert original == hashlib.sha256(private.read_bytes()).digest()
        new = Device(work, env, chat, endpoint, "reclaim")
        new.register("Unused")
        assert "@Unused" in new("whoami")
        current("dm", "Unused")
        assert "request" in new("rooms")
    print("PASS  v0.1.0 database, retained identity and history, inert reservations and untouched legacy directory", flush=True)
