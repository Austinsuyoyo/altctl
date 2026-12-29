#!/usr/bin/env python3
"""Checks what altctl relies on against the Claude Code that is installed here.

    cargo build && python3 tests/lab/claude_code.py [--retry] [case ...]

`altctl run` does this by itself after an update of Claude Code. Every case has a home, tokens and a server of its own that
are all made up, in a network namespace without a way out: no real login is read or used.
Needs Linux, openssl and unshare. docs/claude-code-login.md explains the results.
"""
import ctypes, json, os, pathlib, pty, re, select, shutil, socket, ssl, struct, subprocess, sys, tempfile, threading, time

ALTCTL = pathlib.Path(os.environ.get("ALTCTL_BIN") or pathlib.Path(__file__).resolve().parents[2] / "target/debug/altctl")
NOT_HERE = 3  # the exit code that src/lab.rs knows
PRIMARY, LEGACY, STORAGE = ".claude/.oauth_refresh.lock", ".claude.lock", ".claude/.storage-write.lock"
LOGIN = ".claude/.credentials.json"


def ms(minutes):
    return int((time.time() + minutes * 60) * 1000)


def login(name, minutes, token=None):
    return {"accessToken": f"at-{token or name}", "refreshToken": f"rt-{token or name}", "expiresAt": ms(minutes),
            "refreshTokenExpiresAt": ms(28800), "scopes": ["user:inference", "user:profile"], "subscriptionType": "team",
            "accountUuid": name, "organizationUuid": "team"}


def account(name):
    return {"accountUuid": name, "emailAddress": f"{name}@example.com", "organizationUuid": "team"}


class Lab:
    """One case: a home, the server, and the log of what happened when."""

    def __init__(self, work, minutes=-60, refuse=False, delay=0.3):
        self.work, self.refuse, self.delay = work, refuse, delay
        self.home = work / "home"
        (self.home / ".claude").mkdir(parents=True)
        self.write(LOGIN, {"claudeAiOauth": login("one", minutes), "mcpOAuth": {"keep": 1}})
        self.write(".claude.json", {"hasCompletedOnboarding": True, "oauthAccount": account("one")})
        store = self.home / ".local/share/altctl/claude"
        store.mkdir(parents=True)
        (store / "two.team.json").write_text(json.dumps({"login": login("two", 300), "account": account("two")}))
        self.log, self.start = [], time.time()
        subprocess.run(["ip", "link", "set", "lo", "up"], check=True)
        self.certificates()
        server = socket.create_server(("127.0.0.1", 0))
        self.env = {"PATH": os.environ["PATH"], "HOME": str(self.home), "TERM": "dumb", "LANG": "C.UTF-8", "DISABLE_AUTOUPDATER": "1",
                    "HTTPS_PROXY": f"http://127.0.0.1:{server.getsockname()[1]}", "NODE_EXTRA_CA_CERTS": str(work / "ca.pem"),
                    "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC": "1"}
        threading.Thread(target=self.accept, args=(server,), daemon=True).start()
        threading.Thread(target=self.watch, daemon=True).start()
        time.sleep(0.2)

    def write(self, name, value):
        path = self.home / name
        path.write_text(json.dumps(value))
        path.chmod(0o600)

    def read(self, name):
        return json.loads((self.home / name).read_text())

    def note(self, what):
        self.log.append((time.time() - self.start, what))

    def when(self, pattern):
        return next((t for t, what in self.log if re.search(pattern, what)), None)

    def order(self, *patterns):
        times = [self.when(p) for p in patterns]
        assert None not in times, f"never happened: {patterns[times.index(None)]}"
        assert times == sorted(times), f"another order: {list(zip(patterns, times))}"

    def certificates(self):
        def run(*args):
            subprocess.run(["openssl", *args], cwd=self.work, check=True, capture_output=True)
        run("req", "-x509", "-newkey", "rsa:2048", "-nodes", "-keyout", "ca.key", "-out", "ca.pem", "-days", "2", "-subj", "/CN=altctl lab")
        run("req", "-newkey", "rsa:2048", "-nodes", "-keyout", "leaf.key", "-out", "leaf.csr", "-subj", "/CN=lab")
        (self.work / "ext").write_text("subjectAltName=DNS:*.anthropic.com,DNS:*.claude.com,DNS:claude.ai,DNS:*.claude.ai\n")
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
                (method, path), headers, body = r
                code, kind, reply = self.answer(path, headers, body)
                reply = reply if isinstance(reply, str) else json.dumps(reply)
                s.sendall(f"HTTP/1.1 {code} X\r\ncontent-type: {kind}\r\ncontent-length: {len(reply)}\r\n\r\n{reply}".encode())
        except (OSError, ValueError):
            pass

    def answer(self, path, headers, body):
        token = headers.get("authorization", "").removeprefix("Bearer at-")
        if "/oauth/token" in path:
            sent = json.loads(body)
            self.note(f"NET token {sent['refresh_token']} fields={sorted(sent)}")
            time.sleep(self.delay)
            self.note("NET token answered")
            if self.refuse:
                return 400, "application/json", {"error": "invalid_grant"}
            return 200, "application/json", {"access_token": "at-one-new", "refresh_token": "rt-one-new", "expires_in": 28800,
                                             "token_type": "Bearer", "scope": "user:inference user:profile"}
        if "/oauth/profile" in path:
            who = token.split("-")[0]
            return 200, "application/json", {"account": {"uuid": who, "email": f"{who}@example.com", "display_name": who, "full_name": who},
                                             "organization": {"uuid": "team", "name": "Lab", "organization_type": "claude_team"}}
        if "/v1/messages" in path and "count_tokens" not in path:
            self.note(f"NET message {token}")
            usage = {"input_tokens": 1, "output_tokens": 1}
            events = [{"type": "message_start", "message": {"id": "m", "type": "message", "role": "assistant", "model": "lab", "content": [],
                                                            "stop_reason": None, "stop_sequence": None, "usage": usage}},
                      {"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}},
                      {"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "ok"}},
                      {"type": "content_block_stop", "index": 0},
                      {"type": "message_delta", "delta": {"stop_reason": "end_turn", "stop_sequence": None}, "usage": usage},
                      {"type": "message_stop"}]
            return 200, "text/event-stream", "".join(f"event: {e['type']}\ndata: {json.dumps(e)}\n\n" for e in events)
        return 404, "application/json", {"type": "error", "error": {"type": "not_found_error", "message": "lab"}}

    def watch(self):
        libc = ctypes.CDLL(None)
        fd = libc.inotify_init()
        dirs = {libc.inotify_add_watch(fd, str(self.home / d).encode(), 0x3C0): d for d in ("", ".claude")}
        kinds = {0x40: "from", 0x80: "to", 0x100: "create", 0x200: "delete"}
        while True:
            data, i = os.read(fd, 65536), 0
            while i < len(data):
                wd, mask, _, size = struct.unpack_from("iIII", data, i)
                name = os.path.join(dirs[wd], data[i + 16:i + 16 + size].rstrip(b"\0").decode())
                self.note(f"FS {next(k for bit, k in kinds.items() if mask & bit)} {name}")
                i += 16 + size

    def claude(self, *args, **env):
        return subprocess.run(["claude", *args], env={**self.env, **env}, cwd=self.home, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=45)

    def switch(self, name):
        subprocess.run([ALTCTL, "switch", name], env={"HOME": str(self.home), "PATH": os.environ["PATH"]}, check=True, capture_output=True)

    def session(self, between):
        """One session with a message, `between`, and another message."""
        p = subprocess.Popen(["claude", "-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose"],
                             env=self.env, cwd=self.home, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
        def say(meanwhile=None):
            p.stdin.write(json.dumps({"type": "user", "message": {"role": "user", "content": "hi"}}) + "\n")
            p.stdin.flush()
            if meanwhile:
                meanwhile()
            for line in p.stdout:
                if '"type":"result"' in line:
                    return
            raise AssertionError("the session ended early")
        try:
            between(say)
            p.stdin.close()
            p.wait(timeout=15)
        finally:
            p.kill()


def renewal_order(work):
    """It renews under both locks, primary first, and writes under the storage lock."""
    lab = Lab(work)
    lab.claude("-p", "hi")
    time.sleep(0.2)
    lab.order(rf"FS create {PRIMARY}$", rf"FS create {LEGACY}$", "NET token rt-one ", "NET token answered", rf"FS create {STORAGE}$",
              rf"FS to {LOGIN}$", rf"FS delete {STORAGE}$", rf"FS delete {LEGACY}$", rf"FS delete {PRIMARY}$")
    file = lab.read(LOGIN)
    assert file["claudeAiOauth"]["refreshToken"] == "rt-one-new" and file["claudeAiOauth"]["accountUuid"] == "one", file
    assert file["mcpOAuth"] == {"keep": 1}


def waits_for(lock):
    def case(work):
        lab = Lab(work)
        (lab.home / lock).mkdir()
        threading.Timer(4, lambda: (lab.note("released"), (lab.home / lock).rmdir())).start()
        lab.claude("-p", "hi")
        time.sleep(0.2)
        lab.order("released", rf"FS to {LOGIN}$")
        if lock != STORAGE:
            lab.order("released", "NET token rt-one ")
    case.__doc__ = f"It waits while somebody else holds {lock}."
    return case


def takes_a_new_login(work):
    """A login that changes while it waits for the lock is used, and the old one is not renewed."""
    lab = Lab(work)
    for lock in (PRIMARY, LEGACY):
        (lab.home / lock).mkdir()
    def swap():
        lab.write(LOGIN + ".new", {"claudeAiOauth": login("two", 300)})
        (lab.home / (LOGIN + ".new")).rename(lab.home / LOGIN)
        for lock in (LEGACY, PRIMARY):
            (lab.home / lock).rmdir()
    threading.Timer(3, swap).start()
    lab.claude("-p", "hi")
    assert lab.when("NET message two$") and not lab.when("NET message one") and not lab.when("NET token"), lab.log


def refused_login_is_emptied(work):
    """After invalid_grant the file has empty tokens. altctl must not store those."""
    lab = Lab(work, refuse=True)
    lab.claude("-p", "hi")
    now = lab.read(LOGIN)["claudeAiOauth"]
    assert (now["accessToken"], now["refreshToken"]) == ("", ""), now


def session_follows_a_switch(work):
    """A running session uses the new account from its next message on, there and back."""
    lab = Lab(work, minutes=300)
    def talk(say):
        say()
        for name in ("two", "one", "two"):
            lab.switch(name)
            say()
    lab.session(talk)
    assert [w.split()[-1] for _, w in lab.log if "NET message" in w] == ["one", "two", "one", "two"], lab.log


def switch_during_renewal(seconds):
    def case(work):
        lab = Lab(work, minutes=-5, delay=1)
        lab.session(lambda say: (say(lambda: (time.sleep(seconds), lab.switch("two"))), say()))
        renewed = lab.when("NET token rt-one ") is not None
        stored = json.loads((lab.home / ".local/share/altctl/claude/one.team.json").read_text())["login"]["refreshToken"]
        assert stored == ("rt-one-new" if renewed else "rt-one"), f"renewed: {renewed}, stored: {stored}"
        assert lab.read(LOGIN)["claudeAiOauth"]["refreshToken"] == "rt-two"
    case.__doc__ = f"A switch {seconds} s into a renewal keeps the newest token of both accounts."
    return case


def sign_in_elsewhere(work):
    """With CLAUDE_CONFIG_DIR neither a sign-in nor a renewal touches the active login, and BROWSER is respected."""
    lab = Lab(work)
    files = lambda: [(lab.home / f).read_bytes() for f in (LOGIN, ".claude.json")]
    before, other = files(), lab.home / "other"
    other.mkdir()
    shutil.copy(lab.home / LOGIN, other)
    lab.claude("-p", "hi", CLAUDE_CONFIG_DIR=str(other))
    assert json.loads((other / ".credentials.json").read_text())["claudeAiOauth"]["refreshToken"] == "rt-one-new"
    assert files() == before, "a renewal reached the active login"
    opened = lab.home / "opened"
    for name in ("chosen", "xdg-open", "wslview", "sensible-browser"):
        tool = work / name
        tool.write_text(f"#!/bin/sh\necho {name} >> {opened}\n")
        tool.chmod(0o755)
    (other / ".credentials.json").unlink()
    pid, fd = pty.fork()
    if pid == 0:
        os.execvpe("claude", ["claude", "auth", "login", "--claudeai"],
                   {**lab.env, "CLAUDE_CONFIG_DIR": str(other), "BROWSER": "chosen", "PATH": f"{work}:{lab.env['PATH']}", "COLUMNS": "2000"})
    seen, end = b"", time.time() + 20
    while time.time() < end and not (opened.exists() and b"/oauth/authorize" in seen):
        if select.select([fd], [], [], 0.2)[0]:
            seen += os.read(fd, 65536)
    os.kill(pid, 9)
    assert b"/oauth/authorize" in seen, seen[-300:]
    assert opened.read_text().split() == ["chosen"], opened.read_text()
    assert files() == before, "a sign-in reached the active login"


CASES = {
    "renewal-order": renewal_order,
    "waits-primary": waits_for(PRIMARY),
    "waits-legacy": waits_for(LEGACY),
    "waits-storage": waits_for(STORAGE),
    "takes-new-login": takes_a_new_login,
    "refused": refused_login_is_emptied,
    "session-follows": session_follows_a_switch,
    **{f"race-{s}": switch_during_renewal(s) for s in (0.3, 0.8, 1.2, 1.6, 2.0)},
    "sign-in-elsewhere": sign_in_elsewhere,
}


def main():
    if sys.argv[1:2] == ["--inside"]:
        CASES[sys.argv[2]](pathlib.Path(sys.argv[3]))
        return
    retry = "--retry" in sys.argv
    names = [a for a in sys.argv[1:] if a != "--retry"] or list(CASES)
    missing = [p for p in ("claude", "openssl", "unshare", "ip") if not shutil.which(p)]
    if missing or not ALTCTL.exists() or subprocess.run(["unshare", "-rn", "true"], capture_output=True).returncode:
        print("cannot run here:", ", ".join(missing) or (f"no {ALTCTL}; run cargo build" if not ALTCTL.exists() else "no network namespaces"))
        sys.exit(NOT_HERE)
    print("Claude Code", subprocess.run(["claude", "--version"], capture_output=True, text=True).stdout.strip())
    work = pathlib.Path(tempfile.mkdtemp(prefix="altctl-lab-"))
    gate = threading.Semaphore(4)
    def run(name, part, failed):
        with gate:
            place = work / part / name
            place.mkdir(parents=True)
            try:
                r = subprocess.run(["unshare", "-rn", sys.executable, "-B", __file__, "--inside", name, str(place)], capture_output=True, text=True, timeout=90)
                error = (r.stderr.strip().splitlines() or ["no message"])[-1][:400] if r.returncode else None
            except subprocess.TimeoutExpired:
                error = "no end after 90 s"
        failed.extend([name] if error else [])
        print(f"{'FAIL' if error else 'ok  '} {name}: {CASES[name].__doc__}" + (f"\n     {error}" if error else ""), flush=True)
    failed = []
    threads = [threading.Thread(target=run, args=(n, "first", failed)) for n in names]
    [t.start() for t in threads]
    [t.join() for t in threads]
    if failed and retry:
        # One at a time: a busy computer is not another Claude Code.
        first, failed = failed, []
        print("again:", ", ".join(first))
        for name in first:
            run(name, "second", failed)
    shutil.rmtree(work)
    print(f"{len(names) - len(failed)} of {len(names)} as expected")
    sys.exit(bool(failed))


if __name__ == "__main__":
    main()
