# nanosub

目標：每個 PR 只解決一件事，而且附上真的跑過的證據。

Sublime Text 風格的編輯器，Rust + gpui-kit。功能現況看 `ROADMAP.md`，各功能的檢查紀錄看 `README.md`（很長，用 `rg` 找段落，不要整份讀）。

## 指令

- 完整驗收：`scripts/verify.sh`
- 只跑建置和單元測試：`scripts/verify.sh --unit`
- 只跑某個視窗自我測試：`scripts/verify.sh --gui --no-build groups`
- 紀錄在 `target/verify/`，摘要是 `summary.txt`

視窗自我測試需要螢幕未鎖定，輸入法要切到英文。注音輸入法下 `vi` 曾經失敗。

**不要只看自我測試的結束碼**：`column`、`groups`、`minimap`、`themes` 有檢查失敗時仍會回傳 0。一律用 `verify.sh` 判定。

## 完成的定義

1. 修 bug：先寫出會失敗的測試或自我測試步驟，再修到通過。
2. `scripts/verify.sh` 顯示 `PASSED`。出現 `FLAKY` 要寫進 PR。
3. 功能或限制有變，同一個 PR 更新 `README.md` 和 `ROADMAP.md`。
4. 沒檢查的項目明白寫「未檢查」。不寫沒有跑過的結果。

## 改程式的規則

- 一個 issue、一個分支、一個 PR。順手看到的其他問題另開 issue。
- `src/main.rs` 將近一萬行。同一時間只能有一個分支改它；新邏輯優先放進獨立模組，並附單元測試。
- 大檔檢視器是唯讀的。任何改動都不能讓占位文字寫回檔案（README 的 Guarded code paths）。
- 存檔必須保留原本的編碼、BOM 和換行。
- 自我測試不可以碰真正的 session 或設定，新的開關要加進 `automation_running()`。
- 不為了讓測試通過而刪測試、放寬斷言、加 `#[ignore]` 或加長等待。

## 一定要先問人

- push 到 `main`、合併 PR、打 `v*` tag（會產生 release 草稿）
- 新增或升級相依套件、改 `rust-toolchain.toml`
- 改存檔、session 格式、刪除檔案或單一執行個體的通訊
- 改 `.github/workflows/`、`scripts/verify.sh`、本檔或 `.claude/`

## 踩過的坑

同一個錯出現兩次，就變成測試或 `verify.sh` 的檢查；真的無法自動檢查才寫在這裡，一行一條。
