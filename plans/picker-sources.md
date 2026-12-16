# picker 來源規劃

> 狀態：草案（2026-12-16）。各 milestone 在 §6 的清單中，完成一個勾一個。
> 設計問題 Q1–Q4 已經確認，見 §7；其他決定見 §3。
> 跟 `location-list.md` 有關：那份的 D7（`picker.locations`、`picker.diagnostics`、`<C-q>`）在這份的 M1 做完之後，用 D1 的 `picker-source` 來寫。

## 1. 目標與不做的事

**目標**

- 加一個來源不用改 `picker.mlisp`：別的插件（或使用者的 init 檔）用一個函式登記來源，就有自己的 `picker.<名稱>` 指令。
- 每個來源都用同一種模糊比對，不只是檔案。
- 命令面板：列出每個指令、它的說明和綁的鍵，選了就執行。
- 分頁的清單：視窗裡每個分頁，最近用過的在前面。
- 回到上一次的 picker：同一個來源、同樣打的字、選在同一列。
- 找檔案時，還沒打字就先列出最近用過的檔案。

**不做（至少第一版不做）**

- 預覽窗（選到哪一列就在旁邊顯示那個檔案）。程式現在沒有讀檔案內容的函式，面板裡也沒有顯示一段上色程式碼的元件；等有了再做。
- 把比對到的字母標出來。
- 一次選好幾列再一起處理。
- register、記號、jump list 的來源。引擎還沒有把它們給程式的函式；`vim-gaps.md` 的 `:reg` 先用分頁。
- 佈景主題的來源、指令的歷史。
- 在分頁的清單裡關分頁。

## 2. 現況

- `examples/picker.mlisp`（224 行）的來源是寫死的。`picker-mode` 是 `'files`、`'grep`、`'symbols`、`'list`、`'projects` 之一，每個地方各有一個 `cond` 分開處理：`picker-update`（怎麼找）、`picker-confirm`（選了做什麼，只認得 `:project` 和 `:path`）、輸入欄的提示文字、一列怎麼排（`member? picker-mode '(files symbols projects)`）。模組只匯出 `picker-limit`。
- 所以加一個來源要 `:plugin.eject picker` 之後改它。`titlebar.mlisp` 的分支清單、`structural.mlisp`、`plugins.mlisp` 都各自做了一個有列、有選取、有上下鍵的 popup。
- 只有檔案是模糊比對：`(fuzzy query list limit)`（`host.rs:526`）收一串字串、給回一串字串，底下是 `search::fuzzy_files`（`search.rs:91`），用的是比對路徑的設定。其他來源用 `picker-matches?`：小寫之後看 `:label` 或 `:detail` 裡有沒有那段字。
- 搜尋和符號是每打一個字就重新問（`grep`、`workspace-symbols`），結果回來時各自檢查「打的字還是不是當時的」。
- 每次 `picker-open` 都把打的字清掉，沒有辦法回到上一次的結果。
- 程式拿不到指令的清單。指令在 `Commands`（`commands.rs:42`）裡，有名稱和說明；`:help` 的頁面是 Rust 做的（`help.rs`：`index` 列出全部，`keys_for` 找出綁到一個指令的鍵）。程式只有 `(bindings table [keys])`，是從鍵查指令。
- 程式拿不到全部的分頁。`(panes)`（`script.rs:2693`，底下是 `Workspace::pane_infos`，`workspace.rs:2601`）只給每個 pane 現在顯示的那一個；`(scratch-tabs)` 只給程式的文字分頁；`(terminals)` 只給終端機。一個分頁是 `Item::Editor`、`Item::Terminal` 或 `Item::Panel`（`workspace.rs:135`）。
- 沒有「最近用過」的順序。每個 pane 只記著上一個分頁（`alternate`，`workspace.rs:93`），給 `ctrl-^` 用。
- 所有視窗共用一個直譯器，所以 picker 記的東西要照 `(project-root)` 分開；現在 `picker-files-root` 和 `picker-root` 是這樣做的。
- 面板的按鍵有兩個已知的限制（之前在 GUI 裡看到的，M1 要再確認一次）：有輸入欄的面板收不到 `ctrl-a` `c` `e` `f` `h` `v` `x` `y` `z`，輸入欄自己用掉了；開著輸入法時，字母先給輸入法。所以 picker 的新按鍵只能用這幾個以外的 ctrl 鍵。
- 已經用掉的 leader 鍵：`space f` `/` `S` `p` `space`（picker），`a` `b` `d` `e` `g` `i` `l` `m` `q` `r` `s` `t` `w` `-` `.` `=` `P` `R`，以及 `c` 和 `h` 開頭的。`location-list.md` 訂了 `x` 和 `X`。`,` `:` `'` 還沒有人用。
- `tests.rs` 裡 `finds_files_and_searches_the_project` 測了檔案、搜尋、符號和 `locations` hook 的清單，`a_click_on_the_title_switches_project` 測了專案的清單；它們直接讀 picker 內部的名稱（`picker-items`、`picker-query`、`picker-mode`）。草案原本寫「沒有測試」，是錯的。

## 3. 設計決定

### D1. 來源用 `picker-source` 登記

`picker.mlisp` 匯出一個函式，其他五個現有的來源也改成用它寫：

```lisp
(import picker :only (picker-source))

(picker-source 'branches
  :description "Switch to another branch of the project"
  :placeholder "Switch branch…"
  :load (fn (give)                          ; 開的時候呼叫一次
          (git 'branches (fn (branches problem)
            (give (map (fn (b) (list :label (get b :name)
                                     :detail (get b :subject)
                                     :branch b))
                       branches)))))
  :confirm (fn (item)
             (git 'checkout (get (get item :branch) :name)
               (fn (output problem) (when problem (message problem))))))
```

| 欄位 | 是什麼 |
| --- | --- |
| `:description` | 指令 `picker.<名稱>` 的說明。登記時就用 `defcommand` 定義這個指令 |
| `:placeholder` | 輸入欄空的時候顯示的字 |
| `:load` | `(fn (give) ...)`：開的時候呼叫一次，用 `(give items)` 交出全部的列，可以晚一點才交（`walk-files`、`git`）。之後 picker 自己照打的字比對（D2）。`(give items true)` 是先交一批、後面還有（檔案的來源先交上一次的清單），這時還是顯示「searching…」 |
| `:match` | `(fn (query given limit) ...)`：來源自己把 `:load` 交的東西照打的字變成列。給了它，`:load` 交的就不一定要是列。檔案的來源用它：交的是一串路徑，用比對路徑的 `fuzzy` 挑出最好的幾個之後才做成列，不用把每個檔案都先做成列 |
| `:search` | `(fn (query give) ...)`：每次打的字變了就呼叫，來源自己找（`grep`、`workspace-symbols`）。跟 `:load` 只能有一個 |
| `:min-query` | 打的字比這個短就不找，預設 0；搜尋是 2 |
| `:confirm` | `(fn (item) ...)`：選了之後做什麼。沒有的話照列的欄位：有 `:index` 就 `(location-go index)`，有 `:project` 就 `open-project`，有 `:path` 就 `open-file` |
| `:order` | `'name-first`（名稱在前，後面是灰色的說明，預設）或 `'place-first`（位置在前，後面是那一行的文字） |
| `:keep` | `false` 的話不算是「上一次的 picker」（D4），預設 `true` |

一列是 `(:label :detail ...)`，其他欄位是來源自己的，原樣交給 `:confirm`。`:load` 交的列裡有 `:selected` 是真的那一列，在還沒打字前是選著的（`location-list.md` 的 M3 加的）。

`give` 交回來時，如果 picker 已經關了、換了來源、換了視窗，或（`:search` 的）打的字已經不是當時的，就丟掉。這個檢查現在每個來源各寫一次，以後 picker 做一次。

匯出的名稱：

| 名稱 | 是什麼 |
| --- | --- |
| `(picker-source name ...)` | 登記，或取代同名的 |
| `(picker-open name)` | 打開某個來源，跟 `picker.<名稱>` 一樣 |
| `(picker-item)` | 選著的那一列，給來源自己綁的鍵用 |
| `(picker-items)` | 畫面上的列 |
| `(picker-query)` | 打的字 |
| `(picker-close)` | 關掉 |
| `(picker-source-name)` | 現在的來源的名稱 |
| `picker-limit` | 照舊 |

來源自己的鍵用 `(bind 'picker "<C-q>" "user.something")` 綁在 picker 的表上，指令裡用 `(picker-source-name)` 看現在是不是自己的來源。

`:workspace.reload_init` 之後直譯器是新的，登記的來源自然都沒有了，重新載入時再登記。

### D2. 每個來源都用模糊比對

`fuzzy` 多收一個引數：

```lisp
(fuzzy query list limit)            ; 照舊：一串字串
(fuzzy query list limit :label)     ; 一串列，照每一列的 :label 比對，給回那些列
(fuzzy query list limit '(:label :detail))   ; 兩個欄位接起來比對
```

- 沒打字時給回前 `limit` 個，順序不變。
- 給了欄位時不用比對路徑的設定（那個設定偏好檔名的部分），用一般的。檔案的來源照舊用路徑的。
- 分數一樣時，原本排在前面的還是在前面。這讓來源可以用順序表達「最近用過的在前」。

`:load` 的來源都改用它，`picker-matches?` 拿掉。

### D3. 給程式的函式

| 函式 | 給什麼、做什麼 |
| --- | --- |
| `(commands)` | 每個可以執行的指令：`((:name :description :ex :keys :engine)...)`。`:ex` 是命令列認得它的名稱（`("w" "write")`），`:keys` 是綁到它的鍵，每個是 `(:table "normal" :keys "<Space>f")`，跟 `:help` 的頁面用同一份資料（`help.rs` 的 `keys_for`）。`:engine` 是它是不是 vim 引擎的指令（`motion.*`、`operator.*`…），那些沒有說明 |
| `(tabs)` | 視窗裡每個分頁：`((:pane :tab :shown :focused :path :file :scratch :terminal :panel :title :modified :used)...)`。`:pane` 和 `:tab` 是第幾個 pane（跟 `with-pane` 一樣從 0）和它裡面第幾個分頁；`:shown` 是它是不是那個 pane 現在顯示的；`:file` 是從專案的根算的路徑；`:title` 是分頁上寫的字；`:used` 是最近用過的順序，0 是現在這個 |
| `(show-tab pane tab)` | 讓那個 pane 顯示那個分頁，按鍵也過去。有沒有那個分頁 |

「最近用過」：`Workspace` 多一個遞增的計數，每個分頁記著它上一次拿到按鍵時的值。`(tabs)` 照它排出 `:used`。不存進 session；重開之後的順序就是分頁的順序。

### D4. 回到上一次的 picker

`picker.resume`：打開上一次的來源，打的字和選著的列跟關掉時一樣。

- 照 `(project-root)` 各記一份。
- `:load` 的來源重新呼叫 `:load`（檔案可能變了），再套上記著的字；選著的列用 `:label` 加 `:detail` 找回來，找不到就是第一列。
- `:search` 的來源直接顯示記著的結果，不重新找；再打一個字才重新找。
- 上一次是 `:keep false` 的來源（專案的清單）就不算，往前找一個。
- 沒有上一次：狀態列說「No picker to go back to」。

### D5. 新的來源

- **`picker.commands`**（`space :`、`⌘⇧P`）：`(commands)` 裡不是引擎的指令（Q1）。一列是名稱，後面是說明、ex 名稱和鍵（`workspace.save  Write the file  :w  <Space>w`）。比對名稱和說明。選了之後關掉 picker 再 `(run name)`。命令列會幫它補引數的指令（`:e`、`:w`、`:h`，也就是 `EX_ARGS` 裡的）改成打開命令列並填好 `:名稱 `，讓使用者接著打（Q2）。
- **`picker.tabs`**（`space ,`）：`(tabs)` 照 `:used` 排，但現在這個排到最後，所以打開之後第一列就是上一個用的分頁，按 enter 就像 `ctrl-^`。一列是 `:title`，後面是所在的資料夾；有修改的前面加一個點。選了之後 `(show-tab pane tab)`。
- **找檔案時先列最近用過的**：`picker.files` 還沒打字時，先放 `(tabs)` 裡有 `:path` 的分頁（照 `:used`，不含現在這個），再放其他檔案。開始打字之後就是照舊的模糊比對。
- **分支**：`titlebar.mlisp` 在 picker 有載入時，把分支登記成一個來源，`titlebar.branches` 就打開它；沒載入時照舊用自己的 popup。它已經用同樣的方式處理專案的清單了。

### D6. 按鍵

`examples/picker.mlisp`：

```lisp
(bind 'normal "<Space>:" "picker.commands")
(bind 'normal "<Space>," "picker.tabs")
(bind 'normal "<Space>'" "picker.resume")
(bind 'app "cmd-shift-p" "picker.commands")
```

現有的 `space f`、`space /`、`space S`、`space p` 和 `⌘P`、`⌘⇧F`、`⌘T`、`⌘⌥O` 不變。現有的指令名稱（`picker.files`、`picker.search`、`picker.symbols`、`picker.projects`）也不變：來源的名稱就是 `files`、`search`、`symbols`、`projects`。

## 4. 影響的檔案

| 檔案 | 改什麼 |
| --- | --- |
| `examples/picker.mlisp` | `picker-source` 和其他匯出的函式（D1）；五個現有的來源改寫；`picker.resume`（D4）；`commands`、`tabs` 兩個來源和檔案的最近用過（D5）；按鍵（D6） |
| `examples/titlebar.mlisp` | 分支的來源（D5） |
| `crates/med/src/host.rs` | `fuzzy` 的第四個引數（D2） |
| `crates/med/src/search.rs` | 比對列的欄位用的函式；分數一樣時保持順序（D2） |
| `crates/med/src/script.rs` | `(commands)`、`(tabs)`、`(show-tab)`（D3） |
| `crates/med/src/help.rs` | 把 `keys_for` 和列出全部指令的部分給 `(commands)` 用 |
| `crates/med/src/workspace.rs` | 分頁的「最近用過」；`tab_infos`；`show_tab` |
| `crates/med/src/tests.rs` | 見 §5 |
| `docs/lisp.md`、`docs/examples.md`、`docs/keys.md`（含 zh-TW）、兩份 README | 新的函式、`picker-source`、新的來源和按鍵 |

## 5. 測試

`search.rs` 的單元測試：

1. 照欄位比對：`wsave` 找得到 `workspace.save`；兩個欄位接起來時，說明裡的字也找得到。
2. 沒打字時順序不變、只取 `limit` 個；分數一樣的保持原本的順序。

`tests.rs`，載入 picker 之後用按鍵和 `:eval` 驅動：

3. 改寫之後，原本的五個來源行為不變：`picker.files` 打幾個字找到檔案、enter 打開；`picker.search` 找到某一行；`gr` 的參照進到清單的來源；`picker.projects`。這幾個現在沒有測試，M1 改寫之前先寫好，確認改寫前後都過。
4. `picker-source` 登記一個 `:load` 的來源：有 `picker.<名稱>` 這個指令和它的說明；`give` 的列顯示出來；打字之後照模糊比對；enter 呼叫 `:confirm`，收到的是那一列，多的欄位還在。
5. `:search` 的來源：每打一個字呼叫一次；比 `:min-query` 短時不呼叫；晚回來的舊結果被丟掉。
6. picker 關掉之後才 `give`：不出錯，也不會重新打開。
7. `(commands)`：`workspace.save` 的 `:ex` 有 `"w"`，`:keys` 有 `<Space>w`；程式 `defcommand` 的指令在裡面；`motion.left` 的 `:engine` 是 `true`。
8. `picker.commands`：沒有引擎的指令；選 `workspace.split_right` 之後多了一個 pane；選 `workspace.edit` 之後命令列開著，裡面是 `e `。
9. `(tabs)`：兩個 pane、三個分頁，欄位都對；依序看過 a、b、c 之後 `:used` 是 c=0、b=1、a=2；終端機和程式的文字分頁也在裡面。
10. `(show-tab 1 0)` 讓另一個 pane 顯示那個分頁、按鍵過去；沒有那個分頁時是 `false`。
11. `picker.tabs`：第一列是上一個用的分頁，enter 過去。
12. `picker.files` 沒打字時，最前面是最近用過的檔案，現在這個不在裡面；打了字之後照比對。
13. `picker.resume`：搜尋 `foo`、選第三列、關掉，`picker.resume` 之後字還是 `foo`、選在第三列，沒有重新搜尋；檔案的來源會重新載入；上一次是專案的清單時回到再上一次的；沒有上一次時狀態列有訊息；兩個視窗各自的。
14. `titlebar.branches` 在 picker 載入時打開的是 picker。
15. `the_examples_load_together` 照常通過。

另外在真的 GUI 裡看一次：`space :`、`space ,`、`space '` 和 `⌘⇧P`；開著 Rime 時在命令面板裡打英文字；§2 說的那幾個 ctrl 鍵的限制還是不是那樣。

## 6. Milestones

- [x] **M1 來源的登記**：先寫測試 3，再做 D1，把五個現有的來源改寫。行為不變。測試 3、4、5、6、15。做的時候多了這幾件事：測試 3 原本就有（見 §2），只把它們讀的內部名稱換成 `(picker-items)`、`(picker-query)`、`(picker-source-name)`；D1 多了 `:match` 和 `(give items true)`；`locations` hook 的清單現在是名稱為 `locations` 的來源，所以已經有 `picker.locations` 這個指令（重新打開上一次列出的位置），`location-list.md` 的 M3 只要換它的 `:load`；沒有 `:description` 的來源，指令的說明是「Pick from 名稱」；`:load` 和 `:search` 都沒有或都有是錯誤。`:load` 的來源在 M2 之前還是照舊看 `:label` 或 `:detail` 裡有沒有那段字，測試 4 的「模糊比對」到 M2 才成立。`:keep` 還沒用到（M2）。
- [x] **M2 模糊比對和回到上一次**：D2、D4。測試 1、2、13。做的時候多了這幾件事：還沒打字時 picker 照舊顯示來源交的每一列，不只前 `picker-limit` 個（`fuzzy` 本身照 D2 只給前 `limit` 個），這樣很長的位置清單裡選著的那一列還在；打的每個字（用空白分開）都要找得到，打大寫字母時大小寫要一樣；欄位的值是 `nil` 就略過，兩個欄位中間隔一個空白。「上一次」是邊用邊記的（打字、移動、列交回來時），不是關掉時才記，因為 escape 關面板不經過程式；每個 `(project-root)` 一份。`:search` 的來源如果關掉時還在找，回去時會重新找。回去之後選著的是關掉時那一列，不是之後 `]q` 走到的那個位置（`space x` 才是選走到的那個）。不是清單的位置（檔案的符號那種）原本只留到 picker 打開為止，現在留到下一次列出位置為止，這樣才回得去；所以直接 `(picker-open 'locations)` 會看到它們，`picker.locations` 不會。D6 的 `space '` 這次就綁了。測試 13 分成三個（一般的、位置的、兩個視窗的），另外加了一個從 Lisp 呼叫 `fuzzy` 的測試。`docs/` 留到 M5。
- [x] **M3 命令面板**：`(commands)` 和 `picker.commands`。測試 7、8。做的時候多了這幾件事：`(commands)` 的每一項多一個 `:argument`（`file`、`command` 或 `nil`），是命令列會不會幫它補引數（`EX_ARGS`），命令面板靠它決定要不要改開命令列；可以用名稱執行的指令照名稱排在前面，引擎的排在後面。`workspace.command_line` 現在收一個引數，是命令列一開始就有的字，命令面板用 `(run "workspace.command_line" "e ")` 開；填的是最短的 ex 名稱。一列後面只寫最短的那個 ex 名稱，鍵每個只寫一次（不分哪個表）。比對照 D5 只看名稱和說明，不看鍵。`space :` 和 `⌘⇧P` 這次就綁了。從命令面板執行另一個 picker 指令（`picker.files`）時，測試裡新的 picker 會留著舊的字：面板輸入欄的 `:on-change` 和 `:on-submit` 是晚一點才呼叫的，拿到的卻是事件當時的字。現在改成呼叫時才讀輸入欄的字（`set-input` 放的也算）。
- [x] **M4 分頁**：「最近用過」、`(tabs)`、`(show-tab)`、`picker.tabs`、檔案的最近用過。測試 9、10、11、12。做的時候多了這幾件事：`(tabs)` 照 pane 和分頁的順序給，不是照 `:used`；`:focused` 是「正在編輯的那個分頁」（它的 pane 有按鍵，而且 pane 顯示的是它）；從來沒拿過按鍵的分頁（一開始就開著、還沒切過去的）`:used` 排在用過的後面，照分頁的順序。程式在 `with-pane` 裡切分頁不算「用過」，因為按鍵會回到原本的 pane。Lisp 沒有排序的函式，`picker.mlisp` 自己照 `:used` 排（`picker-recent-tabs`）。找檔案時最前面那幾列是從分頁的 `:path` 做的，所以專案外面的、git 忽略的檔案只要開著也會在；正在編輯的檔案不在最前面那幾列，但還在後面原本的位置。`space ,` 這次就綁了。測試 9 和 10 寫在同一個測試裡。
- [x] **M5 分支、文件與實測**：`titlebar.mlisp`；`docs/` 和 README 的兩個語言版本；§5 最後一段的 GUI 實測。測試 14。做的時候多了這幾件事：Lisp 沒有「有那個 module 才 import」的寫法，所以 `titlebar.mlisp` 用 `(member? 'picker (modules))` 看 picker 有沒有載入，再用 `picker/picker-source` 這種寫法呼叫；載入時登記一次，`titlebar.branches` 執行時再看一次，所以 picker 比 titlebar 晚載入也可以（這時 `picker.branches` 要等 `titlebar.branches` 執行過一次才有）。分支的列：最近有 commit 的在前，目前所在的排最後、前面有 `●`；專案不是 repository 時說出原因並關掉 picker。測試 14 把兩個範例當成 plugin 載入（各自的 module），titlebar 在前。GUI 實測（背景操作一份測試用的 med）：`space ,`（跨 pane 也對）、`space :`、`space '`、分支的清單和 checkout 都正常；真的 enter 沒有 M3 在測試裡看到的「留著舊的字」。實測時發現命令面板打 `split`，`workspace.split_down` 排在只在說明裡有 split 的指令後面（分數一樣，照名稱排），所以加了一條：名稱（`:label`）裡原樣有打的字的列排在其他列前面（`picker-narrow`，`:load` 的來源和命令面板都用）。§2 寫的 ctrl 鍵限制不對：在 macOS 上輸入欄只用掉 `ctrl-a` 和 `ctrl-e`（實測 `ctrl-f` `h` `y` `z` `d` 都到得了 picker 的表；`c` `v` `x` 沒辦法在背景送，照 gpui-base 的原始碼它們在 macOS 上是 `cmd` 的）。沒實測到的：`⌘⇧P`（背景送不了 `⌘` 鍵；測試裡有，而且命令面板裡 `picker.commands` 那一列有 `cmd-shift-p`）、Rime 在中文模式時打字（背景送的字母直接進了輸入欄，看不出輸入法的狀態）。

`location-list.md` 的 M3 排在這份的 M1 之後，它的三個東西才能直接用 `picker-source` 寫。

## 7. 已確認

四題都照建議決定了（2026-12-16）。

- **Q1** 命令面板不列 vim 引擎的指令（`motion.*`、`operator.*`…）。它們大多要配合 count 或 operator 才有意義；要查哪個鍵綁到哪個引擎指令有 `:help`。
- **Q2** 選到要引數的指令時打開命令列並填好名稱，只對 `EX_ARGS` 裡列的那幾個這樣做；其他的直接執行。
- **Q3** 按鍵：`picker.tabs` 是 `space ,`，命令面板是 `space :`，回到上一次是 `space '`。
- **Q4** `:load` 的來源在 `picker.resume` 時重新載入，不顯示記著的列。
