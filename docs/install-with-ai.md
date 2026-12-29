# Install altctl for your user

These are instructions for an AI agent whose user asked it to install
[altctl](https://github.com/Austinsuyoyo/altctl). Do the steps in this order. Say what a step does before you do it,
in the language of the user.

## Rules

- Never read, print or copy a login: not `~/.claude/.credentials.json`, `~/.claude.json`, `~/.codex/auth.json`,
  `~/.copilot/config.json` or anything below `~/.gemini` and `~/.local/share/altctl`. You do not need them.
- Do not run `altctl login`. It opens a browser and waits for the user, who runs it in a terminal of their own.
- Stop and wait for a clear yes at steps 2 and 7. Without one, change nothing more.
- Run every block as one script in one shell. When it fails, stop, show the message, and do not work around it.

## 1. Check the computer

```sh
uname -sm                                  # must be: Linux x86_64
systemctl --user is-system-running || true         # "running" or "degraded" is good
command -v claude codex copilot agy || true        # the agents that altctl can switch: at least one
ls ~/.local/bin/altctl ~/.config/altctl/config.toml 2>/dev/null || true        # is it installed already?
```

- Another processor: stop. The user can build it from source, as the README says. macOS and Windows do not work.
- No systemd for the user: stop. In WSL, `systemd=true` below `[boot]` in `/etc/wsl.conf` and a restart of WSL turn it on.
- No agent: stop. The user installs one and signs in to it first.
- altctl is installed already: go to [Update](#update).

## 2. Tell the user about the risk, and ask

Tell the user this in your own words, and leave nothing out:

- A tool like this goes against the terms of Claude, Codex and Antigravity CLI (`agy`). A provider can close the account.
  GitHub allows one free account for each person. The words of the providers are in the
  [Terms](https://github.com/Austinsuyoyo/altctl#terms).
- altctl keeps a copy of every login in `~/.local/share/altctl`. Only the user can read these files. altctl sends a login
  only to the provider that it belongs to.
- A switch affects every project on this computer. If the code of an employer must not go through a private account, do
  not give altctl the account of the employer and the private one.
- It is for accounts of the user, not for those of other people.
- `agy` does not work with altctl when the desktop has a keyring.

Ask: "Do you want to go on?" Wait for the answer.

## 3. Download and install

```sh
set -e
cd "$(mktemp -d)"
url=https://github.com/Austinsuyoyo/altctl/releases/latest/download/altctl-x86_64-linux.tar.gz
curl -fsSLO "$url" && curl -fsSLO "$url.sha256"
sha256sum -c altctl-x86_64-linux.tar.gz.sha256        # must say OK
# Only with the GitHub CLI: proves that GitHub built it from this repository. Says nothing when all is well.
if gh auth status >/dev/null 2>&1; then gh attestation verify altctl-x86_64-linux.tar.gz --repo Austinsuyoyo/altctl; fi
tar xzf altctl-x86_64-linux.tar.gz && cd altctl-x86_64-linux
install -Dm755 altctl -t ~/.local/bin
install -Dm644 altctl.service -t ~/.config/systemd/user
[ -e ~/.config/altctl/config.toml ] || install -Dm600 config.example.toml ~/.config/altctl/config.toml
~/.local/bin/altctl --version
```

If `command -v altctl` finds nothing, `~/.local/bin` is not in `PATH`. Tell the user how to add it for their shell, and
write `~/.local/bin/altctl` in the commands below until then.

## 4. Write the config

Ask the user:

1. Which accounts do you have, and of which agent? For Copilot CLI it is the GitHub login, not an email.
2. How much of each account may altctl use? `weekly` is the percentage of the week, `five_hour` of the 5 hours, and
   `five_hour_work` of the 5 hours in working time. `steps` change them on certain days, such as the last one of the week.
3. Which account shall altctl wait on when all are at their caps? That is the `fallback`, one for each agent.
4. What are your time zone, your working days and hours, and your holidays?

Then change `~/.config/altctl/config.toml`. Its comments explain every key. Take out all entries of the example, and write
one for each account of the user, also for the ones in use now. Keep `redeem = false` unless the user wants altctl to
spend saved resets, which cannot be undone. Show the user the file at the end.

Only for Copilot CLI: its login must be in a file. Tell the user that its token is readable there from then on. If they
agree, add `"storeTokenPlaintext": true` to `~/.copilot/settings.json`, keep what is there, and ask them to run
`copilot login`.

## 5. The user signs in

altctl finds the account that each agent is signed in to by itself. For every other account, ask the user to run one of
these in a terminal of their own, and to open the link in a private window. With one account there is nothing to do here,
and nothing to switch to.

```sh
altctl login claude        # or: codex, copilot, agy
```

Wait until they say that it is done. Then look at the result:

```sh
altctl status        # all accounts, with their usage
```

## 6. Try it without changing anything

```sh
timeout 20 altctl run --dry-run || [ $? = 124 ]        # 124: ended by the 20 seconds, which is right
altctl why
```

It writes its own notes about the usage, and changes no login. Explain to the user which account altctl would use now, and
why.

## 7. Ask, then start it

Ask: "Shall altctl run from now on and switch by these rules?" Wait for the answer.

```sh
systemctl --user enable --now altctl
sleep 5
systemctl --user is-active altctl      # must say: active
journalctl --user -u altctl -n 10 --no-pager
```

Then tell the user:

- `altctl watch` shows all accounts.
- Open sessions of Claude Code and Copilot CLI use a new account at once. Codex and `agy` need a restart.
- `systemctl --user disable --now altctl` stops it. The README says how to remove it.
- altctl works while the user is signed in to this computer. In WSL, it stops when WSL stops.

## Update

Say which version is there (`altctl --version`), and ask before you go on. Do step 3 again: it keeps the config. When
altctl was running, start the new version:

```sh
systemctl --user daemon-reload
systemctl --user try-restart altctl
```
