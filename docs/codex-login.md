# Codex 的登入

2026-12-29 對照 Codex 0.164.0 的原始碼（tag `rust-v0.164.0`），再用本機安裝的程式實測。`tests/lab/codex.py` 會重做這些實測。

## 檔案

- 登入在 `$CODEX_HOME/auth.json`，沒設時是 `~/.codex/auth.json`。整個檔案都屬於一個帳號，所以切換時整個換掉。
- `tokens.id_token` 說這是誰：`email`、`chatgpt_user_id`、`chatgpt_account_id`、`chatgpt_plan_type`。altctl 用使用者加 workspace 當帳號的識別。
- `tokens.access_token` 有效 10 天，到期時間在它自己的 `exp`。
- `tokens.refresh_token` 只能用一次。
- `config.toml` 的 `cli_auth_credentials_store` 不是 `file` 時，登入在桌面的鑰匙圈。altctl 不切換這種。
- `auth_mode` 不是 `chatgpt` 時，例如 API key，altctl 不碰它。

## Codex 怎麼用它

- **啟動時讀一次，之後留在記憶體。** 別的程式換掉檔案時，開著的 Codex 不會發現，繼續用原本的帳號。
- **要更新 token 時，先重讀檔案。** 檔案裡是別的帳號時，它不更新，並請使用者重新登入。它不會用到別的帳號的 token。
- 在到期前 5 分鐘內更新，或伺服器拒絕 token 時更新。
- **寫檔案時直接蓋過去**，不是寫暫存檔再改名。altctl 讀到一半的檔案時，等一下再讀。
- **沒有給其他程式用的鎖。** 寫之前會再讀一次檔案，不是同一次登入就不寫。

## 後果

- 切換只影響之後啟動的 Codex。altctl 依規則選下一次啟動用的帳號。有切換前就開著的 Codex 時，`status` 和 `watch` 會提醒重開。
- 切換的那一刻，如果開著的 Codex 正在更新 token，新的 token 沒有地方寫，原本的帳號要重新登入。目標帳號不受影響。使用中的 token 剩不到 10 分鐘，而且有開著的 Codex 時，altctl 不切換。伺服器提早拒絕 token 的情況無法避免。
- **不要直接執行 `codex login` 或 `codex logout`。** 兩個都會先向伺服器撤銷現在的登入，altctl 保管的那份也跟著失效。加帳號用 `altctl login codex`，它在自己的資料夾登入，不撤銷任何東西。

## 伺服器

- 更新 token：`POST https://auth.openai.com/oauth/token`，JSON，欄位是 `client_id`、`grant_type`、`refresh_token`。
- 不能再用的登入：`refresh_token_expired`、`refresh_token_reused`、`refresh_token_invalidated`，或 400 的 `invalid_grant`。
- 用量：`GET https://chatgpt.com/backend-api/wham/usage`，要帶 `ChatGPT-Account-Id`。`rate_limit` 有 `primary_window` 和 `secondary_window`，長度看方案。免費方案只有一個 30 天的。
- 這是非公開的 API。它改變時，只有用量讀不到。
