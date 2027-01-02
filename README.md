<p align="center"><img src="docs/pictures/hero.png" alt="altctl: your agent keeps going when an account is used up"></p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-22d3ee?style=flat-square" alt="License: MIT"></a>
  <img src="https://img.shields.io/badge/Linux-x86__64%20%C2%B7%20systemd-22d3ee?style=flat-square" alt="Linux on x86_64 with systemd">
  <a href="https://github.com/Austinsuyoyo/altctl/releases"><img src="https://img.shields.io/github/v/release/Austinsuyoyo/altctl?style=flat-square&color=22d3ee" alt="Latest release"></a>
</p>

<p align="center"><b>English</b> · <a href="README.zh-TW.md">繁體中文</a></p>

**When an account of your AI agent reaches the cap that you set, altctl moves to the next one.**

<p align="center"><img src="docs/pictures/switch.gif" alt="Claude Code beside altctl watch. The account team reaches its cap, altctl moves to work, and the same session answers the next question"></p>
<p align="center"><sub>The real Claude Code and the real altctl. The accounts and the answers are made up.</sub></p>

| | After a switch | |
|---|---|---|
| **Claude Code** | open sessions keep going | |
| **Codex** | restart it | |
| **Copilot CLI** | open sessions keep going | tested only with a stand-in for its server; its login must be in a file, not in the keyring |
| **Antigravity CLI** (`agy`) | restart it | does not work with a desktop keyring |

Your logins stay on your computer. altctl has no server and no telemetry.

> [!WARNING]
> A tool like this goes against the terms of Claude, Codex and `agy`, and a provider can close your account. Read the [terms](#terms) first.

## Install

**Let your AI agent do it.** Paste this into Claude Code, Codex or another agent:

```text
Install altctl for me. Follow https://raw.githubusercontent.com/Austinsuyoyo/altctl/main/docs/install-with-ai.md
step by step. Say what each step does before you do it. Never read or show my logins.
```

It asks you before it installs, and again before altctl starts. You sign in to your accounts yourself.

**Or do it by hand:**

```sh
curl -fL https://github.com/Austinsuyoyo/altctl/releases/latest/download/altctl-x86_64-linux.tar.gz | tar xz
cd altctl-x86_64-linux
install -Dm755 altctl -t ~/.local/bin
install -Dm600 config.example.toml ~/.config/altctl/config.toml    # first time only; write your accounts into it
install -Dm644 altctl.service -t ~/.config/systemd/user
```

```sh
altctl login claude                     # once for each extra account; codex, copilot and agy work too
altctl run --dry-run                    # only says what it would do; Ctrl+C ends it
systemctl --user enable --now altctl    # starts it now and at every login
```

<sub>**Needs** Linux with systemd on x86_64, and the agents from their own installers. For Copilot CLI, first put `"storeTokenPlaintext": true` into `~/.copilot/settings.json` and run `copilot login`: its token is in a readable file from then on.</sub>

<details>
<summary><b>Check the download, or build it yourself</b></summary>

GitHub builds every [release](https://github.com/Austinsuyoyo/altctl/releases) from this repository and signs it:

```sh
curl -fLO https://github.com/Austinsuyoyo/altctl/releases/latest/download/altctl-x86_64-linux.tar.gz
gh attestation verify altctl-x86_64-linux.tar.gz --repo Austinsuyoyo/altctl
```

With [Rust](https://rustup.rs), these lines take the place of the first three above:

```sh
git clone https://github.com/Austinsuyoyo/altctl && cd altctl
cargo install --path . --root ~/.local --locked
```
</details>

## One entry for each account

<p align="center"><img src="docs/pictures/platforms.png" alt="Three entries of the config with the same email and another platform, and the three accounts in altctl watch that they are for"></p>

## Your caps, by day and by hour

<p align="center"><img src="docs/pictures/config.png" alt="The lines of config.toml on the left, and the limits that they set on the right"></p>

<details>
<summary><b>A whole week with four accounts</b></summary>

<p align="center"><img src="docs/pictures/week.png" alt="Seven days of four accounts: how much altctl may use, how much it used, and when it worked with each account"></p>
<p align="center"><sub>Calculated with the real rules for a made-up week, by <a href="examples/week.rs">examples/week.rs</a>.</sub></p>
</details>

<details>
<summary><b>A small config to start with</b></summary>

```toml
timezone = "Europe/Berlin"

[work]
days = ["mon", "tue", "wed", "thu", "fri"]
start = "09:00"
end = "18:00"

[default]              # for every account without an entry
five_hour = 97         # percent of the 5h limit
five_hour_work = 40    # the same, while these 5 hours reach into working hours
weekly = 20            # percent of the longest limit: 7d, or 30d
steps = [{ from = "-1d", five_hour_work = 97, weekly = 100 }]    # the last day before the reset
redeem = false         # true: uses a saved reset by itself, which cannot be undone

[[accounts]]
email = "me@example.com"
fallback = true        # where to wait when all are at their caps
five_hour_work = 97
weekly = 100

[[accounts]]
platform = "codex"     # the same email, but the account of Codex
email = "me@example.com"
weekly = 80
```

If an agent has only one account and you wrote no entry for it, no cap applies: there is no other account to move to. altctl reads the file again every minute. After a mistake in it, the last good rules stay in force. [`config.example.toml`](config.example.toml) explains every key.
</details>

## One screen

<p align="center"><img src="docs/pictures/watch.png" width="680" alt="altctl watch with several accounts of Claude Code, Codex, Copilot CLI and agy"></p>

<details>
<summary><b>On a phone, in half a window, and the settings page</b></summary>

<p align="center"><img src="docs/pictures/widths.png" width="720" alt="altctl watch in a wide window, in a half window and on a phone"></p>
<p align="center"><img src="docs/pictures/settings.png" width="760" alt="The settings of altctl watch, the question before a saved reset is used, and the output of altctl why"></p>

`Full` is a saved limit reset that a provider sometimes gives away. altctl uses it by itself when 7d is at 100% and your cap is 100% too. It does so with `redeem = true`, and also when your config has no `redeem` line. `redeem = false` turns it off.
</details>

Do you use [Orca](https://github.com/stablyai/orca)? [`orca/`](orca/README.md) is a side panel for it that shows the accounts and changes their caps. It is in Traditional Chinese.

## How it works

<p align="center"><img src="docs/pictures/how.png" alt="What happens at a cap: open sessions of Claude Code and Copilot CLI keep going, Codex and agy use the next account when they start again. The logins stay on your computer and go only to their own provider"></p>

> [!IMPORTANT]
> A switch affects **every** project: all open sessions of Claude Code and Copilot CLI, and every new start of Codex and `agy`. If your employer's code must not go through your private account, do not give altctl both accounts.

<details>
<summary><b>What is tested, and what can still go wrong</b></summary>

- The tests stop altctl at every step of a switch of Claude Code and Codex. For Claude Code they also fill the disk and make the server slow. After that, every login must still work.
- After an update of Claude Code, Codex or `agy`, altctl first tries the new version out with made-up accounts. If that fails, it does not switch. Without `python3`, `openssl`, `unshare` or `ip` it cannot try the new version, and switches as usual.
- Signing in to a second account was tested only with made-up accounts.
- If the network or the computer goes down at the moment a login is renewed, you may have to sign in to that account again.
- altctl reads the usage every 1 to 10 minutes, so an account can end a little over its cap. The provider stops an account at 100%, so altctl leaves it at 99% when another account has room.
</details>

## Commands

| | |
|---|---|
| `altctl watch` | all accounts, live |
| `altctl why` | why this account |
| `altctl login <agent>` | add an account |
| `altctl switch <name>` | use this one until it is used up |
| `altctl release` | let the rules choose again |
| `altctl remove <name>` | forget its login |
| `altctl set <name>` | change its caps, for another program |

Leave a word out, and altctl lists what you can write:

```console
$ altctl switch work
altctl: "work" is more than one account. Which one?
  altctl switch claude work
  altctl switch codex work    active
  altctl switch agy work      active
```

<details>
<summary><b>For another program, such as a panel</b></summary>

```sh
altctl status --json                                   # everything, from the files alone: fast, and without any login
echo '{"weekly": 80}' | altctl set claude work         # writes config.toml and keeps your comments
echo '{"weekly": 100}' | altctl set claude work --until-reset    # only until its week ends; config.toml stays as it is
altctl revert claude work                              # ends that sooner
altctl undo                                            # takes the last change back
```

`set` takes any of `five_hour`, `five_hour_work`, `weekly`, `steps`, `auto` and `fallback`. With `--dry-run` it only says what would follow. With `--revision`, the one from `status --json`, it refuses when somebody else changed the rules since. The [design](docs/design.md) says more, in Chinese.
</details>

## Terms

altctl moves only between accounts that you signed in to on your own computer. This is what the providers say about it:

| | |
|---|---|
| **Claude** | [Developers](https://code.claude.com/docs/en/legal-and-compliance) "may not collect, store, or intermediate Claude.ai credentials". altctl stores them, on your computer. |
| **Codex** | You may not "[circumvent any rate limits or restrictions](https://openai.com/policies/row-terms-of-use/)". |
| **agy** | [No other software](https://antigravity.google/terms) may use its login, and nobody may share or pool usage. |
| **Copilot CLI** | "[No more than one free Account](https://docs.github.com/en/site-policy/github-terms/github-terms-of-service)" for each person. |
| **Accounts of others** | The consumer terms of [Anthropic](https://www.anthropic.com/legal/consumer-terms) and [OpenAI](https://openai.com/policies/row-terms-of-use/) forbid shared accounts. Business plans have their own terms. |
| **No public API** | altctl calls endpoints meant for the agents, and renews logins with their client IDs. When it asks for saved resets, it identifies itself as Claude Code. |

altctl is not affiliated with Anthropic, OpenAI, GitHub or Google.

## More

<details>
<summary><b>Remove altctl</b></summary>

Each agent stays on the account that it uses at that moment. The last line deletes the logins of all other accounts. Copilot CLI keeps its own copy of them, so first run `altctl remove copilot <name>` for each of the others.

```sh
systemctl --user disable --now altctl
rm ~/.config/systemd/user/altctl.service ~/.local/bin/altctl
rm -r ~/.config/altctl ~/.local/state/altctl ~/.local/share/altctl
```
</details>

`cargo test` needs no real account. To add an agent, write one file in [`src/platform`](src/platform) and list it in [`src/platform.rs`](src/platform.rs). In Chinese: [design](docs/design.md), and notes about [Claude Code](docs/claude-code-login.md), [Codex](docs/codex-login.md), [Copilot CLI](docs/copilot-login.md) and [`agy`](docs/agy-login.md).

[MIT](LICENSE)
