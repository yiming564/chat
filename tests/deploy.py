"""Exercise the shipped unit and isolated Compose projects."""
import contextlib
import json
import os
from pathlib import Path
import secrets
import select
import sys
import shutil
import subprocess
import time
import urllib.request

from integration import port, run
from scenarios import Device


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


def register_with_demo_inbox(device, smtp_port):
    """Follow the README path through the real test-inbox executable and TUI."""
    from terminal import Terminal

    def line(mail):
        assert select.select([mail.stdout], [], [], 15)[0], "inbox timed out"
        return mail.stdout.readline().decode().strip()

    mail = subprocess.Popen([sys.executable, "tests/smtp_fixture.py", "--demo", smtp_port],
                            stdin=subprocess.DEVNULL, stdout=subprocess.PIPE)
    try:
        assert "Test inbox" in line(mail)
        with contextlib.closing(Terminal(device, prompt=True)) as term:
            term.click("Register")
            term.until("Invitation code")
            term.type("river@example.test\r\r")
            term.until("Verification code")
            address, code = line(mail).split()
            assert address == "river@example.test" and code.isdigit() and len(code) == 6
            term.type(code + "\r")
            term.until("Create identity")
            password = device.password.read_text().strip()
            term.type(f"River\r\r\r{password}\r{password}\r")
            term.until("live")
            term.quit()
        print("PASS  README loopback demo inbox and interactive registration", flush=True)
    finally:
        mail.terminate()
        mail.wait(8)


def compose_command(project, env_file):
    return ["docker", "compose", "--project-name", project, "--env-file", env_file,
            "--file", "compose.yaml"]


@contextlib.contextmanager
def restored_relay(work, project, env, credentials):
    """Use the first project's stores over loopback, with a separate DB and keyspace."""
    config = work / "restore.env"
    config.touch(mode=0o600)
    base = compose_command(project + "-restore", config)
    env = dict(env, CHAT_PORT=str(port()))
    pg = (f"postgres://chat:{credentials['CHAT_DB_PASSWORD']}@127.0.0.1:"
          f"{env['CHAT_PG_PORT']}/restored?sslmode=disable")
    kv = f"redis://:{credentials['CHAT_KV_PASSWORD']}@127.0.0.1:{env['CHAT_KV_PORT']}/1"

    def compose(*args):
        return run([*base, *args], env=env)

    def configure(bundled, **settings):
        config.write_text("".join(f"{key}={value}\n" for key, value in settings.items()))
        model = json.loads(compose("config", "--format", "json"))
        relay = model["services"]["chatd"]
        assert set(model["services"]) == {"chatd"} | bundled
        dependencies = relay.get("depends_on", {})
        assert set(dependencies) == bundled
        assert all(d["condition"] == "service_healthy" for d in dependencies.values())
        assert ("chat-postgres" in model.get("volumes", {})) == ("postgres" in bundled)
        for key in ("CHAT_DATABASE_URL", "CHAT_VALKEY_URL"):
            if key in settings:
                assert relay["environment"][key] == settings[key]

    # Omit each external service's bootstrap credentials entirely.
    configure({"valkey"}, CHAT_DATABASE_URL=pg, CHAT_KV_PASSWORD=credentials["CHAT_KV_PASSWORD"])
    configure({"postgres"}, CHAT_VALKEY_URL=kv, CHAT_DB_PASSWORD=credentials["CHAT_DB_PASSWORD"],
              CHAT_PG_ADMIN_PASSWORD=credentials["CHAT_PG_ADMIN_PASSWORD"])
    configure(set(), CHAT_DATABASE_URL=pg, CHAT_VALKEY_URL=kv)
    print("PASS  independent PostgreSQL and Valkey DSNs, dependencies and volumes", flush=True)
    try:
        compose("up", "--wait", "--wait-timeout", "30", "--pull", "never")
        yield f"http://127.0.0.1:{env['CHAT_PORT']}"
    finally:
        compose("down", "--timeout", "4")


def compose_check(work, image, chat):
    project = "chat-test-" + secrets.token_hex(6)
    env_file = work / "compose.env"
    run(["sh", "deploy/init-env.sh", env_file])
    assert env_file.stat().st_mode & 0o777 == 0o600
    run(["sh", "deploy/init-env.sh", env_file], success=False)
    env = {k: v for k, v in os.environ.items() if not k.startswith(("CHAT_", "COMPOSE_"))}
    env.update(CHAT_REGISTRATION="open", CHAT_SMTP_HOST="127.0.0.1", CHAT_SMTP_PORT=str(port()),
               CHAT_SMTP_SECURITY="plain", CHAT_SMTP_FROM="chat@example.test", LC_ALL="C.UTF-8",
               CHAT_IMAGES="off")
    env.update(CHAT_PORT=str(port()), CHAT_PG_PORT=str(port()), CHAT_KV_PORT=str(port()),
               CHATD_IMAGE=image)
    url = f"http://127.0.0.1:{env['CHAT_PORT']}"
    base = compose_command(project, env_file)

    def compose(*args):
        return run([*base, *args], env=env)

    try:
        compose("up", "--wait", "--wait-timeout", "75", "--pull", "never")
        ready(url)
        assert compose("exec", "-T", "chatd", "id", "-u") == "65532"
        user = Device(work, env, chat, url, "river")
        register_with_demo_inbox(user, env["CHAT_SMTP_PORT"])
        room = user("group", "Practice")
        original = work / "note.txt"
        original.write_bytes(b"the backup includes ciphertext chunks")
        user("send-file", room, original)
        user("send", room, "Remember this")

        # Verify the documented backup commands, then run a second relay
        # against the restored copy without modifying the live database.
        pg = ["exec", "-T", "postgres"]
        archive = subprocess.run([*base,*pg,"pg_dump","-U","chat_admin","-Fc","chat"],
                                 capture_output=True, env=env, timeout=60, check=True).stdout
        assert "TABLE DATA public messages" in run([*base,*pg,"pg_restore","--list"], data=archive, env=env)
        compose(*pg,"createdb","-U","chat_admin","-O","chat","restored")
        run([*base,*pg,"pg_restore","-U","chat_admin","-d","restored","--exit-on-error"],data=archive,env=env)
        credentials = dict(line.split("=", 1) for line in env_file.read_text().splitlines()
                           if line.startswith("CHAT_"))
        with restored_relay(work, project, env, credentials) as endpoint:
            recovered = Device(work, env, chat, endpoint, "backup-river", user.password)
            recovered("recover", "River")
            history = recovered("history", room)
            assert history.endswith("Remember this") and "[file] note.txt" in history
            recovered("download", room, history.split("\t")[0], work / "backup-copy")
            assert (work / "backup-copy").read_bytes() == original.read_bytes()
        print("PASS  pg_dump, pg_restore and client recovery through a DSN-only relay", flush=True)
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


def hosted_unit(work, binary, chat, env):
    """Use a disposable hosted VM for a full system service lifecycle check."""
    if os.environ.get("GITHUB_ACTIONS") != "true" or os.environ.get("CHAT_TEST_RUNNER") != "github-hosted":
        raise RuntimeError("the runtime unit check is only for a GitHub-hosted runner")
    if Path("/proc/1/comm").read_text().strip() != "systemd":
        raise RuntimeError("the runner does not use systemd")
    name = "chat-ci-" + secrets.token_hex(6)
    base = Path("/opt") / name
    unit = Path("/run/systemd/system") / (name + ".service")
    config = work / "ci.env"
    config.write_text("".join(f"{key}={env[key]}\n" for key in
                              ("CHAT_DATABASE_URL", "CHAT_VALKEY_URL", "CHAT_LISTEN", "CHAT_REGISTRATION",
                               "CHAT_SMTP_HOST", "CHAT_SMTP_PORT", "CHAT_SMTP_SECURITY", "CHAT_SMTP_FROM")))
    config.chmod(0o600)
    unit_file = work / unit.name
    unit_file.write_text(Path("deploy/chatd.service").read_text()
                         .replace("/etc/chat/chatd.env", str(base / "chatd.env"))
                         .replace("/usr/local/bin/chatd", str(base / "chatd")))
    url = "http://" + env["CHAT_LISTEN"]

    def sudo(*args):
        return run(["sudo", "-n", *args])

    sudo("mkdir", "-m", "0755", base)
    try:
        sudo("install", "-m", "0755", binary, base / "chatd")
        sudo("install", "-m", "0600", config, base / "chatd.env")
        sudo("install", "-m", "0644", unit_file, unit)
        sudo("systemctl", "daemon-reload")
        sudo("systemctl", "start", unit.name)
        ready(url)
        run([binary, "health"], env=env)
        user = Device(work, env, chat, url, "unit-device")
        user.register("UnitTest")
        room = user("group", "Unit test")
        user("send", room, "Service reboot")
        sudo("systemctl", "restart", unit.name)
        ready(url)
        assert user("history", room).endswith("Service reboot")
        print("PASS  systemd start, readiness, email registration, restart and history", flush=True)
    except Exception:
        print(sudo("journalctl", "--no-pager", "-n", "15", "-u", unit.name))
        raise
    finally:
        subprocess.run(["sudo", "-n", "systemctl", "stop", unit.name], check=False)
        for path in (unit, base / "chatd", base / "chatd.env"):
            subprocess.run(["sudo", "-n", "unlink", path], check=False)
        sudo("rmdir", base)
        sudo("systemctl", "daemon-reload")
