# 命令列（CLI）規劃

> 狀態：草案（2026-12-08）。各 milestone 在 §6 的清單中，完成一個勾一個。
> §7 的問題（Q1–Q5）都已決定（2026-12-08），見 D4、D1、D8、D3、D11。其他決定見 §3。

## 1. 目標與不做的事

**目標**

- 在終端機裡用起來像一般的編輯器命令：`med src/main.rs:12`、`med --help`，以及在 `git commit` 時當 `$EDITOR`。
- 不需要視窗就能做的事（插件、預設設定、檢查環境），可以在終端機裡做，也能寫進 script 和 dotfiles。
- 在終端機裡開檔時，交給已經在跑的 med，而不是每次都多開一個 process。

**不做（至少第一版不做）**

- Windows（理由同 `plans/ci.md`）。
- 在終端機裡畫畫面的 TUI 模式。
- 遠端（ssh）編輯。

## 2. 現況

- `parse_args`（`crates/med/src/lib.rs`）：每個參數，是目錄的話第一個當專案根目錄，其他全部當成要開的檔案。**沒有任何選項**，所以 `med --help`、`med -n` 會開一個名叫 `--help`、`-n` 的新檔案。
- `--version` 在 GPUI 啟動前檢查，出現在任何位置都算：`med a.rs --version` 也只印版本。
- 從終端機啟動時，med 一直佔著那個終端機，直到 med 結束。
- 沒有單一實例：每次 `med` 都是新的 process，各有自己的 session、語言伺服器和插件狀態。`open_project`（`:project`）只會重用同一個 process 裡的視窗。
- 選項只能用環境變數：`MED_FONT`、`MED_FONT_SIZE`、`MED_NO_LSP`、`MED_NO_PROJECT_ENV`、`MED_NO_SESSION`、`MED_CONFIG_DIR`、`MED_STATE_DIR`、`MED_EXAMPLES_DIR`。
- `init_globals` 不需要視窗系統（註解寫明是給 headless 用的）。插件的安裝與更新目前是 ex 命令 `plugin.install`、`plugin.update`（`crates/med/src/plugins/commands.rs`），預設設定是 `:install_default_config`（`defaults.rs` + `workspace.rs`），都要從視窗裡執行。
- 安裝方式：macOS 的 .app/.dmg、Linux 的 .deb（`/usr/bin/med`，本來就在 `PATH` 上）和 AppImage。AppImage 的 `$OWD` 已經有處理（`launch_dir`）。
- **本次加入**：`:install_cli`（`crates/med/src/cli_install.rs`）把正在執行的 med 做成 symlink 放到 `~/.local/bin`（或給定的目錄）。AppImage 連到 `$APPIMAGE`；macOS 從下載資料夾直接執行（App Translocation）時拒絕；`med` 已經在 `PATH` 上而且就是這一個時，什麼都不做；沒有寫入權限時顯示要執行的 `sudo ln -sf …`。

## 3. 設計決定

### D1. 參數解析

新增 `crates/med/src/cli.rs`：把參數解析成一個 `Invocation`，`parse_args` 改成呼叫它。解析和執行分開，解析部分可以用表格測試，不必開視窗。

```rust
pub struct Invocation {
    pub root: Option<PathBuf>,
    pub files: Vec<FileArg>,      // 路徑 + 可選的行、欄
    pub stdin: bool,              // `-`
    pub commands: Vec<String>,    // `-c`、`+N`
    pub wait: bool,
    pub new_instance: bool,
    pub flags: Flags,             // D9
    pub action: Action,           // Open | Version | Help | Subcommand(…)
}
```

- 不認得的 `-x`、`--xxx`：印出錯誤和一行用法，exit code 2，不開視窗。
- `--` 之後全部當成路徑，`med -- -n` 可以開名叫 `-n` 的檔案。
- `--version`、`--help` 只在選項的位置才算，不再是「出現在哪裡都算」。
- 已決定（Q2）：用 `clap`（derive）。`--help`、`--version`、錯誤訊息和 exit code 2 都用 clap 的；`#[command(version)]` 印出的 `med 0.2.8` 跟現在的 `--version` 一樣。
- `-c` 用 `ArgAction::Append`，可以給多次。
- clap 不懂 `+12` 和 `file:12:5`：位置參數先全部收成字串，解析完再由 `cli.rs` 自己轉成 `FileArg`（D2）。
- `--version`、`--help` 要在 GPUI 啟動之前處理完，跟現在一樣不需要視窗。

### D2. 開檔的位置

- `med file:12`、`med file:12:5`：去掉結尾的 `:行` 或 `:行:欄`。**只在**原本的名字不存在、去掉後的名字存在（或它的目錄存在）時才這樣解讀，所以真的叫 `a:1` 的檔案還是開得到。這是編譯器和 grep 輸出的格式，從終端機複製過來就能開。
- `med +12 file`：vim 的寫法，等於 `-c 12`（D7），作用在它後面的第一個檔案。
- `Workspace::new` 的 `files` 不變（仍是路徑）。視窗開好後由 `Workspace::start(files, commands)` 把游標移到每個 `FileArg` 的位置並置中，再依序執行命令。M4 收到送進既有視窗的請求時，也呼叫 `start`。

### D3. 單一實例

- 已決定（Q4）：先做成一個使用者一個 med process，所有專案共用，跟現在 `:project` 的行為一致。以後若要改成每個專案一個，只要改 socket 的名字和請求的分派。
- med 啟動時，在 `MED_STATE_DIR` 裡開一個 unix socket（`med.sock`）。
- 之後在終端機執行 `med …`：先試著連線；連得上就把請求（目前目錄、`Invocation` 的內容、`-` 讀到的文字）用一行 JSON 送過去，由那個 process 處理：專案已經有視窗就用那個（`open_project`），沒有就開一個新視窗，然後開檔、跑 `-c`。
- 連不上（socket 檔還在但沒人接）：刪掉它，自己當 server。
- `-n` / `--new-instance`：不連線，自己開一個獨立的 process（除錯、測試用）。
- 專案環境本來就是每個 workspace 自己算的（`EnvCell`），所以從不同 shell 送來的請求不需要帶環境變數。

實作（M4，`crates/med/src/instance.rs`）：
- 連線或監聽在 GPUI 啟動前決定。socket 先用別的名字建立、設成 0600（`-c 'eval …'` 能跑程式碼，只有自己能連），再 hard link 到 `med.sock`：link 遇到已存在的檔案會失敗，所以同時啟動的兩個 med 只有一個監聽，另一個改成送過去。連不上的舊 socket 檔會被刪掉再接手。
- `--no-lsp`、`--no-session`、`--no-project-env`、`--config-dir` 只對新啟動的 med 有意義，所以這些選項等於 `-n`。`--state-dir` 換一個 socket。環境變數不影響。
- 請求是一行 JSON：`{"version":1,"start":{root, files, commands}}`，回覆是 `{"error":null}` 或錯誤訊息。版本不同時告訴使用者先關掉舊的 med，或用 `med -n`。路徑不是 UTF-8 時送不出去，會報錯。
- 第一個視窗開好、init 檔跑完後才開始處理請求；在那之前送來的請求等著。client 最多等 30 秒，逾時建議 `med -n`。
- 選視窗（`open_request`）：root 相同的視窗；沒有的話，檔案都在某個視窗的 root 底下就用那個；都沒有就開新視窗（沒給檔案時照常還原 session）。先把視窗帶到前面，再開檔、放游標、跑 `-c`。
- 每個連線一個 thread，回覆的 sender 跟著請求走，M5 的 `--wait` 可以留著它。
- med 結束時刪掉 socket，但只刪自己建立的（比對 inode）。被強制結束時留下的檔案由下一個 med 接手。
- 選視窗時，檔案同時在兩個巢狀專案底下，用最裡面的那個。
- **未確認：macOS 會不會把視窗帶到前面。** macOS 14 起，在背景的 app 用 `activateIgnoringOtherApps` 不一定搶得到焦點。M4 實測時送出請求後最前面的 app 不變。M5 實測（server 由離開終端機的 med 啟動、Finder 在最前面）時，幾次都有帶到前面，但同一台機器上另一個 med 正在使用，結果不能當準。試過讓 client 執行 `open -a <med.app>`：從 shell 直接執行的 med 不被 Launch Services 認得，`open -a` 反而啟動第二個 med，所以拿掉了。改由 Launch Services 啟動 server（`open -a med.app --args …`）沒有做：Launch Services 不傳 shell 的環境變數（`MED_STATE_DIR` 會不見，client 找錯 socket），而且同 bundle id 的另一個 med（例如 /Applications 裡的）可能被當成同一個。
- 未驗證：Linux（hard link 到 socket、Wayland 把視窗帶到前面）。
- 測試時出現過：其他測試同時啟動 git，在 macOS 建立 socket 與設定 close-on-exec 之間 fork，git 暫時握著已關掉的 socket。med 在 GPUI 啟動前、還沒有其他 thread 和子行程時就建立 socket，所以只會發生在測試裡；測試會等 socket 真的關掉。

### D4. 要不要離開終端機

已決定（Q1）：預設離開終端機，跟 `code`、`zed` 一樣：

- 送給已經在跑的 med 之後，命令立刻結束。
- 沒有在跑的 med 時，在 GPUI 啟動**之前**用 `setsid` 重新執行自己（stdin、stdout 導到 `/dev/null` 或 `MED_STATE_DIR` 的紀錄檔），然後命令結束。
- `--foreground`（或 `MED_FOREGROUND`）：照現在的方式佔著終端機，stderr 印在終端機上，除錯用。

實作（M5）：
- 只在 stdin、stdout、stderr 有一個是終端機，或給了 `-w` 時才離開。從 Finder、桌面啟動器啟動的 med 沒有終端機可離開，它自己就是留下來的那個，跟 M4 一樣。
- 沒有 med 在跑時，用 `setsid` 重新執行自己成為 `med --serve --state-dir …`（隱藏的選項）：它只監聽，不開視窗。原本的命令等它開始監聽（最多 10 秒），再跟平常一樣把請求送過去，所以第一個視窗也走 socket。`--serve` 30 秒內沒收到請求，或請求處理完沒有視窗時，就結束。
- 重新執行的是 `cli_install::program()`：AppImage 是 `$APPIMAGE` 本身，因為裡面的檔案只在它執行時才在。工作目錄是啟動時的目錄。
- `-n`（和等於 `-n` 的選項）、socket 連不上（`Alone`）、沒有狀態目錄時：用 `--foreground` 加上原本的參數重新執行，然後結束。
- 離開後的輸出寫到狀態目錄的 `med.log`（append，超過 1 MiB 就清空）。
- 子行程用隱藏的選項標記，不用環境變數：med 裡的終端機繼承 med 的環境，在裡面執行的 `med` 會被誤認。
- 實測（macOS）：離開後的 med 在自己的 session（PPID 1，沒有 tty），關掉啟動它的終端機後還在；第一個視窗會到最前面；`--foreground` 留在終端機。

### D5. `--wait`

- `-w` / `--wait`：命令不結束，連線保持開著；這次請求開的檔案的 tab 都關掉（或那個視窗關掉、med 結束）時，server 回一行，命令以 0 結束。
- 這樣 `EDITOR="med -w"`、`git config core.editor "med -w"` 就能用。
- `--wait` 一定走 D3 的 socket，就算 med 是這次才啟動的也一樣，這樣只有一套等待的方式。

實作（M5）：
- 請求多了 `wait`，協定版本升到 2：舊的 med 不會等，會直接回覆，所以要讓它說版本不同。回覆有兩行：第一行是開好了或錯誤訊息（30 秒逾時），第二行 `{"done":true}` 在關掉時送出（不限時）。只收到第一行連線就斷了（med 當掉）時，命令以 1 結束。
- 等的是：這次給的檔案在那個視窗裡都沒有 tab；沒給檔案時等視窗關掉。workspace 每次變動和每個視窗關掉時檢查（`waiting.rs`）。開好時就被 `-c wq` 關掉的也算。
- med 結束時，先把在等的連線都回完（最多等 1 秒）才結束，所以在最後一個視窗 `:wq` 時，`git commit` 不會失敗。實測 20 次都以 0 結束。
- `-n -w`，以及沒有 socket 時的 `-w`：留在終端機，等到那個 med 結束。
- 沒有終端機時（例如 GUI 的 git 工具設 `EDITOR="med -w"`）也一樣走 socket：沒有 med 在跑時照樣啟動一個離開的 med，等 tab 關掉。
- 已知限制：給的檔案一個 tab 都沒開成（讀不了、不是 UTF-8、被插件的 `open-with` 接走）時，`-w` 馬上以 0 結束。
- 已知限制：med 收到請求後當掉時，client 只說連線斷了，沒有指向 `med.log`。
- 未驗證：沒有 med 在跑時同時啟動兩個 `med`（`--serve` 發現別人在監聽而以 0 結束的那條路）；`--serve` 的第一個請求失敗後結束；在 med 自己的終端機裡執行 `med -w`；Linux。
- 實測：`EDITOR="med -w -c wq" git commit -e`，沒有 med 在跑和有 med 在跑時都成功。

### D6. 從 stdin 讀

- `med -`：先讀到 EOF，再開成一個 scratch tab（`editor::Scratch`，跟 `:help` 一樣），不和任何檔案連在一起，存檔時要給名字。
- 只有明確給 `-` 才讀；stdin 不是 tty 但沒有 `-` 時不讀，免得被 script 卡住。

實作（M6）：
- 改成不用 scratch tab：`Scratch` 沒有 `on_save` 時永遠不算未存檔，改過的內容 `:q` 就丟了；而且它會出現在 `scratch-tabs`、`scratch-name`，被當成程式的 tab，`open-scratch` 還會用名字找到它、換掉內容。現在是沒有路徑的一般 editor，名稱 `[No Name]`（跟 vim 一樣）：改過就算未存檔，`:q` 會擋；`:w` 說 `No file name`；`:w 檔名` 之後就是那個檔案。`-c` 在它上面執行。
- `-` 只在 `--` 之前才算 stdin，可以給多次（只讀一次）；`med -- -` 開名叫 `-` 的檔案。
- 在 `run()` 一開始就讀到 EOF（stdin 是終端機時先印一行 `reading from stdin (ctrl-d to end)`），不是 UTF-8 就 exit 1，跟開不是 UTF-8 的檔案一樣拒絕。
- 文字放在請求的 `start.stdin` 裡送，協定版本升到 3：版本 2 的 med 會忽略不認得的欄位，什麼都不開卻回覆成功。server 讀的一行上限從 1 MiB 改成 64 MiB；要送的請求超過時 exit 1，建議 `med -n -`。離開終端機時在啟動任何 med 之前就檢查；`--foreground` 而沒有 med 在跑時不送，由自己開，所以不受限。
- `-n`（離開終端機時）重新執行自己，stdin 改成 pipe，把讀到的文字寫進去再關掉，子程序照樣讀 `-`。
- tab 開在目前 pane 的最後（所以在給的檔案之後）、成為顯示的那個，在 `-c` 之前；送到已經開著的視窗時也一樣。內容是空的（只有換行）時算空白 tab，下一個開的檔案會取代它，跟 `[No Name]` 一樣。
- 給了 `-` 時新視窗不開 session，結束時也不寫 session，跟給了檔案一樣。
- `-w -` 等那個 editor 從所有 tab 消失（`:w 檔名` 之後也一樣，認的是 editor 而不是路徑）。
- 行尾和最後的換行跟開檔一樣處理：CRLF 寫回 CRLF；沒有最後換行時會補上，跟其他檔案一樣。
- `:wa` 跳過沒有名字的 tab（`0 file(s) written`），接著 `:qa` 會因為它未存檔而不結束，文字不會丟。
- 實測（macOS）：CRLF 與 UTF-8 的輸入經 `--serve`、已在跑的 med、`-n` 離開終端機、`--foreground -n` 四條路，用 `-c 'w out' -c q` 寫出來，`cmp` 都完全相同，結束後沒有 med 留著。`-w -` 時不是 UTF-8、超過 64 MiB 都在啟動任何 med 之前 exit 1。
- 已知限制：在已開專案的子目錄裡 `med -`，會開一個以子目錄為根的新視窗（跟不給參數的 `med` 一樣）。stdin 是空的時 `med -w -` 在下一個開的檔案取代那個空白 tab 時就結束。
- 未驗證：Linux；stdin 是終端機時打字再 ctrl-d；`med -` 在 med 自己的終端機裡。

### D7. 啟動時的命令

- `-c CMD`：開好檔之後執行 ex 命令，可以給多次，依順序執行。`+N` 就是 `-c N`。
- `:eval` 已經是 ex 命令，所以 `-c 'eval (…)'` 就能跑 mlisp，不另外加 `--eval`。
- 命令在 init 檔跑完、`opened` hook 之後才執行。

### D8. 不開視窗的子命令

已決定（Q3）：當成子命令，用 clap 的 subcommand。只在第一個參數的位置才認得；要開叫 `plugin` 的檔案，就寫 `med ./plugin` 或 `med -- plugin`。`--help` 要寫明這一點。

| 子命令 | 做的事 |
| --- | --- |
| `med doctor` | 版本、設定和狀態目錄、找到哪個 init 檔、已安裝的插件、`git`/`curl` 在不在，以及目前目錄的專案環境裡找得到哪些語言伺服器（`(lsp-servers)` 的內容）。 |
| `med plugin install [名稱] [--yes]`、`med plugin update [名稱] [--yes]` | 跟 ex 命令一樣，但印在終端機上。先列出會裝到（或更新到）的 commit，在終端機上問 `[y/N]`，答 y 就裝列出的那些 commit，即使分支在這期間又動了。stdin 不是終端機時只列出、不問，什麼都不做並 exit 1，讓 script 看得出來。有插件列出時就抓不到，其他的照樣裝，但 exit 1。`--yes` 不列不問，直接裝分支現在指的 commit，跟沒列過時的 `:plugin.install!` 一樣。 |
| `med plugin list`、`med plugin check` | 列出 init 檔用的插件（名稱、來源、ref 與 commit、有沒有載入）；`check` 印出 `:plugin.check` 的內容，有問題時 exit 1。 |
| `med config install [ref] [--force]` | `:install_default_config` 的終端機版本。不跑 init 檔，寫完後提示 `med plugin install`。 |
| `med install-cli [dir] [--force]` | `:install_cli` 的終端機版本，給 script 用（例如 `/Applications/med.app/Contents/MacOS/med install-cli`）。 |

插件和預設設定的程式碼要拆成不需要 `Workspace` 的函式，ex 命令和子命令都呼叫它。

實作（M3）：
- `install-cli`、`config install` 不需要 GPUI，在 `run()` 解析完參數就做完。
- `doctor`、`plugin` 要 init 檔裡的 `use`，所以用 `WindowingRequest::Headless` 啟動 GPUI（macOS 沒有 Dock 圖示，Linux 不需要 display），跟開視窗時一樣先讀 `themes/`（init 檔指定的 theme 不在時 init 檔會中斷），跑 init 檔，同步做完後用 `std::process::exit` 結束。
- 子命令跟 ex 命令共用 `fetch_all`、`install_jobs`、`pinned_updates`、`install_listing`、`update_listing`、`write_fetched`（`plugins/commands.rs`），終端機的部分在 `plugins/commands/shell.rs` 和 `subcommands.rs`。
- 提示要輸入的指令時，分 `Asked::Ex`（`:install_cli!`）和 `Asked::Shell`（`med install-cli --force`）。
- `-c` 跟子命令一起給時報錯（exit 2）。`med help` 開叫 `help` 的檔案。
- 已知限制：開著的 med 和 `med plugin install` 同時抓同一個 repository 時，兩邊不會互相等。
- 已知限制：`med plugin check` 印的是 `:plugin.check` 的內容，裡面的提示仍是 ex 命令（`:plugin.sync`、`:plugin.clean` 等）。

### D9. 用選項代替環境變數

`--no-lsp`、`--no-session`、`--no-project-env`、`--config-dir DIR`、`--state-dir DIR`，跟對應的環境變數設同一個 `Settings` 欄位；兩者都有時選項優先。環境變數保留。

### D10. 補完與打包

- `med completions bash|zsh|fish`：印出 shell 補完（用 `clap_complete`）。
- Homebrew cask 用 `binary "#{appdir}/med.app/Contents/MacOS/med"`，安裝時就放到 `PATH` 上，不必跑 `:install_cli`。
- exit code：0 成功，1 執行失敗，2 用法錯誤。

實作（M7）：
- `med completions SHELL`：bash、zsh、fish、elvish、powershell（clap_complete 的 `Shell`）。路徑參數用 `ValueHint` 標成檔案或目錄。clap_complete 也會列出隱藏的 `--serve`（沒辦法拿掉），所以它的說明改成寫明是給 med 自己用的。fish 的輸出不會補 `completions` 後面的 shell 名稱，med 在後面自己補一行。實測：bash 和 fish 實際補出選項、命令和 shell 名稱；zsh 只確認語法正確、compinit 會把 `_med` 註冊給 `med`。
- 打包：`scripts/completions.sh` 用剛建好的 `target/release/med` 寫出三個補完檔到 `target/completions`，由 `before-packaging-command` 跟授權檔一起執行。它們放進 med.app 的 `Contents/Resources/completions`（本機打包確認過，簽章仍然有效）；`.deb` 用 `files` 放到 bash、zsh（`vendor-completions`）、fish 找補完的地方。`.deb` 在 macOS 上打不出來，所以 `.deb` 的路徑沒驗證，要等 Linux 的 CI。
- Homebrew cask：`scripts/homebrew-cask.sh <tag>` 印出某個 release 的 cask。sha256 用 GitHub 記錄的 asset digest，不必下載。內容：`app`、`binary "#{appdir}/med.app/Contents/MacOS/med"`、三個補完、`depends_on arch: :arm64` 和 `macos: :ventura`、清掉 quarantine。Homebrew 7 不再接受 `postflight` 區塊，改用 `postflight_steps`（在 sandbox 裡執行）的 `run "/usr/bin/xattr"`。`brew style` 沒有問題，Homebrew 的 loader 讀得到每個 artifact；沒有實際安裝過（/Applications 已經有使用者自己的 med.app）。v0.2.8、v0.2.9 的 app 裡沒有補完檔，所以 cask 要從 v0.2.9 的下一個 release 開始用。GitHub 沒有記錄 digest 時，script 改成下載 zip 自己算（這條路沒實測）。
- tap：`iceice666/homebrew-tap`（public，2026-12-09 建立，只有 README）。release workflow 的 `homebrew` job 在 `package` 之後（Linux 失敗也照跑），只在那個 tag 是最新 release 時，用 main 上的 script 寫出 `Casks/med.rb` 並 push 到 tap。需要 med repo 的 secret `HOMEBREW_TAP_TOKEN`（能寫 tap 內容的 fine-grained token），沒有時只發警告、不做事。安裝指令：`brew install --cask iceice666/tap/med`。
- 未驗證：這個 job 還沒跑過（要等下一個 release）；actionlint 沒有裝，workflow 只確認 YAML 讀得進來。
- 文件：新增 `docs/cli.md`、`docs/cli.zh-TW.md`，README 的命令列段落縮成摘要並連過去。

### D11. `:install_cli` 的位置

已決定（Q5）：預設 `~/.local/bin`，不需要管理員權限；不在 `PATH` 上時 med 會提示。要放到別的地方就給目錄：`:install_cli /usr/local/bin`、`:install_cli ~/bin`（`~` 會展開）。沒有寫入權限時只顯示 `sudo ln -sf …`，不用 `osascript` 問密碼。M3 的 `med install-cli [dir]` 用同樣的規則。

## 4. 影響的檔案

- `crates/med/src/cli.rs`（新）：`Invocation`、解析、`--help` 的文字（D1、D2、D7、D9）。
- `crates/med/src/instance.rs`（新）：socket 的 server 和 client、請求的格式、`--wait` 的回覆（D3、D5）。
- `crates/med/src/lib.rs`：`run` 依 `Invocation` 分派；離開終端機（D4）；`parse_args` 移到 `cli.rs`。
- `crates/med/src/workspace.rs`：開檔帶位置；把外來的請求開在既有視窗；追蹤 `--wait` 的 tab。
- `crates/med/src/plugins/commands.rs`、`plugins/store.rs`、`defaults.rs`：拆出不需要 `Workspace` 的函式（D8）。
- `crates/med/src/cli_install.rs`：`install-cli` 子命令共用。
- `README.md`、`README.zh-TW.md`、`docs/`。

## 5. 測試

1. 解析：表格測試，參數 → `Invocation`。包括目錄和檔案混合、`--`、不認得的選項、`-`、`+N`、`file:12:5`、真的叫 `a:1` 的檔案存在時。
2. 位置：`#[gpui::test]` 開 `a.rs:3:2`，游標在第 3 行第 2 欄。
3. `-c`：依順序執行，在 init 檔之後。
4. 單一實例：暫存目錄裡的 socket；client 送請求後 server 開了檔；server 的錯誤傳回 client；沒人接的 socket 檔被取代；只刪自己的 socket；路徑太長時不監聽；版本不同；socket 是 0600；`-n` 和只對新 med 有意義的選項不連線；`open_request` 選對視窗；實際跑兩個 binary。
5. `--wait`：關掉 tab 後 client 收到回覆並結束。
6. 子命令：參數解析（只有第一個參數才是子命令）；`plugins_from_the_shell` 測 `plugin list/install/update/check` 與 `doctor` 的輸出，包含列出後分支又動了的情況；實際執行 binary 確認 exit code 0、1、2。
7. 實測（不進 CI）：`EDITOR="med -w" git commit`；離開終端機後關掉終端機，med 還在；AppImage；從 Finder 開的 med 收到終端機的請求。M5 在 macOS 做了前兩項；AppImage 和從 Finder 開的 med 還沒。

## 6. Milestones

- [x] **M0 `:install_cli`**：`cli_install.rs`、ex 命令、README。
- [x] **M1 參數解析與 `--help`**：`cli.rs`、不認得的選項報錯、`--`、選項（D1、D9）。測試 1。這一步不改開檔的行為以外的任何東西，可以單獨發布。
- [x] **M2 位置與啟動命令**：`file:行:欄`、`+N`、`-c`（D2、D7）。測試 2、3。
- [x] **M3 不開視窗的子命令**：`doctor`、`plugin`、`config install`、`install-cli`（D8）。測試 6。
- [x] **M4 單一實例**：socket、請求、開在既有視窗、`-n`（D3）。測試 4。
- [x] **M5 離開終端機與 `--wait`**：（D4、D5）。測試 5、7。
- [x] **M6 stdin**：`med -`（D6）。
- [x] **M7 文件與打包**：補完、Homebrew cask、`docs/` 和 README 的兩個語言版本（D10）。tap 的 job 要等下一個 release 才會第一次跑，見 D10。

M1–M3 不需要 socket，可以先做；M5 要等 M4。

## 7. 待確認

- ~~**Q1** 預設要不要離開終端機？~~ 已決定：要，`--foreground` 保留現在的行為（D4）。
- ~~**Q2** 解析器用 `lexopt` 還是 `clap`？~~ 已決定：`clap`（D1）。
- ~~**Q3** `med plugin` 要當子命令還是開叫 `plugin` 的檔案？~~ 已決定：當子命令，用 `./plugin` 或 `--` 開檔（D8）。
- ~~**Q4** 所有專案共用一個 med process，還是每個專案一個？~~ 已決定：先共用一個（D3）。一次當機會帶走所有視窗，這由 `plans/crash-recovery.md` 的復原檔來補。
- ~~**Q5** `:install_cli` 預設放在哪裡？~~ 已決定：預設 `~/.local/bin`，其他位置用參數指定（D11）。
