"""Local SMTP capture for disposable registration tests. Never relays mail."""
import contextlib
from email import message_from_bytes, policy
from pathlib import Path
import re
import socketserver
import threading


class Capture(socketserver.StreamRequestHandler):
    def handle(self):
        self.connection.settimeout(20)
        self.wfile.write(b"220 localhost test inbox\r\n")
        destination = None
        while line := self.rfile.readline(4096):
            verb = line.split(b" ", 1)[0].strip().upper()
            if verb in (b"EHLO", b"HELO"):
                self.wfile.write(b"250-localhost\r\n250 8BITMIME\r\n")
            elif verb == b"RCPT":
                match = re.search(rb"<([A-Za-z0-9_-]+)@example\.test>", line, re.I)
                if not match:
                    self.wfile.write(b"550 test addresses only\r\n")
                    continue
                destination = self.server.inbox / (match[1].decode().lower() + ".otp")
                self.wfile.write(b"250 OK\r\n")
            elif verb == b"DATA" and destination is not None:
                self.wfile.write(b"354 Send\r\n")
                data = bytearray()
                while (line := self.rfile.readline(4096)) and line != b".\r\n":
                    data += line
                    if len(data) > 32768:
                        self.wfile.write(b"552 Message too large\r\n")
                        return
                mail = message_from_bytes(bytes(data), policy=policy.default)
                body = mail.get_content() or ""
                found = re.search(r"code is ([0-9]{6})\.", body)
                if not found:
                    self.wfile.write(b"550 expected a chat registration email\r\n")
                    return
                code = found[1]
                if f"注册验证码为 {code}" not in body:
                    self.wfile.write(b"550 missing matching Chinese code\r\n")
                    return
                if getattr(self.server, "demo", False):
                    print(f"{destination.stem}@example.test   {code}", flush=True)
                    self.wfile.write(b"250 Displayed locally\r\n")
                    destination = None
                    continue
                tmp = destination.with_suffix(".tmp")
                tmp.write_text(code)
                tmp.chmod(0o600)
                tmp.replace(destination)
                destination = None
                self.wfile.write(b"250 Stored\r\n")
            elif verb == b"QUIT":
                self.wfile.write(b"221 Bye\r\n")
                return
            else:
                self.wfile.write(b"250 OK\r\n")


@contextlib.contextmanager
def inbox(work):
    path = Path(work) / "test-inbox"
    path.mkdir(mode=0o700)
    with socketserver.ThreadingTCPServer(("127.0.0.1", 0), Capture) as server:
        server.inbox = path
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield dict(CHAT_SMTP_HOST="127.0.0.1", CHAT_SMTP_PORT=str(server.server_address[1]),
                       CHAT_SMTP_SECURITY="plain", CHAT_SMTP_FROM="chat@example.test",
                       CHAT_REGISTRATION="open", CHAT_TEST_INBOX=str(path), CHAT_IMAGES="off")
        finally:
            server.shutdown()
            thread.join()


if __name__ == "__main__":
    import argparse
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--demo", type=int, required=True, metavar="PORT",
                        help="Print test OTPs on this terminal. Only use on a private development host.")
    args = parser.parse_args()
    with socketserver.ThreadingTCPServer(("127.0.0.1", args.demo), Capture) as server:
        server.inbox = Path(".")
        server.demo = True
        print(f"Test inbox on 127.0.0.1:{server.server_address[1]} · @example.test only · Ctrl+C to stop", flush=True)
        with contextlib.suppress(KeyboardInterrupt):
            server.serve_forever()
