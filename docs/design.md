# altctl 設計

## 原則

1. **一個 token 只有一份有效。** 使用中帳號的 token 以原本程式的檔案為準，其他帳號以 altctl 的保管區為準。
2. **使用中帳號的 token 由原本的程式更新，altctl 不碰。** altctl 只更新閒置帳號。
3. **不認識的登入不丟掉。** 先存起來，再做別的事。
4. **平台只回答問題，流程只寫一次。** 規則是純函式，不知道 Claude 或 Codex。
5. **不呼叫其他切換工具。** 帳號只用 `altctl login` 新增，不影響使用中的帳號。

原則 1 不支援「同一個帳號同時給兩個設定目錄用」。這是刻意的取捨，它省掉大部分的對帳程式。要在另一個終端機同時用另一個帳號時，用官方的 `CLAUDE_CONFIG_DIR`，那個帳號不要放進 altctl。

## 結構

| 模組 | 工作 |
|---|---|
| `platform` | `Platform` 和 `Switching` 介面，和平台的登記表 `ALL` |
| `platform/claude`、`codex`、`copilot`、`agy` | 每個平台一個檔案。只放它自己的部分 |
| `logins`、`store` | 登入的共用流程：讀取、備份、更新、切換、登入、刪除。保管區負責安全寫檔 |
| `engine` | 一個平台的一輪：讀用量、兌換、決策、切換 |
| `policy` | 上限、一週的分段、排序。輸入時間、帳號和設定，輸出決策 |
| `readings`、`grants`、`lab` | 用量的紀錄、兌換的紀錄、新版本的檢查 |
| `edit` | 改 `config.toml` 的文字，其他內容和註解不動 |
| `change`、`temporary` | 給面板用的修改：版本檢查、復原、暫時上限 |
| `status` | `altctl status --json` 的內容 |
| `program`、`server` | 執行別的程式和連伺服器。兩種都有時間上限 |
| `picture`、`screen`、`panel`、`watch` | 畫面。每個平台一區 |
| `main` | 指令，和每分鐘跑一次的迴圈 |

### 加一個平台

1. 新增 `src/platform/xxx.rs`，實作 `Platform`。這樣就有用量和畫面。
2. 要切換帳號時，再實作 `Switching`，並讓 `switching` 回傳它。這樣就有 `altctl login xxx` 等指令、保管區和 token 更新。
3. 在 `src/platform.rs` 加上 `pub mod xxx;`，並登記到 `ALL`。

不用改其他檔案。`Platform` 一定要回答的問題：

| 方法 | 回答什麼 |
|---|---|
| `key`、`program` | 指令和資料夾用的名字，畫面上的名字 |
| `switching` | 怎麼切換帳號。`None` 代表只顯示用量 |
| `live`、`about` | 現在的登入，和它說自己是誰、何時到期 |
| `usage` | 怎麼讀用量 |

`Switching` 一定要回答的問題：

| 方法 | 回答什麼 |
|---|---|
| `follows` | 切換後，開著的程式會不會跟著換帳號 |
| `write`、`hold_still` | 怎麼換掉登入，和換的時候怎麼讓原本的程式不要動 |
| `sign_in`、`signed_in` | 怎麼在另一個資料夾執行官方的登入，和登入後怎麼讀 |
| `renew` | 怎麼更新 token |

有預設值、需要時才寫的：

- `Platform`：`renews_when_asked`（問用量時，程式會自己更新使用中的登入）、`misnamed`（設定檔的 `email` 寫成別的東西）、`resets`（送的額度重置）。
- `Switching`：`fresh`（多早更新閒置的 token）、`forget`（從程式的檔案拿掉閒置的登入）、`mend`（修復當機留下的檔案）、`left_behind`（有沒有開著的程式還在用舊帳號）、`trial`（新版本的檢查）。

規則：

- 只顯示用量的平台沒有保管區，指令和設定檔都不接受它。現在沒有這種平台，`tests/platform.rs` 用假的平台測。
- `follows` 是 false 時，切換從下一次啟動生效。altctl 記下切換的時間。有更早啟動的程式還開著時，`status` 和 `watch` 顯示要重開它。
- 平台只有一個帳號，而且設定檔沒有寫它時，不套用上限。沒有地方可以換，上限只會誤導人。
- 重置時間相同的帳號之間不切換。換了沒有好處，還可能要重開程式。
- 用量是任意長度的上限清單。不到一天的算短的，用 `five_hour` 和 `five_hour_work`。一天以上的算長的，用 `weekly` 和 `steps`。長的不只一個時，以最長的重置時間排序。
- 一個平台出錯時，其他平台照常執行。每個平台有自己的鎖。
- 現在的平台：`claude`、`codex`、`copilot`（長上限是月配額）、`agy`。四個都依規則切換。開著的 `codex` 和 `agy` 不會跟著換。

## 檔案

| 檔案 | 內容 |
|---|---|
| `~/.claude/.credentials.json` | Claude Code 使用中的 token。只換 `claudeAiOauth`，保留 `mcpOAuth` |
| `~/.claude.json` | 只換 `oauthAccount`，保留其他欄位 |
| `~/.codex/auth.json` | Codex 使用中的登入，整個檔案一起換 |
| `~/.copilot/config.json` | Copilot CLI 使用中的登入（`authTokens`、`loggedInUsers`、`lastLoggedInUser`）。只換這些欄位。切換時保留別的帳號的 token，`altctl remove` 才拿掉它 |
| `~/.copilot/settings.json` | `storeTokenPlaintext = true` 時 Copilot CLI 把 token 存在 `config.json`；預設在系統 keyring。altctl 只支援明文 |
| `~/.gemini/antigravity-cli/antigravity-oauth-token-unified` | `agy` 使用中的登入。旁邊的空檔 `…-session` 一起寫 |
| `~/.local/share/altctl/<平台>/<帳號>.json` | 閒置帳號的登入，權限 0600。Claude 的帳號是 `<accountUuid>.<organizationUuid>` |
| `~/.local/state/altctl/<平台>/` | 冷卻和 hold（`state.json`）、用量、兌換紀錄、檢查結果、決策紀錄 |
| `~/.local/state/altctl/<平台>/temporary.json` | 暫時上限 |
| `~/.local/state/altctl/` | `undo.json`（上一次修改前的規則）、`round.json`（`run` 上一輪的時間）、`run.lock`、`config.lock` |
| `~/.config/altctl/config.toml` | 規則和帳號對應 |

`claudeAiOauth` 裡有 `accountUuid` 和 `organizationUuid`，所以不用連線就知道 token 是誰的。兩個一起當作帳號的識別，因為同一個人可以在兩個組織各有一個 seat。

保管區不可以複製到另一台電腦。refresh token 只能用一次，兩台共用會讓其中一台失效。每台電腦各自登入。

## 切換 Claude Code

共用的順序在 `logins::install`：先檢查新版本，再讓程式不要動，備份現在的登入，最後寫入新的。下面是 Claude Code 的細節，Codex 的在 [`codex-login.md`](codex-login.md)。

1. 拿 altctl 自己的鎖，再拿 Claude Code 的鎖。順序在 [`claude-code-login.md`](claude-code-login.md)。
2. 讀使用中的 token，依帳號存回保管區。不認識的帳號存成新的一筆。token 是空字串時不存，並標成要重新登入。
3. 把目標的 `claudeAiOauth` 寫進 `.credentials.json`。
4. 把目標的 `oauthAccount` 寫進 `~/.claude.json`。
5. 放開鎖。

- 沒試過的 Claude Code 版本，不切換。見「Claude Code 更新」。
- 每次寫檔都是：寫暫存檔、`fsync`、改名、`fsync` 目錄。
- 拿著鎖的時候不連網路。
- 中途當機時，下次啟動以 `.credentials.json` 裡的 `accountUuid` 為準。保管區裡同一個帳號的那份當作舊的，不使用。
- 四個鎖一次全拿。有一個拿不到就全部放開再試，最多等 5 秒，然後放棄這一輪。
- 鎖超過 2 分鐘沒有更新時間時，當作沒人用。
- `altctl run` 每一輪都把使用中的 token 備份到保管區。使用者在 Claude Code 裡 `/login` 換帳號時，舊的登入不會消失。

## 新增帳號

`altctl login <平台>` 的步驟，每個平台都一樣。沒寫平台是錯誤，免得登入到別的平台：

1. 建立一個暫時的設定目錄，權限 0700。
2. 用 `CLAUDE_CONFIG_DIR` 或 `CODEX_HOME` 指到這個目錄，執行官方的登入畫面。使用中的帳號不受影響。
3. 把登入結果收進保管區，刪除暫時的目錄。
4. 登入的帳號剛好是使用中的帳號時，走「切換」的流程換上新 token。

- 登入失敗或取消時，只刪除暫時的目錄。
- 登入畫面不自己寫。登入網址的參數經過編碼，官方改版時自己寫的會壞。
- 測試用假的登入程式，確認使用中帳號的兩個檔案完全沒變。

## 刪除帳號

`altctl remove <帳號>` 刪掉保管區裡那個帳號的登入。

- 使用中的帳號不能刪。它的登入在原本程式的檔案裡，下一輪又會存回保管區。先切到別的帳號。
- 刪除前先收完中斷的登入，否則下一輪會把它加回來。
- Copilot CLI 的 `config.json` 留著所有帳號的 token，所以也從那裡拿掉。
- 只刪這台電腦上的登入，不通知伺服器。要再用時執行 `altctl login <平台>`。
- 設定檔裡的規則和 `grants.json` 的兌換紀錄留著，重新登入後照樣有效。

`remove` 和 `switch` 接受 email、`@` 前面的部分，或帳號識別。同一個 email 有兩個組織的 seat 時，要用帳號識別。

## 更新閒置帳號的 token

- access token 快到期，而且需要讀用量時才更新。
- 請求最多等 30 秒。新 token 先寫進保管區，再使用。
- 送出請求前，先確認保管區寫得進去。磁碟滿了就不送出。
- 沒收到回應時，不知道伺服器有沒有換掉舊 token。這時用舊 token 再試一次。
- 伺服器回 `invalid_grant` 時，標成要重新登入，不再重試。
- 登入本身也有期限（`refreshTokenExpiresAt`）。更新 token 不會延長它。`status` 和 `watch` 一直顯示剩多久，例如 `login 28d`，剩 3 天時變黃色。完整日期在 `watch` 的設定頁。

## 用量

- 來源：Claude Code `GET /api/oauth/usage`、Codex `GET /wham/usage`、Copilot CLI `GET /copilot_internal/user`、`agy usage --json`。重置時間四捨五入到分鐘，因為 API 每次回的值差不到一秒，會影響排序。
- 使用中的帳號 3 分鐘讀一次。5h 離上限 10 個百分點以內，或 7d 離上限 2 個百分點以內時，1 分鐘讀一次。
- 閒置帳號 10 分鐘讀一次。
- 遇到 429 時照 `Retry-After` 等。沒有這個值就從 5 分鐘開始加倍，最多 30 分鐘。
- 讀不到時沿用 15 分鐘內的舊值。超過 15 分鐘時，不是 `fallback` 的帳號當作不合格。

## 程式更新

Claude Code 幾乎每天自動更新。鎖定規則一變，切換就可能弄丟 token。

- `altctl run` 看到新版本時，先跑 `tests/lab/` 裡那個平台的檢查：`claude_code.py` 約 15 秒，`codex.py` 約 5 秒，`agy.py` 約 30 秒。失敗的項目會單獨再試一次。
- 通過：照常切換。
- 沒通過：不碰那個程式的任何檔案，也不切換。閒置帳號的 token 照常更新，所以登入不會失效。`status` 和 `watch` 用紅字顯示原因。
- 這台電腦跑不了實驗：照常切換，並在紀錄裡說明。
- Copilot CLI 還沒有 `tests/lab/` 的實驗，不跑這項檢查。`agy` 的檔案沒有寫版本，所以用更新的時間分辨。
- `altctl check` 重跑一次。`altctl check --accept` 表示使用者接受這個版本。

沒通過的期間，可能停在已經到上限的帳號。寧可多用一點額度，也不要弄丟登入。

## 規則

### 上限

用量大於或等於上限時，帳號不合格。

| 設定 | 上限 | 範例檔的 `[default]` |
|---|---|---|
| `five_hour` | 5h | 97% |
| `five_hour_work` | 5h，視窗碰到上班時間 | 40% |
| `weekly` | 7d | 20% |

- 上面是週重置後的上限。`steps` 可以從某個時刻起改掉它們，看「一週的分段」。
- 帳號不分類。`[default]` 是所有帳號的預設值，每個帳號可以個別改掉任何一項。
- 沒寫在設定檔的帳號全部用 `[default]`。
- 7d 是帳號的總用量，包含本人用的量。

兩個開關決定規則怎麼選這個帳號，不能同時設在一個帳號：

- `fallback = true`：沒有合格帳號時停在這裡，通常是自己的帳號。讀不到用量，或用量太舊時，也只有它能繼續用。
- `auto = false`：規則不選它，只能手動切換。

### 上班時間

- 週一到週五 09:00–18:00，加上設定檔的假日清單。
- **只要 5h 視窗和上班時間重疊，就用 `five_hour_work`。** 視窗結束時間是 `resets_at`；沒有這個值時，用現在加 5 小時。

### 一週的分段

每個帳號的一週從自己的週重置開始，到下一次週重置結束。這個時間來自用量 API，不寫在設定檔。

`steps` 把一週分成幾段。每段有 `from`，和至少一個上限（`five_hour`、`five_hour_work`、`weekly`）。

| `from` | 開始的時間 |
|---|---|
| `"reset"` | 週重置。用來代替寫在 `steps` 旁邊的上限，同一個上限不能兩邊都寫 |
| `"wed"`、`"fri 18:00"` | 那一天。兩次重置之間只會出現一次 |
| `"-1d"`、`"-2d 18:00"` | 重置日的前幾天，0 到 7 |

- 沒寫時間就是 00:00。
- 一段持續到下一段開始，最後一段到週重置結束。沒有空檔，也不會重疊。
- 沒寫的上限沿用前一段。上限可以升，也可以降。
- 寫的順序沒有影響。兩段不能有相同的 `from`。不同的寫法算出同一個時刻時，後寫的優先。
- 帳號寫了自己的 `steps` 時，`[default]` 的 `steps` 對它完全沒有作用。`steps = []` 就是整週不變。
- 有可用的 full reset grant 時，`-Nd` 的段提早一天，因為多了一倍的額度要用。
- `-Nd` 換算出來早於週重置時，從週重置開始。晚於下一次重置時，不會生效。
- 不知道週重置時間時，只用第一段。

星期幾的寫法好讀，但重置日改變時，段的先後也會改變。`[default]` 要用 `-Nd`，因為每個帳號的重置日不同。

### 選帳號

1. 合格帳號中，7d 最早重置的先用。
2. 目前帳號還合格時，也會換到排序更前面的帳號。兩次主動切換至少隔 5 分鐘，而且目標離每個上限要有 3 個百分點以上。
3. 目前帳號不合格時立刻切換，不管冷卻。
4. 目前帳號快用完時也立刻切換，但只換到離每個上限 3 個百分點以上的帳號。沒有這種帳號就留下來用完。
   - 快用完：任何一個額度到 99%。上次讀用量失敗時（例如 429），7d 從 98%、5h 從 95% 開始算。
   - 原因：伺服器在 100% 就停止服務，altctl 要到下一次讀用量才知道。遇到 429 時至少晚 5 分鐘。
   - 有 full reset 可以自動兌換的帳號，7d 不算快用完。它要到 100% 才兌換。
5. 沒有合格帳號時，切到 `fallback` 帳號。不可以停在其他帳號。
6. 手動切換會自動 hold，直到那個帳號的額度真的用完（100%）、需要重新登入，或執行 `altctl release`。到上限時不會解除，因為使用者是知道上限才選它的。`auto = false` 的帳號也一樣。快用完時也不解除，所以會停在 100%，直到下一次讀到用量。

### 兌換 reset grant

grant 是 Anthropic 送的額度重置。altctl 認得兩種，其他的不顯示：

| 種類 | 伺服器的 `clears` | 清空什麼 | 自動兌換 |
|---|---|---|---|
| full | 有 `seven_day` | 5h 和 7d | 看下面的條件 |
| Fable | 只有 `seven_day_overage_included` | Fable 的上限。`gives_back_weekly` 時，7d 也拿回 Fable 用掉的量 | 不會，只能由使用者按按鈕 |

全部條件成立才自動兌換：

1. 帳號的 7d 到 100%，而且現在的 7d 上限也是 100%。例如 `weekly = 100` 的帳號，或最後一段放寬到 100% 的帳號。
2. 設定檔的 `redeem` 沒有關掉。`auto = false` 的帳號預設是關，可以替它打開。
3. grant 現在可以用。這個答案不可以超過 5 分鐘。
4. 離週重置還有 1 小時以上。快重置時，留著比較有價值。

做法：

- 先把請求編號寫進 `grants.json`，再送出。沒收到回應時，用同一個編號再試，伺服器只算一次。最多試 3 次。
- `grants.json` 壞掉時，不兌換任何 grant。
- 每小時查一次有沒有 grant，也查不自動兌換的帳號，這樣畫面才看得到。

使用者按按鈕時：

- 打開確認畫面時，重新讀 grant 和用量。拿到新的數字之前，不能按「使用」。
- 送出前再查一次。grant 不在了，或伺服器說現在不能用，就不送出。
- 不看規則、不看用量。其他做法和自動兌換一樣：先寫編號再送出，沒收到回應時用同一個編號。
- 這是非公開的 API，而且只回應 Claude Code 的 User-Agent。它失效時，只停用兌換，不影響切換。

## 指令

| 指令 | 作用 |
|---|---|
| `altctl status [--json]` | 每個帳號的用量、上限、能不能用，印一次。`--json` 給其他程式讀 |
| `altctl why` | 為什麼用現在這個帳號 |
| `altctl watch` | 全螢幕畫面，每 5 秒更新。寬度和高度跟著視窗變。有按鈕可以兌換 grant 和改設定 |
| `altctl switch <帳號>` | 手動切換並 hold |
| `altctl release` | 解除 hold |
| `altctl login <平台>` | 新增帳號，或重新登入。不影響使用中的帳號 |
| `altctl remove <帳號>` | 刪除帳號的登入 |
| `altctl set <帳號>` | 從 stdin 讀一份 JSON，改這個帳號的上限。看「給面板用的指令」 |
| `altctl revert <帳號>` | 提早結束暫時上限 |
| `altctl undo` | 復原上一次的 `set` 或 `revert` |
| `altctl check [--accept]` | 試本機的程式，或接受沒通過的版本 |
| `altctl run [--dry-run]` | 常駐程式，由 systemd user service 執行 |

平台是 `claude`、`codex`、`copilot`、`agy`。沒有預設的平台，altctl 不猜：

- `login` 一定要寫平台。
- `switch`、`remove` 沒寫平台時，找所有平台。只有一個帳號符合就用它。
- `release` 沒寫平台時，只有一個平台固定著才解除。
- `check` 沒寫平台時，檢查每一個。
- 少寫、寫錯，或符合的不只一個時，錯誤訊息列出可以照抄的完整指令。

`altctl login codex --device-auth`、`altctl login copilot --device-code` 用代碼登入，瀏覽器可以在別的裝置。

### 給面板用的指令

`orca/` 的面板用這些指令，它自己沒有規則。每個指令在 stdout 印一個 JSON 物件，裡面有 `schema`。失敗時印 `{"schema":1,"error":{"code","message"}}`，stderr 也有同一句話，結束碼是 1。

**`altctl status --json`**

- 只讀檔案：設定、登入、用量、狀態。不問伺服器，不啟動 `agy`，也不等 `altctl run` 的鎖。所以可以每幾秒問一次。
- 值是一個一個列出來的，不把登入整個轉成 JSON。`tests/status.rs` 用隨機改壞的登入檔確認沒有 token。
- `run.alive`：`altctl run` 活著的時候一直拿著 `run.lock`。這比看上一輪的時間準，因為讀用量或檢查新版本可能要幾分鐘。
- `decision` 是 `policy::decide` 現在的答案。`next` 是 `policy::next`：同一份規則，假設使用中的帳號到了上限。
- `configured` 是設定檔的內容，`temporary` 是暫時上限。兩者都有 `caps`（重置後的上限）和 `steps`（之後的每一段）。每段有原本的 `from` 文字，和它在這一週的時刻 `at`。這週用不到，或不知道重置時間時，`at` 是 `null`。
- `from = "reset"` 的段算在 `caps` 裡，因為它只是上限的另一種寫法。

**`altctl set <平台> <帳號> [--until-reset] [--dry-run] [--revision <版本>]`**

- 從 stdin 讀 `five_hour`、`five_hour_work`、`weekly`、`steps`、`auto`、`fallback` 的任何幾項。不認識的鍵和 `null` 都是錯誤。沒寫的不變。
- `steps` 是重置後全部的段。`from` 沒變的段保留註解和文字；數量一樣時，其他的段當作移動過，也保留註解。
- `fallback: true` 在同一次寫檔裡，把同平台其他帳號的 `fallback` 改成 `false`。
- 先檢查再寫：新的文字要通過 `Config::parse`，而且結果要和要求的一樣。
- `--revision` 是 `status --json` 給的版本，由設定檔和還有效的暫時上限算出來。版本不同時拒絕，`code` 是 `conflict`。這樣不會蓋掉面板沒看過的修改。編輯器不會拿 `config.lock`，所以檢查和改名之間的一瞬間還是可能撞上。
- `--dry-run` 不寫檔，只回答改了以後的樣子。面板用它說「存檔後會換到誰」，所以面板不用再寫一份規則。

**暫時上限（`--until-reset`）**

- `config.toml` 不動，它一直是長期的設定。暫時上限放在 `temporary.json`，記下全部的上限、`steps` 和結束時間。電腦在重置時關機也沒關係，不用有人把設定改回來。
- `run`、`status`、`watch`、`why` 都在 `engine` 的同一個地方套用它。
- 到了結束時間就失效。重置時間往後移超過 1 小時也失效，因為帳號已經在新的一週，例如用掉了 full reset。`run` 會從檔案裡刪掉失效的。
- 不知道重置時間時拒絕，`code` 是 `unknown-reset`。用量是 0，而且離重置剛好一整週時，也算不知道：有些方案的一週從第一則訊息才開始。
- `auto` 和 `fallback` 不會是暫時的。和 `--until-reset` 一起送時，它們照樣寫進設定檔。
- 沒有 `--until-reset` 的上限修改會結束暫時上限，否則新的上限到重置前都沒有作用。
- `temporary.json` 壞掉時，用設定檔的上限，照常切換，並說出來。

**`altctl undo`** 把設定檔和暫時上限還原成上一次修改前的內容，一個字都不差。只有規則之後沒再變過時才可以。做法是寫設定檔之前先寫 `undo.json`，裡面有舊的內容和新的版本。中途當機時版本對不上，所以不會復原錯的東西。

### Orca 的面板

`orca/` 是 Orca 桌面版的外掛。Orca 直接載入 TypeScript，所以沒有編譯步驟。

| 檔案 | 工作 |
|---|---|
| `panel.html`、`src/panel.ts` | 畫面和手勢 |
| `src/model.ts` | 一個帳號的草稿：時間、分段、要送出的修改 |
| `src/worker.ts`、`src/run.ts` | 執行 altctl，更新狀態列 |
| `src/commands.ts` | 能執行的程式和參數。其他都拒絕 |

- 外掛沒有規則。「會換到誰」來自 `set --dry-run`，「下一個」來自 `status --json`。
- worker 在 Orca 那台電腦執行。Windows 上用 `wsl.exe --cd ~ --exec ./.local/bin/altctl`，不經過 shell。修改的內容走 stdin。
- 「啟動」用 `systemctl --user restart`。更新 altctl 之後舊版的 `run` 還開著，它沒有 `run.lock`，`start` 對它沒有作用。
- 面板一隱藏，Orca 就關掉頁面，所以草稿放在 worker 的記憶體。
- 字越少越好：只寫和平常不同的事。「到上限就換下一個」由「下一個」標籤表示，不另外寫。
- 狀態列的項目只能執行外掛自己的指令，Orca 不顯示指令回傳的文字，也沒有打開面板的 API。所以它執行 Orca 的 `orca plugin open`。
- 測試用真的 Chrome、真的 worker 和真的 altctl，帳號是假的。只有 Orca 是替身。

### 用量的顯示

看過 cswap、CodexBar、OpenUsage、Claude Usage Tracker 和 btop 的畫面後定下的規則：

- 有兩個以上的平台時，每個平台一區，上面是程式的名字。沒有規則的平台在狀態後面寫方案，例如 `free`。
- 每個帳號佔視窗的整個寬度，再寬也不並排，右邊不留空。第一行左邊是名字和狀態，右邊是登入還剩多久。下面是 5h 和 7d，上下對齊、一樣長。帳號之間留白，不畫線。
- 其他資訊放在 7d 下面，一行一項，左邊是名稱，右邊是剩多久。沒有就不佔位置。現在有暫時上限和可用的 reset。以後要多顯示什麼，就加在這裡（`screen.rs` 的 `facts`）。
- 字越少越好，因為每個帳號都會重複一次。時間只寫剩多久，不寫 `resets` 和日期。
- 進度條滿格代表到上限，不管上限是多少。7d 上限 20% 的帳號用了 5% 時，是四分之一滿。沒到上限就不會畫成全滿。
- 數字和進度條同色：不到上限的八成是綠色，八成以上是黃色，到上限是紅色。上限不是全部時，寫成 `5/20%`。
- 每個計量有自己的重置倒數。
- 使用中的帳號排第一，左邊有色塊。接著是 `next`，也就是下一個會用的帳號。不能用的帳號排最後，整塊灰色。
- 灰色用固定的顏色，不用終端機的「暗色」。Herdr 手機 App 把暗色畫成半透明，線會斷成一節一節。
- 視窗太矮時，先拿掉平台名稱下面的空行，再把不能用的帳號收成一行，最後拿掉其他空行。

### 按鈕

看過 huh、btop、Textual 和 lazygit 的畫面後定下的規則：

- 按鈕是一塊底色，選到的換成亮色。不能復原的按鈕選到時是紅色，現在不能按的變暗。
- 每個按鈕都能用鍵盤和滑鼠按：方向鍵或 Tab 選，Enter 按。`s` 設定、`r` 更新、`q` 離開或返回。
- 手指比一行字粗，所以按鈕上下一行也算，除非那裡有別的按鈕。
- 會用掉東西的按鈕先問一次。問的時候選在「取消」，連按兩次 Enter 不會用掉。
- 按完後的訊息有固定的位置，不會把按鈕推走。設定頁照名字排，順序不變。
- 設定頁只改設定檔裡那個帳號的 `redeem`，其他內容和註解都不動。`altctl run` 下一輪讀到。
- 設定頁也列出每個帳號一週的 7d 上限，從上次重置開始，現在的那段是粗體。這樣看得出 `steps` 寫錯。視窗太矮時，先拿掉登入期限，再拿掉這個。
- 7d 上限永遠不到 100% 的帳號顯示 `never`，因為自動兌換的條件不會成立。

## 相依套件

`ureq`（HTTPS）、`base64`（讀 Codex 的 token 是誰的）、`serde`、`serde_json`、`toml`、`toml_edit`（改設定檔時保留註解）、`jiff`（時區）、`crossterm`（終端機的大小、按鍵和還原）。TLS 不自己寫。不用 async，禁止 `unsafe`。

## 測試

| 檔案 | 檢查什麼 |
|---|---|
| `tests/policy.rs` | 規則的每個切點和上限，以及兩週的模擬 |
| `tests/properties.rs` | 隨機輸入。規則和照本文件另外寫的一份比對；切換後不會馬上再切換；任何錯誤訊息都不含 token |
| `tests/switching.rs` | 每個指令，以及在每個步驟當機 |
| `tests/codex.rs` | Codex 的指令、當機、用量，以及兩個平台互不影響 |
| `tests/copilot.rs` | Copilot CLI 的切換、JSONC 設定和其他欄位、月配額和免費方案的用量、登入隔離、keyring 拒絕、刪除帳號、token 只送到 github.com |
| `tests/agy.rs` | 規則和切換、透過 `agy` 讀用量和更新、`agy` 失敗或卡住、撤銷的登入、不留下暫時的登入 |
| `tests/platform.rs` | 只顯示用量的平台 |
| `tests/simulation.rs` | 切換、當機、伺服器故障和外部登入的隨機序列。伺服器知道每個帳號唯一有效的 token，每一步都和檔案比對 |
| `tests/faults.rs` | 磁碟寫不進去、寫到一半被終止、任意時間點被終止、伺服器很慢 |
| `tests/readings.rs`、`config.rs`、`report.rs` | 用量、設定、輸出 |
| `tests/grants.rs` | 自動和手動兌換的條件，以及沒收到回應和當機時只算一次 |
| `tests/panel.rs` | 按鈕的位置和作用。隨機按鍵和點擊不會誤用 grant |
| `tests/change.rs` | `set`、`revert`、`undo`：註解和其他內容不變、版本不同時拒絕、暫時上限的開始和結束、寫到一半當機、同時寫 |
| `tests/status.rs` | `status --json`：內容、不含 token、不問任何人、知道 `run` 有沒有活著 |
| `orca/test/` | 面板：允許的指令、草稿、在 Chrome 裡真的按和拖 |
| `tests/check.rs` | Claude Code 更新後的檢查 |
| `tests/lab/claude_code.py` | 真正的 Claude Code 是否還照 `claude-code-login.md` 的規則 |
| `tests/lab/codex.py`、`agy.py` | 真正的 Codex 和 `agy` 是否還照它們的 `*-login.md` |

新的測試要先證明會失敗：故意改壞程式，確認測試抓得到。

## README 的圖片

`docs/pictures/make.py` 產生所有圖片。畫面或規則改變時，重跑它：

- `hero`、`watch`、`widths`、`settings`、`platforms`：在終端機執行真的 `altctl watch`，帳號是假的。
- `how`：示意圖，內容寫在 `make.py`。切換或連線的方式改變時，要手動更新。
- `switch`：同一個假的 HOME 裡，真的 Claude Code 和 `altctl watch` 並排。兩者都沒有網路，模型的回答寫在 `make.py`。它檢查每個回答用的是哪個帳號的 token。
- `config`、`week`：`examples/week.rs` 用真的規則算出一週。設定檔的內容取自 `docs/pictures/config.toml`，兩者不一致時會失敗。

有文字的圖有中英兩版，中文版的檔名是 `*.zh.*`。

## 發布

`.github/workflows/build.yml` 在每次推送和 PR 時檢查格式、跑 clippy 和測試，並編譯靜態的 x86_64 執行檔。

1. 改 `Cargo.toml` 的 `version`，編譯一次讓 `Cargo.lock` 跟著改，然後 commit 並推送。
2. 等 GitHub 上的檢查通過。
3. 推 `v<版本>` 的 tag。版本和 `Cargo.toml` 不同時，workflow 會停下來。

`docs/install-with-ai.md` 是給使用者的 AI 看的步驟。改了安裝方式時，它和兩份 README 要一起改。

## 還沒做

| 項目 | 內容 |
|---|---|
| 真實的 `altctl login` | 登入完成的那一刻只用假的登入程式測過 |
| Copilot CLI 的新版本檢查 | 沒有 `tests/lab/` 的實驗，所以新版本改了格式時不會先知道 |
| github.com 以外的 Copilot 帳號 | 可以手動切換，但讀不到用量。altctl 只把 token 送到 github.com |
| Copilot CLI 的 `steps` | 它的長上限是月配額，`steps` 仍以一週為週期算，只建議單一 `weekly` 上限 |

## 風險

- **更新 token 的瞬間當機會弄丟登入。** 伺服器換了新 token，但 altctl 還沒寫進磁碟時當機，那個帳號要重新登入。這段時間很短，無法完全避免。
- **不可以有另一個工具更新同一批登入。** 一邊更新 token 後，另一邊的那份就失效。
- **鎖定規則會變。** 更新後的自動檢查只涵蓋實驗裡有的項目。
- **存檔格式會變。** 2.1.358 的執行檔裡有 `.credentials.json.sealed` 字串，用途還沒確認。讀到不認識的格式時，altctl 停止切換並提示，不寫檔。
- **Antigravity 的條款。** 它禁止別的軟體使用登入，也禁止多人共用或集中使用額度。altctl 不自己連 Google，但會替換登入檔。Google 可以停用帳號的 Antigravity。
- **Copilot CLI 的環境變數。** `COPILOT_GITHUB_TOKEN`、`GH_TOKEN`、`GITHUB_TOKEN` 蓋過 `config.json`；`gh` 的登入最後才用。要用 altctl 管帳號時不要設這些變數。
