<p align="center"><img src="docs/pictures/hero.zh.png" alt="altctl：帳號的額度用完了，agent 照樣繼續"></p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-22d3ee?style=flat-square" alt="授權：MIT"></a>
  <img src="https://img.shields.io/badge/Linux-x86__64%20%C2%B7%20systemd-22d3ee?style=flat-square" alt="有 systemd 的 x86_64 Linux">
  <a href="https://github.com/Austinsuyoyo/altctl/releases"><img src="https://img.shields.io/github/v/release/Austinsuyoyo/altctl?style=flat-square&color=22d3ee" alt="最新版本"></a>
</p>

<p align="center"><a href="README.md">English</a> · <b>繁體中文</b></p>

**AI agent 的帳號到了你設的上限，altctl 就換到下一個。**

<p align="center"><img src="docs/pictures/switch.zh.gif" alt="Claude Code 和 altctl watch 並排。team 到上限，altctl 換到 work，同一個 session 回答下一個問題"></p>
<p align="center"><sub>畫面是真的 Claude Code 和真的 altctl。帳號和回答是假的。</sub></p>

| | 切換之後 | |
|---|---|---|
| **Claude Code** | 開著的 session 直接繼續 | |
| **Codex** | 要重開 | |
| **Copilot CLI** | 開著的 session 直接繼續 | 只用假的伺服器測過。登入資料要存成檔案，不能放在 keyring |
| **Antigravity CLI**（`agy`） | 要重開 | 桌面有 keyring 時不能用 |

登入資料只留在你的電腦。altctl 沒有伺服器，也不收集資料。

> [!WARNING]
> 這類工具違反 Claude、Codex 和 `agy` 的條款，服務商可以停用你的帳號。請先看[條款](#條款)。

## 安裝

**請 AI agent 幫你裝。** 把這段貼給 Claude Code、Codex 或其他 agent：

```text
請幫我安裝 altctl。照 https://raw.githubusercontent.com/Austinsuyoyo/altctl/main/docs/install-with-ai.md
一步一步做，每一步先說明再執行。不要讀取或顯示我的登入資料。
```

它在安裝前會問你一次，啟動 altctl 前再問一次。登入帳號由你自己來。

**或自己動手：**

```sh
curl -fL https://github.com/Austinsuyoyo/altctl/releases/latest/download/altctl-x86_64-linux.tar.gz | tar xz
cd altctl-x86_64-linux
install -Dm755 altctl -t ~/.local/bin
install -Dm600 config.example.toml ~/.config/altctl/config.toml    # 只有第一次要做，然後寫上你的帳號
install -Dm644 altctl.service -t ~/.config/systemd/user
```

```sh
altctl login claude                     # 每多一個帳號做一次，也可以是 codex、copilot、agy
altctl run --dry-run                    # 只說明會怎麼做，按 Ctrl+C 結束
systemctl --user enable --now altctl    # 現在啟動，以後登入時也自動啟動
```

<sub>**需要**：有 systemd 的 x86_64 Linux，以及用官方安裝程式裝的 agent。要用 Copilot CLI 時，先在 `~/.copilot/settings.json` 寫上 `"storeTokenPlaintext": true`，再執行 `copilot login`。之後它的 token 會存成可以直接讀的檔案。</sub>

<details>
<summary><b>驗證下載的檔案，或自己編譯</b></summary>

每個 [Release](https://github.com/Austinsuyoyo/altctl/releases) 都由 GitHub 從這個倉庫編譯並簽章：

```sh
curl -fLO https://github.com/Austinsuyoyo/altctl/releases/latest/download/altctl-x86_64-linux.tar.gz
gh attestation verify altctl-x86_64-linux.tar.gz --repo Austinsuyoyo/altctl
```

有 [Rust](https://rustup.rs) 時，用這兩行代替上面的前三行：

```sh
git clone https://github.com/Austinsuyoyo/altctl && cd altctl
cargo install --path . --root ~/.local --locked
```
</details>

## 每個帳號寫一段設定

<p align="center"><img src="docs/pictures/platforms.zh.png" alt="同一個 email 寫三段設定，platform 各不相同，對應 altctl watch 裡的三個帳號"></p>

## 上限可以依日子和時段不同

<p align="center"><img src="docs/pictures/config.zh.png" alt="左邊是 config.toml 的內容，右邊是它設定的上限"></p>

<details>
<summary><b>四個帳號的完整一週</b></summary>

<p align="center"><img src="docs/pictures/week.zh.png" alt="四個帳號的七天：altctl 可以用多少、用了多少、何時用哪個帳號"></p>
<p align="center"><sub>用真的規則算出來，工作量是假設的。程式是 <a href="examples/week.rs">examples/week.rs</a>。</sub></p>
</details>

<details>
<summary><b>可以直接拿來改的設定檔</b></summary>

```toml
timezone = "Asia/Taipei"

[work]
days = ["mon", "tue", "wed", "thu", "fri"]
start = "09:00"
end = "18:00"

[default]              # 沒有寫到的帳號都用這一組
five_hour = 97         # 5h 額度的百分比
five_hour_work = 40    # 同上，這 5 小時碰到上班時間時
weekly = 20            # 最長那個額度的百分比：7d 或 30d
steps = [{ from = "-1d", five_hour_work = 97, weekly = 100 }]    # 重置前的最後一天
redeem = false         # true：自動用掉服務商送的重置，不能復原

[[accounts]]
email = "me@example.com"
fallback = true        # 全部到上限時，停在這個帳號
five_hour_work = 97
weekly = 100

[[accounts]]
platform = "codex"     # 同一個 email，但這是 Codex 的帳號
email = "me@example.com"
weekly = 80
```

某個 agent 只有一個帳號，你也沒幫它寫設定時，不套用上限，因為沒有別的帳號可以換。altctl 每分鐘重讀一次這個檔案。檔案寫錯時，沿用上一次正確的規則。每個設定的說明在 [`config.example.toml`](config.example.toml)，內容是英文。
</details>

## 一個畫面看完

<p align="center"><img src="docs/pictures/watch.png" width="680" alt="altctl watch 顯示 Claude Code、Codex、Copilot CLI 和 agy 的多個帳號"></p>

<details>
<summary><b>手機、半個視窗，和設定頁</b></summary>

<p align="center"><img src="docs/pictures/widths.zh.png" width="720" alt="altctl watch 在寬視窗、半個視窗和手機上的樣子"></p>
<p align="center"><img src="docs/pictures/settings.png" width="760" alt="altctl watch 的設定頁、使用送的重置前的確認，和 altctl why 的輸出"></p>

`Full` 是服務商有時會送的額度重置。7d 到 100%，而且你的上限也是 100% 時，altctl 會自動用掉它。設定檔寫 `redeem = true` 或沒寫這一行，都是這樣。寫 `redeem = false` 就關掉。
</details>

你用 [Orca](https://github.com/stablyai/orca) 嗎？[`orca/`](orca/README.md) 是它的側邊面板，可以看帳號、改上限。

## 運作方式

<p align="center"><img src="docs/pictures/how.zh.png" alt="到上限時：Claude Code 和 Copilot CLI 開著的 session 直接繼續，Codex 和 agy 下次啟動才用新帳號。登入只留在你的電腦，只送給原本的服務商"></p>

> [!IMPORTANT]
> 切換會影響**所有**專案：Claude Code 和 Copilot CLI 開著的 session 全部換帳號，Codex 和 `agy` 之後每次啟動都用新帳號。公司的程式碼如果不能經過你的私人帳號，就不要把兩個帳號都交給 altctl。

<details>
<summary><b>測過什麼，還有什麼可能出錯</b></summary>

- 測試會在 Claude Code 和 Codex 切換的每一步中斷 altctl。Claude Code 還會測塞滿磁碟和伺服器變慢。做完之後，每個登入都還要能用。
- Claude Code、Codex 或 `agy` 更新後，altctl 先用假帳號試新版本，沒通過就不切換。少了 `python3`、`openssl`、`unshare` 或 `ip` 時沒辦法試，altctl 會照常切換。
- 登入第二個帳號，只用假帳號測過。
- 更新登入的那一刻斷網或當機，那個帳號可能要重新登入。
- altctl 每 1 到 10 分鐘讀一次用量，所以可能稍微超過上限。用到 100% 時服務商會停掉帳號，所以別的帳號還有額度時，altctl 在 99% 就先換。
</details>

## 指令

| | |
|---|---|
| `altctl watch` | 所有帳號，持續更新 |
| `altctl why` | 為什麼用這個帳號 |
| `altctl login <agent>` | 新增帳號 |
| `altctl switch <名稱>` | 換到這個帳號，用到額度用完 |
| `altctl release` | 讓規則重新決定 |
| `altctl remove <名稱>` | 刪除這個帳號的登入 |
| `altctl set <名稱>` | 改這個帳號的上限，給其他程式用 |

指令沒寫完整時，altctl 會列出可用的寫法：

```console
$ altctl switch work
altctl: "work" is more than one account. Which one?
  altctl switch claude work
  altctl switch codex work    active
  altctl switch agy work      active
```

<details>
<summary><b>給其他程式用，例如面板</b></summary>

```sh
altctl status --json                                   # 全部的狀態。只讀檔案，很快，不含任何登入
echo '{"weekly": 80}' | altctl set claude work         # 改 config.toml，保留你的註解
echo '{"weekly": 100}' | altctl set claude work --until-reset    # 只到這週重置，config.toml 不動
altctl revert claude work                              # 提早結束
altctl undo                                            # 復原上一次修改
```

`set` 接受 `five_hour`、`five_hour_work`、`weekly`、`steps`、`auto`、`fallback` 的任何幾項。加上 `--dry-run` 時只說結果，不寫檔。加上 `status --json` 給的 `--revision` 時，別人改過規則就會拒絕。細節在[設計](docs/design.md)。
</details>

## 條款

altctl 只在你自己電腦上登入過的帳號之間切換。服務商的規定是這樣寫的：

| | |
|---|---|
| **Claude** | [開發者](https://code.claude.com/docs/en/legal-and-compliance)「may not collect, store, or intermediate Claude.ai credentials」（不可收集、保存或轉手登入憑證）。altctl 會保存它們，存在你的電腦。 |
| **Codex** | 不可「[circumvent any rate limits or restrictions](https://openai.com/policies/row-terms-of-use/)」（規避用量限制）。 |
| **agy** | [其他軟體](https://antigravity.google/terms)不可使用它的登入，也不可多人共用或集中使用額度。 |
| **Copilot CLI** | [一個人只能有一個免費的 GitHub 帳號](https://docs.github.com/en/site-policy/github-terms/github-terms-of-service)。 |
| **別人的帳號** | [Anthropic](https://www.anthropic.com/legal/consumer-terms) 和 [OpenAI](https://openai.com/policies/row-terms-of-use/) 的個人條款都禁止共用帳號。商業方案有另外的條款。 |
| **不是公開的 API** | altctl 連的是服務商給 agent 用的網址，並用 agent 的 client ID 更新登入。查詢送的重置時，altctl 以 Claude Code 的名義連線。 |

altctl 和 Anthropic、OpenAI、GitHub、Google 沒有關係。

## 其他

<details>
<summary><b>移除 altctl</b></summary>

agent 會留在當時使用中的帳號。最後一行會刪除其他帳號的登入。Copilot CLI 自己也存了一份，所以要先對其他每個帳號執行 `altctl remove copilot <名稱>`。

```sh
systemctl --user disable --now altctl
rm ~/.config/systemd/user/altctl.service ~/.local/bin/altctl
rm -r ~/.config/altctl ~/.local/state/altctl ~/.local/share/altctl
```
</details>

`cargo test` 不需要真的帳號。要加一個 agent，在 [`src/platform`](src/platform) 寫一個檔案，再登記到 [`src/platform.rs`](src/platform.rs)。文件：[設計](docs/design.md)，以及 [Claude Code](docs/claude-code-login.md)、[Codex](docs/codex-login.md)、[Copilot CLI](docs/copilot-login.md) 和 [`agy`](docs/agy-login.md) 的筆記。

[MIT](LICENSE)
