[English](README.md) | 繁體中文

# med

**M**y **ED**itor：一個建構在 [GPUI](https://www.gpui.rs/)（Zed 背後的 UI 框架）之上的模式式（vim 風格）程式碼編輯器。

- 自有的編輯核心：具分組復原的 rope 緩衝區（`med-core`），以及不需 UI 就能執行的 vim 引擎（`med-vim`）
- 約 35 種語言的 Tree-sitter 語法高亮，以及依循語法樹的文字物件與移動（函式、型別、引數、註解）
- LSP：診斷、自動完成、懸停說明、簽章提示、跳至定義、宣告、型別定義與實作、參照、標示游標下名稱的其他位置、呼叫階層、檔案與專案符號、語意 token、code lens、可逐一填寫位置的 snippet、重新命名、程式碼動作、格式化；伺服器、其設定與同一檔案的多個伺服器都在 init 檔中設定
- 沒有內建按鍵。vim 按鍵配置、oil.nvim 風格的目錄編輯器、模糊搜尋器、lazygit 風格的 git 畫面和 which-key 都是 [`examples/`](examples) 裡的 Lisp 程式，由你載入、修改或替換

## 安裝

每個 [release](https://github.com/iceice666/med/releases) 都提供 Apple silicon macOS 用的 `.dmg` 與壓縮的 `med.app`，以及 x86_64 和 arm64 Linux 用的 `.deb` 與 `.AppImage`。

macOS 版沒有經過 Apple 開發者簽署，因此 macOS 會說下載來的副本「已損毀」。移到「應用程式」後，清除一次隔離標記即可：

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

`med` 接受一個專案目錄、要開啟的檔案，或什麼都不給（即目前目錄）。`med --help` 會列出選項：`--no-lsp`、`--no-session`、`--no-project-env`、`--config-dir DIR`、`--state-dir DIR` 的作用跟下面對應的環境變數一樣。不認得的選項會報錯；要開名字以 `-` 開頭的檔案，就放在 `--` 後面（`med -- -n`）。`med src/main.rs:12`、`med src/main.rs:12:5`（編譯器和 grep 印出的格式）與 `med +12 src/main.rs` 會在那一行、那一欄開檔；真的叫 `main.rs:12` 的檔案仍照原名開啟。`-c CMD` 會在檔案開好後執行一個 ex 命令，就像在 `:` 後面輸入；給多次就依序執行（`med -c vs -c 'eval (…)' a.rs`）。`med --version` 會印出版本後結束。已經有 med 在跑時，`med` 會把檔案交給它然後結束：檔案開在所屬專案的視窗，沒有的話開新視窗。沒有 med 在跑時，`med` 會啟動一個離開終端機的 med，然後結束；`--foreground`（或 `MED_FOREGROUND`）讓它留在終端機，錯誤訊息印在那裡，否則寫到狀態目錄的 `med.log`。`-n` 會另外啟動一個 med，`--no-lsp`、`--no-session`、`--no-project-env`、`--config-dir` 也一樣。`-w` 會等到這些檔案的 tab 都關掉（沒給檔案時等視窗關掉）才結束，所以 `git commit` 這類用途請設 `EDITOR="med -w"`。`med -` 會把 stdin 讀到結束，開在一個不對應任何檔案的 tab（`git diff | med -`），名稱是 `[No Name]`：`:w 檔名` 把它寫成檔案，改過之後就算未存檔。加上 `-w` 時，med 會等到這個 tab 關掉。放在 `--` 後面的 `-` 則是名叫 `-` 的檔案（`med -- -`）。在 med 裡執行 `:install_cli` 會把正在執行的 med 連結到 `~/.local/bin`，之後在 shell 裡就能用 `med`，不論是 med.app、AppImage 還是自己建置的都一樣。給它其他目錄（`:install_cli /usr/local/bin`）就連結到那裡；`!` 會取代那裡已經有的 `med`。沒有權限寫入時，它會顯示要執行的 `sudo ln -sf …`。有幾個指令不開視窗、在終端機裡就能用，只有放在第一個參數時才算（要開同名的檔案，寫 `med ./doctor`）：`med doctor` 會列出 med 在哪裡找東西、找到了什麼：init 檔、插件、git、curl 和目前目錄能用的語言伺服器。`med plugin install [名稱]` 與 `med plugin update [名稱]` 先列出插件會裝到的 commit，問過才裝那些 commit；`--yes` 不列也不問。`med plugin list` 與 `med plugin check` 列出插件和它們的問題。`med config install [REF] [--force]` 跟 `:install_default_config` 一樣寫入範例設定，`med install-cli [DIR] [--force]` 跟 `:install_cli` 一樣。成功時 exit code 是 0，失敗是 1，參數寫錯是 2。`scripts/bundle.sh [debug|release]` 會把執行檔包成 `med.app`。

環境變數：`MED_FONT`、`MED_FONT_SIZE`（預設 14）、`MED_NO_LSP`、`MED_NO_PROJECT_ENV`、`MED_NO_SESSION`、`MED_CONFIG_DIR`（預設為 `$XDG_CONFIG_HOME/med`，否則為 `~/.config/med`）、`MED_STATE_DIR`（預設為 `$XDG_STATE_HOME/med`，否則為 `~/.local/state/med`）、`MED_FOREGROUND`。

### Session

沒有指定檔案啟動時（`med` 或 `med dir`），med 會開啟這個專案上次結束時開著的內容：pane 的分割方式、每個 pane 裡的檔案，以及游標所在位置。已經不在磁碟上的檔案會略過，終端機與程式的文字永遠不會保存。指定了檔案（或 `-`）啟動時，med 只開那些檔案，結束時也不會動到專案的 session；不論哪種情況，`:mksession`（`:mks`）都會把目前開著的內容存起來。Session 存在 `MED_STATE_DIR` 底下的 `sessions/`，每個專案一個檔案；`MED_NO_SESSION` 可關閉此功能。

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
| `keys.mlisp` | LSP 按鍵（`gd`、`gr`、`K`）、分頁、窗格、flash 風格跳躍、`space` leader 鍵、`⌘` 快捷鍵 |
| `oil.mlisp` | 把目錄當成緩衝區來編輯，如同 oil.nvim（`space e`、`space -`） |
| `picker.mlisp` | 模糊檔案搜尋、專案搜尋、專案符號與最近的專案（`space f`、`space /`、`space S`、`space p`） |
| `structural.mlisp` | 像 IntelliJ IDEA 那樣的 structural search and replace：依結構找程式碼（`space R`） |
| `git.mlisp` | lazygit 風格的 git 畫面（`space g`） |
| `plugins.mlisp` | 查看、更新與尋找插件的畫面（`space P`） |
| `which-key.mlisp` | 停頓片刻後，列出接下來可按的鍵 |
| `todo.mlisp` | 在 TODO/FIXME/NOTE 行旁加上標示，`]T` / `[T` |
| `tree.mlisp` | 側邊欄的檔案樹（`space e`、`⌘B`）；`init.mlisp` 不會載入 |
| `dired.mlisp` | Emacs 風格的 dired 與 wdired（`space -`）；`init.mlisp` 不會載入 |
| `statusline.mlisp`、`titlebar.mlisp` | 以可編輯版面呈現的狀態列與標題列 |
| `rss.mlisp` | 訂閱閱讀器（`:newsticker`）；`init.mlisp` 不會載入 |
| `images.mlisp` | 側欄列出專案的圖片，每張圖開成一個分頁來看（`space i`）；`init.mlisp` 不會載入 |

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
- [範例程式](docs/examples.zh-TW.md)：oil、檔案樹、搜尋器、git 畫面、which-key 與 dired 的詳細說明
- [腳本](docs/lisp.zh-TW.md)：面板、版面、狀態列與標題列、宿主函式、hook、緩衝區 API 以及 Lisp 本身
- [插件](docs/plugins.zh-TW.md)：`use`、安裝與更新插件、插件畫面，以及在 GitHub 上找插件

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

[release-plz](https://release-plz.dev) 會在 `main` 上維持一個 release PR，依 conventional commits 更新版本號與 `CHANGELOG.md`。合併它會打上 `v{version}` 標籤，接著 `.github/workflows/release.yml` 用 [cargo-packager](https://github.com/crabnebula-dev/cargo-packager) 建置安裝包。在本機打包：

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
- [oil.nvim](https://github.com/stevearc/oil.nvim)、[lazygit](https://github.com/jesseduffield/lazygit)、[which-key.nvim](https://github.com/folke/which-key.nvim) 與 Emacs 的 dired：[`examples/`](examples) 裡的程式取用了它們的想法
- [tree-sitter](https://tree-sitter.github.io/) 及其語法
- [Catppuccin](https://github.com/catppuccin/palette)：佈景主題的配色（MIT）

## 授權

MIT。請見 [LICENSE](LICENSE)。
