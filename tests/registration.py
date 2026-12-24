"""Registration policy and per-server profile checks with a real local SMTP peer."""
import contextlib
import secrets
import re

from integration import port, run, sql, start
from scenarios import Device, secret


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
        other = dict(env, CHAT_LISTEN=f"127.0.0.1:{port()}", CHAT_REGISTRATION="invite")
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
