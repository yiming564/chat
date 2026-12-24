"""Use a temporary private CA with the actual deployment NGINX configuration."""
import os
from pathlib import Path
import socket
import subprocess
import time

from integration import port, process, run
from scenarios import Device
from terminal import terminal_check


def certificates(work):
    def openssl(*args):
        run(["openssl", *args], cwd=work)

    key = ["-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256", "-nodes"]
    openssl("req", "-x509", *key, "-days", "1", "-subj", "/CN=Chat test root",
            "-addext", "basicConstraints=critical,CA:TRUE",
            "-keyout", "ca.key", "-out", "ca.pem")
    openssl("req", "-new", *key, "-subj", "/CN=localhost",
            "-keyout", "server.key", "-out", "server.csr")
    (work / "extensions").write_text("subjectAltName=IP:127.0.0.1,DNS:localhost\n"
                                     "basicConstraints=critical,CA:FALSE\n"
                                     "extendedKeyUsage=serverAuth\n")
    openssl("x509", "-req", "-in", "server.csr", "-CA", "ca.pem", "-CAkey", "ca.key",
            "-CAcreateserial", "-days", "1", "-extfile", "extensions", "-out", "server.pem")
    return work / "ca.pem"


def secure_checks(work, env, server, chat, nginx_image):
    work = work / "tls"
    work.mkdir(mode=0o700)
    ca = certificates(work)
    tls_port, classical_port = port(), port()
    url = f"https://127.0.0.1:{tls_port}"
    template = (Path(__file__).resolve().parent.parent / "deploy/nginx.conf").read_text()
    template = (template.replace("127.0.0.1:7878", env["CHAT_LISTEN"])
                .replace("/etc/ssl/chat/fullchain.pem", str(work / "server.pem"))
                .replace("/etc/ssl/chat/privkey.pem", str(work / "server.key"))
                .replace("chat.example.org", "localhost"))
    secure = template.replace("listen 443", f"listen 127.0.0.1:{tls_port}")
    classical = template[template.index("server {"):].replace("X25519MLKEM768", "X25519")
    classical = classical.replace("listen 443", f"listen 127.0.0.1:{classical_port}")
    config = work / "nginx.conf"
    config.write_text(f"""
        daemon off;
        master_process off;
        pid {work}/nginx.pid;
        error_log stderr;
        events {{}}
        http {{
            client_body_temp_path {work}/body;
            proxy_temp_path {work}/proxy;
            fastcgi_temp_path {work}/fastcgi;
            uwsgi_temp_path {work}/uwsgi;
            scgi_temp_path {work}/scgi;
            log_format transport '$ssl_protocol $ssl_curve $ssl_cipher $status $uri';
            access_log {work}/tls.log transport;
            {secure}
            {classical}
        }}
    """)
    args = ["nginx", "-e", "stderr", "-p", str(work), "-c", config]
    if nginx_image:
        args = ["docker", "run", "--rm", "--network=host", "--read-only",
                "--user", f"{os.getuid()}:{os.getgid()}", "-v", f"{work}:{work}",
                "--entrypoint", "nginx", nginx_image, *args[1:]]
    run([*args, "-t"])
    with process(args, env, work / "nginx.log"):
        for _ in range(100):
            try:
                with socket.create_connection(("127.0.0.1", tls_port), timeout=.5):
                    break
            except OSError:
                time.sleep(.05)
        a = Device(work, env, chat, url, "tls_a", ca=ca)
        b = Device(work, env, chat, url, "tls_b", ca=ca)
        name = "TLSClient"
        for endpoint, anchor in [(url, None), (f"https://127.0.0.1:{classical_port}", ca)]:
            wrong = Device(work, env, chat, endpoint, "wrong", ca=anchor)
            args = wrong.invocation("register", "--email", "fail@example.test", "--otp-stdin")
            rejected = subprocess.run(args, input=b"", capture_output=True, env=env, timeout=20)
            assert rejected.returncode and b"cannot contact chatd" in rejected.stderr, rejected.stderr
            assert not (Path(env["CHAT_TEST_INBOX"]) / "fail.otp").exists()
        a.register(name)
        b.register("TLSPeer")
        room = a("dm", "TLSPeer", "Secure transport")
        b("accept", room)
        assert b("history", room).endswith("Secure transport")
        terminal_check(a, b, room)
        value = b"Q" * (1024**2)
        a("send", room, data=value)
        assert b("history", room, "--limit", "1").endswith(value.decode())
        attachment = work / "via-nginx.bin"
        attachment.write_bytes(os.urandom(5 * 1024**2))
        a("send-file", room, attachment)
        position = b("history", room, "--limit", "1").split("\t")[0]
        b("download", room, position, work / "tls-copy")
        assert (work / "tls-copy").read_bytes() == attachment.read_bytes()
        log = (work / "tls.log").read_text()
        for row in ["200 /v1/rpc", "101 /v1/notify"]:
            assert f"TLSv1.3 X25519MLKEM768 TLS_AES_256_GCM_SHA384 {row}" in log, log[-500:]
    print("PASS  HTTPS, WSS, private CA, 1 MiB text, 5 MiB attachment and classical-only key exchange rejection", flush=True)
