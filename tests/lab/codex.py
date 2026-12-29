#!/usr/bin/env python3
"""Checks what altctl relies on against the Codex that is installed here.

    cargo build && python3 tests/lab/codex.py [--retry] [case ...]

`altctl run` does this by itself after an update of Codex. Every case has a home, tokens and a server of its own that are
all made up, in a network namespace without a way out: no real login is read or used.
Needs Linux and unshare. docs/codex-login.md explains the results.
"""
import base64, http.server, json, os, pathlib, select, shutil, subprocess, sys, tempfile, threading, time, urllib.parse

ALTCTL = pathlib.Path(os.environ.get("ALTCTL_BIN") or pathlib.Path(__file__).resolve().parents[2] / "target/debug/altctl")
NOT_HERE = 3  # the exit code that src/lab.rs knows
LOGIN = ".codex/auth.json"
# No way out of its network, and nothing that it started lives longer than the case.
APART = ["unshare", "-rn", "--pid", "--fork", "--mount-proc", "--kill-child"]
DAYS = 3 * 24 * 60  # altctl renews an idle login only on its last day


def jwt(claims):
    part = lambda v: base64.urlsafe_b64encode(json.dumps(v).encode()).rstrip(b"=").decode()
    return f"{part({'alg': 'none'})}.{part(claims)}.c2ln"


def tokens(name, minutes, number=1):
    about = {"chatgpt_user_id": f"user-{name}", "chatgpt_account_id": f"ws-{name}", "chatgpt_plan_type": "plus"}
    now = int(time.time())
    return {"id_token": jwt({"email": f"{name}@example.com", "iat": now, "exp": now + 3600, "https://api.openai.com/auth": about}),
            "access_token": jwt({"iat": now, "exp": now + minutes * 60, "n": number, "https://api.openai.com/auth": about}),
            "refresh_token": f"rt-{name}-{number}"}


class Lab:
    """One case: a home, the server, and what it was asked."""

    def __init__(self, work, minutes=DAYS, delay=0.0):
        self.home, self.delay, self.asked, self.next = work / "home", delay, [], "two"
        (self.home / ".codex").mkdir(parents=True)
        store = self.home / ".local/share/altctl/codex"
        store.mkdir(parents=True)
        subprocess.run(["ip", "link", "set", "lo", "up"], check=True)
        lab = self

        class Answer(http.server.BaseHTTPRequestHandler):
            def do_POST(self):
                body = self.rfile.read(int(self.headers["content-length"])).decode()
                lab.answer(self, self.path, json.loads(body) if body.startswith("{") else dict(urllib.parse.parse_qsl(body)))

            def do_GET(self):
                lab.answer(self, self.path, {})

            def log_message(self, *_):
                pass

        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Answer)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.url = f"http://127.0.0.1:{server.server_port}"
        self.write("one", minutes)
        (store / "user-two.ws-two.json").write_text(json.dumps({"login": self.file("two", DAYS)}))
        config = self.home / ".config/altctl"
        config.mkdir(parents=True)
        self.env = {"PATH": os.environ["PATH"], "HOME": str(self.home), "TERM": "dumb", "LANG": "C.UTF-8", "BROWSER": "true", "ALTCTL_TEST_API": self.url,
                    "CODEX_REFRESH_TOKEN_URL_OVERRIDE": f"{self.url}/oauth/token", "CODEX_REVOKE_TOKEN_URL_OVERRIDE": f"{self.url}/oauth/revoke"}

    def file(self, name, minutes):
        return {"auth_mode": "chatgpt", "OPENAI_API_KEY": None, "tokens": {**tokens(name, minutes), "account_id": f"ws-{name}", "login_owner_id": f"owner-{name}"},
                "last_refresh": "2026-12-22T07:36:49.123456789Z"}

    def write(self, name, minutes):
        (self.home / LOGIN).write_text(json.dumps(self.file(name, minutes), indent=2))

    def live(self):
        return json.loads((self.home / LOGIN).read_text())["tokens"]

    def stored(self, name):
        return json.loads((self.home / f".local/share/altctl/codex/user-{name}.ws-{name}.json").read_text())["login"]["tokens"]

    def answer(self, request, path, body):
        self.asked.append((path, body))
        reply = {}
        if path == "/oauth/token" and body.get("grant_type") == "refresh_token":
            name, number = body["refresh_token"][3:].rsplit("-", 1)
            time.sleep(self.delay)
            reply = tokens(name, DAYS, int(number) + 1)
        elif path == "/oauth/token":
            reply = tokens(self.next, DAYS, 7)
        elif path.endswith("/deviceauth/usercode"):
            reply = {"device_auth_id": "d", "user_code": "ABCD-EFGH", "interval": "1"}
        elif path.endswith("/deviceauth/token"):
            reply = {"authorization_code": "c", "code_challenge": "x", "code_verifier": "y"}
        data = json.dumps(reply).encode()
        request.send_response(200)
        request.send_header("content-type", "application/json")
        request.send_header("content-length", str(len(data)))
        request.end_headers()
        request.wfile.write(data)

    def renewals(self):
        return [b["refresh_token"] for p, b in self.asked if p == "/oauth/token" and b.get("grant_type") == "refresh_token"]

    def run(self, *args, **env):
        return subprocess.run([str(a) for a in args], env={**self.env, **env}, capture_output=True, text=True, timeout=60)

    def switch(self, name):
        r = self.run(ALTCTL, "switch", "codex", name)
        assert r.returncode == 0, r.stderr
        return r.stdout

    def codex(self):
        return Server(self)


class Server:
    """An open Codex: the part of it that the editors and the terminal talk to."""

    def __init__(self, lab):
        self.p = subprocess.Popen(["codex", "app-server"], env=lab.env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
        self.id = 0
        self.ask("initialize", clientInfo={"name": "lab", "title": "lab", "version": "1"})
        self.send(method="initialized")

    def send(self, **message):
        self.p.stdin.write(json.dumps(message) + "\n")
        self.p.stdin.flush()

    def start(self, method, **params):
        self.id += 1
        self.send(id=self.id, method=method, params=params)
        return self.id

    def wait(self, number, seconds=30):
        end = time.time() + seconds
        while time.time() < end:
            if select.select([self.p.stdout], [], [], 0.2)[0]:
                line = self.p.stdout.readline()
                assert line, "codex app-server ended"
                message = json.loads(line)
                if message.get("id") == number:
                    return message
        raise AssertionError("codex app-server does not answer")

    def ask(self, method, **params):
        return self.wait(self.start(method, **params))

    def account(self, renew=False):
        """The workspace whose token it uses, and the number of the token."""
        return whose(self.ask("getAuthStatus", includeToken=True, refreshToken=renew))

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.p.kill()
        self.p.wait()


def whose(answer):
    token = (answer.get("result") or {}).get("authToken")
    if not token:
        return None
    part = token.split(".")[1]
    claims = json.loads(base64.urlsafe_b64decode(part + "=" * (-len(part) % 4)))
    return claims["https://api.openai.com/auth"]["chatgpt_account_id"], claims["n"]


def uses_the_new_login(work):
    """A Codex that starts after a switch uses the new account."""
    lab = Lab(work)
    with lab.codex() as c:
        assert c.account() == ("ws-one", 1), c.account()
    lab.switch("two")
    with lab.codex() as c:
        assert c.account() == ("ws-two", 1), c.account()
    assert "Logged in using ChatGPT" in "".join(lab.run("codex", "login", "status").stderr + lab.run("codex", "login", "status").stdout)


def sign_in_elsewhere(work):
    """`altctl login codex` does not touch the active login, revokes nothing, and stores a login that works."""
    lab = Lab(work)
    before = (lab.home / LOGIN).read_bytes()
    lab.next = "three"
    # The real program, with the made-up server.
    real, stand_in = shutil.which("codex"), work / "bin/codex"
    stand_in.parent.mkdir()
    stand_in.write_text(f'#!/bin/sh\nexec {real} "$@" --experimental_issuer {lab.url}\n')
    stand_in.chmod(0o755)
    r = lab.run(ALTCTL, "login", "codex", "--device-auth", PATH=f"{stand_in.parent}:{lab.env['PATH']}")
    assert r.returncode == 0 and "signed in: three@example.com (Codex)\n" in r.stdout, (r.stdout + r.stderr)[-300:]
    assert (lab.home / LOGIN).read_bytes() == before
    assert not [p for p, _ in lab.asked if "revoke" in p], lab.asked
    lab.switch("three")
    with lab.codex() as c:
        assert c.account(renew=True) == ("ws-three", 8), c.account()
    assert lab.live()["refresh_token"] == "rt-three-8", lab.live()


def renews_the_file(work):
    """It renews its token itself, and writes the new one into the same file with the same keys."""
    lab = Lab(work, minutes=2)
    keys = sorted(lab.live())
    with lab.codex() as c:
        assert c.account() == ("ws-one", 2), c.account()
    assert lab.live()["refresh_token"] == "rt-one-2" and sorted(lab.live()) == keys, lab.live()
    assert lab.renewals() == ["rt-one-1"], lab.renewals()


def an_open_one_stays_behind(work):
    """An open Codex keeps its account after a switch, never uses the token of the new one, and does not write over its login."""
    lab = Lab(work)
    with lab.codex() as c:
        assert c.account() == ("ws-one", 1)
        said = lab.switch("two")
        assert "Restart it" in said, said
        after = (lab.home / LOGIN).read_bytes()
        assert c.account() == ("ws-one", 1), c.account()
        c.account(renew=True)
        assert (lab.home / LOGIN).read_bytes() == after
    assert lab.renewals() == [], lab.renewals()
    assert lab.live()["refresh_token"] == "rt-two-1"
    lab.switch("one")
    assert lab.live()["refresh_token"] == "rt-one-1", "the login of the first account is lost"


def switch_during_renewal(work):
    """A switch during a renewal keeps the login of the new account."""
    lab = Lab(work, delay=2.0)
    with lab.codex() as c:
        c.account()
        number = c.start("getAuthStatus", includeToken=True, refreshToken=True)
        time.sleep(0.7)
        assert lab.renewals() == ["rt-one-1"], lab.renewals()
        lab.switch("two")
        c.wait(number)
        time.sleep(0.5)
    assert lab.live()["refresh_token"] == "rt-two-1", lab.live()["refresh_token"]


CASES = {"new-login": uses_the_new_login, "sign-in-elsewhere": sign_in_elsewhere, "renewal": renews_the_file, "stays-behind": an_open_one_stays_behind,
         "race": switch_during_renewal}


def main():
    if sys.argv[1:2] == ["--inside"]:
        CASES[sys.argv[2]](pathlib.Path(sys.argv[3]))
        return
    retry = "--retry" in sys.argv
    names = [a for a in sys.argv[1:] if a != "--retry"] or list(CASES)
    missing = [p for p in ("codex", "unshare", "ip") if not shutil.which(p)]
    if missing or not ALTCTL.exists() or subprocess.run([*APART, "true"], capture_output=True).returncode:
        print("cannot run here:", ", ".join(missing) or (f"no {ALTCTL}; run cargo build" if not ALTCTL.exists() else "no network namespaces"))
        sys.exit(NOT_HERE)
    print("Codex", subprocess.run(["codex", "--version"], capture_output=True, text=True).stdout.strip())
    work = pathlib.Path(tempfile.mkdtemp(prefix="altctl-lab-"))
    failed = []

    def run(name, part):
        place = work / part / name
        place.mkdir(parents=True)
        try:
            r = subprocess.run([*APART, sys.executable, "-B", __file__, "--inside", name, str(place)], capture_output=True, text=True, timeout=90)
            error = (r.stderr.strip().splitlines() or ["no message"])[-1][:400] if r.returncode else None
        except subprocess.TimeoutExpired:
            error = "no end after 90 s"
        failed.extend([name] if error else [])
        print(f"{'FAIL' if error else 'ok  '} {name}: {CASES[name].__doc__}" + (f"\n     {error}" if error else ""), flush=True)

    threads = [threading.Thread(target=run, args=(n, "first")) for n in names]
    [t.start() for t in threads]
    [t.join() for t in threads]
    if failed and retry:
        # One at a time: a busy computer is not another Codex.
        first, failed[:] = failed[:], []
        print("again:", ", ".join(first))
        for name in first:
            run(name, "second")
    shutil.rmtree(work, ignore_errors=True)
    print(f"{len(names) - len(failed)} of {len(names)} as expected")
    sys.exit(bool(failed))


if __name__ == "__main__":
    main()
