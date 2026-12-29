#!/usr/bin/env python3
"""Makes the pictures of the README again. Nothing in them is drawn from memory:

- hero, watch, widths, settings: the real `altctl watch` in a terminal, with made-up accounts and a server on this computer.
- switch: the same beside the real Claude Code. Both have no network, and this file answers instead of the model.
- config, week: a week under the real rules, from examples/week.rs and config.toml beside this file.

    cargo build --example week && cargo build && python3 docs/pictures/make.py [picture ...]

A picture with words is made twice, as name.png and in Chinese as name.zh.png. It needs tmux and Chrome or Chromium
(CHROME=/path/to/it). switch also needs ImageMagick and what tests/lab/claude_code.py needs. The numbers of watch belong to
a Monday or Tuesday, from 04:00 to 18:00 in Taipei: on another day the caps of the config are others.
"""

import html
import http.server
import importlib.util
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
import socket
import tempfile
import threading
import time
from datetime import datetime, timedelta, timezone

sys.dont_write_bytecode = True
HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parents[1]
TARGET = pathlib.Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")) / "debug"
CONFIG = (HERE / "config.toml").read_text()

BACK, CARD, LINE, INK, SOFT, FAINT = "#0a1220", "#0f172a", "#233047", "#e6edf6", "#9fb0c6", "#64748b"
BLUE, AQUA = "#338ced", "#22d3ee"
MONO = "'DejaVu Sans Mono', 'Noto Sans Mono', Menlo, Consolas, monospace"
SANS = "'DejaVu Sans', 'Pictures TC', 'Noto Sans CJK TC', 'Noto Sans TC', system-ui, sans-serif"
CHINESE = next((f for f in (os.environ.get("CJK_FONT", ""), "/mnt/c/Windows/Fonts/NotoSansTC-VF.ttf") if f and os.path.exists(f)), None)

SIGNS = next((f for f in ("/mnt/c/Windows/Fonts/seguisym.ttf",) if os.path.exists(f)), None)
# A tmux that is an AppImage cannot mount itself where there is no network.
os.environ["APPIMAGE_EXTRACT_AND_RUN"] = "1"

zh = False


def say(english, chinese):
    return chinese if zh else english


# ---------------------------------------------------------------- the made-up world


class World:
    """Accounts of every platform, and what their servers say."""

    config = CONFIG

    # Percent of 5h and 7d, hours until 5h is empty again, the reset of 7d as in week.rs, and days until the login ends.
    claude = {
        "team": dict(five=31, week=13, five_in=1.7, resets=(3, 9), login=19),
        "work": dict(five=0, week=24, five_in=None, resets=(6, 20), login=27),
        "personal": dict(five=12, week=58, five_in=3.2, resets=(0, 10), login=24),
        "lab": dict(five=7, week=50, five_in=2.4, resets=(4, 15), login=2.3),
    }
    grants = [("personal", "full-1", 1)]
    # The active one first. Percent of 5h and 7d, and hours until they are empty again.
    codex = {"work": (22, 41, 2.2, 38), "personal": (0, 17, 5, 121), "team": (6, 20, 3.4, 90)}
    # Percent of the month, and days until the next one.
    copilot = {"octocat-work": (36, 17), "octocat": (9, 17)}
    # Percent of 7d, and hours until the reset.
    agy = {"work": (27, 61), "personal": (11, 110)}

    def __init__(self, others=True):
        """`others`: also the other platforms."""
        self.others = others
        self.dir = pathlib.Path(tempfile.mkdtemp(prefix="altctl-pictures-"))
        self.claude = {name: dict(row) for name, row in self.claude.items()}
        world = self

        class Server(http.server.BaseHTTPRequestHandler):
            def do_GET(self):
                self.reply(world.answer(self.path, self.headers.get("authorization", "")))

            def do_POST(self):
                self.rfile.read(int(self.headers.get("content-length", 0)))
                self.reply({"result": "reset"})

            def reply(self, body):
                body = json.dumps(body).encode()
                self.send_response(200)
                self.send_header("content-length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            def log_message(self, *_):
                pass

        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Server)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.files()

    def end(self):
        self.server.shutdown()
        shutil.rmtree(self.dir)

    @staticmethod
    def after(hours):
        return (datetime.now(timezone.utc) + timedelta(hours=hours, seconds=40)).strftime("%Y-%m-%dT%H:%M:%SZ")

    def answer(self, path, bearer):
        name = bearer.rsplit("at-", 1)[-1]
        if "cedar_ember=1" in path:
            own = [g for g in self.grants if g[0] == name]
            rows = [
                dict(id=i, resets_left=n, clears=["five_hour", "seven_day"], usable_now=True, paused=False, ends_at=self.after(24 * 21), gives_back_weekly=False, percent_used={})
                for _, i, n in own
            ]
            return {"cedar_ember": {"eligible": bool(rows), "ineligible_reason": "no_grant", "grants": rows}}
        if path.startswith("/api/oauth/usage"):
            row = self.claude[name]
            five_in = row["five_in"]
            return {
                "five_hour": {"utilization": row["five"], "resets_at": five_in and self.after(five_in)},
                "seven_day": {"utilization": row["week"], "resets_at": coming(*row["resets"])},
            }
        if path.startswith("/wham/usage"):
            five, week, five_in, week_in = self.codex[json.loads(unpad(bearer.split(".")[1]))["who"]]
            window = lambda used, seconds, hours: dict(used_percent=used, limit_window_seconds=seconds, reset_at=int(time.time() + hours * 3600))
            return {"plan_type": "plus", "rate_limit": {"primary_window": window(five, 18000, five_in), "secondary_window": window(week, 604800, week_in)}}
        if path.startswith("/copilot_internal/user"):
            used, days = self.copilot[bearer.removeprefix("token gho_")]
            return {"copilot_plan": "individual", "quota_reset_date_utc": self.after(24 * days), "quota_snapshots": {"premium_interactions": {"entitlement": 300, "percent_remaining": 100 - used}}}
        return {}

    def put(self, path, body, mode=0o600):
        path = self.dir / path
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(body if isinstance(body, str) else json.dumps(body))
        path.chmod(mode)

    def files(self):
        ms = lambda days: int((time.time() + days * 86400) * 1000)
        login = lambda n: dict(
            accessToken=f"at-{n}", refreshToken=f"rt-{n}", expiresAt=ms(1), refreshTokenExpiresAt=ms(self.claude[n]["login"]), accountUuid=n, organizationUuid="team",
            scopes=["user:inference", "user:profile"], subscriptionType="max",
        )
        account = lambda n: dict(accountUuid=n, emailAddress=f"{n}@example.com", organizationUuid="team")
        for folder in (".local/share/altctl/claude", ".local/state/altctl/claude"):
            (self.dir / folder).mkdir(parents=True)
        active, *others = self.claude
        self.put(".config/altctl/config.toml", self.config)
        self.put(".claude/.credentials.json", {"claudeAiOauth": login(active)})
        trust = {str(self.dir / "parser"): {"hasTrustDialogAccepted": True, "hasCompletedProjectOnboarding": True}}
        self.put(".claude.json", {"oauthAccount": account(active), "hasCompletedOnboarding": True, "projects": trust})
        for name in others:
            self.put(f".local/share/altctl/claude/{name}.team.json", {"login": login(name), "account": account(name)})
        # The installed Claude Code, which altctl knows already.
        claude = pathlib.Path(shutil.which("claude") or "/versions/9.9.9").resolve()
        self.put(f".local/share/claude/versions/{claude.name}", "")
        (self.dir / ".local/bin").mkdir(parents=True)
        (self.dir / ".local/bin/claude").symlink_to(claude if claude.exists() else self.dir / f".local/share/claude/versions/{claude.name}")
        self.put(".local/state/altctl/claude/checked.json", {"version": claude.name, "outcome": "passed", "at": self.after(0), "said": ""})
        if not self.others:
            return
        store = ".local/share/altctl"
        for i, name in enumerate(self.codex):
            login = self.codex_login(name)
            self.put(".codex/auth.json", login) if i == 0 else self.put(f"{store}/codex/user-{name}.ws-{name}.json", {"login": login})
        for i, name in enumerate(self.copilot):
            (self.dir / ".copilot").mkdir(exist_ok=True)
            user, tokens = dict(host="https://github.com", login=name), {f"https://github.com:{name}": {"token": f"gho_{name}"}}
            if i == 0:
                self.put(".copilot/config.json", {"authTokens": tokens, "loggedInUsers": [user], "lastLoggedInUser": user})
            else:
                self.put(f"{store}/copilot/{name}.json", {"login": tokens, "account": user})
        limits = {}
        for i, (name, (used, hours)) in enumerate(self.agy.items()):
            token = dict(access_token="at", refresh_token=name, token_type="Bearer", expiry=self.after(24))
            login = {"token": token, "id_token_email": f"{name}@example.com"}
            self.put(".gemini/antigravity-cli/antigravity-oauth-token-unified", login) if i == 0 else self.put(f"{store}/agy/{name}_40example_2ecom.json", {"login": login})
            limits[name] = dict(window="weekly", remaining_fraction=1 - used / 100, reset_time=self.after(hours))
        self.put(".local/bin/agy", f"""#!/usr/bin/env python3
import json, os
token = json.load(open(os.environ["HOME"] + "/.gemini/antigravity-cli/antigravity-oauth-token-unified"))["token"]
print(json.dumps(dict(command=dict(data=dict(groups=[dict(buckets=[{limits!r}[token["refresh_token"]]])])))))
""", 0o755)
        # altctl knows an agy by the time of its last update.
        updated = datetime(2026, 12, 28, 3, 7, tzinfo=timezone.utc)
        os.utime(self.dir / ".local/bin/agy", (updated.timestamp(), updated.timestamp()))
        self.put(".local/state/altctl/agy/checked.json", {"version": f"of {updated:%Y-%m-%d %H:%M} UTC", "outcome": "passed", "at": self.after(0), "said": ""})

    @staticmethod
    def codex_login(name):
        about = dict(chatgpt_user_id=f"user-{name}", chatgpt_account_id=f"ws-{name}", chatgpt_plan_type="plus")
        ident = {"email": f"{name}@example.com", "https://api.openai.com/auth": about}
        tokens = dict(id_token=jwt(ident), access_token=jwt(dict(exp=int(time.time()) + 864000, who=name)), refresh_token="rt", account_id=f"ws-{name}")
        return {"auth_mode": "chatgpt", "OPENAI_API_KEY": None, "tokens": tokens}

    def env(self):
        path = f"{self.dir}/.local/bin:/usr/bin:/bin"
        return {"HOME": str(self.dir), "PATH": path, "ALTCTL_TEST_API": f"http://127.0.0.1:{self.server.server_port}", "TERM": "xterm-256color", "LANG": "C.UTF-8"}

    def altctl(self, *args):
        subprocess.run([TARGET / "altctl", *args], env=self.env(), check=True, capture_output=True)

    def forget_readings(self):
        for file in (self.dir / ".local/state/altctl").glob("*/readings.json"):
            file.unlink()


def coming(weekday, hour):
    """The next time that a clock in Taipei shows this. 0: Monday."""
    now = datetime.now(timezone(timedelta(hours=8)))
    then = (now + timedelta(days=(weekday - now.weekday()) % 7)).replace(hour=hour, minute=0, second=0, microsecond=0)
    return (then if then > now else then + timedelta(days=7)).isoformat()


def jwt(claims):
    from base64 import urlsafe_b64encode

    return "e30." + urlsafe_b64encode(json.dumps(claims).encode()).decode().rstrip("=") + ".c2ln"


def unpad(part):
    from base64 import urlsafe_b64decode

    return urlsafe_b64decode(part + "=" * (-len(part) % 4))


class Terminal:
    """A program in a terminal of its own."""

    def __init__(self, env, width, height, line=f"'{TARGET / 'altctl'}' watch", folder="/"):
        self.tmux = ["tmux", "-L", f"altctl-pictures-{os.getpid()}-{id(self)}", "-f", "/dev/null"]
        set_env = [part for key, value in env.items() if key != "TERM" for part in ("-e", f"{key}={value}")]
        size = ["-x", str(width), "-y", str(height), "-c", str(folder)]
        subprocess.run([*self.tmux, "new-session", "-d", *size, *set_env, line], check=True)
        subprocess.run([*self.tmux, "set", "-g", "status", "off"], check=True)

    def press(self, *keys):
        subprocess.run([*self.tmux, "send-keys", *keys], check=True)

    def shows(self, text):
        """What stands there as soon as `text` does."""
        for _ in range(150):
            seen = subprocess.run([*self.tmux, "capture-pane", "-e", "-p"], check=True, capture_output=True, text=True).stdout
            # Without the links behind file names.
            seen = re.sub(r"\x1b\]8;.*?(\x1b\\|\x07)", "", seen)
            if text in re.sub(r"\x1b\[[0-9;]*m", "", seen):
                return seen
            time.sleep(0.1)
        sys.exit(f"{text!r} did not come:\n{seen}")

    def end(self):
        subprocess.run([*self.tmux, "kill-server"], check=False)


# ---------------------------------------------------------------- a terminal as HTML

COLORS = {30: "#0b1220", 31: "#ff6b6b", 32: "#3ddc97", 33: "#f7c04a", 34: "#7aa8ff", 35: "#d59bff", 36: AQUA, 37: "#d5deea"}


def color(codes):
    """What follows 38 or 48: ;5;number or ;2;red;green;blue. Takes it away."""
    if codes.pop(0) == 2:
        return "rgb({},{},{})".format(*(codes.pop(0) for _ in range(3)))
    number = codes.pop(0)
    if number >= 232:
        # The greys of the program, a little towards the blue of the window.
        level = 8 + (number - 232) * 10
        return f"rgb({int(level * 0.92)},{int(level * 0.99)},{min(255, int(level * 1.12))})"
    if number >= 16:
        return "rgb({},{},{})".format(*(0 if n == 0 else 55 + 40 * n for n in ((number - 16) // 36, (number - 16) // 6 % 6, (number - 16) % 6)))
    return "#ffffff" if number == 15 else COLORS[30 + number % 8]


def cells(text):
    """Terminal output as spans. A cell of the left edge is drawn, because fonts leave gaps between the rows."""
    out, style = [], {}
    for part in re.split(r"(\x1b\[[0-9;]*m)", text):
        if not part.startswith("\x1b"):
            if part:
                css = ";".join(f"{k}:{v}" for k, v in style.items())
                words = html.escape(part).replace("▌", '<i class="edge"></i>')
                # These two come from another font, with another width.
                words = re.sub("([⎿⏵])", r'<i class="narrow">\1</i>', words)
                out.append(f'<span style="{css}">{words}</span>' if css else words)
            continue
        codes = [int(c or 0) for c in part[2:-1].split(";")]
        while codes:
            code = codes.pop(0)
            if code == 0:
                style = {}
            elif code == 1:
                style["font-weight"] = "700"
            elif code == 2:
                style["opacity"] = "0.6"
            elif code == 3:
                style["font-style"] = "italic"
            elif code == 7:
                style |= {"color": CARD, "background": style.get("color", "#d5deea")}
            elif code in (38, 48):
                style["color" if code == 38 else "background"] = color(codes)
            elif 30 <= code <= 37 or 90 <= code <= 97:
                style["color"] = "#ffffff" if code == 97 else COLORS[30 + code % 10]
            elif 40 <= code <= 47:
                style["background"] = COLORS[code - 10]
            for end, key in ((39, "color"), (49, "background"), (22, "font-weight"), (22, "opacity"), (23, "font-style"), (27, "background"), (27, "color")):
                if code == end:
                    style.pop(key, None)
    return "".join(out)


FACE = f"@font-face {{ font-family: 'Pictures TC'; src: url('file://{CHINESE}'); font-weight: 100 900 }}" if CHINESE else ""
FACE += f"@font-face {{ font-family: 'Pictures Signs'; src: url('file://{SIGNS}') }}" if SIGNS else ""
STYLE = f"""{FACE}
* {{ margin: 0; box-sizing: border-box }}
body {{ background: {BACK}; color: {INK}; font-family: {SANS}; }}
.window {{ background: {CARD}; border: 1px solid {LINE}; border-radius: 12px; overflow: hidden; box-shadow: 0 18px 50px #0008; }}
.bar {{ display: flex; align-items: center; gap: 8px; padding: 11px 16px; background: #131e34; font: 13px {MONO}; color: {FAINT}; }}
.bar b {{ width: 11px; height: 11px; border-radius: 50%; background: #334155; }}
.bar span {{ margin-left: 8px }}
pre {{ font: 15px/22px {MONO}; padding: 14px 12px 16px; color: #d5deea; }}
.edge {{ display: inline-block; width: 1ch; height: 22px; vertical-align: top; background: linear-gradient(90deg, {AQUA} 45%, transparent 45%); }}
.narrow {{ display: inline-block; width: 1ch; font: normal 13px/22px 'Pictures Signs', {SANS}; vertical-align: top; text-align: center; overflow: visible }}
h1 {{ font-size: 25px; font-weight: 700; }}
h2 {{ font-size: 16px; font-weight: 700; }}
p {{ color: {SOFT}; font-size: 15px; line-height: 1.45; }}
svg text {{ font-family: {SANS}; }}
"""


def window(title, body):
    return f'<div class="window"><div class="bar"><b></b><b></b><b></b><span>{title}</span></div>{body}</div>'


def screen(title, seen):
    rows = seen.rstrip("\n").split("\n")
    return window(title, f"<pre>{cells(chr(10).join(rows))}</pre>")


def chrome():
    known = os.environ.get("CHROME") or next(filter(None, map(shutil.which, ["chromium", "google-chrome", "chrome"])), None)
    return known or sys.exit("no Chrome: set CHROME to its path")


def picture(name, body, width, pad=28):
    """Writes an HTML page and takes its picture, twice as fine as its size."""
    if zh and isinstance(name, str):
        name = name.replace(".png", ".zh.png")
        assert CHINESE, "no Chinese font: set CJK_FONT to its path"
    with tempfile.TemporaryDirectory(prefix="altctl-page-") as folder:
        folder = pathlib.Path(folder)
        page = folder / "page.html"
        # Text without its font is not drawn at all, so the size also waits for the fonts.
        size = "<script>document.fonts.ready.then(() => document.title = [...document.fonts].filter(f => f.status == 'error').length + ' ' + document.querySelector('main').getBoundingClientRect().height)</script>"
        page.write_text(f"<!doctype html><meta charset=utf-8><style>{STYLE}main {{ width: {width}px; padding: {pad}px }}</style><main>{body}</main>{size}")
        base = [chrome(), "--headless", "--no-sandbox", "--disable-gpu", "--hide-scrollbars", "--virtual-time-budget=20000", f"--user-data-dir={folder / 'profile'}"]
        dom = subprocess.run([*base, "--dump-dom", page.as_uri()], capture_output=True, text=True, check=True).stdout
        bad, height = re.search(r"<title>(\d+) ([\d.]+)</title>", dom).groups()
        assert bad == "0", "a font did not load"
        height = round(float(height))
        subprocess.run([*base, "--force-device-scale-factor=2", f"--window-size={width},{height}", f"--screenshot={HERE / name}", page.as_uri()], capture_output=True, check=True)
    print(name, f"{width}x{height}")


# ---------------------------------------------------------------- the pictures of watch


def watch():
    world = World()
    world.altctl("run", "--once")
    # So low that the accounts that cannot be used take one line.
    terminal = Terminal(world.env(), 80, 50)
    try:
        picture("watch.png", screen("altctl watch", terminal.shows("  agy")), 812)
    finally:
        terminal.end()
        world.end()


def widths():
    """The same accounts in a wide window, beside an editor, and on a phone."""
    world = World(others=False)
    world.altctl("run", "--once")
    shots = {}
    for name, width, height in (("wide", 96, 19), ("half", 52, 19), ("phone", 38, 19)):
        terminal = Terminal(world.env(), width, height)
        try:
            shots[name] = terminal.shows("lab")
        finally:
            terminal.end()
    world.end()
    names = {
        "wide": say("96 columns: a full window", "96 欄：整個視窗"),
        "half": say("52 columns: beside your editor", "52 欄：放在編輯器旁邊"),
        "phone": say("38 columns: a phone over SSH", "38 欄：手機用 SSH 連線"),
    }
    part = lambda name: f'''<div><h2 style="margin:0 0 10px 4px;color:{SOFT};font-weight:600">{names[name]}</h2>{screen("altctl watch", shots[name])}</div>'''
    row = "display:grid;grid-template-columns:max-content max-content;gap:26px;align-items:start;justify-content:space-between"
    picture("widths.png", f'<div style="display:grid;gap:26px">{part("wide")}<div style="{row}">{part("half")}{part("phone")}</div></div>', 948)


def settings():
    """The two other pages of watch, and what `altctl why` says."""
    world = World(others=False)
    world.altctl("run", "--once")
    pages = []
    for height, keys, text, title in ((31, ["s"], "Login ends", "altctl watch · settings"), (14, ["Down", "Enter"], "Now 5h is", "altctl watch · a saved reset")):
        terminal = Terminal(world.env(), 48, height)
        try:
            terminal.shows("Quit")
            terminal.press(*keys)
            pages.append(screen(title, terminal.shows(text)))
        finally:
            terminal.end()
    why = subprocess.run([TARGET / "altctl", "why"], env=world.env(), check=True, capture_output=True, text=True).stdout
    world.end()
    first, *others = [*pages, window("altctl why", f"<pre>{html.escape(why.strip())}</pre>")]
    right = f'<div style="display:grid;gap:26px">{"".join(others)}</div>'
    picture("settings.png", f'<div style="display:grid;grid-template-columns:1fr 1fr;gap:26px;align-items:start">{first}{right}</div>', 1000)


def hero():
    world = World(others=False)
    world.altctl("run", "--once")
    terminal = Terminal(world.env(), 56, 19)
    try:
        seen = screen("altctl watch", terminal.shows("lab"))
    finally:
        terminal.end()
        world.end()
    chips = "".join(f"<span>{name}</span>" for name in ("Claude Code", "Codex", "Copilot CLI", "agy"))
    title = say("Your agent keeps going<br>when an account is used up.", "帳號的額度用完了，<br>agent 照樣繼續。")
    words = say("altctl moves Claude Code to your next account,<br>by your rules, in the open session.", "altctl 依你的規則，把 Claude Code 換到<br>下一個帳號。session 不用關。")
    under = say("One screen for all of them", "一個畫面看完所有帳號")
    body = f"""<style>
    main {{ background: radial-gradient(900px 480px at 85% 0%, #12404f88, transparent), radial-gradient(800px 480px at 0% 100%, #17326a88, transparent), {BACK} }}
    .hero {{ display: grid; grid-template-columns: 1fr 560px; gap: 48px; align-items: center }}
    .hero h1 {{ font: 700 112px/1 {MONO}; letter-spacing: -5px; margin-left: -6px }}
    .hero hr {{ width: 84px; height: 5px; border: 0; border-radius: 3px; background: {AQUA}; margin: 20px 0 26px }}
    .hero h2 {{ font-size: 27px; line-height: 1.35; margin-bottom: 14px }}
    .hero p {{ font-size: 18px }}
    .hero small {{ display: block; margin-top: 14px; font-size: 14.5px; color: {FAINT} }}
    .chips {{ display: flex; flex-wrap: wrap; gap: 10px; margin-top: 30px }}
    .chips span {{ font-size: 14.5px; font-weight: 600; color: #cbd5e1; border: 1px solid #2a3a55; background: {CARD}; border-radius: 99px; padding: 8px 15px }}
    </style><div class=hero><div><h1>altctl</h1><hr><h2>{title}</h2>
    <p>{words}</p><div class=chips>{chips}</div><small>{under}</small></div>{seen}</div>"""
    picture("hero.png", body, 1240, 44)


def lab():
    """tests/lab/claude_code.py, which knows how to run the real Claude Code without network."""
    spec = importlib.util.spec_from_file_location("lab", ROOT / "tests/lab/claude_code.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def reply(*blocks):
    """The answer of a model: texts, and tools as (name, input)."""
    usage = {"input_tokens": 1, "output_tokens": 1}
    start = {"id": "m", "type": "message", "role": "assistant", "model": "lab", "content": [], "stop_reason": None, "stop_sequence": None, "usage": usage}
    events = [{"type": "message_start", "message": start}]
    for i, block in enumerate(blocks):
        if isinstance(block, str):
            first, delta = {"type": "text", "text": ""}, {"type": "text_delta", "text": block}
        else:
            first = {"type": "tool_use", "id": f"toolu_{time.time_ns()}", "name": block[0], "input": {}}
            delta = {"type": "input_json_delta", "partial_json": json.dumps(block[1])}
        events += [{"type": "content_block_start", "index": i, "content_block": first}, {"type": "content_block_delta", "index": i, "delta": delta}, {"type": "content_block_stop", "index": i}]
    why = "end_turn" if isinstance(blocks[-1], str) else "tool_use"
    events += [{"type": "message_delta", "delta": {"stop_reason": why, "stop_sequence": None}, "usage": usage}, {"type": "message_stop"}]
    return 200, "text/event-stream", "".join(f"event: {e['type']}\ndata: {json.dumps(e)}\n\n" for e in events)


def talk(world, work):
    """The real Claude Code in the home of this world. Its server plays the model, and notes whose token every answer cost."""

    class Session(lab().Lab):
        def __init__(self):
            self.work, self.home, self.refuse, self.delay, self.log, self.start = work, world.dir, False, 0.1, [], time.time()
            self.used, self.answers = [], []
            self.certificates()
            server = socket.create_server(("127.0.0.1", 0))
            threading.Thread(target=self.accept, args=(server,), daemon=True).start()
            quiet = {"DISABLE_AUTOUPDATER": "1", "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC": "1"}
            env = {**world.env(), **quiet, "COLORTERM": "truecolor", "HTTPS_PROXY": f"http://127.0.0.1:{server.getsockname()[1]}", "NODE_EXTRA_CA_CERTS": str(work / "ca.pem")}
            folder = world.dir / "parser"
            world.put("parser/src/parser.py", "def parse(text):\n    return [node(part) for part in split(text)]\n")
            self.terminal = Terminal(env, 60, 25, f"exec '{world.dir}/.local/bin/claude' --permission-mode acceptEdits 2>/dev/null", folder)

        def answer(self, path, headers, body):
            if "/oauth/profile" in path:
                code, kind, said = super().answer(path, headers, body)
                said["organization"]["organization_type"] = "claude_max"
                return code, kind, said
            # A question without tools is one of the program itself, such as for a title.
            if "/v1/messages" in path and "count_tokens" not in path and json.loads(body).get("tools"):
                self.used.append(headers["authorization"].removeprefix("Bearer at-"))
                return reply(*self.answers.pop(0))
            return super().answer(path, headers, body)

        def ask(self, words, *answers):
            self.answers = list(answers)
            self.terminal.press("-l", words)
            self.terminal.shows(words)
            return lambda: self.terminal.press("Enter")

    return Session()


def switch():
    """The active account reaches its cap, the service moves on, and the open session of Claude Code does not notice."""
    if "ALTCTL_PICTURES_APART" not in os.environ:
        apart = ["unshare", "-rn", "--pid", "--fork", "--mount-proc", "--kill-child"]
        argv = [sys.executable, "-I", __file__, *(["zh"] if zh else []), "switch"]
        subprocess.run([*apart, *argv], env={**os.environ, "ALTCTL_PICTURES_APART": "1", "CHROME": chrome()}, check=True)
        return
    subprocess.run(["ip", "link", "set", "lo", "up"], check=True)
    folder = pathlib.Path(tempfile.mkdtemp(prefix="altctl-frames-"))
    world, frames = World(others=False), []
    world.altctl("run", "--once")
    watch, session = Terminal(world.env(), 48, 25), talk(world, folder)
    team, work = world.claude["team"], world.claude["work"]
    write = lambda name, body: ("Write", {"file_path": str(world.dir / "parser/tests" / name), "content": body})

    def frame(note, hold, claude, seen):
        name = folder / f"{len(frames):02}.png"
        both = screen("claude", session.terminal.shows(claude)) + screen("altctl watch", watch.shows(seen))
        body = f'''<div style="display:grid;grid-template-columns:max-content max-content;gap:18px">{both}</div>
        <p style="padding:16px 4px 0;font-size:21px;color:{INK}">{note}</p>'''
        picture(name, body, 1068, 20)
        frames.append((hold, name))

    def usage(five, of):
        of["week"] += (five - of["five"]) * 0.16
        of["five"] = five
        world.forget_readings()
        watch.press("r")

    try:
        session.terminal.shows("❯")
        first = session.ask(
            "Add a test for empty input",
            ("I read the parser first.", ("Read", {"file_path": str(world.dir / "parser/src/parser.py")})),
            (write("test_empty.py", "def test_empty():\n    assert parse(\"\") == []\n"),),
            ("Done. Empty input gives an empty list.",),
        )
        frame(say("You work in Claude Code. The account in use is <b>team</b>.", "你在 Claude Code 工作，現在用的帳號是 <b>team</b>。"), 260, "Add a test", "31/40%")
        first()
        session.terminal.shows("Done. Empty")
        usage(39, team)
        frame(say("The 5h usage of <b>team</b> comes close to your cap of 40%.", "<b>team</b> 的 5h 用量快到你設的 40% 上限。"), 280, "Done. Empty", "39/40%")
        team["five"] = 40
        world.forget_readings()
        world.altctl("run", "--once")
        work["five_in"] = 5
        watch.press("r")
        frame(say("The cap is reached. altctl moves to <b>work</b>. You do nothing.", "到上限了。altctl 換到 <b>work</b>，你什麼都不用做。"), 330, "Done. Empty", "work · active")
        second = session.ask("Now one for a missing bracket", (write("test_bracket.py", "def test_bracket():\n    with raises(ParseError): parse(\"(\")\n"),), ("Done. A missing bracket raises ParseError.",))
        frame(say("You go on in the same session.", "你在同一個 session 繼續工作。"), 200, "missing bracket", "work · active")
        second()
        session.terminal.shows("raises ParseError")
        usage(4, work)
        assert session.used == ["team"] * 3 + ["work"] * 2, session.used
        frame(say("This answer came through <b>work</b>. Nobody signed in or out.", "這次的回答用的是 <b>work</b>。沒有人登出或登入。"), 420, "raises ParseError", "4/40%")
        delays = [part for hold, name in frames for part in ("-delay", str(hold), str(name))]
        out = HERE / say("switch.gif", "switch.zh.gif")
        subprocess.run(["convert", *delays, "-loop", "0", "-resize", "1440x", "-colors", "128", "-layers", "optimize", str(out)], check=True)
        print(out.name, out.stat().st_size // 1024, "KiB")
    finally:
        for terminal in (watch, session.terminal):
            terminal.end()
        world.end()
        shutil.rmtree(folder)


# ---------------------------------------------------------------- the pictures of a week


def played():
    text = subprocess.run([TARGET / "examples/week", HERE / "config.toml"], capture_output=True, text=True, check=True).stdout
    rows = json.loads(text)["rows"]
    for row in rows:
        row["at"] = datetime.fromisoformat(row["at"])
    return rows


class Plot:
    """Hours and percent on a piece of an SVG."""

    def __init__(self, x, y, width, height, start, hours):
        self.x, self.y, self.width, self.height, self.start, self.hours = x, y, width, height, start, hours

    def at(self, when):
        return self.x + (when - self.start).total_seconds() / 3600 / self.hours * self.width

    def up(self, percent):
        return self.y + self.height * (1 - percent / 100)

    def steps(self, rows, value):
        """A line that stays level until the value changes."""
        points, last = [], None
        for row in rows:
            now = value(row)
            if now != last:
                if last is not None:
                    points.append((self.at(row["at"]), self.up(last)))
                points.append((self.at(row["at"]), self.up(now)))
            last = now
        points.append((self.at(rows[-1]["at"]), self.up(last)))
        return points

    def line(self, rows, value):
        """Falls straight down at a reset."""
        points, last = [], None
        for row in rows:
            now = value(row)
            if last is not None and now < last:
                points.append((self.at(row["at"]), self.up(last)))
            points.append((self.at(row["at"]), self.up(now)))
            last = now
        return points


def path(points):
    return "M" + "L".join(f"{x:.1f} {y:.1f}" for x, y in points)


def under(points, floor):
    return path([*points, (points[-1][0], floor), (points[0][0], floor)]) + "Z"


def label(x, y, words, size=14, fill=SOFT, anchor="start", weight=400):
    return f'<text x="{x:.1f}" y="{y:.1f}" font-size="{size}" fill="{fill}" text-anchor="{anchor}" font-weight="{weight}">{words}</text>'


def badge(x, y, sign):
    return f'<circle cx="{x:.1f}" cy="{y:.1f}" r="11" fill="{AQUA}"/>' + label(x, y + 5, sign, 14, "#06202a", "middle", 700)


def rule(x1, y1, x2, y2, stroke=LINE, width=1, more=""):
    return f'<line x1="{x1:.1f}" y1="{y1:.1f}" x2="{x2:.1f}" y2="{y2:.1f}" stroke="{stroke}" stroke-width="{width}" {more}/>'


LOCK = f'<pattern id="lock" width="7" height="7" patternUnits="userSpaceOnUse" patternTransform="rotate(45)"><rect width="7" height="7" fill="#162136"/><rect width="1.5" height="7" fill="#2b3a55"/></pattern>'


def capped(plot, rows, used, cap):
    """The part that altctl leaves alone, what it may use, what it used, and the cap between them."""
    floor = plot.y + plot.height
    caps, line = plot.steps(rows, cap), plot.line(rows, used)
    return "".join(
        [
            f'<rect x="{plot.x}" y="{plot.y}" width="{plot.width}" height="{plot.height}" fill="url(#lock)"/>',
            f'<path d="{under(caps, floor)}" fill="{CARD}"/><path d="{under(caps, floor)}" fill="{BLUE}" fill-opacity="0.13"/>',
            f'<path d="{under(line, floor)}" fill="{BLUE}" fill-opacity="0.38"/>',
            f'<path d="{path(line)}" fill="none" stroke="{BLUE}" stroke-width="2.5" stroke-linejoin="round"/>',
            f'<path d="{path(caps)}" fill="none" stroke="{INK}" stroke-width="2" stroke-linejoin="round"/>',
        ]
    )


def key(x, y):
    """What the colours mean."""
    swatch = lambda x, fill, more="": f'<rect x="{x}" y="{y - 11}" width="16" height="13" rx="3" fill="{fill}" {more}/>'
    return "".join(
        [
            swatch(x, BLUE, 'fill-opacity="0.6"') + label(x + 23, y, say("used", "已用"), 14),
            swatch(x + 78, BLUE, f'fill-opacity="0.18" stroke="{BLUE}" stroke-opacity="0.5"') + label(x + 101, y, say("altctl may still use", "altctl 還可以用"), 14),
            swatch(x + 252, "url(#lock)", f'stroke="{LINE}"') + label(x + 275, y, say("kept free", "保留不用"), 14),
        ]
    )


def days(plot, bottom=20):
    """A thin line at every midnight, and the names of the days between them."""
    out, midnight = [], (plot.start + timedelta(days=1)).replace(hour=0, minute=0)
    end = plot.start + timedelta(hours=plot.hours)
    while midnight < end:
        out.append(rule(plot.at(midnight), plot.y, plot.at(midnight), plot.y + plot.height, "#ffffff", 1, 'stroke-opacity="0.07"'))
        noon = midnight + timedelta(hours=12)
        if bottom and noon < end:
            out.append(label(plot.at(noon), plot.y + plot.height + bottom, say(noon.strftime("%a"), "週" + "一二三四五六日"[noon.weekday()]), 14, SOFT, "middle"))
        midnight += timedelta(days=1)
    return "".join(out)


def code(lines, config=CONFIG):
    """Lines of the config. Every one must stand in it, and `sign` leads from it to the picture beside it."""
    known = [re.sub(r"\s+", "", line) for line in config.splitlines()]
    out = []
    for line, sign in lines:
        assert not line or re.sub(r"\s+", "", line) in known, line
        text = html.escape(line, quote=False)
        text = re.sub(r'("[^"]*")', rf'<span style="color:#8fd6a8">\1</span>', text)
        text = re.sub(r"(= )(\d+|true|false)", rf'\1<b style="color:{INK}">\2</b>', text)
        text = re.sub(r"^(\[.*\])$", rf'<span style="color:#8ab8f5">\1</span>', text)
        mark = f'<i class="sign">{sign}</i>' if sign else ""
        out.append(f"<div>{text or ' '}{mark}</div>")
    return "<pre class=code>" + "".join(out) + "</pre>"


def config():
    rows = played()
    start = rows[0]["at"]
    work = lambda key: lambda row: row["accounts"]["work"][key]

    # One week of `work`.
    week = Plot(44, 34, 500, 230, start, 168)
    body = [LOCK, capped(week, rows, work("week"), work("week_cap")), days(week)]
    for percent in (0, 50, 100):
        body.append(label(36, week.up(percent) + 5, f"{percent}%", 13, FAINT, "end"))
    stages = week.steps(rows, work("week_cap"))
    for sign, (x, y) in zip("123", stages[::2]):
        # The last one stands below its line: above it there is no room.
        down = 34 if y < week.y + 40 else 0
        body.append(badge(x + 17, y - 17 + down, sign))
        body.append(label(x + 34, y - 11 + down, f"{100 - (y - week.y) / week.height * 100:.0f}%", 16, INK, weight=700))
    body.append(key(44, 14))
    first = f'<svg width="560" height="292" viewBox="0 0 560 292">{"".join(body)}</svg>'

    # Wednesday: the cap of 5 hours that a new window has.
    wednesday = [r for r in rows if r["at"].strftime("%a") == "Wed"]
    day = Plot(44, 10, 500, 110, wednesday[0]["at"], 24)
    caps = day.steps(wednesday, lambda row: row["fresh"])
    caps[-1] = (day.x + day.width, caps[-1][1])
    floor = day.y + day.height
    body = [LOCK, f'<rect x="{day.x}" y="{day.y}" width="{day.width}" height="{day.height}" fill="url(#lock)"/>']
    body.append(f'<path d="{under(caps, floor)}" fill="{CARD}"/><path d="{under(caps, floor)}" fill="{BLUE}" fill-opacity="0.13"/><path d="{path(caps)}" fill="none" stroke="{INK}" stroke-width="2"/>')
    at = lambda hour: day.x + hour / 24 * day.width
    body.append(rule(at(9), floor + 5, at(18), floor + 5, AQUA, 4, 'stroke-linecap="round"'))
    body.append(label(at(13.5), floor + 24, say("working hours 09:00–18:00", "上班時間 09:00–18:00"), 14, SOFT, "middle"))
    body.append(label(at(0), floor + 24, "00:00", 13, FAINT) + label(at(4), floor + 24, "04:00", 13, SOFT, "middle") + label(at(24), floor + 24, "24:00", 13, FAINT, "end"))
    body.append(badge(at(20) + 4, day.up(97) + 22, "4") + label(at(20) + 21, day.up(97) + 28, "97%", 16, INK, weight=700))
    body.append(badge(at(10), day.up(40) + 22, "5") + label(at(10) + 17, day.up(40) + 28, "40%", 16, INK, weight=700))
    for percent in (0, 100):
        body.append(label(36, day.up(percent) + 5, f"{percent}%", 13, FAINT, "end"))
    second = f'<svg width="560" height="150" viewBox="0 0 560 150">{"".join(body)}</svg>'

    above = code(
        [
            ("[[accounts]]", ""),
            ('email = "work@example.com"', ""),
            ("steps = [", ""),
            ('  { from = "reset",     weekly = 30 },', "1"),
            ('  { from = "wed",       weekly = 45 },', "2"),
            ('  { from = "fri 18:00", weekly = 90 },', "3"),
            ("]", ""),
        ]
    )
    below = code([("[default]", ""), ("five_hour = 97", "4"), ("five_hour_work = 40", "5"), ("", ""), ("[work]", ""), ('start = "09:00"', ""), ('end = "18:00"', "")])
    style = f"""<style>
    .grid {{ display: grid; grid-template-columns: 420px 560px; gap: 22px 30px; margin-top: 24px; align-items: start }}
    .code {{ background: {CARD}; border: 1px solid {LINE}; border-radius: 12px; padding: 18px 18px; font: 14.5px/27px {MONO}; color: #b7c5d8 }}
    .code div {{ position: relative; white-space: pre }}
    .sign {{ position: absolute; right: 0; top: 3px; width: 22px; height: 22px; border-radius: 50%; background: {AQUA}; color: #06202a; font: 700 14px/22px {SANS}; text-align: center }}
    h2 {{ margin-bottom: 4px }} .grid p {{ margin-bottom: 10px }}
    </style>"""
    title = say("You write the caps. altctl moves on when an account reaches one.", "上限由你寫。帳號到了上限，altctl 就換下一個。")
    step = say('A step holds until the next one starts, or until the reset. It can start on a day, at a time, or some days before the reset, such as "-1d".', '一段上限維持到下一段開始，或到重置為止。每段可以從星期幾、幾點開始，也可以從重置前幾天開始，例如 "-1d"。')
    week_title = say("The 7d limit of <b>work</b>, which resets on Sundays at 20:00", "<b>work</b> 的 7d 額度，每週日 20:00 重置")
    week_words = say("Little at first: you need it for your job. More from Friday evening, because the rest would be lost on Sunday.", "一開始用得少，因為你上班要用。週五晚上開始多用，因為剩下的額度週日就會消失。")
    day_title = say("The 5h limit on a working day, by its start time", "上班日的 5h 額度，橫軸是這 5 小時的開始時間")
    day_words = say("Five hours that start after 04:00 reach into your working hours, so the lower cap holds.", "04:00 以後開始的 5 小時會碰到 09:00 的上班時間，所以用比較低的上限。")
    text = f"""{style}<h1>{title}</h1>
    <div class=grid>
      <div>{above}<p style="margin-top:16px">{step}</p></div>
      <div><h2>{week_title}</h2><p>{week_words}</p>{first}</div>
      <div>{below}</div>
      <div><h2>{day_title}</h2><p>{day_words}</p>{second}</div>
    </div>"""
    picture("config.png", text, 1066)


def week():
    rows = played()
    assert all(max(r["accounts"][r["active"]][k] for k in ("five", "week")) < 100 for r in rows if r["working"]), "the agent has to wait"
    names = {
        "work": say(("30%, from Wed 45%,", "from Fri evening 90%"), ("30%，週三起 45%，", "週五晚上起 90%")),
        "team": say(("20%, and on the", "last day all of it"), ("20%，最後一天", "全部可以用")),
        "lab": say(("50%, the same", "all week"), ("50%，整週一樣", "")),
        "personal": say(("no cap for the week,", "and the fallback"), ("一週不設上限，", "也是 fallback")),
    }
    height, gap, top = 92, 46, 40
    body = [LOCK]
    for i, (name, words) in enumerate(names.items()):
        plot = Plot(212, top + i * (height + gap), 760, height, rows[0]["at"], 168)
        of = lambda key: lambda row: row["accounts"][name][key]
        body.append(capped(plot, rows, of("week"), of("week_cap")))
        body.append(days(plot, 34 if i == len(names) - 1 else 0))
        middle = plot.y + 26
        body.append(label(0, middle, name, 19, INK, weight=700))
        for j, part in enumerate(words):
            body.append(label(0, middle + 24 + j * 20, part, 14, SOFT))
        # Where the agent worked with this account.
        start = None
        for row in [*rows, None]:
            here = row is not None and row["active"] == name and row["working"]
            if here and start is None:
                start = row["at"]
            if not here and start is not None:
                end = row["at"] if row is not None else rows[-1]["at"]
                body.append(rule(plot.at(start) + 1, plot.y + height + 8, max(plot.at(end) - 1, plot.at(start) + 2), plot.y + height + 8, AQUA, 5))
                start = None
    body.append(key(212, 14))
    body.append(rule(660, 8, 684, 8, AQUA, 5) + label(692, 14, say("the agent works with this account", "agent 正在用這個帳號"), 14))
    total = top + 4 * (height + gap) - gap + 42
    title = say("One week, four accounts, and an agent that never waits", "一週、四個帳號，agent 從來不用等")
    words = say("The work is made up, the rules are the real ones. The account that resets first is used first.", "工作是假設的，規則是真的。最早重置的帳號先用。")
    text = f"""<h1>{title}</h1>
    <p style="margin:8px 0 22px">{words}</p>
    <svg width="980" height="{total}" viewBox="0 0 980 {total}">{"".join(body)}</svg>"""
    picture("week.png", text, 1036)


SIGNED = f"""
.code {{ background: {CARD}; border: 1px solid {LINE}; border-radius: 12px; padding: 18px 18px; font: 14.5px/27px {MONO}; color: #b7c5d8 }}
.code div {{ position: relative; white-space: pre }}
.sign {{ position: absolute; right: 0; top: 3px; width: 22px; height: 22px; border-radius: 50%; background: {AQUA}; color: #06202a; font: 700 14px/22px {SANS}; text-align: center }}
"""

SAME_EMAIL = """
[[accounts]]
platform = "claude"
email = "me@example.com"
auto = false

[[accounts]]
platform = "codex"
email = "me@example.com"
fallback = true
weekly = 100

[[accounts]]
platform = "agy"
email = "me@example.com"
weekly = 40
"""


class SameEmail(World):
    """`me` has an account of three agents."""

    config = CONFIG[: CONFIG.index("[[accounts]]")].replace('steps = [{ from = "-1d", five_hour_work = 97, weekly = 100 }]', "") + SAME_EMAIL
    claude = {"work": dict(five=31, week=13, five_in=1.7, resets=(3, 9), login=19), "me": dict(five=4, week=12, five_in=3.2, resets=(0, 10), login=24)}
    grants, copilot = [], {}
    codex = {"work": (22, 11, 2.2, 38), "me": (0, 57, 5, 121)}
    agy = {"work": (9, 61), "me": (27, 110)}


def platforms():
    """The same email in three agents: one entry for each, beside what watch makes of it."""
    world = SameEmail()
    world.altctl("run", "--once")
    terminal = Terminal(world.env(), 58, 32)
    try:
        seen = terminal.shows("  agy")
    finally:
        terminal.end()
        world.end()
    rows, signs = seen.rstrip("\n").split("\n"), iter("123")
    shown = []
    for row in rows:
        plain = re.sub(r"\x1b\[[0-9;]*m", "", row)
        # The sign stands in the margin before the name.
        sign = f'<i class="sign" style="right:auto;left:-7px;top:0">{next(signs)}</i>' if re.match(r"  me\b", plain) else ""
        shown.append(f'<div style="position:relative;min-height:22px">{sign}{cells(row) or " "}</div>')
    assert next(signs, None) is None, "one of the accounts is not there"
    lines = [(line, "") for line in SAME_EMAIL.strip().split("\n")]
    signs = iter("123")
    lines = [(line, next(signs) if line.startswith("platform") else "") for line, _ in lines]
    notes = [
        say("only by hand", "只能手動選"),
        say("7d may go to 100%, and all wait here", "7d 可以用到 100%，全部到上限時停在這裡"),
        say("stops at 40%", "到 40% 就換帳號"),
    ]
    legend = "".join(f'<p style="margin-top:9px;color:{INK};padding-left:34px;position:relative"><i class="sign" style="right:auto;left:0;top:0">{i}</i>{note}</p>' for i, note in enumerate(notes, 1))
    title = say("One email, three agents, three rules", "同一個 email，三個 agent，三種規則")
    rest = say("Without <code>platform</code> it is <code>claude</code>. An account without an entry has the caps of <code>[default]</code>, or none if it is the only one.", "沒寫 <code>platform</code> 就是 <code>claude</code>。沒有寫到的帳號，用 <code>[default]</code> 的上限。只有一個帳號時沒有上限。")
    body = f"""<style>{SIGNED} code {{ font: 13.5px {MONO}; color: #8fd6a8 }}</style><h1>{title}</h1>
    <div style="display:grid;grid-template-columns:360px max-content;gap:28px;margin-top:22px;align-items:start">
      <div>{code(lines, SameEmail.config)}<div style="margin-top:18px">{legend}</div><p style="margin-top:22px;line-height:1.7">{rest}</p></div>
      {window("altctl watch", f"<pre style='padding-left:20px'>{''.join(shown)}</pre>")}
    </div>"""
    picture("platforms.png", body, 1010)


def how():
    """What happens at a cap, and where the logins are."""
    card = lambda title, words="", more="": f'<div class="card" style="{more}"><b>{title}</b>{f"<span>{words}</span>" if words else ""}</div>'
    arrow = '<svg width="34" height="20" viewBox="0 0 34 20"><path d="M2 10H29M22 3L30 10L22 17" fill="none" stroke="{}" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"/></svg>'.format(AQUA)
    bar = f'<svg width="100%" height="8" viewBox="0 0 150 8" preserveAspectRatio="none"><rect width="150" height="8" rx="4" fill="#2b3a55"/><rect width="150" height="8" rx="4" fill="#f7c04a"/></svg>'
    go, stop = f"border-color:#1f6b52;background:#0f2a26", f"border-color:#6b5320;background:#2a2312"
    first = f"""<div class="flow">
      {card(say("An account reaches your cap", "帳號到了你設的上限"), bar + f'<em>40 / 40%</em>')}{arrow}
      {card(say("altctl saves its login", "altctl 先存好它的登入資料"), say("and writes the one of the next account", "再寫入下一個帳號的"))}{arrow}
      <div class="two">
        {card("Claude Code · Copilot CLI", say("Open sessions keep going.", "開著的 session 直接繼續。"), go)}
        {card("Codex · agy", say("The next start uses it. Until then watch says: restart.", "下次啟動才會用。在那之前，watch 會提醒你重開。"), stop)}
      </div></div>"""
    hosts = "".join(f"<div><b>{name}</b><span>{host}</span></div>" for name, host in (("Claude Code", "api.anthropic.com<br>platform.claude.com"), ("Codex", "chatgpt.com<br>auth.openai.com"), ("Copilot CLI", "api.github.com"), ("agy", say("asks Google itself", "由 agy 自己連 Google"))))
    second = f"""<div class="where">
      <div class="home"><h3>{say("Your computer", "你的電腦")}</h3><div class="pair">
        {card(say("The account in use", "使用中的帳號"), say("in the files of the agent, which renews it", "在 agent 自己的檔案，由 agent 更新"))}
        {card(say("All the others, and a copy", "其他帳號，和一份備份"), "<code>~/.local/share/altctl</code><br>" + say("only you can read them", "只有你能讀"))}
      </div></div>{arrow}
      <div class="hosts">{hosts}</div></div>
      <p style="margin-top:14px">{say("Every login goes only to its own provider. altctl has no server and no telemetry, and it does not read your prompts.", "登入資料只送給原本的服務商。altctl 沒有伺服器，不收集資料，也不讀你的對話。")}</p>"""
    style = f"""<style>
    .card {{ background: {CARD}; border: 1px solid {LINE}; border-radius: 12px; padding: 16px 18px; display: grid; gap: 7px; align-content: center }}
    .card b {{ font-size: 16.5px }} .card span {{ color: {SOFT}; font-size: 14.5px; line-height: 1.45 }} .card em {{ font: 700 14px {MONO}; color: #f7c04a; display: block; margin-top: 6px }}
    code {{ font: 13.5px {MONO}; color: #8fd6a8 }}
    .flow {{ display: grid; grid-template-columns: 218px 34px 218px 34px 1fr; gap: 14px; align-items: center; margin: 18px 0 34px }} .two {{ display: grid; gap: 12px }}
    .where {{ display: grid; grid-template-columns: 1fr 34px 286px; gap: 14px; align-items: center; margin-top: 18px }}
    .home {{ border: 1.5px dashed #3a4c6b; border-radius: 14px; padding: 14px 18px 18px }} h3 {{ font-size: 14.5px; color: {SOFT}; font-weight: 600; margin-bottom: 12px }}
    .pair {{ display: grid; grid-template-columns: 1fr 1fr; gap: 14px }}
    .hosts {{ display: grid; gap: 1px; background: {LINE}; border: 1px solid {LINE}; border-radius: 12px; overflow: hidden }}
    .hosts div {{ background: {CARD}; padding: 8px 14px; display: grid; grid-template-columns: 92px 1fr; font-size: 13.5px; align-items: center }} .hosts span {{ color: {SOFT}; font: 13px/1.5 {MONO}, {SANS} }}
    </style>"""
    body = f"""{style}<h1>{say("What happens at a cap", "到上限時會怎樣")}</h1>{first}<h1>{say("Where your logins are", "登入資料存在哪裡")}</h1>{second}"""
    picture("how.png", body, 1010)


PICTURES = {"platforms": platforms, "how": how, "hero": hero, "watch": watch, "widths": widths, "settings": settings, "switch": switch, "config": config, "week": week}
# No words but the ones of the program.
ENGLISH = ("watch", "settings")

if __name__ == "__main__":
    args = sys.argv[1:]
    zh = args[:1] == ["zh"]
    for wanted in args[zh:] or PICTURES:
        PICTURES[wanted]()
        if not args[zh:] and not zh and wanted not in ENGLISH:
            zh = True
            PICTURES[wanted]()
            zh = False
