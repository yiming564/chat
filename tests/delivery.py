"""Check retries and transaction boundaries against a disposable relay."""
import contextlib
import http.client
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import threading

from integration import sql
from scenarios import Device


@contextlib.contextmanager
def link(env):
    # Test transport only. Pass CBOR through untouched except for the explicitly
    # scheduled delivery fault. Keep no record of authentication traffic.
    class Control:
        lose_receipt = False
        corrupt_pull = False
        corrupt_file = False
        lose_chunk = False
        chunks = 0
        downloads = 0
        max_body = 0
        redirect = False
        before_post = None
        posts = []

    control = Control()

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_POST(self):
            body = self.rfile.read(int(self.headers["Content-Length"]))
            if control.redirect:
                self.send_response(307)
                self.send_header("Location", "http://" + env["CHAT_LISTEN"] + self.path)
                self.end_headers()
                return
            control.max_body = max(control.max_body, len(body))
            post = body.startswith((b"\x82\x14", b"\x82\x18\x20"))
            chunk = body.startswith(b"\x82\x18\x1e")
            if chunk:
                control.chunks += 1
            if body.startswith(b"\x82\x18\x1f"):
                control.downloads += 1
            if post:
                control.posts.append(body)
                if control.before_post:
                    run_first, control.before_post = control.before_post, None
                    run_first()
            with contextlib.closing(http.client.HTTPConnection(env["CHAT_LISTEN"], timeout=30)) as conn:
                conn.request("POST", self.path, body, headers={
                    h: self.headers[h] for h in ["Content-Type", "Authorization"] if h in self.headers
                })
                response = conn.getresponse()
                data = response.read()
                if chunk and control.lose_chunk and response.status == 200:
                    control.lose_chunk = False
                    self.close_connection = True
                    return
                if control.corrupt_file and body.startswith(b"\x82\x18\x1f") and response.status == 200:
                    control.corrupt_file = False
                    data = data[:-1] + bytes([data[-1] ^ 1])
                if post and control.lose_receipt and response.status == 200:
                    control.lose_receipt = False
                    self.close_connection = True
                    return
                if control.corrupt_pull and body.startswith((b"\x82\x15", b"\x82\x18\x21")) and len(data) > 10:
                    control.corrupt_pull = False
                    data = data[:-1] + bytes([data[-1] ^ 1])
                self.send_response(response.status)
                self.send_header("Content-Type", response.getheader("Content-Type"))
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)

    with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as proxy:
        runner = threading.Thread(target=proxy.serve_forever, daemon=True)
        runner.start()
        try:
            yield f"http://127.0.0.1:{proxy.server_port}", control
        finally:
            proxy.shutdown()
            runner.join()


def delivery_checks(work, env, chat, owner):
    with link(env) as (url, control):
        user = "Riley"
        writer = Device(work, env, chat, url, "riley")
        writer.register(user)
        control.redirect = True
        writer("sync", success=False)
        control.redirect = False
        group = owner("group", "Delivery")
        owner("invite", group, user)
        writer("accept", group)
        control.lose_receipt = True
        writer("send", group, "Unique comment", success=False)
        assert not control.lose_receipt
        assert "1 new messages" in writer("sync")
        assert len(control.posts) == 2 and control.posts[0] == control.posts[1]
        assert sql(env, f"SELECT count(*) FROM messages WHERE room='{group}'") == "1"
        assert owner("history", group).count("Unique comment") == 1
        assert owner("history", group).count("Unique comment") == 1
        # The first explicit read adds exactly one encrypted control. Neither
        # repeated history nor a background sync can acknowledge that control.
        assert "0 new messages" in writer("sync")
        assert sql(env, f"SELECT count(*) FROM messages WHERE room='{group}'") == "2"
        owner("send", group, "Retry this delivery")
        control.corrupt_pull = True
        writer("sync", success=False)
        assert not control.corrupt_pull
        assert "Retry this delivery" not in writer("history", group, "--offline")
        assert writer("history", group).endswith("Retry this delivery")

        owner("rename", group, "New epoch")
        control.before_post = lambda: owner("remove", group, user)
        writer("send", group, "Stale membership", success=False)
        assert control.before_post is None
        writer("sync")
        assert "Stale membership" not in owner("history", group)
        owner("invite", group, user)
        writer("accept", group)
        writer("send", group, "New membership")
        assert owner("history", group).endswith("New membership")

        # A change to someone else's devices leaves the writer in the room,
        # but still invalidates their existing sender period.
        tablet = Device(work, env, chat, "http://" + env["CHAT_LISTEN"], "tablet", owner.password)
        control.before_post = lambda: tablet("login", "b.ob_-1")
        writer("send", group, "Old device roster", success=False)
        assert control.before_post is None
        writer("send", group, "New device roster")
        delivered = tablet("history", group)
        assert "Old device roster" not in delivered and delivered.endswith("New device roster")

        # Three maximum messages exceed the byte limit before the row limit.
        # A single sync must follow the continuation into the last page.
        writer("sync")
        for marker in (b"A", b"B", b"C"):
            owner("send", group, data=marker * (1024 * 1024))
        posted = len(control.posts)
        assert "3 new messages" in writer("sync")
        assert writer("history", group, "--offset", "1", "--limit", "1").endswith("B" * (1024 * 1024))
        assert len(control.posts) == posted
        assert writer("history", group, "--limit", "1").endswith("C" * (1024 * 1024))
        assert len(control.posts) == posted + 1
    print("PASS  byte-limited sync continuation and read receipts only on the latest page", flush=True)
    print("PASS  redirects, lost acknowledgement, identical retry, corrupt delivery and stale roster", flush=True)


def many_devices(work, env, chat, url, sender):
    primary = Device(work, env, chat, url, "fleet")
    primary.register("Fleet")
    for n in range(8):
        last = Device(work, env, chat, url, f"linked{n}", primary.password)
        last("login", "Fleet", "--device-name", f"Device {n}")
    assert len(primary("devices").splitlines()) == 9
    # Login now immediately synchronizes each enrolled device. Model eight
    # offline devices whose one-time keys have been consumed since then.
    sql(env, """DELETE FROM prekeys WHERE device IN
        (SELECT d.id FROM devices d JOIN accounts a ON d.account=a.id
         WHERE a.username='Fleet' ORDER BY d.id LIMIT 8 OFFSET 1)""")
    room = sender("dm", "Fleet", "While offline")
    primary("accept", room)
    assert sql(env, "SELECT count(*) FROM devices WHERE fallback_used AND active") == "8"
    assert last("history", room).endswith("While offline")
    assert sql(env, "SELECT count(*) FROM devices WHERE fallback_used AND active") == "7"
    last("send", room, "Ninth device")
    assert sender("history", room).endswith("Ninth device")
    sender("send", room, "Before losing devices")
    recovery = Device(work, env, chat, url, "recovered-fleet", primary.password)
    recovery("recover", "Fleet")
    assert recovery("history", room).endswith("Before losing devices")
    assert len(recovery("devices").splitlines()) == 1
    last("sync", success=False)
    print("PASS  nine devices, signed fallback, replenishment and unread history after losing every device", flush=True)
