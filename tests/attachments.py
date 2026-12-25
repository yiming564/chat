"""Check the encrypted upload path, lazy retrieval and message-based access."""
import contextlib
import hashlib
import os
import struct
import time
import zlib

from delivery import link
from integration import sql
from scenarios import Device


def png(width=96, height=60):
    # Small deterministic RGB fixture with a valid IHDR, IDAT and IEND.
    def chunk(kind, data):
        return (struct.pack(">I", len(data)) + kind + data
                + struct.pack(">I", zlib.crc32(kind + data)))
    # Vary both axes, so the block renderer also needs half-height cells.
    top, bottom = [20, 180, 130], [240, 195, 75]
    assert width % 2 == height % 2 == 0
    rows = b"".join((b"\0" + bytes(left * (width // 2) + right * (width // 2))) * (height // 2)
                    for left, right in [(top, bottom), (bottom, top)])
    return (b"\x89PNG\r\n\x1a\n"
            + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))


def attachment_checks(work, env, chat, url):
    with link(env) as (proxy, control):
        a = Device(work, env, chat, proxy, "sender")
        b = Device(work, env, chat, proxy, "recipient")
        a.register("Sender")
        b.register("Recipient")
        room = a("dm", "Recipient")
        fake = work / "false.png"
        sentinel = b"attachment-marker-" + os.urandom(16)
        payload = sentinel + os.urandom(4 * 1024**2)
        fake.write_bytes(payload)
        a("send-image", room, fake, success=False)
        control.lose_chunk = True
        a("send-file", room, fake, success=False)
        assert not control.lose_chunk and control.chunks == 1
        assert sql(env, "SELECT count(*) FROM uploads WHERE NOT committed") == "1"
        assert sql(env, f"SELECT count(*) FROM messages WHERE room='{room}'") == "0"
        assert b("history", room) == ""
        staged = list(a.directory.rglob("upload-*.vault"))
        assert len(staged) == 1 and sentinel not in staged[0].read_bytes()
        a("cache", "--clear")
        assert staged[0].is_file()
        fake.unlink()
        a("sync")
        assert not staged[0].exists() and control.chunks == 3
        assert b("history", room) == ""
        assert sql(env, f"SELECT count(*) FROM attachment_chunks WHERE position(decode('{sentinel.hex()}','hex') IN ciphertext)>0") == "0"
        assert sql(env, "SELECT count(*) FROM messages WHERE position(convert_to('false.png','UTF8') IN packet)>0") == "0"
        b("accept", room)
        log = b("history", room)
        assert "[file] false.png" in log
        pos = log.split("\t")[0]
        dest = work / "received.bin"
        from terminal import Terminal
        with contextlib.closing(Terminal(b)) as term:
            term.until("false.png")
            control.corrupt_file = True
            term.preview("false.png")
            term.until("Preview unavailable")
            assert not control.corrupt_file and b"attachment-marker-" not in term.raw
            term.click("Close")
            term.preview("false.png")
            term.until("hex dump")
            assert "61 74 74 61 63 68 6d 65" in term.until("attachme")
            term.quit()
        # The reader populated the recipient cache. The sender has its own
        # copy from the completed spool, even though its source was removed.
        downloaded = control.downloads
        saved = work / "sent.bin"
        a("download", room, a("history", room).split("\t")[0], saved)
        assert saved.read_bytes() == payload
        b("download", room, pos, work / "from-reader.bin")
        assert (work / "from-reader.bin").read_bytes() == payload
        assert control.downloads == downloaded
        cached, = b.directory.glob("accounts/*/attachments/*.vault")
        assert sentinel not in cached.read_bytes() and cached.stat().st_mode & 0o077 == 0
        with cached.open("ab") as f:
            f.write(b"trailing")
        b("download", room, pos, work / "repaired.bin")
        assert (work / "repaired.bin").read_bytes() == payload
        assert control.downloads == downloaded + 3
        cached.write_bytes(b"\xff" * 4)
        control.corrupt_file = True
        b("download", room, pos, dest, success=False)
        assert not control.corrupt_file and not dest.exists() and not cached.exists()
        b("download", room, pos, dest)
        assert dest.read_bytes() == payload and dest.stat().st_mode & 0o077 == 0
        b("download", room, pos, dest, success=False)
        assert dest.read_bytes() == payload
        print(f"PASS  interrupted chunk resume, private consent, authenticated retrieval and non-overwrite ({control.max_body} bytes max POST)", flush=True)
        picture = work / "photo without extension"
        picture.write_bytes(png())
        control.lose_receipt = True
        a("send-file", room, picture, success=False)
        assert not control.lose_receipt
        a("sync")
        assert control.posts[-2] == control.posts[-1]
        log = b("history", room)
        assert log.count("[image] PNG 96×60 photo without extension") == 1
        photo_pos = log.splitlines()[-1].split("\t")[0]
        downloaded = control.downloads
        with contextlib.closing(Terminal(b, env=dict(env, CHAT_IMAGES="blocks"))) as term:
            for _ in range(2):
                term.preview("photo without")
                term.until("PNG 96×60 · Unicode blocks")
                term.click("Close")
                term.until("Type a message")
            term.quit()
        assert control.downloads == downloaded + 1
        b("download", room, photo_pos, work / "cached-photo")
        assert control.downloads == downloaded + 1 and (work / "cached-photo").read_bytes() == png()
        assert "2 files" in b("cache")
        assert "0 files" in b("cache", "--clear")
        assert not cached.exists() and "2 files" in a("cache")
        b.env = dict(env, CHAT_CACHE_MIB="0")
        b("download", room, photo_pos, work / "uncached-photo")
        assert control.downloads == downloaded + 2 and "0 files" in b("cache")
        b.env = env
        print("PASS  encrypted sender and reader caches, corrupt entry repair, repeated image preview, clear and opt-out", flush=True)
        a("send-file", room, picture, "--as-file")
        assert "[file] photo without extension" in b("history", room, "--limit", "1")
        empty = work / "empty"
        empty.touch()
        a("send-file", room, empty)
        last = b("history", room, "--limit", "1").split("\t")[0]
        b("download", room, last, work / "empty-copy")
        assert (work / "empty-copy").stat().st_size == 0
        fresh = Device(work, env, chat, url, "new-receiver", b.password)
        fresh("login", "Recipient")
        fresh("download", room, photo_pos, work / "photo-copy")
        assert (work / "photo-copy").read_bytes() == png()
        group = a("group", "File test")
        a("send-image", group, picture)
        a("invite", group, "Recipient")
        b("accept", group)
        assert b("history", group) == ""
        b("download", group, photo_pos, work / "wrong-room", success=False)
        a("send-image", group, picture)
        log = b("history", group)
        assert log.count("[image]") == 1
        a("remove", group, "Recipient")
        b("download", group, log.split("\t")[0], work / "after-leaving")
        assert (work / "after-leaving").read_bytes() == png()
        assert control.max_body < 4 * 1024**2
        print("PASS  decoded formats, explicit file override, empty files, lost receipt, recovery and group history", flush=True)


def large_transfer(work, env, chat):
    with link(env) as (proxy, control):
        size = 1024 ** 3
        a = Device(work, env, chat, proxy, "large-sender")
        b = Device(work, env, chat, proxy, "large-reader")
        a.register("LargeSender")
        b.register("LargeReader")
        room = a("dm", "LargeReader")
        b("accept", room)
        path = work / "one-gib.bin"
        with path.open("wb") as f:
            f.write(os.urandom(65536))
            f.seek(size - 65536)
            f.write(os.urandom(65536))
            f.truncate(size + 1)
        a("send-file", room, path, success=False)
        assert control.chunks == 0
        with path.open("r+b") as f:
            f.truncate(size)
        start = time.monotonic()
        a("send-file", room, path)
        sent = time.monotonic()
        print(f"Uploaded 1 GiB in {sent-start:.2f}s with {control.chunks} parts", flush=True)
        log = b("history", room)
        assert "1073741824 bytes" in log
        from terminal import Terminal
        with contextlib.closing(Terminal(b)) as term:
            term.preview("one-gib.bin")
            term.until("The preview limit is 64 MiB")
            term.until("Save as")
            assert control.downloads == 0
            term.quit()
        sent = time.monotonic()
        dest = work / "copy.bin"
        b("download", room, log.split("\t")[0], dest)
        downloaded = time.monotonic()
        with path.open("rb") as f, dest.open("rb") as g:
            assert hashlib.file_digest(f, "sha256").digest() == hashlib.file_digest(g, "sha256").digest()
        assert control.chunks == control.downloads == 512 and control.max_body < 4 * 1024**2
        assert sql(env, "SELECT count(*) FROM attachment_chunks") == "512"
        print(f"PASS  1 GiB round trip, verified digest, {control.max_body} bytes max request, download {downloaded-sent:.2f}s, rejected 1 GiB + 1", flush=True)
