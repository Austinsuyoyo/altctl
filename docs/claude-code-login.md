# Claude Code 怎麼保管和更新登入

在 Linux 上用 Claude Code 2.1.358 實測。實驗在 [`tests/lab/claude_code.py`](../tests/lab/claude_code.py)，會自動判斷結果。Claude Code 更新後，`altctl run` 會自己重跑。

## 檔案

| 檔案 | 內容 |
|---|---|
| `<設定目錄>/.credentials.json` | `claudeAiOauth`（token、到期時間、`accountUuid`、`organizationUuid`）和 `mcpOAuth` |
| `~/.claude.json` | `oauthAccount`。設了 `CLAUDE_CONFIG_DIR` 時，改用該目錄裡的 `.claude.json` |

兩個檔案都是先寫暫存檔再改名。

## 鎖

鎖是目錄，用 `mkdir` 取得，用 `rmdir` 放開。

| 鎖 | 保護什麼 |
|---|---|
| `<設定目錄>/.oauth_refresh.lock` | 更新 token |
| `<設定目錄>.lock`，例如 `~/.claude.lock` | 同上，舊名稱 |
| `<設定目錄>/.storage-write.lock` | 寫 `.credentials.json` 的那一刻 |
| `~/.claude.json.lock` | 寫 `~/.claude.json` |

`.oauth_refresh.lock.owner` 是一個檔案，記錄持有者的 pid 等資料。沒有這個檔案時，Claude Code 也會遵守鎖。

## 更新 token 的順序

1. 建立 `.oauth_refresh.lock`，再建立 `~/.claude.lock`。
2. 寫 `.oauth_refresh.lock.owner`。
3. `POST https://platform.claude.com/v1/oauth/token`，欄位是 `client_id`、`grant_type`、`refresh_token`、`scope`。
4. 用新 token 讀 `/api/oauth/profile`。
5. 建立 `.storage-write.lock`，寫 `.credentials.json`，放開 `.storage-write.lock`。
6. 刪除 owner 檔，放開 `~/.claude.lock`，最後放開 `.oauth_refresh.lock`。

## 其他程式拿著鎖時

| 情況 | Claude Code 的反應 |
|---|---|
| `.oauth_refresh.lock` 被拿走 6 秒 | 等待，放開後才更新 |
| `~/.claude.lock` 被拿走 6 秒 | 先放開自己的 `.oauth_refresh.lock` 再重試 |
| `.storage-write.lock` 被拿走 5 秒 | 等待，放開後才寫檔 |
| `.oauth_refresh.lock` 被拿走 45 秒 | 約 8 秒後放棄，用過期的 token 繼續 |
| `.oauth_refresh.lock` 90 秒沒有更新時間 | 當作沒人用，直接接手 |
| 等待時，token 換成另一個帳號的有效 token | 直接用新帳號，不更新舊的 token |
| 伺服器回 `invalid_grant` | 把檔案裡的 `accessToken` 和 `refreshToken` 清成空字串 |

## 對 altctl 的要求

- 依序拿 `.oauth_refresh.lock`、`~/.claude.lock`、`.storage-write.lock`，反過來放開。
- 拿鎖的時間要遠少於 8 秒，所以拿著鎖時不連網路。
- 使用中的 token 是空字串時，不可以存回保管區。

## 切換時的實測

用真正的 Claude Code 和 `altctl switch` 在同一個隔離環境測：

- 執行中的工作階段不用重開。切換後的下一則訊息就用新帳號，來回切換都一樣。
- 在更新 token 的前、中、後切換，兩個帳號的最新 token 都還在。
- 更新途中切換時，Claude Code 會把 `~/.claude.json` 的 `oauthAccount` 寫回舊帳號。token 不受影響。`altctl run` 在下一輪修正。

## 登入隔離

用 `CLAUDE_CONFIG_DIR` 指到另一個目錄時：

- `claude auth login` 執行期間，原本的 `.credentials.json` 和 `.claude.json` 沒有任何變動。
- 更新 token 時，新 token 只寫進那個目錄，原本兩個檔案的雜湊值不變。

還沒測到的部分：真實登入完成的那一刻。登入網址的參數經過編碼，假伺服器無法走完流程。
