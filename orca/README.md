# altctl in Orca

A side panel for the [Orca](https://github.com/stablyai/orca) desktop app that shows your accounts and changes their caps. It is in Traditional Chinese.

> [!WARNING]
> altctl goes against the terms of some providers, with or without this panel. Read the [terms](../README.md#terms) first.

- **All accounts**: how much of each limit is used, where its cap is, and who comes next.
- **One account**: its week as a picture. Drag a line or type a number. A change lasts, or ends with the week.
- **Before you save**, it says which account would be used then. altctl answers that, so the panel has no rules of its own.
- **The status bar** has the account of Claude Code with its 5h and 7d. A press on it shows the panel.

## Install

It needs [altctl](../README.md#install) 0.17.0 or later, and Orca 1.4.248 or later.

1. Copy the folder. With Orca on Windows and altctl in WSL, run this in a clone of altctl in WSL:

   ```sh
   to=/mnt/c/Users/<you>/altctl-orca
   mkdir -p "$to" && git archive HEAD:orca | tar -x -C "$to"
   ```

   On Linux, any other folder does.
2. In Orca, open **Settings → Plugins** and click **Turn on plugins**.
3. Click **Development folders…** and add the folder.
4. Review the plugin and enable it. It runs a program on your computer, so Orca asks.

For an update, do step 1 again and press **Restart** at the plugin.

altctl is expected at `~/.local/bin/altctl`, in WSL in the default distribution. The settings of the plugin change both.

## What it can do

It runs only these, with checked arguments and without a shell: `altctl status --json`, `set`, `revert`, `undo`, `switch`, `release`, `--version`, `systemctl --user restart altctl.service`, and Orca's own program to show the panel. In Windows they run through `wsl.exe --exec`. It never sees a login or a token, and has no network. The only capability that it asks for is to read its own settings.

## Limits

- It asks altctl every 10 seconds while it is open, and once a minute for the status bar. On Windows that keeps WSL running.
- For a new login it shows the command. You run it in a terminal.
- When an open Codex still uses the account of before, it says so. It restarts nothing.
- A limit of a month has one cap here. Its steps stay in `config.toml`.
- It needs the desktop app: in a browser, Orca loads no TypeScript.
- A press on the status bar works only when the plugin was added as a folder.

## Change it

Orca loads the files as they are; there is no build step.

```sh
npm install && orca plugin types .    # types only
npx tsc -p .
cargo build && CHROME=/usr/bin/google-chrome npm test    # in a browser without a window, with the real altctl and made-up accounts
node test/page.ts                     # the page with made-up accounts, for your own browser
orca plugin validate . && orca plugin check .
```

Delete `node_modules` before `orca plugin inspect`: it allows no links in a plugin.
