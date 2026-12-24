"""Registration policy and per-server profile checks with a real local SMTP peer."""
import contextlib
from pathlib import Path
import secrets
import re

from integration import port, run, sql, start
from scenarios import Device, secret
from terminal import Terminal


def check_registration(work, env, server, chat, url):
    def device(name):
        return Device(work, env, chat, url, name)

    d = device("multi")
    d.register("Case", email="CaseTest@example.test")
    second = device("multi2")
    second.directory = d.directory
    second.command[2] = d.directory
    second.register("case")
    assert len(d("accounts").splitlines()) == 2
    d("whoami", success=False)
    assert d("--account", "Case", "whoami").startswith("@Case\t")
    assert second("--account", "case", "whoami").startswith("@case\t")
    d("--account", "case", "whoami", success=False)
    assert len(list((d.directory / "accounts").glob("*/device.vault"))) == 2
    assert "Case\tCaseTest@example.test" in run([*server, "users"], env=env)
    assert "incorrect or expired" in device("otp").register("Otp", wrong=True, success=False)
    assert "already registered" in device("duplicate").register("Case", success=False)
    for name in ["+alpha", "alpha+beta", "alias~", "a@b"]:
        device("invalid").register(name, success=False)
    assert sql(env, "SELECT count(*) FROM accounts WHERE vault IS NOT NULL") == "2"
    print("PASS  real SMTP delivery, invalid OTP, uniqueness, exact username and isolated local accounts", flush=True)

    with contextlib.ExitStack() as stack:
        other = dict(env, CHAT_LISTEN=f"127.0.0.1:{port()}", CHAT_REGISTRATION="invite",
                     CHAT_MAX_ATTACHMENT_MIB="1")
        private, _ = start(work, other, server, stack)
        guest = Device(work, other, chat, private, "invited")
        assert "requires" in guest.register("Missing", success=False)

        def invite():
            code = run([*server, "invite"], env=env)
            assert re.fullmatch("[A-HJ-NP-Z2-9]{10}", code)
            return secret(work / (secrets.token_hex(8) + ".code"), code)

        expired = invite()
        sql(env, "UPDATE registration_invites SET expires_at=now()-interval '1 minute'")
        assert "expired" in guest.register("Expired", invite=expired, success=False)
        code = invite()
        assert "already registered" in guest.register("Case", invite=code, success=False)
        guest.register("Invited", invite=code)
        another = Device(work, other, chat, private, "reused")
        assert "already used" in another.register("Reused", invite=code, success=False)
        assert sql(env, "SELECT count(*) FROM registration_invites WHERE used_by IS NOT NULL") == "1"
        # Login is independent of the registration mode and email after creation.
        fresh = Device(work, other, chat, private, "new-device", guest.password)
        fresh("login", "Invited")
        assert len(guest("devices").splitlines()) == 2
        assert fresh("whoami").split()[-1] == guest("whoami").split()[-1]
        print("PASS  invitation enforcement, expiry, rollback, single use and password-only device login", flush=True)

        # Make the user correct a taken username after using a valid email ticket.
        # Neither the code nor the invitation should need to be provided again.
        signup = Device(work, other, chat, private, "invited-terminal")
        invitation = invite().read_text().strip()
        password = signup.password.read_text().strip()
        inbox = Path(env["CHAT_TEST_INBOX"]) / "invitedterminal.otp"
        with contextlib.closing(Terminal(signup, prompt=True)) as term:
            term.click("Register")
            term.until("Invitation code")
            term.type("invitedterminal@example.test\r\r")
            term.until("invitation required")
            assert not inbox.exists()
            term.type(invitation)
            term.click("Send code")
            term.until("Verification code")
            code = inbox.read_text().strip()
            term.type(code + "\r")
            term.until("Create identity")
            term.type(f"Case\rSunny\rTablet\r{password}\r{password}\r")
            term.until("username or email is already registered")
            assert sql(env, "SELECT count(*) FROM registration_invites WHERE used_by IS NOT NULL") == "1"
            term.type("\t\x15SunInvite")
            term.click("Create account")
            term.until("live")
            assert all(s.encode() not in term.raw for s in [password, invitation])
            term.quit()
        assert sql(env, "SELECT count(*) FROM registration_invites WHERE used_by IS NOT NULL") == "2"
        assert signup("whoami").startswith("@SunInvite\tSunny\n")
        print("PASS  TUI invite gate and retry of a taken username with the original verification ticket", flush=True)

        room = signup("group", "Limit")
        attachment = work / "configured-limit.dat"
        attachment.write_bytes(b"x" * 1024**2)
        signup("send-file", room, attachment)
        with attachment.open("ab") as f:
            f.write(b"x")
        signup("send-file", room, attachment, success=False)
        assert sql(env, f"SELECT count(*) FROM uploads WHERE room='{room}'") == "1"
        assert len(signup("history", room).splitlines()) == 1
        print("PASS  configured 1 MiB attachment limit and refusal of an extra byte", flush=True)
