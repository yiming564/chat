"""Exercise the online unlock policy through the public client and admin CLI."""
import contextlib
import subprocess

from integration import run, sql
from scenarios import Device
from terminal import Terminal


def check_sessions(work, env, server, chat, url, restart):
    first = Device(work, env, chat, url, "session-first")
    first.register("North")
    second = Device(work, env, chat, url, "session-second", first.password)
    second("login", "North", "--device-name", "Second")
    room = first("group", "Session check")
    first("send", room, "Local history")
    first("sync")
    assert "Local history" in second("history", room)

    def remembered(device, *args, success=True):
        # Never use an implicit controlling terminal or password file here.
        return run([*device.command, *args], env=env, start_new_session=True,
                   stdin=subprocess.DEVNULL, success=success)

    def key(device):
        return next((device.directory / "accounts").iterdir()) / "resume.key"

    one = remembered(first, "whoami")
    two = remembered(second, "whoami")
    assert one != two
    ids = [s.split("Device\t")[1].splitlines()[0] for s in (one, two)]
    before = sql(env, f"SELECT id,signed_in_at,expires_at IS NULL FROM device_sessions WHERE device='{ids[0]}'")
    assert before.endswith("|t")
    assert key(first).stat().st_mode & 0o077 == 0
    saved = key(first).read_bytes()
    assert len(saved) == 32 and saved != key(second).read_bytes()
    envelope = bytes.fromhex(sql(env, f"SELECT encode(wrapped,'hex') FROM device_sessions WHERE device='{ids[0]}'"))
    assert envelope and saved not in envelope
    for path in key(first).parent.rglob("*"):
        if path.is_file() and path != key(first):
            data = path.read_bytes()
            assert envelope not in data and saved not in data
    remembered(first, "history", room, "--offline", success=False)
    assert "Local history" in first("history", room, "--offline")
    assert sql(env, f"SELECT id,signed_in_at,expires_at IS NULL FROM device_sessions WHERE device='{ids[0]}'") == before
    first("kick", ids[0], success=False)
    with contextlib.closing(Terminal(second, prompt=True)) as term:
        term.until("live")
        remembered(first, "kick", ids[1])
        term.until("Choose an account")
        term.quit()
    assert not key(second).exists()
    assert "Local history" in second("history", room, "--offline")
    assert not key(second).exists()
    assert second("whoami") == two
    assert remembered(first, "whoami") == one

    with contextlib.closing(Terminal(first, prompt=True)) as term:
        term.until("live")
        run([*server, "kick", "North", "--device", ids[0]], env=env)
        term.until("Choose an account")
        term.quit()
    assert not key(first).exists()
    assert remembered(second, "whoami") == two
    assert first("whoami") == one
    assert saved != key(first).read_bytes()
    run([*server, "kick", "North"], env=env)
    for device in (first, second):
        remembered(device, "whoami", success=False)
        assert not key(device).exists()
    assert len(first("devices").splitlines()) == 2
    assert second("whoami") == two
    assert remembered(first, "whoami") == one

    # Simulate an older sign-in before an administrator tightens the policy.
    sql(env, f"UPDATE device_sessions SET signed_in_at=now()-interval '49 hours' WHERE device='{ids[0]}'")
    env["CHAT_SESSION_DAYS"] = "2"
    try:
        restart()
        assert remembered(second, "whoami") == two
        remembered(first, "whoami", success=False)
        assert first("whoami") == one
        assert sql(env, f"""SELECT expires_at-signed_in_at=interval '48 hours'
                   FROM device_sessions WHERE device='{ids[0]}'""") == "t"
        # A locally locked account stays locked across offline reads.
        remembered(first, "lock")
        assert "Local history" in first("history", room, "--offline")
        assert not key(first).exists()
    finally:
        env.pop("CHAT_SESSION_DAYS", None)
    print("PASS  online resume, offline password, device and account kick, live lock and absolute policy", flush=True)
