#!/usr/bin/env python3
"""Tests altctl against the installed Antigravity CLI (agy), with made-up logins and a server on this computer.

    cargo build && python3 tests/lab/agy.py [--retry] [case ...]

Every case runs in a network namespace without a way out, so no real login can be used up. --retry runs a failed case again
by itself. The process namespace takes everything with it that a case started.
Needs Linux, openssl and unshare. docs/agy-login.md explains the results.
"""
import base64, json, os, pathlib, pty, re, select, shutil, socket, ssl, subprocess, sys, tempfile, threading, time

ALTCTL = pathlib.Path(os.environ.get("ALTCTL_BIN") or pathlib.Path(__file__).resolve().parents[2] / "target/debug/altctl")
NOT_HERE = 3  # the exit code that src/lab.rs knows
APART = ["unshare", "-rn", "--pid", "--fork", "--mount-proc", "--kill-child"]
FOLDER, NAME = ".gemini/antigravity-cli", "antigravity-oauth-token-unified"
CONFIG = 'timezone = "Asia/Taipei"\n[work]\ndays = []\nstart = "09:00"\nend = "18:00"\n[default]\nfive_hour = 97\nfive_hour_work = 40\nweekly = 90\n'


def clock(seconds):
    return time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(time.time() + seconds))


def login(name, minutes):
    token = {"access_token": f"at-{name}-0", "token_type": "Bearer", "refresh_token": f"rt-{name}", "expiry": clock(minutes * 60)}
    return {"token": token, "auth_method": "consumer", "unified": True, "id_token_email": f"{name}@example.com"}


class Lab:
    """One case: a home, and a server that plays Google. `one` is active, `two` is in the store."""

    def __init__(self, work, one=300, two=300, lasts=3600):
        self.work, self.home, self.lasts = work, work / "home", lasts
        self.asked, self.trouble, self.renewals = [], None, 0
        self.live = self.home / FOLDER / NAME
        self.stored = self.home / ".local/share/altctl/agy/two_40example_2ecom.json"
        self.put(self.live, login("one", one))
        self.put(self.live.with_name(NAME + "-session"), "")
        self.put(self.stored, {"login": login("two", two), "account": None})
        self.put(self.home / ".config/altctl/config.toml", CONFIG)
        subprocess.run(["ip", "link", "set", "lo", "up"], check=True)
        self.certificates()
        server = socket.create_server(("127.0.0.1", 0))
        threading.Thread(target=self.accept, args=(server,), daemon=True).start()
        proxy = f"http://127.0.0.1:{server.getsockname()[1]}"
        self.env = {"PATH": os.environ["PATH"], "HOME": str(self.home), "TERM": "dumb", "LANG": "C.UTF-8", "HTTPS_PROXY": proxy, "HTTP_PROXY": proxy,
                    "SSL_CERT_FILE": str(work / "ca.pem")}

    def put(self, path, value):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(value if isinstance(value, str) else json.dumps(value))
        path.chmod(0o600)

    def certificates(self):
        def run(*args):
            subprocess.run(["openssl", *args], cwd=self.work, check=True, capture_output=True)
        run("req", "-x509", "-newkey", "rsa:2048", "-nodes", "-keyout", "ca.key", "-out", "ca.pem", "-days", "2", "-subj", "/CN=altctl lab")
        run("req", "-newkey", "rsa:2048", "-nodes", "-keyout", "leaf.key", "-out", "leaf.csr", "-subj", "/CN=lab")
        (self.work / "ext").write_text("subjectAltName=DNS:*.googleapis.com,DNS:*.sandbox.googleapis.com,DNS:*.google.com,DNS:antigravity.google\n")
        run("x509", "-req", "-in", "leaf.csr", "-CA", "ca.pem", "-CAkey", "ca.key", "-CAcreateserial", "-out", "leaf.pem", "-days", "2", "-extfile", "ext")
        self.tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        self.tls.load_cert_chain(self.work / "leaf.pem", self.work / "leaf.key")

    def accept(self, server):
        while True:
            threading.Thread(target=self.serve, args=(server.accept()[0],), daemon=True).start()

    def serve(self, plain):
        def request(f):
            line, headers = f.readline().decode(), {}
            while (h := f.readline()) not in (b"\r\n", b""):
                k, _, v = h.decode("latin1").partition(":")
                headers[k.lower()] = v.strip()
            return line.split()[:2], headers, f.read(int(headers.get("content-length") or 0))
        try:
            request(plain.makefile("rb"))
            plain.sendall(b"HTTP/1.1 200 OK\r\n\r\n")
            s = self.tls.wrap_socket(plain, server_side=True)
            f = s.makefile("rb")
            while (r := request(f))[0]:
                (_, path), headers, body = r
                code, reply = self.answer(path, headers.get("authorization", "").removeprefix("Bearer at-"), body.decode("latin1"))
                kind = "text/event-stream" if isinstance(reply, str) else "application/json"
                reply = reply if isinstance(reply, str) else json.dumps(reply)
                s.sendall(f"HTTP/1.1 {code} X\r\ncontent-type: {kind}\r\ncontent-length: {len(reply)}\r\n\r\n{reply}".encode())
        except (OSError, ValueError):
            pass

    def answer(self, path, token, body):
        who = token.split("-")[0]
        if path.startswith("/token"):
            if self.trouble:
                return self.trouble
            self.renewals += 1
            old = re.search(r"refresh_token=rt-(\w+)", body)
            name = old[1] if old else "three"
            claims = base64.urlsafe_b64encode(json.dumps({"email": f"{name}@example.com", "sub": name}).encode()).decode().rstrip("=")
            more = {} if old else {"refresh_token": f"rt-{name}", "id_token": f"e30.{claims}.c2ln"}
            self.asked.append(("renewal" if old else "sign-in", name))
            return 200, {"access_token": f"at-{name}-{self.renewals}", "expires_in": self.lasts, "token_type": "Bearer", "scope": "x", **more}
        if "userinfo" in path:
            return 200, {"id": who, "email": f"{who}@example.com", "name": who, "verified_email": True}
        if "loadCodeAssist" in path:
            tier = {"id": "g1-pro-tier", "name": "Google AI Pro"}
            return 200, {"currentTier": {"id": "free-tier", "name": "Free"}, "paidTier": tier, "allowedTiers": [{"id": "free-tier", "isDefault": True}], "cloudaicompanionProject": "lab"}
        if "retrieveUserQuotaSummary" in path:
            self.asked.append(("usage", who))
            bucket = {"bucketId": "w", "displayName": "Weekly", "window": "weekly", "remainingFraction": 0.75, "resetTime": clock(86400)}
            return 200, {"groups": [{"displayName": "Gemini Models", "buckets": [bucket]}]}
        if "fetchAvailableModels" in path:
            model = {"displayName": "Lab", "maxTokens": 1000000, "recommended": True, "model": "MODEL_PLACEHOLDER_M7", "apiProvider": "API_PROVIDER_GOOGLE_GEMINI",
                     "modelProvider": "MODEL_PROVIDER_GOOGLE"}
            return 200, {"models": {"lab": model}, "defaultAgentModelId": "lab", "agentModelSorts": [{"displayName": "All", "groups": [{"modelIds": ["lab"]}]}]}
        if "streamGenerateContent" in path:
            self.asked.append(("message", who))
            said = {"content": {"role": "model", "parts": [{"text": "ok"}]}, "finishReason": "STOP"}
            count = {"promptTokenCount": 1, "candidatesTokenCount": 1, "totalTokenCount": 2}
            return 200, f"data: {json.dumps({'response': {'candidates': [said], 'usageMetadata': count}})}\n\n"
        return 200, {}

    def of(self, kind):
        return [who for what, who in self.asked if what == kind]

    def token(self, path=None):
        d = json.loads((path or self.live).read_text())
        return d.get("login", d)["token"]

    def run(self, *args):
        return subprocess.run(args, env=self.env, cwd=self.home, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=60)

    def altctl(self, *args):
        r = self.run(ALTCTL, *args)
        assert r.returncode == 0, (r.stdout + r.stderr)[-300:]
        return r.stdout + r.stderr

    def says_hi(self):
        r = self.run("agy", "--print", "hi")
        assert r.returncode == 0 and "ok" in r.stdout, (r.stdout + r.stderr)[-300:]


def uses_the_new_login(work):
    """An agy that starts after a switch uses the new account, also while a server of the old one runs."""
    lab = Lab(work)
    lab.says_hi()
    lab.run("agy", "server", "start")
    lab.altctl("switch", "agy", "two")
    lab.says_hi()
    assert lab.of("message") == ["one", "two"], lab.asked
    assert "restart agy" in " ".join(lab.altctl("status").split()), lab.altctl("status")


def needs_both_files(work):
    """agy wants the empty file beside its login."""
    lab = Lab(work)
    lab.live.with_name(NAME + "-session").unlink()
    r = lab.run("agy", "usage", "--json")
    assert r.returncode and "sign in" in r.stderr + r.stdout, (r.returncode, r.stdout[-200:])


def renews_the_file(work):
    """agy renews the active login when it is asked for the usage, and keeps the keys of the file."""
    lab = Lab(work, one=-5)
    keys = sorted(json.loads(lab.live.read_text()))
    lab.altctl("run", "--once")
    assert lab.token()["access_token"].startswith("at-one-") and lab.token()["access_token"] != "at-one-0", lab.token()
    assert lab.token()["refresh_token"] == "rt-one" and sorted(json.loads(lab.live.read_text())) == keys, lab.live.read_text()


def renews_an_idle_one(work):
    """altctl lets agy renew a login that is not active, and the active one does not notice."""
    lab = Lab(work, two=5)
    before = lab.live.read_bytes()
    lab.altctl("run", "--once")
    assert lab.token(lab.stored)["access_token"] != "at-two-0" and lab.token(lab.stored)["refresh_token"] == "rt-two", lab.token(lab.stored)
    assert lab.live.read_bytes() == before and lab.of("renewal") == ["two"], lab.asked
    assert set(lab.of("usage")) == {"one", "two"}, lab.asked
    left = [p.name for p in (lab.home / ".local/state/altctl/agy").iterdir() if p.is_dir()]
    assert not left, left


def only_a_refusal_is_one(work):
    """A login is given up when Google revoked it, and not when Google is busy."""
    lab = Lab(work, two=5)
    lab.trouble = 503, {}
    lab.altctl("run", "--once")
    assert not json.loads(lab.stored.read_text())["dead"]
    (lab.home / ".local/state/altctl/agy/readings.json").unlink()
    lab.trouble = 400, {"error": "invalid_grant", "error_description": "Token has been expired or revoked."}
    lab.altctl("run", "--once")
    assert json.loads(lab.stored.read_text())["dead"]


def an_open_one_stays_behind(work):
    """An open agy keeps its account after a switch, and its next renewal does not write over the new login."""
    # agy renews when less than some minutes are left, so every message needs a renewal.
    lab = Lab(work, one=1, lasts=20)
    p = subprocess.Popen(["agy", "--input-format", "stream-json", "--output-format", "stream-json"], env=lab.env, cwd=lab.home, stdin=subprocess.PIPE,
                         stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)

    def say():
        p.stdin.write(json.dumps({"event": "user", "message": {"content": "hi"}}) + "\n")
        p.stdin.flush()
        for line in p.stdout:
            if '"num_turns"' in line:
                return
        raise AssertionError("agy ended early")
    try:
        say()
        lab.altctl("switch", "agy", "two")
        after = lab.token()
        assert after["refresh_token"] == "rt-two"
        renewals = lab.of("renewal").count("one")
        time.sleep(21)
        say()
        time.sleep(1)
    finally:
        p.kill()
    assert lab.of("message") == ["one", "one"], lab.asked
    assert lab.of("renewal").count("one") > renewals, lab.asked
    assert lab.token() == after, lab.token()
    assert lab.token(lab.stored.with_name("one_40example_2ecom.json"))["refresh_token"] == "rt-one"


def sign_in_elsewhere(work):
    """`altctl login agy` does not touch the active login, and stores a login that works."""
    lab = Lab(work)
    before = lab.live.read_bytes()
    pid, fd = pty.fork()
    if pid == 0:
        os.execvpe(str(ALTCTL), ["altctl", "login", "agy"], {**lab.env, "TERM": "xterm-256color", "COLUMNS": "2000"})
    answers = [(b"Paste the authorization code", b"4/made-up\r"), (b"Select a plan", b"1\r")]
    seen, end = b"", time.time() + 40
    while time.time() < end:
        if select.select([fd], [], [], 0.2)[0]:
            try:
                seen += os.read(fd, 65536)
            except OSError:
                break
        if answers and answers[0][0] in seen:
            time.sleep(0.5)
            os.write(fd, answers.pop(0)[1])
    assert b"signed in: three@example.com" in seen, seen[-400:]
    assert lab.live.read_bytes() == before, "a sign-in reached the active login"
    lab.altctl("switch", "agy", "three")
    lab.says_hi()
    assert lab.of("message") == ["three"], lab.asked


CASES = {"new-login": uses_the_new_login, "both-files": needs_both_files, "renewal": renews_the_file, "idle-renewal": renews_an_idle_one,
         "refusal": only_a_refusal_is_one, "stays-behind": an_open_one_stays_behind, "sign-in-elsewhere": sign_in_elsewhere}


def main():
    if sys.argv[1:2] == ["--inside"]:
        CASES[sys.argv[2]](pathlib.Path(sys.argv[3]))
        return
    retry = "--retry" in sys.argv
    names = [a for a in sys.argv[1:] if a != "--retry"] or list(CASES)
    missing = [p for p in ("agy", "openssl", "unshare", "ip") if not shutil.which(p)]
    if missing or not ALTCTL.exists() or subprocess.run([*APART, "true"], capture_output=True).returncode:
        print("cannot run here:", ", ".join(missing) or (f"no {ALTCTL}; run cargo build" if not ALTCTL.exists() else "no network namespaces"))
        sys.exit(NOT_HERE)
    print("agy", subprocess.run(["agy", "--version"], capture_output=True, text=True).stdout.strip())
    work = pathlib.Path(tempfile.mkdtemp(prefix="altctl-lab-"))
    gate, failed = threading.Semaphore(4), []

    def run(name, part):
        with gate:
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
        # One at a time: a busy computer is not another agy.
        first, failed[:] = failed[:], []
        print("again:", ", ".join(first))
        for name in first:
            run(name, "second")
    shutil.rmtree(work, ignore_errors=True)
    print(f"{len(names) - len(failed)} of {len(names)} as expected")
    sys.exit(bool(failed))


if __name__ == "__main__":
    main()
