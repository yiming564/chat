#!/usr/bin/env python3
"""Black-box checks using disposable services, real binaries and an optional image."""
import argparse
import contextlib
import os
from pathlib import Path
import secrets
import socket
import subprocess
import tempfile
import time
import urllib.error
import urllib.request


def port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def run(cmd, *, data=None, success=True, **kwargs):
    result = subprocess.run(cmd, input=data, capture_output=True, timeout=120, **kwargs)
    if (result.returncode == 0) != success:
        raise AssertionError(f"{cmd[0]} unexpected status {result.returncode}\n"
                             f"{result.stderr.decode(errors='replace')[-1500:]}")
    return result.stdout.decode().strip()


@contextlib.contextmanager
def process(command, env, log):
    with log.open("ab") as output:
        p = subprocess.Popen(command, env=env, stdout=output, stderr=subprocess.STDOUT)
        try:
            yield p
        except BaseException:
            print(log.read_text(errors="replace")[-1500:])
            raise
        finally:
            p.terminate()
            try:
                p.wait(8)
            except subprocess.TimeoutExpired:
                p.kill()
                p.wait()


@contextlib.contextmanager
def services(work, native=False):
    from smtp_fixture import inbox
    with inbox(work) as smtp, storage(work, native) as env:
        env.update(smtp)
        yield env


@contextlib.contextmanager
def storage(work, native):
    env = {k:v for k,v in os.environ.items() if not k.startswith("CHAT_")}
    env.update(LC_ALL="C.UTF-8")
    dbpass = secrets.token_hex(24)
    kvpass = secrets.token_hex(24)
    dbport, kvport = port(), port()
    env["CHAT_DATABASE_URL"] = f"postgres://chat:{dbpass}@127.0.0.1:{dbport}/postgres?sslmode=disable"
    env["CHAT_VALKEY_URL"] = f"redis://:{kvpass}@127.0.0.1:{kvport}/0"
    env["CHAT_LISTEN"] = f"127.0.0.1:{port()}"
    env["PGPASSWORD"] = dbpass
    if not native:
        env["POSTGRES_PASSWORD"] = dbpass
        with contextlib.ExitStack() as stack:
            def container(*command):
                identifier = run(["docker", "run", "--rm", "-d", "--network=host",
                                  *command], env=env)
                stack.callback(subprocess.run, ["docker", "stop", "-t", "3", identifier],
                               stdout=subprocess.DEVNULL)
                return identifier

            env["CHAT_TEST_PG"] = container(
                "--tmpfs", "/var/lib/postgresql", "-e", "POSTGRES_USER=chat",
                "-e", "POSTGRES_PASSWORD", "postgres:18-alpine",
                "-c", "listen_addresses=127.0.0.1", "-p", str(dbport))
            env["CHAT_TEST_KV"] = container(
                "valkey/valkey:9-alpine", "valkey-server", "--bind", "127.0.0.1",
                "--port", str(kvport), "--requirepass", kvpass, "--save", "",
                "--appendonly", "no")
            for _ in range(200):
                try:
                    with socket.create_connection(("127.0.0.1", dbport), timeout=1), \
                            socket.create_connection(("127.0.0.1", kvport), timeout=1):
                        break
                except OSError:
                    time.sleep(0.1)
            else:
                raise AssertionError("Docker test services did not become ready")
            yield env
        return
    pg = Path(run(["pg_config", "--bindir"]))
    secret = work / "pw"
    secret.write_text(dbpass)
    db = work / "pg"
    run([pg / "initdb", "-U", "chat", "-D", db, "--auth-host=scram-sha-256",
         "--auth-local=trust", "--pwfile", secret, "--encoding=UTF8", "--no-locale"])
    run([pg / "pg_ctl", "-D", db, "-l", work / "postgres.log", "-o",
         f"-F -h 127.0.0.1 -k {work} -p {dbport}", "-w", "start"])
    try:
        with process(["valkey-server", "--port", str(kvport), "--bind", "127.0.0.1",
                      "--requirepass", kvpass, "--save", "", "--appendonly", "no",
                      "--dir", work], env, work / "valkey.log"):
            for _ in range(100):
                try:
                    with socket.create_connection(("127.0.0.1", kvport), timeout=1):
                        break
                except OSError:
                    time.sleep(0.05)
            yield env
    finally:
        run([pg / "pg_ctl", "-D", db, "-m", "immediate", "-w", "stop"])


def sql(env, query):
    command = (["docker", "exec", "-e", "PGPASSWORD", env["CHAT_TEST_PG"]]
               if "CHAT_TEST_PG" in env else [])
    return run([*command, "psql", "-XAt", env["CHAT_DATABASE_URL"], "-v", "ON_ERROR_STOP=1",
                "-c", query], env=env)


def start(work, env, server, stack):
    p = stack.enter_context(process([*server, "serve"], env, work / "server.log"))
    url = "http://" + env["CHAT_LISTEN"]
    for _ in range(150):
        if p.poll() is not None:
            raise AssertionError("server stopped before becoming ready")
        try:
            with urllib.request.urlopen(url + "/healthz", timeout=2) as response:
                assert response.headers.get_content_type() == "application/cbor"
                assert response.read() == b"\x67chat-v1"
                return url, p
        except OSError:
            time.sleep(0.1)
    raise AssertionError("server did not become ready")


def server_checks(env, server, url):
    run([*server, "health"], env=env)
    run([*server, "serve", "--listen", "0.0.0.0:7878"], env=env, success=False)
    for media, data, status in [("text/plain", b"x", 415), ("application/cbor", b"\x80", 400),
                                ("application/cbor", b"x" * 4_200_000, 413)]:
        req = urllib.request.Request(url + "/v1/rpc", data, {"Content-Type": media})
        try:
            urllib.request.urlopen(req, timeout=10)
            raise AssertionError("malformed frame was accepted")
        except urllib.error.HTTPError as exc:
            assert exc.code == status and exc.headers.get_content_type() == "application/cbor", exc
    count = sql(env, """SELECT count(*) FROM information_schema.tables t
        WHERE table_schema='public' AND table_type='BASE TABLE' AND NOT EXISTS (
         SELECT 1 FROM information_schema.table_constraints c
         JOIN information_schema.key_column_usage k USING (constraint_schema,constraint_name,table_name)
         JOIN information_schema.columns x ON x.table_schema=k.table_schema
           AND x.table_name=k.table_name AND x.column_name=k.column_name
         WHERE c.table_name=t.table_name AND c.constraint_type='PRIMARY KEY'
           AND x.data_type='uuid' AND x.column_name='id')""")
    assert count == "0"
    assert sql(env, """SELECT count(*) FROM pg_class t
        JOIN pg_namespace s ON t.relnamespace=s.oid
        WHERE t.relkind='r' AND s.nspname='public' AND NOT EXISTS (
          SELECT 1 FROM pg_constraint c WHERE c.conrelid=t.oid AND c.contype='c'
            AND pg_get_constraintdef(c.oid) LIKE '%uuid_extract_version(id)%7%')""") == "0"
    print("PASS  PostgreSQL schema, Valkey and CBOR boundary")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--bin-dir", type=Path, default=Path("target/debug"))
    parser.add_argument("--upgrade-from", type=Path, help="Test upgrading a disposable service from earlier release binaries")
    parser.add_argument("--image", help="Run the relay from this Docker image")
    parser.add_argument("--wan", action="store_true", help="Measure two real TUIs over shaped loopback links")
    parser.add_argument("--wan-checks", action="store_true", help="Also exercise delayed RPCs, burst sends and receipts")
    parser.add_argument("--rtt-ms", type=int, default=120)
    parser.add_argument("--up-mbps", type=float, default=5)
    parser.add_argument("--down-mbps", type=float, default=20)
    parser.add_argument("--samples", type=int, default=5)
    parser.add_argument("--onboarding", action="store_true", help="Only test terminal registration, locales and login")
    parser.add_argument("--sessions", action="store_true", help="Check remembered sign-in, policy and live sign-out")
    parser.add_argument("--avatars", action="store_true", help="Check public profile updates and avatar rendering")
    parser.add_argument("--terminal-only", action="store_true", help="Run only interactive room checks")
    parser.add_argument("--interactions", action="store_true", help="Only test terminal messages, gestures and previews")
    parser.add_argument("--server-only", action="store_true")
    parser.add_argument("--tls", action="store_true", help="Also run a local hybrid TLS reverse proxy")
    parser.add_argument("--nginx-image", help="Run the TLS checks with this NGINX image")
    parser.add_argument("--hosted-unit", action="store_true", help="Run the systemd service in hosted CI")
    parser.add_argument("--large", action="store_true", help="Transfer and verify an entire 1 GiB file")
    parser.add_argument("--actions", action="store_true", help="Check replies, recall and local logout")
    parser.add_argument("--files", action="store_true", help="Run attachment tests only")
    parser.add_argument("--capacity", action="store_true", help="Run the opt-in full 2,000-account test")
    parser.add_argument("--deployment", action="store_true", help="Check systemd and a disposable Compose project")
    parser.add_argument("--native", action="store_true", help="Use locally installed PostgreSQL and Valkey")
    args = parser.parse_args()
    server = [args.bin_dir / "chatd"]
    if args.image:
        server = ["docker", "run", "--rm", "--network=host"]
        for key in ("CHAT_DATABASE_URL", "CHAT_LISTEN", "CHAT_VALKEY_URL", "CHAT_REGISTRATION",
                    "CHAT_SMTP_HOST", "CHAT_SMTP_PORT", "CHAT_SMTP_SECURITY", "CHAT_SMTP_FROM",
                    "CHAT_MAX_ATTACHMENT_MIB", "CHAT_SESSION_DAYS"):
            server.extend(["-e", key])
        server.append(args.image)
    with tempfile.TemporaryDirectory(prefix="chat-test.") as root:
        work = Path(root)
        if args.deployment:
            from deploy import compose_check, verify_unit
            verify_unit(work, args.bin_dir / "chatd")
            compose_check(work, args.image or "chatd:local", args.bin_dir / "chat")
            return
        with services(work, args.native) as env, contextlib.ExitStack() as stack:
            if args.upgrade_from:
                from upgrade import check
                check(work, env, args.upgrade_from, server, args.bin_dir / "chat")
                return
            run([*server, "migrate"], env=env)
            if args.hosted_unit:
                from deploy import hosted_unit
                hosted_unit(work, args.bin_dir / "chatd", args.bin_dir / "chat", env)
                return
            url, relay = start(work, env, server, stack)

            if args.wan or args.wan_checks:
                from wan import benchmark
                benchmark(work, env, args.bin_dir / "chat", args)
                return

            def restart():
                nonlocal relay
                relay.terminate()
                relay.wait(10)
                if "CHAT_TEST_KV" in env:
                    run(["docker","restart","-t","2",env["CHAT_TEST_KV"]],env=env)
                _, relay = start(work, env, server, stack)

            if args.capacity:
                assert not args.image, "capacity tests require locally built binaries"
                env.update(CHAT_TEST_CAPACITY="disposable")
                profile = ["--release"] if args.bin_dir.name == "release" else []
                subprocess.run(["cargo", "test", "--locked", *profile, "-p", "chat-client", "--lib", "live_capacity",
                                "--", "--ignored", "--nocapture"],env=env,timeout=2700,check=True)
                assert sql(env,"SELECT count(*) FROM deliveries") == "4000"
                assert sql(env,"SELECT count(*) FROM periods") == "1"
                assert sql(env,"SELECT count(*) FROM messages") == "2"
                print("PASS  2,000 recipients, two stored ciphertexts, one distribution, 4,000 inbox entries")
                return
            if args.sessions:
                from sessions import check_sessions
                check_sessions(work, env, server, args.bin_dir / "chat", url, restart)
                return
            from scenarios import message_actions
            if args.actions:
                message_actions(work, env, args.bin_dir / "chat", url)
                return
            from terminal import onboarding, interactions, avatars
            if args.avatars:
                avatars(work, env, args.bin_dir / "chat", url)
                return
            if args.onboarding or args.interactions:
                scenario = onboarding if args.onboarding else interactions
                scenario(work, env, args.bin_dir / "chat", url)
                return
            from attachments import attachment_checks, large_transfer
            if args.large:
                large_transfer(work, env, args.bin_dir / "chat")
                return
            if args.files:
                attachment_checks(work, env, args.bin_dir / "chat", url)
                return
            if not args.terminal_only:
                server_checks(env, server, url)
                from registration import check_registration
                check_registration(work, env, server, args.bin_dir / "chat", url)
            if not args.server_only:
                from scenarios import exercise
                exercise(work, env, args.bin_dir / "chat", url, restart, args.terminal_only)
                onboarding(work, env, args.bin_dir / "chat", url)
                interactions(work, env, args.bin_dir / "chat", url)
                avatars(work, env, args.bin_dir / "chat", url)
                if not args.terminal_only:
                    message_actions(work, env, args.bin_dir / "chat", url)
                    attachment_checks(work, env, args.bin_dir / "chat", url)
                    from sessions import check_sessions
                    check_sessions(work, env, server, args.bin_dir / "chat", url, restart)
            if args.tls or args.nginx_image:
                from https import secure_checks
                secure_checks(work, env, args.bin_dir / "chat", args.nginx_image)


if __name__ == "__main__":
    main()
