# GitHub Copilot CLI 的登入

2026-12-29 對照 GitHub Copilot CLI 1.0.129 實測。`tests/copilot.rs` 用假的 `copilot` 和假的 server 重做這些規則。

## 檔案

- 設定和登入在 `$COPILOT_HOME`，沒設時是 `~/.copilot/`。
- 使用中的登入在 `config.json`。它是 JSONC，開頭有兩行 `//` 註解，altctl 讀的時候拿掉註解，寫的時候保留同樣的兩行。
- `config.json` 的三個欄位：

```json
{
  "authTokens": {
    "https://github.com:<login>": { "token": "gho_..." },
    "https://github.com:<login>:github": { "token": "gho_..." }
  },
  "loggedInUsers": [{ "host": "https://github.com", "login": "<login>", "kind": "githubDotCom" }],
  "lastLoggedInUser": { "host": "https://github.com", "login": "<login>" }
}
```

- 真正使用中的帳號是 `lastLoggedInUser`。`authTokens` 裡同一個帳號有兩種寫法，`<host>:<login>` 和 `<host>:<login>:github`；簽入時兩個通常都寫。altctl 讀其中一個有 token 的那筆，切換時兩個都寫。
- `config.json` 還有其他不屬於帳號的資料，例如 `trustedFolders`、`installedPlugins`。altctl 只換帳號相關的欄位，其他都保留。
- 預設 token 存在系統 keychain（Linux 是 Secret Service），服務名稱 `copilot-cli`。系統沒有 keychain，或 `settings.json` 設了 `"storeTokenPlaintext": true` 時，token 以明文存在 `config.json`。altctl 只支援明文：`config.json` 有帳號但沒有 token 時，altctl 拒絕切換並說要怎麼改。要改的是 `~/.copilot/settings.json`，然後在 Copilot CLI 自己重新登入（`copilot login`）。`altctl login copilot` 只新增帳號，不會改使用中的登入。
- 程式讀憑證的順序是環境變數 `COPILOT_GITHUB_TOKEN`、`GH_TOKEN`、`GITHUB_TOKEN`，再來才是 keychain 或 `config.json`，最後是 `gh auth token`。有設環境變數時，程式的使用中帳號可能和 `config.json` 不一樣；要用 altctl 管帳號就不要設這些變數，也不要依賴 `gh` 的登入。
- `copilot login` 一次可以加多個帳號。`copilot login --device-code` 在沒有桌面的環境用代碼登入；`--with-token` 從標準輸入讀 token。

## Copilot CLI 怎麼用它

- 開著的 Copilot CLI 會監看 `$COPILOT_HOME` 目錄，`config.json` 換掉後會收到 auth 變更，接下來的請求用新帳號。所以 `follows = true`，規則可以自動切換。
- 但它只認明文檔。用 keychain 時 altctl 看不到，也不能換。
- 環境變數的 token 優先於檔案；altctl 不會改使用者 shell 的環境變數。

## 新增帳號

`altctl login copilot` 會：

1. 在 altctl 的 state 目錄建一個 0700 的暫時目錄。
2. 在裡面放 `settings.json`：`{"storeTokenPlaintext": true}`，讓登入存成明文而不是 keychain。
3. 用 `COPILOT_HOME=<暫時目錄>` 執行 `copilot login --device-code`（可加 `--web-flow` 用瀏覽器）。它不影響使用中的帳號。
4. 讀 `config.json` 的 `lastLoggedInUser`，收進保管區，刪掉暫時目錄。

登入失敗或取消時只刪暫時目錄。`altctl login copilot` 會移除環境變數 `COPILOT_GITHUB_TOKEN`、`GH_TOKEN`、`GITHUB_TOKEN`、`COPILOT_OFFLINE`，避免登入變成用環境變數的 token。

## 切換

- 先拿 altctl 的鎖，讀使用中的 `config.json`。不認識的格式不覆蓋，留下原本的檔案並報錯。
- 把目標帳號的 token 寫進 `authTokens`（兩種寫法都寫），把帳號放進 `loggedInUsers`，`lastLoggedInUser` 改成目標，其他欄位和別的帳號的 token 不動。
- `altctl remove copilot <帳號>` 從保管區和 `config.json` 都拿掉那個帳號的 token。
- 先寫暫存檔、`fsync`、改名、`fsync` 目錄，權限 0600。
- Copilot CLI 自己寫 `config.json` 時有自己的鎖；altctl 沒有它的鎖，只靠原子改名。切換那一刻剛好有另一個程式寫 `config.json` 時，可能少掉那一次別的程式的更新。

## Token 更新

- GitHub OAuth 的 token（`gho_`）在 `config.json` 沒有到期時間，也沒有 refresh token；原程式自己向 GitHub 換 Copilot API 的短期 token。
- altctl 不主動更新。用量 API 回 401 時，下一次查詢把這個帳號標成要重新登入；`altctl login copilot` 再簽一次。

## 用量

- 來源：`GET https://api.github.com/copilot_internal/user`，標頭 `Authorization: token <token>`、`User-Agent: altctl/<版本>`。
- 回覆的 `quota_snapshots` 是幾個配額桶。altctl 選有配額的那個：先 `premium_interactions`，再 `chat`，再 `completions`，最後隨便一個有 `has_quota`、`unlimited`、`entitlement` 或 `remaining` 的。免費方案的 `premium_interactions` 可能是 0 但 `chat` 有 200 次，那時用 `chat`。
- 已用百分比是 `100 - percent_remaining`，沒有這個值時用 `1 - remaining / entitlement`。`unlimited` 是 0%。
- 只查 github.com 的帳號。別的主機的 token 不送到 github.com，所以那些帳號沒有用量。
- 重置時間是 `quota_reset_date_utc`。讀不懂時依序改用 `quota_reset_date`（只有日期，當成 UTC 的 00:00）和 `quota_reset_at`（秒）。Copilot 的長上限是月配額，altctl 當成 30 天的長上限；規則的 `weekly` 上限套在它上面，`steps` 仍以一週為單位，不建議用在 Copilot 帳號上。
- 方案名稱放在 `copilot_plan`（例如 `individual`）。
- 這是非公開的 API。它改變時，只有用量讀不到，不影響切換。

## 設定檔

altctl 用 GitHub 登入名稱認帳號，因為 `config.json` 沒有 email。設定檔的 `email` 要寫登入名稱：

```toml
[[accounts]]
platform = "copilot"
email = "octocat"
weekly = 90
```

寫成有 `@` 的 email 時，altctl 當成錯誤。

## 測試

`tests/copilot.rs`：兩個帳號互切保留其他欄位、月配額和免費方案、登入隔離、keyring 拒絕、壞掉的 `config.json` 不覆蓋、刪除帳號、失效的登入、重置時間的三種寫法、token 只送到 github.com。
