"""Optional service upgrade test. The old local profile must remain untouched."""
import contextlib
import hashlib

from integration import run, start
from scenarios import Device, secret


def check(work, env, old, server, chat):
    legacy = [old / "chatd"]
    version = run([*legacy, "--version"], env=env).split()[-1]
    if version in ("0.2.0", "0.3.0", "0.3.1", "0.4.0", "0.4.1", "0.5.0"):
        return existing_accounts(work, env, old, server, chat)
    assert version == "0.1.0"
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


def existing_accounts(work, env, old, server, chat):
    """Keep existing devices and histories across a coordinated login upgrade."""
    from attachments import png
    from terminal import Terminal
    legacy = [old / "chatd"]
    run([*legacy, "migrate"], env=env)
    with contextlib.ExitStack() as stack:
        endpoint, _ = start(work, env, legacy, stack)
        original = Device(work, env, old / "chat", endpoint, "account")
        peer = Device(work, env, old / "chat", endpoint, "peer")
        original.register("Rowan")
        peer.register("Harper")
        room = original("dm", "Harper", "Before the update")
        peer("accept", room)
        photo = work / "station-platform"
        photo.write_bytes(png(640, 400))
        peer("send-image", room, photo)
        log = original("history", room)
        assert "[image] PNG 640×400" in log
        who = original("whoami")
        devices = original("devices")
    run([*server, "migrate"], env=env)
    with contextlib.ExitStack() as stack:
        endpoint, _ = start(work, env, server, stack)
        current = Device(work, env, chat, endpoint, "account", original.password)
        assert current("whoami") == who
        assert current("devices") == devices
        assert current("history", room, "--offline") == log
        with contextlib.closing(Terminal(current, env=dict(env, CHAT_IMAGES="blocks"))) as term:
            term.preview("station-platform")
            term.until("PNG 640×400 · Unicode blocks")
            term.quit()
        current("send", room, "Same device")
        peer("sync", success=False)
        peer.command[0] = chat
        assert peer("history", room).endswith("Same device")
        peer("send", room, "Upgraded peer")
        assert current("history", room).endswith("Upgraded peer")
    print("PASS  original profile, identity, old encrypted image, offline history and bidirectional delivery", flush=True)
