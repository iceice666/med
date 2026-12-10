# 測試 CI 規劃

> 狀態：草案（2026-12-08）。各 milestone 在 §6 的清單中，完成一個勾一個。
> §7 的 Q3 已決定（不放 badge）；Q1、Q2、Q4 還沒確認。其他決定見 §3。

## 1. 目標與不做的事

**目標**

- 每個 pull request 和每次推到 `main`，都自動跑 `cargo fmt --check`、`cargo clippy`、`cargo test --workspace`。
- 在 Linux 和 macOS 兩邊都跑測試：release 出的就是這兩個平台的安裝包。
- `main` 上測試沒過時，不會打 tag、不會出安裝包。
- 需要外部程式的測試（clangd、python3）在 CI 上真的有跑，不是悄悄跳過。

**不做（至少第一版不做）**

- Windows。med 目前不能在 Windows 上建置（`host.rs`、`env.rs` 大量 `cfg(unix)`）。
- 開真的視窗的 GUI 測試。現有測試全部用 GPUI 的測試平台或 `gpui::platform::headless()`，不需要顯示器。
- 測試覆蓋率、benchmark、MSRV 檢查、nightly。
- 把 `#[ignore = "downloads from GitHub"]` 那個測試放進每次的 CI（見 Q4）。

## 2. 現況

- `.github/workflows/` 只有 `release.yml`：`release-pr`、`release`、`package` 三個 job，都在推到 `main` 時跑。**沒有任何地方跑測試**，連出安裝包之前也沒有。
- 2026-12-08 在本機（flake 的 cargo 1.99）量到的結果：
  - `cargo fmt --all --check`：通過。
  - `cargo clippy --workspace --all-targets`：0 個警告。
  - `cargo test --workspace`：375 個通過，1 個 ignored，0 個失敗。快取是熱的時候全部約 74 秒（其中編譯 36 秒）。
  - 所以加上 CI 之前不用先清理任何東西，`-D warnings` 可以直接開。
- 工具鏈：`flake.nix` 用 nixpkgs-unstable 的 rustc；`release.yml` 用 `dtolnay/rust-toolchain@stable`。gpui-pre 0.3.12 需要比 1.95 新的 rustc。專案裡沒有 `rust-toolchain.toml`、`rustfmt.toml`、`clippy.toml`。
- Linux 建置需要的系統套件寫在 `release.yml` 的 `Install Linux build dependencies` 步驟裡（`pkg-config libfontconfig-dev libfreetype-dev libwayland-dev libxkbcommon-dev libxkbcommon-x11-dev libx11-dev libx11-xcb-dev libxcb1-dev libvulkan1`）。
- 測試用到的外部程式：
  - `git`：`med-git` 的測試。runner 上本來就有。
  - `/bin/sh`：`med-term` 的測試和 `spawn` 的測試。
  - `clangd`：`crates/med/tests/lsp.rs` 和 `crates/med-lsp/tests/clangd.rs`。找不到時印出「skipped」然後算通過。
  - `python3`：`crates/med/tests/lsp_config.rs`（`tests/fake_lsp.py`）。找不到時一樣跳過。
  - `curl`：只有 ignored 的那個測試會真的連網路。
- release-plz 的 release PR 是用 `GITHUB_TOKEN` 開的。**GitHub 不會為 `GITHUB_TOKEN` 開的 PR 觸發 `pull_request` workflow**，所以只靠 `on: pull_request` 的話，release PR 上不會有 CI 結果。
- repo 是公開的（`gh repo view`），GitHub Actions 的 Linux 和 macOS runner 都不計費。

## 3. 設計決定

### D1. 新的 `ci.yml`，和 `release.yml` 分開

`ci.yml` 的觸發條件：

```yaml
on:
  pull_request:
  workflow_call:
  workflow_dispatch:
```

沒有 `push: branches: [main]`：推到 `main` 時由 `release.yml` 呼叫它（D5），這樣一次 push 只跑一次。

同一個 PR 有新的 commit 時取消舊的那次：

```yaml
concurrency:
  group: ci-${{ github.workflow }}-${{ github.ref }}
  cancel-in-progress: ${{ github.event_name == 'pull_request' }}
```

權限只給 `contents: read`。

### D2. 三個 job

| Job | Runner | 做什麼 |
| --- | --- | --- |
| `fmt` | `ubuntu-24.04` | `cargo fmt --all --check`。不用裝系統套件，不用快取，一分鐘內結束。 |
| `clippy` | `ubuntu-24.04` | `cargo clippy --workspace --all-targets --locked -- -D warnings` |
| `test` | `ubuntu-24.04`、`macos-latest` | `cargo test --workspace --locked` |

- `clippy` 和 `test` 都用 `Swatinem/rust-cache@v2`，跟 `package` job 一樣。GPUI 編譯很久，沒有快取的話一次要十幾分鐘。
- `test` 的 matrix 用 `fail-fast: false`：一邊失敗時，還是要看另一邊的結果。
- 每個 job 都設 `timeout-minutes: 30`，測試卡住時不會跑到 GitHub 預設的 6 小時。
- `--locked`：`Cargo.lock` 跟 `Cargo.toml` 對不上時直接失敗，不會悄悄更新相依套件。

### D3. 工具鏈跟 release 一樣用 stable

`dtolnay/rust-toolchain@stable`，加上 `components: clippy, rustfmt`。

代價：Rust 出新版時，新的 clippy lint 可能讓 CI 在沒有改任何程式碼的情況下變紅。這種時候修掉或 `#[allow]` 就好。沒有選的做法是用 `rust-toolchain.toml` 釘住版本（見 Q1）。

### D4. Linux 系統套件抽成一個 script

新增 `scripts/linux-build-deps.sh`，內容是 `release.yml` 現在那一段 `apt-get`。`ci.yml` 和 `release.yml` 都呼叫它，清單只寫在一個地方。

CI 另外多裝 `clangd`，讓 LSP 的測試真的有跑（D6）。這個不放進共用的 script：出安裝包不需要它。script 收額外的套件名當參數（`scripts/linux-build-deps.sh clangd`），M3 用得到。

`package` job checkout 的是 tag，而這個 script 之前的 tag（v0.2.9 和更早）都沒有這個檔案，手動重建舊 tag 會找不到。所以 `package` 另外用 sparse checkout 只把 workflow 本身那個 commit 的這個 script 放到 `.workflow/`，從那裡執行。

### D5. `main` 沒過測試就不 release

`release.yml` 加一個 job 呼叫 `ci.yml`，`release` job 等它：

```yaml
  ci:
    name: CI
    if: github.event_name == 'push'
    permissions:
      contents: read
    uses: ./.github/workflows/ci.yml

  release:
    needs: ci
    # 其他不變
```

- `release-pr` 不等 CI：測試紅的時候，release PR 還是照常更新版本號和 changelog。
- `package` 的 `if: always() && (...)` 不用改。手動用 `workflow_dispatch` 重建某個 tag 的安裝包時，`ci` 和 `release` 都被跳過，`package` 照舊執行。
- 這樣也繞過 §2 最後一點：release PR 上沒有 CI 結果沒關係，因為 PR 合併後、打 tag 之前一定會跑一次。

### D6. 不可以悄悄跳過

現在少了 `clangd` 或 `python3` 時，測試印一行「skipped」就算通過。在 CI 上這等於沒測。

新增環境變數 `MED_TEST_REQUIRE_TOOLS`。有設的時候，`lsp.rs`、`lsp_config.rs`、`med-lsp/tests/clangd.rs` 找不到程式就 `panic!`，訊息寫出缺哪個程式。沒設的時候行為不變，在本機沒有 clangd 也能跑測試。`ci.yml` 的 `test` job 設這個變數。

macOS runner 上 `clangd` 來自 Xcode（`xcrun --find clangd`），不一定在 `PATH` 裡。M3 要確認；不在的話，`test` job 在 macOS 上把它的資料夾加進 `PATH`。

M3 的結果：macOS 有 `/usr/bin/clangd`，它會去執行 Xcode 裡的 clangd，而 `/usr/bin` 本來就在 `PATH` 上，所以不用改 `PATH`（本機確認過，runner 上還沒）。`test` job 多一步印出 `clangd --version` 和 `python3 --version`：runner 上少了任何一個，這一步就會失敗，在跑測試之前就看得出來。

### D7. 文件

- `README.md` 和 `README.zh-TW.md` 的「建置與執行」加一句：送 PR 前跑哪三個命令。
- 「發布」加一句：推到 `main` 時先跑 CI，沒過就不 release（D5）。
- 不放 badge（Q3，2026-12-10 決定）。

## 4. 影響的檔案

| 檔案 | 改什麼 |
| --- | --- |
| `.github/workflows/ci.yml` | 新增：`fmt`、`clippy`、`test`（D1、D2、D3） |
| `.github/workflows/release.yml` | 加 `ci` job，`release` 加 `needs: ci`（D5）；apt 那一段改成呼叫 script（D4） |
| `scripts/linux-build-deps.sh` | 新增（D4） |
| `crates/med/tests/lsp.rs`、`crates/med/tests/lsp_config.rs`、`crates/med-lsp/tests/clangd.rs` | `MED_TEST_REQUIRE_TOOLS`（D6） |
| `README.md`、`README.zh-TW.md` | D7 |

## 5. 驗收

CI 沒辦法用單元測試來測，要在一個分支上實際試：

1. 開一個故意排版錯誤的 PR：`fmt` 是紅的，其他兩個 job 照常跑。
2. 加一個 clippy 會警告的寫法（例如沒用到的變數）：`clippy` 是紅的。
3. 加一個會失敗的測試：`test` 在兩個平台都是紅的。
4. 三個都修好之後整個是綠的。記下有快取和沒快取時各花多久，寫進這份文件。
5. `test` 的 log 裡，`lsp`、`lsp_config`、`clangd` 三個測試沒有印「skipped」。把 `clangd` 從安裝步驟拿掉試一次：`test` 是紅的，訊息說缺 `clangd`。
6. 合併到 `main` 之後：`release.yml` 裡的 `ci` 有跑，`release-pr` 照常更新 release PR。
7. 用 `workflow_dispatch` 對一個已經有的 tag 重建安裝包：`ci` 被跳過，`package` 照常執行。

## 6. Milestones

- [x] **M1 `ci.yml`**：`fmt`、`clippy`、`test`（Linux 和 macOS），快取、timeout、concurrency（D1、D2、D3）。這一步 apt 清單先直接寫在 `ci.yml` 裡。驗收 1–4。
- [x] **M2 共用 script 與 release 把關**：`scripts/linux-build-deps.sh`（D4）；`release.yml` 的 `ci` job 和 `needs`（D5）。驗收 6、7。
- [x] **M3 不悄悄跳過**：`MED_TEST_REQUIRE_TOOLS`（D6）；Linux 裝 `clangd`；確認 macOS runner 上找得到 `clangd`。驗收 5。
- [x] **M4 文件**：README 兩個語言的版本、badge（D7）。如果 Q2 決定要，在 GitHub 的設定裡把三個 job 設成 `main` 的必要檢查（這一步要由 repo 擁有者在網頁上做）。

## 7. 待確認

- **Q1** 要不要用 `rust-toolchain.toml` 釘住 Rust 版本？建議：先不釘（D3）。釘住的話 flake 也要改成讀同一個檔案，不然本機和 CI 還是不同版本。
- **Q2** 要不要開 branch protection，讓 `main` 只能經由通過 CI 的 PR 合併？現在大多是直接推到 `main`，開了之後這個習慣要改。建議：先不開，靠 D5 擋住 release。
- **Q3** README 要不要放 CI badge？**決定（2026-12-10）：不放。** 推到 `main` 時，CI 是在 Release workflow 裡跑的（D5），GitHub 把那次算在 Release 上，所以 `ci.yml` 的 badge 只會顯示最近一次 PR 或手動執行，不是 `main` 的狀態。Release 的 badge 在安裝包或 Homebrew 那一步失敗時也會變紅，看不出是不是測試的問題。
- **Q4** 要連網路的那個 ignored 測試（`defaults.rs:476`），要不要另外開一個每週跑一次的 workflow（`cargo test -- --ignored`）？它測的是從 GitHub 下載預設設定，這條路壞了的話使用者第一次安裝就會遇到。
