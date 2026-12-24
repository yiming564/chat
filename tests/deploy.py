"""Exercise the shipped unit and an isolated Compose project."""
import os
from pathlib import Path
import secrets
import shutil
import time
import urllib.request

from integration import port, run
from scenarios import Device, secret


def verify_unit(work, binary):
    root = work / "root"
    units = Path("/usr/lib/systemd/system")
    shutil.copytree(units, root / "usr/lib/systemd/system", symlinks=True)
    target = root / "usr/local/bin/chatd"
    target.parent.mkdir(parents=True)
    shutil.copy2(binary, target)
    unit = root / "etc/systemd/system/chatd.service"
    unit.parent.mkdir(parents=True)
    shutil.copy2("deploy/chatd.service", unit)
    run(["systemd-analyze", "verify", "--root", root, "--man=no", "chatd.service"])
    print("PASS  systemd unit verification in a temporary installation root", flush=True)


def ready(url):
    for _ in range(180):
        try:
            with urllib.request.urlopen(url + "/healthz", timeout=2) as response:
                assert response.read() == b"\x67chat-v1"
                return
        except OSError:
            time.sleep(.15)
    raise AssertionError("Compose stack never became ready")


def compose_check(work, image, chat):
    project = "chat-test-" + secrets.token_hex(6)
    env_file = work / "compose.env"
    run(["sh", "deploy/init-env.sh", env_file])
    assert env_file.stat().st_mode & 0o777 == 0o600
    run(["sh", "deploy/init-env.sh", env_file], success=False)
    env = {k: v for k, v in os.environ.items() if not k.startswith(("CHAT_", "COMPOSE_"))}
    env.update(CHAT_PORT=str(port()), CHAT_PG_PORT=str(port()), CHAT_KV_PORT=str(port()),
               CHATD_IMAGE=image)
    url = f"http://127.0.0.1:{env['CHAT_PORT']}"
    base = ["docker", "compose", "--project-name", project, "--env-file", env_file,
            "--file", "compose.yaml"]

    def compose(*args):
        return run([*base, *args], env=env)

    compose("config", "--quiet")
    try:
        compose("up", "--wait", "--wait-timeout", "75", "--pull", "never")
        ready(url)
        assert compose("exec", "-T", "chatd", "id", "-u") == "65532"
        code = secret(work / "compose.code", compose("exec", "-T", "chatd", "chatd", "register", "River"))
        user = Device(work, env, chat, url, "river")
        user("activate", "River", "--code-file", code)
        room = user("group", "Practice")
        user("send", room, "Remember this")
        compose("down", "--timeout", "5")
        compose("up", "--wait", "--wait-timeout", "75", "--pull", "never")
        ready(url)
        restored = Device(work, env, chat, url, "new-river", user.password)
        restored("recover", "River")
        assert restored("history", room).endswith("Remember this")
        print("PASS  non-root Compose deployment, service recreation and PostgreSQL volume recovery", flush=True)
    except Exception:
        print(compose("logs", "--tail", "12")[-1600:])
        raise
    finally:
        # Only this randomized, disposable test project owns this volume.
        compose("down", "--timeout", "4", "--volumes")
