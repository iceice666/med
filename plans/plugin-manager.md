# 插件管理系統規劃

> 狀態：草案（2026-12-06）。各 milestone 在 §10 的清單中，完成一個勾一個。
> 所有設計問題都已決定，見 §11 的決定紀錄。

## 1. 目標與不做的事

**目標**

- 在 `init.mlisp` 裡用一行宣告一個插件，用指令安裝、鎖定版本、更新、回滾、移除。
- 啟動時完全不碰網路：只讀本機已經裝好的 checkout。
- 同一份設定在另一台機器上可以重現（lockfile 跟著 dotfiles 走）。
- 停用、移除、重載之後，插件留下的東西（鍵、指令、選項、panel、hook）真的消失。
- 每個插件是一個 module：自己的名稱不會和別人的撞在一起，對外只露出它 export 的名稱。
- 知道每個指令、每個鍵、每個 panel 是哪個插件定義的；兩個插件衝突時說出來。
- 管理介面本身是 `examples/` 裡的一個 Lisp 程式，延續「編輯器沒有內建 UI，全部是 Lisp」的設計。
- 現在的 `(load "gh:owner/repo/path@ref")` 照常可用，沒寫 `module` 的檔案行為不變。

**不做（至少第一版不做）**

- 沙箱 / 權限系統：插件和 init 檔一樣有完整能力（`spawn`、`delete-file`…）。改用「更新前看 diff」和「鎖 SHA」來管控信任。
- 自己架設的 registry：改用 GitHub topic `med-plugin` 搜尋（§5.1）。
- 語意化版本求解：依賴是扁平的，不解 semver 範圍。
- Rust 寫的原生插件（dylib / WASM）。
- macro：`med-lisp` 還沒有 macro，module 系統不依賴它。

## 2. 現況

插件目前就是 `.mlisp` 檔：

- `load` 讀本機檔，或用 `curl` 從 `raw.githubusercontent.com` 一次抓一個檔案（`crates/med/src/github.rs`），快取在 `$MED_STATE_DIR/github/<owner>/<repo>/<ref>/`。`:fetch` 會重新下載。
- 單位是**檔案**，不是 repo：要知道一個插件有哪些檔，只能把它跑一遍。沒有 SHA、沒有 lockfile、沒有「已安裝清單」。只能用公開 repo。
- 單一 interpreter，單一全域命名空間（`Interp.globals`，一個 `HashMap<Symbol, Value>`）。範例靠前綴約定（`picker-*`、`todo-*`）避免撞名。一個插件 `(def message ...)` 就會蓋掉內建的 `message`，所有人一起壞。
- `med-lisp` 是 lexical scope：`Lambda` 帶著它的 `Env`（一串 `Scope`），找不到的名稱最後去 `Interp.globals` 找。
- 載入錯誤：`load_file` 把錯誤記成訊息；但巢狀 `load` 的錯誤會往上傳，整個 init 檔就停在那裡，後面的插件都沒載入。
- `:install_default_config`（`defaults.rs`）有「全部抓到才寫入」和「不覆蓋既有檔」的邏輯，可以重用。
- examples 之間幾乎不共用全域名稱：唯一跨檔用到的是 `init.mlisp` 呼叫 `which-key.mlisp` 的 `which-key-help-key`。改成 module 的成本很低。

### 2.1 插件能登記的東西、存在哪、重載時會不會清掉

這張表決定停用、移除、重載能不能做對。

| 呼叫 | 狀態存在哪 | `reset_panels` 會清？ | 能撤銷？ |
| --- | --- | --- | --- |
| `def` / `defn` 定義的全域名稱 | `Interp.globals` | 否 | 否：`Interp` 沒有移除全域名稱的 API |
| `set!` 改全域名稱的值（包括別人的） | `Interp.globals` | 否 | 否；這是設定插件的正常方式，不算衝突 |
| `defcommand` | `Commands`，`Handler::Script` | 否 | 否：舊的留著，只能被覆蓋 |
| `bind` / `bind-keys` / `defkeys` / `unbind`（mode 表） | `VimGlobal` 的 keymap | 否 | `unbind` 只能一個一個拿掉 |
| `bind` 到 panel 表 | `PanelKeymaps` | 否 | 同上 |
| `bind 'app`（⌘ 快捷鍵） | `Script.app_keys` 加上 GPUI 的 `cx.bind_keys` | 否 | GPUI 的綁定無法單獨移除 |
| `set-buffer-keys` | 每個 buffer 自己的表 | 否 | 否 |
| `set-option` / `set-buffer-option` | `Settings`、vim 選項、buffer 選項 | 否 | `reset-buffer-option` 只針對 buffer |
| `defpanel` / `set-layout` | `UserPanels`、`Layouts` | **是** | 是 |
| `add-hook` | `Script.hooks` | **是** | 只能全部清 |
| `after` | `Script.timers` | **是** | `cancel` |
| `set-theme-color` | 主題覆蓋色 | **是**（`clear_colors`） | 是 |
| `lsp-server` / `deflanguage` | `LspConfig` | **是** | 是 |
| `decorate` | 每個 buffer 的 decoration group | 否 | `(decorate group nil)` |
| `open-scratch` / `open-terminal` | workspace 的 tab | 否 | 由使用者關 |

結論：今天重新跑 init 檔只會清掉一半。要做停用、移除，得先把另一半補齊。

## 3. 核心決策

### D1. 重載 = 整個重來（full reset），不做「逐插件撤銷」

med 沒有內建鍵，預設狀態是空的，所以「全部清掉再照設定跑一次」既簡單又正確：

- 換一個新的 `Interp`（`script::init` 已經會建立）。所有 module 也跟著一起清掉。
- 移除所有 `Handler::Script` 指令。
- 清空 mode keymap、`defkeys` 的表、`PanelKeymaps`；程式綁在 GPUI 的 `app` 快捷鍵（`unbind` 蓋上的 `NoAction` 也算）照記下的位置拿掉，其他的重新綁回去。
- 選項回到程式第一次 `set-option` 之前的值（所以環境變數和啟動時給的值都還在）。
- 現有的 `reset_panels` 那一半照舊。
- **每個 tab 自己的東西保留**：鍵表、`:w` 回呼、tab 自己的選項、decoration。否則開著的 oil、dired 會失去鍵和 `:w`。舊的 closure 在新 interpreter 裡會找到重新定義的函式，所以照樣能用；而 oil、dired 記在全域變數裡的清單狀態被清空，`:w` 只會說沒有要改的，不會動到檔案（有測試）。停用插件之後要清掉它留下的 decoration 和 tab 選項，等 M2 有 ownership 再做。

停用、啟用、移除、更新、回滾都變成「改清單，然後整個重載」。逐插件撤銷要在每個登記點記帳，邊界情況多（一個插件 `unbind` 了另一個的鍵），價值不夠。

**要先驗證的風險**（M0）：

- GPUI 的 `app` 綁定：keymap 只會往後加，所以記下程式綁的每一筆的位置，重載時把那些拿掉、其餘的清掉重綁。（M0 已做）
- **重入**：程式在跑的時候 `Script.interp` 是 `None`。重載可能從 Lisp 裡被呼叫（`(run "workspace.reload_init")`、`on-click`、`:eval`），所以重載不能當場做，要排到目前這次呼叫回來之後。（M0 已做）
- **還在路上的一次性回呼**：timer 會被清，但 `spawn`、`grep`、`git`、`copy-file`、`structural-search`、`workspace-symbols`（以及之後的 `plugin-updates`、`plugin-search`）的回呼經過 `in_background` / `call_back`。`Script` 有一個重載世代編號（generation），回呼帶著它，世代不符就丟掉。（M0 已做）tab 的 `:w` 回呼不丟，見上面。

### D2. 記錄「誰登記的」（ownership），用來顯示和偵測衝突，不用來撤銷

`Script.loading` 已經知道現在正在載入哪個檔。加一個「目前的插件」（`Option<PluginId>`），每個登記點（`defcommand`、`bind`、`defpanel`、`add-hook`、`set-option`）都記下 owner。用途：

- `:help` 和插件管理畫面顯示「這個指令來自 `picker`」。
- 衝突警告：兩個插件綁同一個鍵、定義同一個指令、同一個 panel 名稱、設同一個選項。後面的覆蓋前面的（跟現在一樣），但 `:plugin.check` 會列出來。
- Lisp 的名稱不需要記 owner：module（D9）讓名稱本來就不會撞在一起。
- 指令、panel、key table 仍然是全域的。建議指令以 module 名稱開頭（`harpoon.mark`），panel 用 module 名稱；不這樣做的，`plugin.check` 提醒，但不擋。

### D3. 單位是 git repo，用 `git` CLI 抓，不用 raw URL

| | `git` CLI | codeload tarball + `curl` |
| --- | --- | --- |
| 拿到 commit SHA（給 lockfile） | `git rev-parse`，直接有 | 要打 GitHub API，未登入每小時 60 次 |
| 更新前看改了什麼 | `git log` / `git diff old..new` | 要自己比對 |
| 私有 repo、非 GitHub（GitLab、自架） | 可以，用使用者的 git 憑證 | 不行 |
| 依賴 | 要有 `git`（med 本來就需要：git 畫面、`med-git`） | 只要 `curl` |

選 `git`。在 `med-git` 加不需要工作目錄的函式：`clone`（`--filter=blob:none`）、`fetch`、`rev_parse`、`worktree add --detach`、`log a..b`、`diff a..b`。所有網路操作都放在 `in_background`，不卡主執行緒。

既有的 `gh:` 單檔載入（`github.rs`）保留不動，當成「輕量、不鎖版本」的路徑。

### D4. 檔案放哪

| 東西 | 位置 | 原因 |
| --- | --- | --- |
| 宣告 | `init.mlisp` 裡的 `(use ...)` | 一個設定檔就看得到全部 |
| lockfile | `<config>/plugins.lock`（JSON） | **已決定**：跟 dotfiles 一起進版控，換機器能重現 |
| checkout | `$MED_STATE_DIR/plugins/<host>/<owner>/<repo>/` 放一個 clone，`.../worktrees/<sha>/` 每個 SHA 一個 worktree | 回滾只是換一個目錄；更新失敗不會留下半新半舊的檔；同一個 repo 的多個插件（例如 examples）共用一個 clone |
| 這台機器的狀態（停用清單、最近幾個 SHA、上次載入耗時、錯誤） | `$MED_STATE_DIR/plugins/state.json` | 屬於這台機器，不進 dotfiles |

lockfile 用 JSON（`serde_json` 已是依賴），因為它是機器寫的，不是給人手改的。

### D5. 宣告方式：`use`

```lisp
; ~/.config/med/init.mlisp
(use "med:vim")                                     ; med 自己的 examples，見 D10
(use "med:picker")
(use "gh:someone/med-surround")                     ; 預設分支，入口 init.mlisp
(use "gh:someone/med-harpoon" :ref "v1.2")          ; tag、分支或 SHA
(use "gh:someone/plugins" :path "zen"               ; monorepo 的子目錄
     :entry "zen.mlisp")
(use "~/code/med-myplugin")                          ; 本機目錄：開發用，不鎖、不抓
(use "gh:someone/med-rss" :disabled true)           ; 裝著但不載入
(use "gh:someone/med-zen"
     :config (fn () (set! zen/width 100)))           ; 載入後馬上跑
```

- `use` 在呼叫的當下就載入（照 init 檔的順序），跟 `load` 一樣好預測。
- 插件的名稱就是它入口檔 `module` 宣告的名稱（D9）；入口檔沒有 `module` 的舊式插件，用 repo 名稱去掉 `med-` 前綴，並在 `user` module 裡跑（行為和今天的 `load` 一樣）。
- **沒安裝：只提醒**（已決定）。記一則訊息「`harpoon` 尚未安裝，`:plugin.install` 安裝」，然後繼續下一個。啟動時不會自動下載。
- 每個插件各自 catch 錯誤：一個插件壞掉，不會讓後面的插件和 init 檔剩下的部分都沒載入。錯誤記在該插件名下。
- 不在 init 檔裡、但在 lockfile 裡的插件不載入；`:plugin.clean` 會清掉它。
- **宣告和 lockfile 不一致**（例如把 `:ref "v1.1"` 改成 `"v1.2"`，但還沒 `:plugin.install`）：啟動不能上網，所以照 lockfile 的 SHA 載入，記一則訊息「`harpoon` 宣告 v1.2，鎖的是 v1.1 的 SHA，`:plugin.sync` 更新」，`plugin.check` 也會列出來。

### D6. 插件的 metadata 就寫在入口檔的 `module` 表單裡

不另外放 `plugin.mlisp`。入口檔的第一個表單是 `module`（D9），裡面就有 metadata。安裝、列清單、檢查依賴時，med 只用 reader 讀這一個表單，**不執行**插件的程式碼：

```lisp
; init.mlisp of gh:someone/med-harpoon
(module harpoon
  :description "Marks four files and jumps between them"
  :med ">=0.3.0"                          ; 需要的 med 版本（只支援 >=）
  :requires ("gh:someone/med-picker")     ; 其他插件，寫法和 use 相同
  :export (mark jump marks width))
```

repo 的說明和 star 數在搜尋時直接拿 GitHub 的（§5.1），不用重複寫。

### D7. 依賴：在安裝時解析，啟動時照 lockfile 深度優先載入

`use` 是當場載入（D5），所以啟動時沒辦法先看完所有 `use` 再排序。因此分成兩個時間點：

- **安裝 / sync 時解析**：`plugin.install` 和 `plugin.sync` 先把 init 檔裡所有 `use` 收集起來（只記錄、不載入），看得到全部宣告後再解析依賴，把整組結果（包括隱含依賴和它們的 SHA）寫進 lockfile。
  - `:requires` 的插件如果使用者沒有自己 `use`，就自動加進來（lockfile 標 `"implicit": true`）。
  - 兩個插件需要同一個依賴的不同 ref：用使用者自己 `use` 寫的那個；都沒寫就用第一個看到的，`:plugin.check` 報警告。
- **啟動時載入**：`(use A)` 先深度優先載入 A 的 `:requires`，SHA 取自 lockfile，然後才載入 A。「正在載入中」的集合用來偵測循環：有循環就報錯，循環上的插件都不載。
- 之後走到使用者自己寫的 `(use B)` 時，B 已經因為是 A 的依賴而載入過：只跑 B 的 `:config`，不重載。如果那裡的 `:ref` 和 lockfile 不一致，照 D5 的「不一致」規則提醒。
- 插件程式碼裡用 `(import picker)` 取用依賴的名稱（D9）。`import` 一個還沒載入的 module 會報錯，訊息指出要 `use` 哪一個。

### D8. 信任模型

沒有沙箱。插件和 init 檔權限相同。取而代之：

- `:plugin.install` 第一次裝一個插件時，顯示 repo、ref、解析到的 SHA，要使用者確認。
- `:plugin.update` 分兩步：先 `fetch` 並列出每個插件的 `git log old..new`（可以展開看 diff），使用者確認後才切換並寫 lockfile。
- lockfile 永遠記 SHA，不記分支名，所以 force-push 不會悄悄換掉程式碼。
- 文件明講：插件可以讀寫檔案、執行程式。module 只隔開名稱，不是安全邊界。

### D9. module 系統（已決定要做）

#### 要解決的問題

- 插件之間的名稱互相蓋掉（今天一個 `(def message ...)` 就能讓所有人壞掉）。
- 插件內部的輔助函式全部暴露在外。
- 名稱很長（`which-key-help-key`），因為只能靠前綴。

#### 寫法

```lisp
; which-key.mlisp
(module which-key
  :export (help-key delay))

(def delay 300)                       ; 這個 module 自己的 delay
(defn table-rows (table) ...)         ; 沒有 export：外面看不到
(defn help-key (table keys) ...)
```

```lisp
; 使用的一方
(import which-key)                    ; which-key/help-key
(import which-key :as wk)             ; wk/help-key
(import which-key :only (help-key))   ; 直接寫 help-key
(which-key/help-key 'oil "g?")
(set! which-key/delay 500)            ; 設定別人 export 的變數
```

#### 規則

1. **一個檔案最多一個 `module`，而且必須是第一個表單。** 它之後的表單都在這個 module 裡定義。
2. **沒有 `module` 的檔案，加入載入它的那一方的 module。** 所以一個插件可以拆成好幾個檔，用 `load` 互相載入，共用同一個 module（examples 今天就是這樣寫）。init 檔和 `:eval` 在 `user` module。
3. **名稱查找順序**：區域變數（`let`、參數）→ 這個 module 自己定義的 → `:only` import 進來的 → `core`。`core` 是內建函式和 med 的 host 函式（`bind`、`defpanel`…）。
4. **`def` 永遠定義在目前的 module。** 在 module 裡 `def` 一個和 `core` 同名的名稱，只會在這個 module 裡遮住它，別人不受影響；`core/str` 還是原本的。`set!` 不能改 `core` 的名稱（以前可以，現在一個插件不能再讓大家的 `message` 一起壞掉）。
5. **限定名稱 `mod/name`**：`/` 前面是 module 名稱或 `:as` 給的別名，後面必須是 export 的名稱。單獨的 `/`（除法）不受影響。現有的 examples 和內建函式裡沒有名稱含 `/`，不會衝突。
6. **`set!` 可以改別的 module export 的變數**（`(set! zen/width 100)`）。這是設定插件的方式，取代今天直接 `set!` 全域名稱。沒有 export 的不能改。
7. **函式記得自己的 module。** `Lambda` 和每個 `Scope` 都帶著 module；呼叫它時，函式本體裡的名稱在它定義的 module 裡找，不是在呼叫者的 module 裡找。hook、`on-click`、`after`、`spawn` 的回呼都是函式，所以自動正確；tail call 帶著 scope，所以也不用另外處理。函式同時記著 module 的名稱：M0 會把舊 interpreter 的 closure 留到新的裡（tab 的 `:w`），所以進入函式時若位置上已經不是那個 module，就用名稱重找；找不到就回報「not loaded any more」，不會當掉。
8. **module 名稱撞了**：同一個檔案重新載入時可以再次宣告（名稱重新定義）；別的檔案宣告同一個名稱就是錯誤。M3 之後，這個錯誤記在第二個插件名下，它不載入。`core` 和 `user` 是保留名稱。
9. **除錯**：在最上層寫 `(in-module harpoon)`（名稱不加引號，和 `import` 一致），之後到這次求值結束的表單都在那個 module 裡跑，看得到沒有 export 的名稱。直譯器分不出 `:eval` 和檔案，所以不限制只能在 `:eval` 用，只在文件裡說它是除錯用的。

#### 實作重點（`crates/med-lisp`）

- `Interp.globals` 留著當 `core`；另外有 `modules: Vec<Module>`（`user` 在第一個）和 `by_name`。`Module { defs, exports, aliases, imported, origin }`，再加「最上層目前的 module」。
- reader 不用改：`which-key/help-key` 本來就讀成一個 symbol。只有在 module、import 和 `core` 都找不到時才拆 `/`，所以一般的查找不用切字串。
- `Interp::define` / `define_native`（host 用的）定義在 `core`；`Interp::global` 先找 `user` 再找 `core`。med 這邊的程式碼幾乎不用改。
- `module`、`import`、`in-module` 是新的 special form。`eval_file(source, origin)` 記下宣告 module 的檔案；med 的 `load` 傳入檔案的完整路徑（GitHub 的檔案用 `gh:` 名稱）。host 的函式（例如 `load`）執行時，「目前的 module」是呼叫它的程式碼所在的 module，所以沒有 `module` 的檔案會加入載入它的 module。每個切換 module 的地方都在結束時還原，出錯也一樣。
- 效能：百萬次尾呼叫的測試從 0.26 秒變成 0.30 秒（release，約慢 15%）：查 core 的名稱前要先查 module 自己的和 import 的，進入函式時要確認 module。之後若有需要，可以快取查找結果。
- 在 `med-lisp` 的 repl 和單元測試裡就能完整測試，不需要編輯器。

### D10. examples 改成插件（已決定）

- `med:name` 是 `gh:iceice666/med` 的縮寫，`:path "examples"`，`:entry "name.mlisp"`，ref 是**正在跑的 med 版本的 tag**（`v0.3.0`）。所以 `(use "med:picker")` 就是 med 版本對應的 picker。
- 所有 `med:` 插件共用一個 clone，每個版本一個 worktree。
- 每個 example 加上 `module` 表單和 `:export`。互相依賴的寫進 `:requires`（目前只有 `init.mlisp` → `which-key`）。`examples/init.mlisp` 改成一串 `(use "med:...")`，可以當範本，也能讓整組一起用。
- **升級 med 之後**：lockfile 鎖的還是舊 tag 的 SHA，照 D5 的「不一致」規則提醒，`:plugin.sync` 就換到新版本的 examples。
- `:install_default_config` 改成：寫一個只有 `(use "med:...")` 的 `init.mlisp`，然後跑 `plugin.install`。不再把 examples 複製到設定目錄。
- 想改 examples 的人：`:plugin.eject picker` 把那個插件目前的檔案複製到 `<config>/plugins/picker/`，然後提醒把 `use` 改成本機路徑（和 `plugin.remove` 一樣只提醒，不動 init 檔）。
- 從原始碼 checkout 跑的開發版：`MED_EXAMPLES_DIR` 或 `(set-option 'med-examples-dir "...")` 讓 `med:` 指到本機的 `examples/`，不鎖、不抓，方便開發 examples 本身。

## 4. 指令

全部是一般指令（`Commands` 裡的內建指令），可以綁鍵、在 `:` 打，也可以從 Lisp `run`。

| 指令 | 做什麼 |
| --- | --- |
| `plugin.install [name]` | 安裝 init 檔裡宣告但還沒裝的插件（或指定的那一個），寫 lockfile，然後重載 |
| `plugin.sync` | 讓本機和宣告、lockfile 一致：缺的就裝，SHA 不同就切過去。換新機器、升級 med 之後用這個 |
| `plugin.update [name]` | 抓新版、列出改變、確認後切換、寫 lockfile、重載 |
| `plugin.rollback [name]` | 切回上一個 SHA（`state.json` 保留最近幾個） |
| `plugin.enable name` / `plugin.disable name` | 改 `state.json` 的停用清單，然後重載；不改 init 檔 |
| `plugin.remove name` | 從 lockfile 拿掉並刪除 checkout。**只提醒**要刪 init 檔裡的那行 `use`，不自動改 |
| `plugin.eject name` | 把插件的檔案複製到設定目錄，提醒把 `use` 改成本機路徑（D10） |
| `plugin.clean` | 刪掉沒有任何 `use` 指到的 checkout 和舊 worktree |
| `plugin.check` | 健康檢查：沒裝的、宣告和 lockfile 不一致的、med 版本不符、依賴缺漏、衝突（D2）、module 名稱衝突、載入錯誤、載入耗時 |
| `plugin.reload` | 整個重載（D1）；現在的重新跑 init 檔改為呼叫它 |
| `plugin.list` | 沒有 UI 時，把清單寫到一個 scratch tab |

## 5. 給 Lisp 的函式（UI 用）

| 函式 | 給 / 做 |
| --- | --- |
| `(plugins)` | `((:name :source :ref :sha :installed :enabled :loaded :error :load-ms)...)` |
| `(plugin-info name)` | 單一插件的完整資料：metadata、依賴、export 的名稱、它登記的指令／鍵／panel |
| `(plugin-owner kind name)` | 某個指令、鍵、panel、選項是誰定義的；`kind` 是 `'command` `'key` `'panel` `'option` |
| `(plugin-updates function)` | 背景 fetch，回呼得到每個插件的 `(:name :from :to :log)` |
| `(plugin-search query function)` | 見 §5.1 |
| `(modules)`、`(module-exports name)` | 已載入的 module，和某個 module export 的名稱 |

### 5.1 用 GitHub topic 找插件（已決定）

- 插件作者在 repo 加上 topic `med-plugin`。
- `(plugin-search query function)` 在背景用 `curl` 打 `https://api.github.com/search/repositories?q=topic:med-plugin+<query>&sort=stars`，回呼得到 `((:repo :description :stars :updated :url)...)`。
- 未登入的搜尋 API 每分鐘只能打 10 次：輸入時要等使用者停下來再搜（像 `grep` 一樣只回答最後一次），結果在 `state.json` 快取幾分鐘。如果設定了 `GITHUB_TOKEN` 就帶上，額度變大。
- 搜尋要用到網路，只在使用者打開搜尋畫面時才搜，啟動時絕不搜。
- 從搜尋結果「安裝」：打開 `init.mlisp`，在最後加上 `(use "gh:owner/repo")` 但**不存檔**，讓使用者看過再 `:w`，然後 `:plugin.install`。這樣 init 檔永遠是使用者自己確認過才改的，和「`plugin.remove` 只提醒」的原則一致。

### 5.2 管理畫面

`examples/plugins.mlisp`（本身也是 `med:plugins` 插件）：一個 `'full` panel，兩個分頁。

- **已安裝**：名稱、版本、狀態、錯誤、載入耗時。`u` 更新、`d` 停用 / 啟用、`x` 移除、`e` eject、`<CR>` 看詳細（export 的名稱、登記了什麼、更新的 log）。
- **搜尋**：輸入框加上結果列表，`<CR>` 照 §5.1 安裝。

和 `git.mlisp` 一樣，鍵綁在 panel 自己的表。

## 6. 延遲載入（後期）

插件很多時才需要。設計先留位置，不先做：

```lisp
(use "gh:someone/med-rss" :on-command "rss.open")   ; 打這個指令才載入
(use "gh:someone/med-zig" :on-language "zig")       ; 開到 zig 檔才載入
(use "gh:someone/med-big" :on-key (normal "<Space>B"))
```

做法：先登記一個佔位指令或鍵，第一次觸發時載入插件，然後重跑原本的指令或鍵。`:on-language` 接 `buffer-entered` hook。佔位的 owner 記成該插件，所以 `:help` 看得到。別的插件 `import` 一個還沒載入的延遲插件時，就在那時候載入它。

## 7. 和現有東西的關係

- `(load "gh:...")` 照常；`github.rs` 不動。文件改成推薦 `use`。
- 沒有 `module` 表單的檔案在 `user` module 裡跑，行為和今天一樣，所以使用者現有的 init 檔不用改。
- `examples/` 改成插件（D10），`:install_default_config` 的行為跟著改。

## 8. 程式碼放哪

- `crates/med-lisp`：module 系統（D9）。
- `crates/med-git`：不需要工作目錄的 `clone`、`fetch`、`rev_parse`、`worktree_add`、`log_range`、`diff_range`。
- 新 module `crates/med/src/plugins/`：`spec.rs`（解析 `use`、`med:` 縮寫、讀 `module` 表單）、`lock.rs`（lockfile 讀寫）、`store.rs`（clone、worktree、clean、eject）、`resolve.rs`（依賴和載入順序）、`search.rs`（GitHub topic 搜尋）、`commands.rs`（`plugin.*`）、`lisp.rs`（§5 的函式）。
- `script.rs`：`reset_panels` 擴大成 `reset_all`（D1）；`Script` 加上「目前的插件」和重載世代編號。
- `defaults.rs`：`:install_default_config` 改寫（D10）。
- `examples/*.mlisp`：加上 `module` 表單。
- 文件：`docs/plugins.md`、`docs/plugins.zh-TW.md`；`docs/lisp.md` 加上 module 一節；README 的表格和 Getting started 改用 `use`。

## 9. 測試

- **`med-lisp` 單元測試**（module）：export 和沒 export、`:as`、`:only`、遮住 `core` 只影響自己、限定名稱的 `set!`、函式在別的 module 被呼叫時還是在自己的 module 找名稱（包括 tail call 和當回呼傳出去）、沒有 `module` 的檔案加入載入者的 module、module 名稱衝突、`in-module`。
- **純函式單元測試**：`use` 參數解析、`med:` 縮寫展開、從 `module` 表單讀 metadata、lockfile 讀寫來回、依賴排序與循環偵測、`>=` 版本比較、搜尋結果 JSON 解析。
- **`med-git` 新函式**：用測試裡建立的本機 repo（`file://`），不碰網路。
- **GPUI 測試**（`tests.rs` 的風格）：
  - 定義指令、鍵、選項、panel、hook、名稱之後 `plugin.reload`，全部消失，再照設定回來。
  - 從 Lisp 裡 `(run "plugin.reload")` 不會出錯；重載前發出的 `spawn` 回呼在重載後被丟掉。
  - 一個插件載入時報錯，後面的插件照樣載入，錯誤記在它名下。
  - 停用一個插件後重載，它的指令和鍵都不在了。
  - 衝突偵測：兩個插件綁同一個鍵，`plugin.check` 報出來。
  - 改成 module 之後的 examples 全部照樣能用（現有測試應該不用改就通過）。
- 實際在 GUI 裡跑一次管理畫面和搜尋（`scripts/bundle.sh` 加上點擊操作）。

## 10. Milestones

每一個都能單獨合併、單獨有用。

- [x] **M0 完整重載**：`reset_all` 清掉 §2.1 表裡的全域狀態，換新 `Interp`；重入時延後重載；回呼帶世代編號；`workspace.reload_init` 改用它（`plugin.reload` 這個名稱等 M3 有插件時再加）；測試。這一步不需要任何插件概念就有價值（改了 init 檔重載會正確）。
  - 每個 tab 自己的東西（鍵表、`:w` 回呼、tab 自己的選項、decoration）**保留**，否則開著的 oil、dired 會失去鍵和 `:w`。舊的 closure 在新 interpreter 裡會找到重新定義的名稱，所以照樣能用。停用插件後要清掉它的 decoration 和 tab 選項，等 M2 有 ownership 再做。
- [x] **M1 module 系統**（`med-lisp`）：D9 的全部規則、`in-module`；`docs/lisp.md` 的 module 一節。只動 `med-lisp` 和 host 定義 `core` 的地方。
- [x] **M2 錯誤隔離 + ownership**：每個插件各自 catch 錯誤；`Script` 記目前的來源；`defcommand`、`bind`、`defpanel`、`add-hook`、`set-option` 記 owner；`:help` 顯示來源。
  - 隔離做在 `load`：被載入檔案裡的錯誤變成訊息、`load` 回傳 `nil`，載入它的檔案繼續跑；找不到或讀不到的檔案仍然是錯誤。`take_message` 只顯示最後一則，多個錯誤要等 M8 `plugin.check` 一次列出。
  - owner 記在 `Script.owners`（檔案 + module，同一來源連續做不重複記），`reset_all` 清空。`:help` 顯示「Defined in X, over Y」和每個鍵的「bound in」。
- [x] **M3 `use` 本機目錄**：`use` 解析、從 `module` 表單讀 metadata、只支援本機路徑；`:disabled`、`:config`、`:path`、`:entry`；`(plugins)`、`(modules)`。
  - `med_lisp::Header::read` 只讀第一個表單（後面有語法錯誤也讀得到），`declare_module` 用同一個解析。沒有 `module` 的插件用 `eval_user_file` 在 `user` 跑，誰 `use` 它都一樣。
  - 同一個入口檔（canonical path）第二次 `use` 只跑 `:config`（D7 的這一半提前做了）；正在載入中又被 `use` 是錯誤，不會無限遞迴。不同入口檔但插件名稱相同：記在第二個名下，不載入（D9 規則 8）。
  - `gh:`、`med:` 先只解析，`use` 提醒「not installed」，等 M4。`load` 和 `use` 都認 `~/`。加了 `plugin.reload` 指令（和 `workspace.reload_init` 相同）。
  - 程式碼在 `crates/med/src/plugins/`（`mod.rs`、`spec.rs`）；文件先寫在 `docs/lisp.md` 的 Plugins 一節，M9 再搬到 `docs/plugins.md`。
  - 留到之後：A → B → A 的循環現在是 B 失敗、A 載入，D7 要整個循環都不載（M6）；入口檔讀不到或 `module` 表單有錯的插件被 `use` 兩次會有兩筆紀錄；還沒安裝的 `gh:` 插件也佔著名稱。
- [x] **M4 `med-git` 和 store**：clone、fetch、rev-parse、每個 SHA 一個 worktree；`plugin.install`、lockfile 寫入；`use "gh:..."` 從 store 載入；宣告和 lockfile 不一致時提醒。
- [x] **M5 sync / update / rollback / enable / disable / remove / clean / eject**：更新兩步確認、log 和 diff；`state.json`。
- [x] **M6 依賴**：安裝時收集所有 `use` 再解析、隱含依賴寫進 lockfile；啟動時依 lockfile 深度優先載入、循環偵測；已載入的插件只跑 `:config`；`:med` 版本檢查。
- [x] **M7 examples 改成插件**：每個 example 加 `module` 表單；`med:` 縮寫和 `MED_EXAMPLES_DIR`；`examples/init.mlisp` 改用 `use`；`:install_default_config` 改寫；README 和文件更新。
- [x] **M8 `plugin.check`**：衝突、缺漏、不一致、錯誤、載入耗時。
- [x] **M9 管理畫面和搜尋**：`examples/plugins.mlisp`、§5 其餘函式、GitHub topic 搜尋；`docs/plugins.md`、`docs/plugins.zh-TW.md`。
- [ ] **M10 延遲載入**：`:on-command`、`:on-language`、`:on-key`。

## 11. 決定紀錄與待決定的問題

**已決定**（2026-12-06）

1. lockfile 放設定目錄（D4）。
2. `plugin.remove` 只提醒，不改 init 檔（§4）。
3. 宣告了但沒安裝：只提醒，不自動安裝（D5）。
4. examples 改成插件（D10）。
5. 不架 registry，用 GitHub topic `med-plugin` 搜尋（§5.1）。
6. 做真正的 module 系統（D9）。
7. 要明確寫在 `:export` 的名稱，外面才看得到（D9）。
8. `med:` 插件的 ref 跟著正在跑的 med 版本的 tag（D10）。
9. 從搜尋結果安裝：打開 init 檔、在最後加上一行但不存檔，使用者看過再 `:w`（§5.1）。
10. 別的 module 只要 export 了一個變數，就可以用 `set!` 改它，不另外宣告（D9 規則 6）。

目前沒有待決定的問題。
