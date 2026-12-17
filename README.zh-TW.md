[English](README.md) | 繁體中文

# med

**M**y **ED**itor：一個建構在 [GPUI](https://www.gpui.rs/)（Zed 背後的 UI 框架）之上的模式式（vim 風格）程式碼編輯器。

- 自有的編輯核心：具分組復原的 rope 緩衝區（`med-core`），以及不需 UI 就能執行的 vim 引擎（`med-vim`）
- 約 35 種語言的 Tree-sitter 語法高亮，以及依循語法樹的文字物件與移動（函式、型別、引數、註解）。檔案裡另一種語言的程式碼會當成那種語言：Markdown 的程式碼區塊、HTML 或 Svelte 的 `<script>`、Nix 檔案裡的 shell 指令稿
- LSP：診斷、自動完成、懸停說明、簽章提示、跳至定義、宣告、型別定義與實作、參照（留成一份可以逐一前往的清單，如同 vim 的 quickfix）、標示游標下名稱的其他位置、呼叫階層、檔案與專案符號、語意 token、code lens、可逐一填寫位置的 snippet、重新命名、程式碼動作、格式化；伺服器、其設定與同一檔案的多個伺服器都在 init 檔中設定
- 沒有內建按鍵。vim 按鍵配置、oil.nvim 風格的目錄編輯器、模糊搜尋器、以文字分頁呈現的 git 和 which-key 都是 [`examples/`](examples) 裡的 Lisp 程式，由你載入、修改或替換

## 安裝

每個 [release](https://github.com/iceice666/med/releases) 都提供 Apple silicon macOS 用的 `.dmg` 與壓縮的 `med.app`，以及 x86_64 和 arm64 Linux 用的 `.deb` 與 `.AppImage`。

在 macOS 上可以用 Homebrew 安裝，它會把 `med` 放到 PATH 上並裝好 shell 補完（從 v0.2.9 的下一個 release 開始）：

```sh
brew install --cask iceice666/tap/med
```

macOS 版沒有經過 Apple 開發者簽署，因此 macOS 會說下載來的副本「已損毀」。移到「應用程式」後，清除一次隔離標記即可（cask 會自己做）：

```sh
xattr -dr com.apple.quarantine /Applications/med.app
```

## 建置與執行

flake 提供版本夠新的 rustc 與 rust-analyzer。macOS 需要完整的 Xcode 來使用 Metal 著色器編譯器。

```sh
nix develop            # or: direnv allow
cargo run -p med -- path/to/project
cargo test --workspace
```

`scripts/bundle.sh [debug|release]` 會把執行檔包成 `med.app`。

`.github/workflows/ci.yml` 會在 Linux 和 macOS 上檢查每個 pull request。送出之前，先在本機跑同樣的檢查：

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

`PATH` 上找不到 `clangd` 或 `python3` 時，語言伺服器的測試會跳過。CI 設定了 `MED_TEST_REQUIRE_TOOLS=1`，所以在 CI 上缺少這些程式會算失敗。

### 命令列

在 med 裡執行 `:install_cli` 會把 `med` 放到 shell 的 PATH 上，不論是 med.app、AppImage 還是自己建置的都一樣。之後：

```sh
med                       # 目前目錄，或一個專案：med dir
med src/main.rs:12        # 開檔，在某一行（或 +12、:12:5）
med -c vs a.rs b.rs       # 開好之後再執行一個 ex 命令
git diff | med -          # stdin 的內容，開在不對應檔案的 tab
export EDITOR="med -w"    # 等檔案關掉才結束，給 git 用
med doctor                # med 找到了什麼：設定、插件、語言伺服器
med completions zsh       # shell 補完（或 bash、fish）
```

已經有 med 在跑時，`med` 會把檔案交給它然後結束：一個 med，每個專案一個視窗。沒有 med 在跑時，它會啟動一個離開終端機的 med（`--foreground` 讓它留下），`-n` 則另外啟動一個 med。完整說明見[命令列](docs/cli.zh-TW.md)：開檔的位置、等待、stdin、不開視窗的命令（`doctor`、`plugin`、`config`、`install-cli`、`completions`）、選項和環境變數（`MED_CONFIG_DIR`、`MED_STATE_DIR`、`MED_FONT` 等）。

### Session

沒有指定檔案啟動時（`med` 或 `med dir`），med 會開啟這個專案上次結束時開著的內容：pane 的分割方式、每個 pane 裡的檔案，以及游標所在位置。已經不在磁碟上的檔案會略過，終端機與程式的文字永遠不會保存。指定了檔案（或 `-`）啟動時，med 只開那些檔案，結束時也不會動到專案的 session；不論哪種情況，`:mksession`（`:mks`）都會把目前開著的內容存起來。Session 存在 `MED_STATE_DIR` 底下的 `sessions/`，每個專案一個檔案，開著的內容一有變動就會在片刻後寫入，結束時也會寫；`MED_NO_SESSION` 可關閉此功能。

### med 停下時

med 寫檔案時要嘛整份寫完、要嘛完全不寫，檔案不會只寫到一半：先寫到旁邊的新檔案，再換到原本的位置。有不只一個名字（hard link）的檔案，以及在 med 不能建立檔案的資料夾裡的檔案，照舊直接寫在原處。還沒存檔的修改會在打字時保留在硬碟上，所以 med 沒存檔就停了的話，再打開檔案時修改會回來，session 也會有當時開著的分頁（做法和關閉方式見[按鍵](docs/keys.zh-TW.md)）。med 因為 bug 停下時，它說的話會保留在 `MED_STATE_DIR` 底下的 `crash/`（最近的十份），下一個 med 會說在哪裡，可以附在 issue 裡。

每個視窗就是一個專案。`:project dir` 會在新視窗中開啟另一個專案；載入 `picker.mlisp` 後，`space p` 或點擊標題列上的目錄，會列出以前開過的專案。在最後一個分頁上 `:q`，或在任何分頁上 `:qa`，都只會關掉那個視窗；`cmd-q` 則會全部結束。

### 專案環境

語言伺服器（rust-analyzer、clangd、gopls、pyright 等，從專案的 `PATH` 中尋找）以及用 `spawn` 啟動的程式，都在專案的環境中執行。從終端機啟動時，med 沿用它既有的環境；從 Finder、Dock 或桌面啟動器啟動時，則取用你的登入 shell 的環境（`$SHELL -l -i`）。無論哪種情況，只要裝了 direnv，就會再疊上 `direnv export json` 的結果，devbox 與 nix-direnv flake 也因此涵蓋在內。med 從不自行執行 `direnv allow`；允許或編輯 `.envrc` 之後，`:workspace.reload_env` 會重新載入環境並重啟語言伺服器。`MED_NO_PROJECT_ENV` 或 `(set-option 'project-env false)` 可關閉此功能。

## 入門

沒有初始化檔時，除了 `:` 以外沒有任何按鍵有綁定。執行 `:install_default_config` 會寫一個 init 檔，用 [`examples/`](examples) 裡的程式，每個都是一個插件（加 `!` 會覆寫已存在的檔案）；`:plugin.install` 列出它們，`:plugin.install!` 從 GitHub 安裝，取執行中版本的 tag（`:install_default_config main` 取最新的）。這需要網路、`curl` 與 `git`。或者自己寫：

```lisp
; ~/.config/med/init.mlisp
(use "med:init")   ; 全部載入，或挑選：
(use "med:vim")
(use "med:keys")
```

設定 `MED_EXAMPLES_DIR=/path/to/med/examples` 時，`med:` 插件直接取自原始碼目錄，不安裝。

| 檔案 | 加入的功能 |
| --- | --- |
| `vim.mlisp` | 各模式的 vim 按鍵，以及 nvim-surround 風格的 `ys` / `ds` / `cs` |
| `keys.mlisp` | LSP 按鍵（`gd`、`gr`、`K`）、位置清單（`]q`、`[q`）、分頁、窗格、flash 風格跳躍、`space` leader 鍵、`⌘` 快捷鍵 |
| `oil.mlisp` | 把目錄當成緩衝區來編輯，如同 oil.nvim（`space e`、`space -`） |
| `picker.mlisp` | 模糊檔案搜尋、專案搜尋、專案符號、最近的專案、位置清單、所有命令與分頁（`space f`、`space /`、`space S`、`space p`、`space x`、`space :`、`space ,`）；其他程式可以加入自己的來源 |
| `structural.mlisp` | 像 IntelliJ IDEA 那樣的 structural search and replace：依結構找程式碼（`space R`） |
| `git.mlisp` | 把 repository 呈現為一個文字分頁，每個動作一個按鍵（`space g`） |
| `plugins.mlisp` | 查看、更新與尋找插件的畫面（`space P`） |
| `which-key.mlisp` | 停頓片刻後，列出接下來可按的鍵 |
| `todo.mlisp` | 在 TODO/FIXME/NOTE 行旁加上標示，`]T` / `[T` |
| `tree.mlisp` | 側邊欄的檔案樹（`space e`、`⌘B`）；`init.mlisp` 不會載入 |
| `dired.mlisp` | Emacs 風格的 dired 與 wdired（`space -`）；`init.mlisp` 不會載入 |
| `statusline.mlisp`、`titlebar.mlisp` | 以可編輯版面呈現的狀態列與標題列 |
| `rss.mlisp` | 訂閱閱讀器（`:newsticker`）；`init.mlisp` 不會載入 |
| `images.mlisp` | 側欄列出專案的圖片，每張圖開成一個分頁來看（`space i`）；`init.mlisp` 不會載入 |
| `auto-save.mlisp` | 離開視窗時把有修改的檔案存檔；`init.mlisp` 不會載入 |
| `make.mlisp` | `:make` 建置專案，並列出建置指出的位置，用 `]q` 逐一前往；`init.mlisp` 不會載入 |

`:help`（`:h`）會說明任一命令，並列出綁定到它的按鍵。

## 設定

編輯器做的每件事都是一個具名命令，按鍵則在初始化檔（`<config>/init.mlisp`）中或透過 `:eval` 綁定到這些名稱：

```lisp
(bind 'normal "<Space>n" "workspace.next_tab")
(bind 'insert "jk" "insert.escape")
(set-option 'font-size 16)

(defcommand "user.save-and-close" "Write the file, then close its tab"
  (fn ()
    (run "workspace.save")
    (run "workspace.close_tab")))
(bind 'normal "<Space>x" "user.save-and-close")
```

程式也能加入面板、讀取與編輯緩衝區、裝飾行，以及回應 hook。參考文件在 `docs/`：

- [按鍵與命令](docs/keys.zh-TW.md)：預設按鍵、按鍵表、`bind`、`defcommand`、選項、語言伺服器（`lsp-server`、`deflanguage`）
- [範例程式](docs/examples.zh-TW.md)：oil、檔案樹、搜尋器、git 分頁、which-key 與 dired 的詳細說明
- [腳本](docs/lisp.zh-TW.md)：面板、版面、狀態列與標題列、宿主函式、hook、緩衝區 API 以及 Lisp 本身
- [插件](docs/plugins.zh-TW.md)：`use`、安裝與更新插件、插件畫面，以及在 GitHub 上找插件
- [命令列](docs/cli.zh-TW.md)：從 shell 開檔、給 `EDITOR` 用的 `-w`、stdin、不開視窗的命令、補完和環境變數

不開編輯器也能試用這個 Lisp：`cargo run -p med-lisp --example repl`。

## Crate

| Crate | 內容 |
| --- | --- |
| `med-core` | 文字緩衝區、復原、座標轉換 |
| `med-vim` | 模式式編輯引擎 |
| `med-lsp` | 語言伺服器的 JSON-RPC 傳輸層 |
| `med-git` | `git` CLI 的包裝 |
| `med-lisp` | 腳本語言 |
| `med` | GPUI 應用程式 |

## 發布

[release-plz](https://release-plz.dev) 會在 `main` 上維持一個 release PR，依 conventional commits 更新版本號與 `CHANGELOG.md`。合併它會打上 `v{version}` 標籤，接著 `.github/workflows/release.yml` 用 [cargo-packager](https://github.com/crabnebula-dev/cargo-packager) 建置安裝包。每次推到 `main` 都會先跑 CI 的檢查，release 會等它：沒有通過的 `main` 不會打標籤，也不會出安裝包。在本機打包：

```sh
cargo install cargo-packager --locked
cargo build -p med --release
cargo packager -p med --release --formats app,dmg --out-dir "$PWD/dist"        # macOS
cargo packager -p med --release --formats deb,appimage --out-dir "$PWD/dist"   # Linux
```

相對路徑的 `--out-dir` 以 `crates/med` 為基準。要重建某個 release 的安裝包，請以它的標籤手動執行該 workflow。

每個安裝包都附有 `THIRD-PARTY-LICENSES.txt`，列出 med 所用 crate 的授權。cargo packager 會先用 `scripts/third-party-licenses.sh` 產生它，因此打包也需要 [cargo-about](https://github.com/EmbarkStudios/cargo-about)（flake 已提供；否則執行 `cargo install cargo-about --locked --features cli`）。若有 crate 的授權不在 `about.toml` 的清單中，打包會停下，直到把它加進去為止。

## 致謝

- [GPUI](https://www.gpui.rs/) 與 [Zed](https://zed.dev/)：med 建構於其上
- [Vim](https://www.vim.org/)：`med-vim` 依循它的模式式編輯
- [oil.nvim](https://github.com/stevearc/oil.nvim)、[which-key.nvim](https://github.com/folke/which-key.nvim) 與 Emacs 的 dired：[`examples/`](examples) 裡的程式取用了它們的想法
- [tree-sitter](https://tree-sitter.github.io/) 及其語法
- [Catppuccin](https://github.com/catppuccin/palette)：佈景主題的配色（MIT）

## 授權

MIT。請見 [LICENSE](LICENSE)。
