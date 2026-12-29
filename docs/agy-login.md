# Antigravity CLI 的登入

2026-12-29 用 Antigravity CLI（`agy`）1.6.4 實測。實驗在 [`tests/lab/agy.py`](../tests/lab/agy.py)：真的 `agy`、假的帳號、假的 Google，沒有對外網路。`agy` 更新後，`altctl run` 會自己重跑。

## 條款

[Antigravity 的條款](https://antigravity.google/terms)禁止兩件事：

- 官方程式以外的軟體使用它的登入。
- 多人共用或集中使用額度。

違反時，Google 可以停用 Antigravity。altctl 不自己連 Google，需要 token 的事都交給安裝好的 `agy`。但替換登入檔來輪流用多個帳號，仍然可能違反第二點。要不要用，由使用者決定。只有一個帳號時，altctl 不切換，只讀用量。

## 檔案

都在 `~/.gemini/antigravity-cli/`：

| 檔案 | 內容 |
|---|---|
| `antigravity-oauth-token-unified` | JSON：`token`（`access_token`、`refresh_token`、`expiry`）、`auth_method`、`unified`、`id_token_email` |
| `antigravity-oauth-token-unified-session` | 空檔。沒有它，`agy` 會說沒有登入 |

- altctl 用 `id_token_email` 認帳號。
- 桌面有系統 keyring 時，`agy` 把登入放在 keyring。altctl 換不了，所以拒絕切換。

## `agy` 怎麼用登入

| 情況 | 結果 |
|---|---|
| 切換後新開 `agy` | 用新帳號。舊帳號的背景 server 還在執行時也一樣 |
| 切換時開著的 `agy` | 一直用舊帳號，不會再讀檔案。一般畫面、`stream-json` 和背景 server 都一樣 |
| 開著的 `agy` 之後更新 token | 更新自己的帳號，不會蓋掉檔案裡的新登入 |
| 啟動時 token 已過期 | 先更新，再寫回同一個檔案 |
| 更新 token | access token 約一小時到期。`refresh_token` 不變，可以重複使用 |

## altctl 怎麼做

- **切換：** 先寫 `…-session`，再寫登入檔。兩個都是先寫暫存檔再改名。
- **使用中帳號的用量：** 在使用者的 `HOME` 執行 `agy usage --json`。token 過期時，`agy` 自己更新。
- **閒置帳號的用量和更新：** 在 `~/.local/state/altctl/agy/agy-<pid>-<n>/` 放好登入，用它當 `HOME` 執行 `agy usage --json`。更新時把 `expiry` 改成過去的時間，再把新的登入讀回保管區。用完就刪除。altctl 被中斷時，下一次會清掉。
- **新增帳號：** 用另一個 `HOME` 執行 `agy login --no-browser`。在瀏覽器登入後，把授權碼貼回來，再選方案。
- **隔離：** 閒置帳號的 `HOME` 不讓 `agy` 用系統 keyring，也拿掉 `AGY_ADC_AUTH`、`AGY_ACCOUNT`、`GOOGLE_APPLICATION_CREDENTIALS`。
- `agy` 30 秒沒有回答時，altctl 結束它。

## 登入失效

斷網、Google 忙線和登入被撤銷時，`agy` 都說「Please sign in」。只有它的 `cli.log` 分得出來：被撤銷時有 `"invalid_grant"`。altctl 只看這個，所以斷網不會讓帳號變成要重新登入。

## 用量的格式

`command.data.groups[].buckets[]` 的每一筆是一個上限：

| 欄位 | 內容 |
|---|---|
| `window` | 上限的長度。altctl 認得 `five_hour`、`5h`、`daily`、`weekly`、`monthly` |
| `remaining_fraction` | 剩下的比例，0 到 1 |
| `reset_time` | 重置時間 |

- 沒有 `remaining_fraction` 代表 `agy` 不知道，不是用完了。altctl 略過這一筆。
- 有的 group 只有說明文字，沒有 `buckets`。altctl 也略過。
- 不認得的 `window` 也略過。一筆都讀不到時，用量顯示未知。
- 這不是公開的 API。格式改變時，只有用量讀不到。
