# Install altctl for your user

These are instructions for an AI agent whose user asked it to install [altctl](https://github.com/Austinsuyoyo/altctl). Do the steps in this
order. Say what a step does before you do it, in the language of the user.

## Rules

- Never read, print or copy a login: not `~/.claude/.credentials.json`, `~/.claude.json`, `~/.codex/auth.json`,
  `~/.copilot/config.json` or anything below `~/.gemini` and `~/.local/share/altctl`. You do not need them.
- Do not run `altctl login`. It opens a browser and waits for the user, who runs it in a terminal of their own.
- Stop and wait for a clear yes at steps 2 and 7. Without one, change nothing more.
- Stop at the first step that fails. Show the message, and do not work around it.

## 1. Check the computer

```sh
uname -sm                                  # must be: Linux x86_64
systemctl --user is-system-running         # any answer but "offline" is fine
command -v claude codex copilot agy        # the agents that altctl can switch
ls ~/.config/altctl/config.toml            # is there already a config? Then keep it
```

Another processor needs a build from source: see [Install](https://github.com/Austinsuyoyo/altctl#install) in the README. macOS and Windows do not
work. In WSL, systemd must be on.

## 2. Tell the user about the risk, and ask

Tell the user this in your own words, and leave nothing out:

- A tool like this goes against the terms of Claude, Codex and Antigravity CLI. A provider can close the account. The
  [Terms](https://github.com/Austinsuyoyo/altctl#terms) quote them.
- altctl keeps a copy of every login in `~/.local/share/altctl`. Only the user can read it, and it goes only to its own
  provider.
- A switch affects every project on this computer. If the code of an employer must not go through a private account,
  altctl must not have both.
- It is for accounts of the user, not for those of other people.

Ask: "Do you want to go on?" Wait for the answer.

## 3. Download and install

```sh
cd "$(mktemp -d)"
url=https://github.com/Austinsuyoyo/altctl/releases/latest/download/altctl-x86_64-linux.tar.gz
curl -fsSLO "$url" && curl -fsSLO "$url.sha256"
sha256sum -c altctl-x86_64-linux.tar.gz.sha256        # must say OK
tar xzf altctl-x86_64-linux.tar.gz && cd altctl-x86_64-linux
install -Dm755 altctl -t ~/.local/bin
install -Dm644 altctl.service -t ~/.config/systemd/user
[ -e ~/.config/altctl/config.toml ] || install -Dm600 config.example.toml ~/.config/altctl/config.toml
~/.local/bin/altctl --version
```

When `gh` is signed in, this also proves that GitHub built the archive from this repository:

```sh
gh attestation verify ../altctl-x86_64-linux.tar.gz --repo Austinsuyoyo/altctl
```

If `altctl` is not found by its name, `~/.local/bin` is not in `PATH`. Tell the user how to add it for their shell.

## 4. Write the config

Ask the user:

1. Which accounts do you have, and of which agent? For Copilot CLI it is the GitHub login, not an email.
2. How much of each account may altctl use? The defaults are in the file.
3. Which account shall altctl wait on when all are at their caps? That is the `fallback`, one for each agent.
4. What are your time zone and your working hours?

Then change `~/.config/altctl/config.toml`. Its comments explain every key. Replace all accounts that end in
`example.com`. Keep `redeem = false` unless the user wants altctl to spend saved resets, which cannot be undone.

Only for Copilot CLI: its login must be in a file. Tell the user that its token is readable there from then on. If they
agree, put `"storeTokenPlaintext": true` into `~/.copilot/settings.json`, and ask them to run `copilot login`.

## 5. The user signs in

The account that each agent uses now is already known. For every other account, ask the user to run one of these in a
terminal of their own, and to open the link in a private window:

```sh
altctl login claude        # or: codex, copilot, agy
```

Wait until they say that it is done. Then look at the result:

```sh
altctl status
```

## 6. Try it without changing anything

```sh
timeout 20 altctl run --dry-run        # ends by itself after 20 seconds
altctl why
```

Exit code 124 is right here. Explain to the user which account altctl would use now, and why.

## 7. Ask, then start it

Ask: "Shall altctl run from now on and switch by these rules?" Wait for the answer.

```sh
systemctl --user enable --now altctl
systemctl --user is-active altctl      # must say: active
```

Then tell the user:

- `altctl watch` shows all accounts.
- Open sessions of Claude Code and Copilot CLI use a new account at once. Codex and `agy` need a restart.
- `systemctl --user disable --now altctl` stops it. The README says how to remove it.

## Update

Do step 3 again. It keeps the config. Then run `systemctl --user restart altctl`.
