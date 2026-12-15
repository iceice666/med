[English](cli.md) | 繁體中文

# 命令列

在 shell 裡執行 `med`，會把檔案開在 med 的視窗裡，跟 `code`、`zed` 一樣；也有幾個不開視窗的命令。`med --help` 會列出所有選項。

## 開檔

```sh
med                      # 目前目錄
med path/to/project      # 專案目錄
med src/main.rs README.md
med src/main.rs:12       # 第 12 行，編譯器和 grep 印出的格式
med src/main.rs:12:5     # 第 12 行第 5 欄
med +12 src/main.rs      # 同上，vim 的寫法
```

- 第一個目錄就是專案。沒給目錄時，只給一個檔案的話，專案是它所在的 git repo，不在 repo 裡就是它的目錄；連檔案都沒給時是目前目錄（從 `/` 啟動時是家目錄，Finder 就是從 `/` 啟動的）。
- `file:12` 只有在沒有名叫 `file:12` 的檔案、而 `file`（或它的目錄）存在時，才當成行號。真的叫 `main.rs:12` 的檔案照原名開啟。
- `--` 之後的參數全部照原樣當路徑：`med -- -n` 開名叫 `-n` 的檔案，`med -- +3` 開名叫 `+3` 的檔案。
- 不認得的選項會報錯（exit code 2）。
- `-c CMD` 會在檔案開好後執行一個 ex 命令，就像在 `:` 後面輸入。給多次就依序執行：`med -c vs -c 'eval (…)' a.rs`。`:eval` 可以執行 Lisp，所以沒有 `--eval`。
- 給了檔案（或 `-`）啟動時，med 只開那些，不動專案的 session。什麼都沒給時，會開專案上次在那裡結束時開著的內容（見 README 的 Session）。

## 所有專案共用一個 med

第一個 med 在狀態目錄的 `med.sock` 上監聽。之後啟動的 `med` 把專案、檔案和 `-c` 命令送給它，然後結束：檔案開在所屬專案的視窗，或它們所在最內層專案的視窗，都沒有就開新視窗。med 會要求那個視窗跑到最前面，但 macOS 不一定照做。這個 socket 只有你自己能連，因為 `-c` 可以執行程式。

- `-n`（`--new-instance`）另外啟動一個 med。`--no-lsp`、`--no-session`、`--no-project-env`、`--config-dir` 也一樣，因為只有剛啟動的 med 能照這些選項做。
- 升級前啟動、還在跑的 med 是另一個版本，med 會這樣告訴你：把它關掉，或用 `med -n`。

## 離開終端機

沒有 med 在跑時，`med` 會在自己的 session 裡啟動一個 med，然後結束：關掉終端機不會關掉 med。它印出的訊息寫到狀態目錄的 `med.log`（超過 1 MiB 就重新開始）。

- `--foreground`（或 `MED_FOREGROUND=1`）讓 med 留在終端機直到結束，錯誤訊息印在那裡。
- 沒有終端機時啟動的 med（例如從 Finder 或桌面啟動器）沒有終端機可離開，會自己開視窗。

## 等待：`-w`

`med -w` 會等到它給的檔案都關掉（每個 pane 裡那個檔案的 tab 都關掉）才結束。沒給檔案時等視窗關掉。`git commit` 這類會啟動編輯器的程式需要這樣：

```sh
export EDITOR="med -w"
git config --global core.editor "med -w"
```

- `-w` 一定走 socket，所以沒有終端機時也能用，例如有視窗的 git 工具。
- med 結束時會先通知在等的命令，它們以 0 結束。med 在檔案關掉之前就停了（當掉）時，它們以 1 結束。
- 沒有開成 tab 的檔案（讀不到）不會等。

## 從 stdin 讀：`-`

```sh
git diff | med -
git log --oneline | med -w -   # 等它的 tab 關掉才結束
```

`-` 會把 stdin 讀到結束，開在一個不對應任何檔案的 tab，名稱是 `[No Name]`，放在給的檔案之後並顯示出來；`-c` 在它上面執行。

- 改過就算未存檔，所以 `:q` 不會把它丟掉；`:w` 會說 `No file name`，`:w 檔名` 把它寫成檔案，之後這個 tab 就是那個檔案。
- 行尾照原樣保留：讀到 `\r\n` 就寫回 `\r\n`。最後一行沒有換行時會補上，跟 med 寫的其他檔案一樣。
- 加上 `-w` 時，med 會等到這個 tab 關掉。
- 不是 UTF-8 的文字會被拒絕，跟不是 UTF-8 的檔案一樣。超過 64 MiB 就超過一個 med 送給另一個 med 的上限：用 `med -n -` 開在自己的 med 裡。
- stdin 是終端機時，med 會先說一聲，然後讀你輸入的內容，直到 ctrl-d。
- `--` 之後的 `-` 是名叫 `-` 的檔案：`med -- -`。

## 不開視窗的命令

這些命令只有放在第一個參數時才算；要開同名的檔案，寫 `med ./doctor` 或 `med -- doctor`。它們把結果印在終端機上，成功時 exit code 是 0，失敗是 1，參數寫錯是 2。

| 命令 | 作用 |
| --- | --- |
| `med doctor` | 列出 med 在哪裡找東西、找到了什麼：它的目錄、init 檔、插件、git、curl，以及目前目錄的專案能用的語言伺服器。 |
| `med plugin install [名稱]` | 列出 init 檔用到的插件（或指定的那個）會裝到的 commit，問過才裝那些 commit。stdin 不是終端機時只列出，並以 1 結束。`--yes` 不列也不問，直接裝。 |
| `med plugin update [名稱]` | 同上，對已安裝插件的更新。 |
| `med plugin list` | init 檔用到的插件，以及每個所在的 commit。 |
| `med plugin check` | 插件有什麼問題，跟 `:plugin.check` 說的一樣。 |
| `med config install [REF] [--force]` | 寫入範例設定，跟 `:install_default_config` 一樣；用這個版本的 tag，或 `REF`。`--force` 會覆寫。 |
| `med install-cli [DIR] [--force]` | 把 `med` 放到 shell 的 PATH 上，跟 `:install_cli` 一樣（見下面）。 |
| `med completions SHELL` | 印出 `bash`、`zsh`、`fish`、`elvish` 或 `powershell` 的補完（見下面）。 |

## 把 med 放到 PATH 上

在 med 裡執行 `:install_cli`（或 `med install-cli`），會把正在執行的 med 連結到 `~/.local/bin`，不論是 med.app、AppImage 還是自己建置的都一樣。給它其他目錄就連結到那裡（`:install_cli /usr/local/bin`；`~` 是家目錄）。`!`（或 `--force`）會取代那裡已經有的 `med`。沒有權限寫入時，它會顯示要執行的 `sudo ln -sf …`；那個目錄不在 PATH 上時也會說。

`.deb` 會自己把 `med` 放在 `/usr/bin`，Homebrew cask（`brew install --cask iceice666/tap/med`）則放在 Homebrew 的 `bin`。

## Shell 補完

`med completions SHELL` 會印出讓 shell 補完 med 的選項、命令和路徑的內容。放到你的 shell 讀補完的地方：

```sh
med completions bash > ~/.local/share/bash-completion/completions/med
med completions fish > ~/.config/fish/completions/med.fish
# zsh：放在 $fpath 裡的目錄，~/.zshrc 執行 compinit 之前
mkdir -p ~/.zfunc && med completions zsh > ~/.zfunc/_med
#   並在 ~/.zshrc 加上：fpath=(~/.zfunc $fpath); autoload -U compinit; compinit
```

`.deb` 和 Homebrew cask 會裝好 bash、zsh、fish 的補完。med.app 把它們放在 `Contents/Resources/completions`，由 cask 連結。release workflow 用 `scripts/homebrew-cask.sh` 把 cask 寫進 [iceice666/homebrew-tap](https://github.com/iceice666/homebrew-tap)。

## 選項

| 選項 | 作用 |
| --- | --- |
| `-c CMD` | 檔案開好後執行一個 ex 命令；可以給多次 |
| `-n`、`--new-instance` | 另外啟動一個 med |
| `-w`、`--wait` | 等檔案（或視窗）關掉才結束 |
| `--foreground` | 留在終端機直到 med 結束（同 `MED_FOREGROUND`） |
| `--no-lsp` | 不啟動語言伺服器（同 `MED_NO_LSP`） |
| `--no-session` | 不開也不保存專案的 session（同 `MED_NO_SESSION`） |
| `--no-project-env` | 用 med 自己的環境，不用登入 shell 和 direnv 的（同 `MED_NO_PROJECT_ENV`） |
| `--config-dir DIR` | init 檔和主題所在的地方（同 `MED_CONFIG_DIR`） |
| `--state-dir DIR` | session、undo 紀錄、未存檔的修改、當機紀錄、插件、socket 和紀錄檔所在的地方（同 `MED_STATE_DIR`） |
| `-h`、`--help` | 印出選項 |
| `-V`、`--version` | 印出版本 |

選項和環境變數都有時，選項優先。補完也會列出 `--serve`，那是給 med 自己用的：離開終端機的 med 用它啟動留下來的那個 med。

## 環境變數

| 變數 | 作用 |
| --- | --- |
| `MED_CONFIG_DIR` | init 檔所在的地方；預設 `$XDG_CONFIG_HOME/med`，否則 `~/.config/med` |
| `MED_STATE_DIR` | med 寫東西的地方；預設 `$XDG_STATE_HOME/med`，否則 `~/.local/state/med` |
| `MED_FONT`、`MED_FONT_SIZE` | 字型和字級（預設 14） |
| `MED_NO_LSP`、`MED_NO_SESSION`、`MED_NO_PROJECT_ENV` | 跟上面對應的選項一樣，只要有設，即使是空的 |
| `MED_NO_RECOVERY` | 不在硬碟上保留未存檔的修改，只要有設，即使是空的（見[按鍵](keys.zh-TW.md)） |
| `MED_FOREGROUND` | 跟 `--foreground` 一樣，設成非空的值時 |
| `MED_EXAMPLES_DIR` | `med:` 插件直接從這個 `examples/` 的 checkout 拿，不安裝 |
