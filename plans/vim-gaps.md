# Vim 引擎缺口規劃

> 狀態：草案（2026-12-16）。各 milestone 在 §6 的清單中，完成一個勾一個。
> 設計問題 Q1–Q4 已經確認，見 §7；其他決定見 §3。

## 1. 目標與不做的事

**目標**

把 vim 使用者每天會按到、但 `med-vim` 還沒有的東西補上：

- insert 模式：`ctrl-r` 貼 register、`ctrl-o` 做一個 normal 指令、`ctrl-v` 照字面輸入。命令列也有 `ctrl-r`。
- register：`"1`–`"9`、`"-`、`".`、`":`、`"/`、`"%`，以及 `:reg`。
- 記號：`'[` `']` `'<` `'>` `'.` `'^`，`gi`，`g;` / `g,`。
- `R` 取代模式、`ctrl-a` / `ctrl-x`、`gn`、`&`，幾個小的移動。
- ex：`:g`、`:v`、`:norm`、`:m`、`:t`、`:j`、`:pu`、`:sort`、`:r`，以及讓 host 的指令收得到行的範圍。
- 程式可以定義 operator（`defoperator`），`=` 和 `!` 用它做。
- `gq` / `gw` 和 `text-width` 選項。

每一項都要能用 `.` 重複、能被巨集錄下來、`u` 一步復原，跟現有的指令一樣。

**不做（至少第一版不做）**

- vim 的正規表示式語法。`/` 和 `:s` 照舊用 Rust 的 `regex`（沒有 `\v`、`\<`、`\zs`）。
- `:s///c`（逐一確認）。要逐一決定的取代，等 location list 之後的搜尋後取代。
- 多游標。那是另一份規劃。
- digraph（`ctrl-k`）、`q:` 命令列視窗、手動的 fold（`zf`）、`:set`、`:map`、縮寫、`gR`、`:earlier`、句子的移動和文字物件（`(` `)` `is` `as`）。
- 標籤的文字物件 `it` / `at`。這兩個鍵在 med 是型別，標籤等 tree-sitter 那邊再說。
- 不用語言伺服器的重新縮排。`=` 交給語言伺服器（Q1）。

## 2. 現況

- 模式有六個：`Normal`、`Insert`、`Visual`、`VisualLine`、`VisualBlock`、`Command`（`vim.rs:63`）。沒有 Replace；`r` 是等一個字元的 `Await::Replace`（`vim.rs:1394`），visual 的 `R` 綁到 `edit.change_lines`。
- operator 有十個（`vim.rs:357`）：`Delete`、`Change`、`Yank`、`Indent`、`Outdent`、`Lower`、`Upper`、`ToggleCase`、`Comment`、`Surround`。沒有 `=`、`gq`、`!`，程式也不能自己加：`Effect::Command` 只帶名稱和 count（`vim.rs:340`），所以 host 的指令拿不到 operator 的範圍。
- insert 模式的指令（`command.rs` 的 `InsertCmd`）有十七個，都是移動和刪除。`vim.mlisp` 在 insert 綁了 `<C-w>` `<C-u>` `<C-t>` `<C-d>` `<C-h>` `<C-j>` `<C-m>`，沒有 `<C-r>`、`<C-o>`、`<C-v>`。
- 命令列的按鍵（`vim.rs:3251` 一帶）有 enter、backspace、delete、`ctrl-u`、`ctrl-w`、左右、home，以及歷史（`Recall`）。沒有 `ctrl-r`。
- register（`vim.rs:249`）：`a`–`z`、大寫是接在後面、`"0` 是上一次 yank、`"_` 丟掉、`"` `+` `*` 都是系統剪貼簿。刪除不會進 `"1`–`"9`，沒有 `"-` `".` `":` `"/` `"%`。
- 記號（`vim.rs:1403`、`vim.rs:2031`）：`a`–`z`、`A`–`Z` 和 `'`（上一次跳之前的位置）。上一次的 visual 範圍記在 `last_visual`，只給 `gv` 和 ex 的範圍用，沒有 `'<` `'>` 這兩個記號。記號已經跟著文字移動（`Vim::sync`）。
- ex（`vim.rs:3378`）：引擎自己做的只有行的範圍（跳到那一行）、`:s`、`:d`、`:y`、`:>`、`:<`、`:noh`。其他的原樣變成 `Effect::Ex(text)` 交給 host。
- host 的 `Workspace::run_ex`（`workspace.rs:3455`）把收到的字串在第一個空白切成名稱和引數，查 `EX` 表。字串裡還帶著範圍，所以 `:2,4format` 會被當成叫做 `2,4format` 的指令而找不到：host 的指令現在收不到範圍。`:!cmd` 只把輸出放進分頁，不能過濾文字。
- 格式化：`Editor::format`（`editor.rs:5054`）在有選取時用 `lsp.range_formatting`（`lsp.rs:2509`）。沒有任何不靠語言伺服器的縮排計算，新的一行的縮排是照上一行。
- `Lang`（`vim.rs:103`）有 `tab_width`、`expand_tab`、`line_comment`、`pairs`、`wrap`、`hidden`，由 `editor.rs:1621` 填。沒有文字寬度。
- 按鍵表有兩份要一起改：`examples/vim.mlisp`，以及給測試用的 `Keymap::vim()`（`med-vim/src/keymap.rs`）。
- 測試的寫法（`med-vim/src/tests.rs`）：`check("a\n|b\nc\n\nd", "dap", "|d")`，`|` 是游標。引擎不需要 UI 就能測。

## 3. 設計決定

### D1. insert 模式和命令列的三個鍵

| 指令 | 按鍵 | 做什麼 |
| --- | --- | --- |
| `insert.register` | `<C-r>` | 等一個 register 的名稱，把它的文字打進來。整行的 register 照樣打進來，包括最後的換行 |
| `insert.normal_once` | `<C-o>` | 做一個 normal 模式的指令（包括 count、operator 和它的移動），做完回到 insert |
| `insert.literal` | `<C-v>` | 下一個鍵照字面輸入：`Tab` 是真的 tab 字元（不管 `expand_tab`），括號不自動補另一半 |

- `insert.register` 用新的 `Await::InsertRegister`，`keys-pending` hook 的 `:awaiting` 給 `'register`。
- `insert.normal_once`：`Vim` 多一個欄位 `once: bool`。指令做完、`pending` 空了、而且模式還是 Normal 時回到 insert。指令自己進了別的模式（`v`、`:`）就不回來，跟 vim 一樣。游標可以停在行尾之後。
- 貼進來的文字算是這一次 insert 打的：`.` 會重打一樣的文字，不是再讀一次 register。
- 命令列：`ctrl-r` 加 register 名稱貼上它的第一行；`ctrl-r ctrl-w` 貼上游標下的字。

### D2. register

- 刪除或改掉的文字有一整行以上（或是用 `%`、`(`、`{`、`/`、`n` 這類跨行的移動）：`"1` 到 `"8` 往後移一格，新的放 `"1`。
- 不到一行的刪除放 `"-`。
- 指定了 register（`"ad`）時只寫那一個，不動 `"1` 和 `"-`。
- 唯讀的：`".` 上一次 insert 打的文字，`":` 上一行 ex，`"/` 上一次搜尋的 pattern，`"%` 檔案的路徑（從專案的根算）。`"%` 由 host 給：`Ctx` 多一個 `file: Option<&str>`。寫進唯讀的 register 是錯誤，狀態列會說。
- 沒有名稱的 register 照舊是系統剪貼簿，刪除的文字也照舊會進去。
- `:reg`（`:registers`、`:di`、`:display`）是 host 的指令 `workspace.registers`：把有內容的 register 列在一個叫 `registers` 的分頁裡，每個一行，換行顯示成 `^J`，跟 `:help` 的分頁一樣每次重用。`:reg a b` 只列那幾個。

### D3. 記號、`gi`、changelist

- 新的記號：`'[` 和 `']` 是上一次改動或 yank 的頭和尾；`'<` 和 `'>` 是上一次 visual 選取的兩端（從 `last_visual` 來）；`'.` 是上一次改動的位置；`'^` 是上一次離開 insert 時游標的位置。都放在現有的 `marks` 裡，所以自動跟著文字移動，`'x` 和 `` `x `` 也都能用。
- `m` 能設的記號多了 `[` `]` `<` `>`。`'.` 和 `'^` 不能設。
- `mode.insert_last`（`gi`）：到 `'^` 進 insert。沒有的話就是 `i`。
- changelist：`Vim` 多一個 `changes: Vec<usize>`（最多一百個）和現在在第幾個。每次有改動的指令做完，記下游標的位置；跟上一個在同一行就取代它。`motion.change_older`（`g;`）和 `motion.change_newer`（`g,`）在裡面走，是跳（會設 `''`）。這些位置跟記號一樣跟著文字移動。

### D4. `R` 取代模式

- 新的 `Mode::Replace`，`label()` 是 `"REPLACE"`，`(mode)` 給 `'replace`。`mode.replace` 綁到 normal 的 `R`；visual 的 `R` 照舊。
- 按鍵查 `insert` 的表（Q3）：`insert.*` 的指令在這裡一樣能用。
- 打一個字元：游標在行尾之前就取代游標下的字元，在行尾就加在後面。換行是插入一個新的行，不取代。
- `insert.backspace`：往回一格，把那裡原本的字元放回來；回到比開始的地方更前面時只往左移。`Vim` 記著這一次取代掉的原本的字元。
- 一個 tab 被取代時整個換掉，不管它佔幾欄（不做 `gR`）。
- count：`3Rab<Esc>` 把 `ab` 打三次，三次都是取代（`1234567890` 變成 `ababab7890`），跟 vim 一樣。
- 整個過程是一步復原，`.` 重做一樣的取代。
- 自動補括號在這個模式關掉。
- host 這邊：游標畫成底線；輸入法送來的一段文字（Rime 選好的字）一個字取代一個字元。

### D5. `ctrl-a` / `ctrl-x`

- `edit.increment`、`edit.decrement`：游標所在或它之後、同一行的第一個數字，加上或減去 count（預設 1）。游標停在數字的最後一位。行上沒有數字就什麼都不做。
- 認得的數字：十進位（前面緊接的 `-` 算負號，但前面是字母或數字時不算，所以 `foo-1` 是 `foo-2`）、`0x` 十六進位（保留大小寫和位數）、`0b` 二進位（保留位數）。不認八進位，`007` 是十進位，保留前面的零。
- visual：選取的每一行各做一次，只動選取範圍裡的第一個數字。`edit.increment_each`（`g<C-a>`）和 `edit.decrement_each`：第一行加一倍 count，第二行加兩倍，依此類推。
- 超過 `i64` 的範圍時停在邊界。

### D6. `gn`、`&` 和幾個小的移動

- `gn` / `gN`：下一個（上一個）搜尋的符合。normal 模式是選取它；operator 之後是它作用的範圍，所以 `cgn` 加上 `.` 可以一個一個改。游標已經在一個符合裡面時就是那一個。
- `edit.repeat_substitute`（`&`）：在游標的行重做上一次的 `:s`，不帶旗標。`g&` 用 `bind-keys` 做成 `:%s//~/&<CR>` 不行（沒有 `~`），所以也是引擎的指令 `edit.repeat_substitute_all`：整個檔案、同樣的旗標。ex 的 `:&&` 和 `:&` 一樣加進去。
- 移動：`g_`（最後一個不是空白的字元）、`[(` `[{` `])` `]}`（往外第一個沒配對的括號）。
- `ZZ` 和 `ZQ` 不用動引擎，在 `vim.mlisp` 用 `bind-keys` 綁到 `:x<CR>` 和 `:q!<CR>`。

### D7. ex：引擎自己做的

`run_ex` 多認這些。範圍沒寫時，預設是括號裡的：

| 指令 | 做什麼 |
| --- | --- |
| `:[range]g/pat/cmd`、`:g!`、`:v`（整個檔案） | 先標出符合（或不符合）的行，再依序在每一行上執行 `cmd`；沒有 `cmd` 不做事（不做 `:p`）。`cmd` 可以是任何 ex，包括 `norm` 和 host 的指令。整個是一步復原 |
| `:[range]norm[al] keys`（游標的行） | 在每一行的開頭、normal 模式下打這些鍵。`keys` 用 `bind` 的寫法（`<Esc>`、`<C-a>`），這跟 vim 不一樣，但 med 沒有辦法在命令列打出真的控制字元。一行上的指令沒做完就丟掉，下一行重新開始 |
| `:[range]m addr`（游標的行） | 把行搬到 `addr` 那一行的下面；`:m 0` 是最上面 |
| `:[range]t addr`、`:co`（游標的行） | 複製到 `addr` 下面 |
| `:[range]j[!]`（游標的行和下一行） | 接成一行，`!` 不加空白 |
| `:[line]pu[!] [x]`（游標的行） | 把 register 當成整行放在下面，`!` 是上面 |
| `:[range]sort[!] [i][n][u][r] [/pat/]`（整個檔案） | 排序：`!` 反過來，`i` 不分大小寫，`n` 照行裡第一個數字，`u` 拿掉重複的，有 `pat` 時照它之後的文字排（加 `r` 是照符合的文字排） |
| `:[range]d [x]`、`:[range]y [x]` | 多收一個 register 的名稱 |
| `:[range]&&`、`:[range]&` | D6 |
| `:[range]k x`、`:mark x` | 設記號 |

`addr` 用 `parse_addr` 解析，跟範圍一樣（數字、`.`、`$`、`'a`、`+n`、`-n`）。

`:g` 裡再用 `:g` 是錯誤。`:g` 執行時，行被前面的指令刪掉了就跳過（標的是行的記號，跟著文字移動）。

`EX_NAMES`（`vim.rs:337`）加上這些名稱，`Tab` 才補得到。

### D8. ex：範圍交給 host

- `Effect::Ex(String)` 改成 `Effect::Ex { range: Option<(usize, usize)>, line: String }`，`line` 不帶範圍。`Workspace::run_ex` 把範圍放進 `Args`（新欄位 `range: Option<(usize, usize)>`，行從 0 算）。
- 程式用 `command-range` 讀：`(first last)`，行從 1 算；沒有範圍是 `nil`。
- 不收範圍的指令給了範圍：照舊執行，不報錯（vim 會報 E481，但 med 的指令沒有登記自己收不收）。
- 用到範圍的 host 指令：
  - `:{range}format`：格式化那幾行，跟在 visual 裡按 `space =` 一樣。
  - `:{range}!cmd`：把那幾行的文字當成 stdin 交給 `cmd`，用它的 stdout 換掉那幾行。結束碼不是 0 時不換，狀態列顯示 stderr 的第一行。一步復原。沒有範圍的 `:!cmd` 照舊。
  - `:[line]r file`、`:[line]r !cmd`（`workspace.read`）：把檔案的內容或指令的輸出放在那一行下面。

### D9. 程式定義的 operator

```lisp
(defoperator "user.sort-lines" "Sort the lines of what it is given"
  (fn (start end kind)          ; 兩個位置 (line column)，從 1；kind 是 'chars 或 'lines
    (let ((first (nth 0 start)) (last (nth 0 end)))
      (feed-keys (str ":" first "," last "sort<CR>")))))
(bind '(normal visual operator) "gs" "user.sort-lines")
```

- 新的 `Operator::Host(u16)` 和 `Effect::Operate { name, start, end, linewise }`。引擎照平常的方式算出範圍（operator 加移動、加文字物件、按兩次是整行、visual 的選取），然後不改文字，把範圍交給 host。host 呼叫登記的函式。
- 函式是在 operator 做完之後才被呼叫的，所以它做的修改是另一步復原。`.` 重打一樣的鍵，所以能重複。
- 做完之後游標放在範圍的開頭，除非函式自己移了游標。
- 登記的 operator 在 `:workspace.reload_init` 時忘掉，跟 `defcommand` 一樣。`operator` 表的按兩次規則照舊：綁到 `gs` 的 operator，`gss` 是整行。
- 用它做的：
  - `operator.format`（`=`，`==` 是整行）：寫在 Rust 裡，對範圍呼叫 `lsp.range_formatting`。沒有伺服器能格式化一段時，狀態列說（Q1）。
  - `operator.filter`（`!`）：打開命令列，裡面已經填好 `:{first},{last}!`，跟 vim 一樣；`!!` 是游標的行。接下來走 D8。

### D10. `gq`、`gw` 和 `text-width`

- 新的選項 `text-width`（預設 80，分頁可以有自己的），進 `Lang.text_width`。
- `Operator::Reflow { keep_cursor }`：`operator.reflow`（`gq`）做完游標在最後一行，`operator.reflow_keep`（`gw`）游標留在原地。
- 做法：範圍裡的行依空行分成段落。每一段取第一行的前綴（縮排，加上 `line_comment` 和它後面的空白，如果這一行是註解；Markdown 的 `>`、`- `、`1. ` 也算，後續的行用同樣寬度的空白），把其餘的文字接起來，在空白的地方斷成不超過 `text-width` 欄的行。寬度照顯示的欄算，中日韓的字算兩欄。
- 中日韓的字之間沒有空白，也可以在任兩個字之間斷，但不斷在句號、逗號這類標點之前。
- 一個字比一行還寬時不拆開，那一行就是超過。
- 段落裡有一行不是同一種前綴（註解裡混了程式碼）就在那裡分成兩段。
- 不會自己在打字時斷行（vim 的 `formatoptions` 的 `t`）。

## 4. 影響的檔案

| 檔案 | 改什麼 |
| --- | --- |
| `crates/med-vim/src/vim.rs` | `Mode::Replace`；`Operator::Host`、`Reflow`；`Effect::Ex` 的範圍、`Effect::Operate`；register（D2）；記號和 changelist（D3）；`once`；`run_ex` 的新指令（D7）；`Ctx.file`；`Lang.text_width` |
| `crates/med-vim/src/command.rs` | 新指令的名稱；`Await::InsertRegister`；`InsertCmd` 的三個 |
| `crates/med-vim/src/ex.rs` | `:g`、`:sort`、`:m`、`:t`、`:pu` 的解析；`parse_addr` 給外面用 |
| `crates/med-vim/src/motion.rs`、`textobj.rs` | `g_`、沒配對的括號；`gn` |
| `crates/med-vim/src/reflow.rs` | 新增：D10 的演算法和測試 |
| `crates/med-vim/src/number.rs` | 新增：D5 找數字和加減 |
| `crates/med-vim/src/keymap.rs`、`examples/vim.mlisp` | 新的按鍵，兩邊一起 |
| `crates/med-vim/src/tests.rs` | 見 §5 |
| `crates/med/src/commands.rs` | `Args.range` |
| `crates/med/src/workspace.rs` | `run_ex` 傳範圍；`:{range}!`、`workspace.read`；`workspace.registers` 的分頁 |
| `crates/med/src/editor.rs` | `Effect::Operate` 的處理；`operator.format`；`:{range}format`；Replace 的游標和輸入法的文字；`Ctx.file`；`text_width` |
| `crates/med/src/script.rs` | `defoperator`；`command-range`；`text-width` 選項；`(mode)` 的 `'replace` |
| `crates/med/src/defaults.rs` | `EX` 表：`reg`、`r` |
| `examples/statusline.mlisp` | `REPLACE` 的顏色，如果它是照模式上色的 |
| `docs/keys.md`、`docs/lisp.md`（含 zh-TW） | 新的按鍵、ex 指令、`defoperator`、`command-range`、`text-width` |

## 5. 測試

`med-vim/src/tests.rs`，用 `check`：

1. `ctrl-r a` 在 insert 貼 register；整行的 register 貼進來帶換行；`.` 重打的是當時的文字。`ctrl-o` 之後 `dw` 回到 insert；`ctrl-o v` 留在 visual。`ctrl-v <Tab>` 在 `expand_tab` 時是真的 tab。
2. 命令列 `ctrl-r a`、`ctrl-r ctrl-w`。
3. `dd` 三次：`"1` `"2` `"3` 是後、中、前刪的；`dw` 進 `"-` 不動 `"1`；`"add` 不動 `"1`。`".` `":` `"/` `"%` 給對的文字；`"%yy` 是錯誤。
4. `'[` `']` 在 `p` 和 `yiw` 之後；`'<` `'>` 在離開 visual 之後，文字改了也跟著；`'.`、`gi`；`g;` 走三個改動再 `g,` 回來，同一行的兩次改動只算一個。
5. `R`：取代、到行尾之後加在後面、backspace 放回原本的字元、`3Rab<Esc>`、`.`、`u` 一步。中文字取代一個字元。
6. `ctrl-a`：`x = 9` 變 `10`、`-1` 變 `0`、`foo-1` 變 `foo-2`、`0xff` 變 `0x100`、`0x0F` 加一是 `0x10`、`007` 變 `008`、`0b011` 變 `0b100`；`5<C-a>`；游標在數字之前；沒有數字。visual 的 `<C-a>` 和 `g<C-a>`。
7. `cgn` 再 `.` 兩次改了三個；`dgn`；游標在符合裡面。`&`、`g&`、`:&&`。
8. `g_`、`[(`、`]}`，包括巢狀和沒有的情況。
9. `:g/x/d`、`:v/x/d`、`:g/x/norm Aend`、`:g/x/s/a/b/`、`:2,4g/x/d`；`:g` 刪掉後面的行時不出錯；`u` 一步。
10. `:norm`：`:%norm I- `、`:norm dw`、沒做完的指令不影響下一行。
11. `:m`、`:t`：往上、往下、`:m 0`、`:m $`、範圍、搬到自己裡面是錯誤。`:j`、`:j!`、`:pu`、`:pu!`、`:pu a`。
12. `:sort`、`:sort!`、`:sort n`、`:sort u`、`:sort i`、`:sort /\d+/`、`:sort r /\d+/`、範圍。
13. `:d a`、`:y a`、`:k a`。
14. 給 host 的 `Effect::Ex` 有範圍，`line` 裡沒有；沒有範圍時是 `None`。
15. `Operator::Host`：`gsip`、`gss`、visual、`3gsj` 給出對的範圍和 `linewise`；`.` 再給一次。
16. `reflow.rs`：一段長的文字斷成八十欄；`// ` 註解保留前綴；縮排；Markdown 的清單項目後續行對齊；兩段之間的空行留著；中文字照兩欄算、不斷在標點之前；比一行寬的字；`gw` 游標不動。
17. `Keymap::vim()` 和 `vim.mlisp` 一樣的那個測試照常通過。

`crates/med/src/tests.rs`：

18. `:2,4format` 用假的伺服器只格式化那幾行；`=ip` 也是。沒有伺服器時狀態列有訊息。
19. `:%!sort` 把檔案排序，`u` 一步；指令失敗時文字不變。`!ip` 打開命令列，裡面是對的範圍。
20. `:r other.txt` 和 `:r !echo hi`。
21. `defoperator`：函式收到 `(line column)` 和 `kind`；`reload_init` 之後綁的鍵沒有了。`command-range` 在 `:2,4user.cmd` 是 `(2 4)`。
22. `:reg` 的分頁列出 register；`"%` 是從專案的根算的路徑。
23. `(mode)` 在 `R` 之後是 `'replace`，`mode-changed` hook 有被呼叫。
24. `(set-buffer-option 'text-width 40)` 之後 `gqip` 斷在四十欄。

另外在真的 GUI 裡看一次：`R` 的游標樣子；開著 Rime 在 `R` 模式打中文；`ctrl-a`、`ctrl-x`、`ctrl-v`、`ctrl-r`、`ctrl-o` 這幾個鍵在編輯器裡都到得了引擎（面板的輸入欄會吃掉其中幾個，編輯器不應該）。

## 6. Milestones

- [x] **M1 insert、register、記號**：D1、D2、D3。測試 1、2、3、4、22。都是小的、互不相干的改動，先做可以熟悉 `vim.rs`。做的時候多了這幾件事：`:reg` 的指令叫 `workspace.registers`，不是 `editor.registers`，因為它開分頁，跟 `workspace.help` 一樣登記在 workspace；分頁裡每一行是 `"a   文字`，tab 顯示成 `^I`。`ctrl-v` 的指令是 `insert.literal`，用 `Await::InsertLiteral` 等下一個鍵，只收字元、`Tab`、`Enter`，其他的鍵是放棄；只有空白的一行在離開 insert 時照舊會被清掉，用 `ctrl-v` 打的 tab 也一樣。`ctrl-r` 之後不是 register 名稱的鍵是放棄（insert 和命令列都是），命令列的 `ctrl-r` 之後按 escape 只放棄這一次，命令列還開著。`.` 重打 `ctrl-r` 的做法：那次貼的文字跟按鍵一起記在 `Shared.last_pasted`，重做時照順序拿，不讀 register；巨集照舊是重讀。`ctrl-o` 的那一個指令跟前後打的字是同一步復原，`.` 也是整個重做（vim 是分開的）；`ctrl-o` 之後不能跑巨集（`@a`），`ctrl-o u` 不做事，因為 insert 的復原群組還開著。`".` 是「這次 insert 開始的地方到離開時游標」之間的文字，按方向鍵會重新開始算，自動補的另一半括號不算。記號 `'[` `']` `'.` 和 changelist 都是在 `Vim::sync` 裡從 buffer 的 edit 算的，所以每個會改文字的指令都有，不用一個一個加；`'<` `'>` 本來就能用（從 `last_visual` 來），這次只加了 `m<` `m>`。undo 和 redo 不設 `'[` `'.`，也不進 changelist。`g;` 走過頭時狀態列會說。`"1`–`"9` 的規則照 vim：跨行、整行，或是用 `%` `{` `}` `n` `N` `` ` `` 這幾個移動刪的都進 `"1`。寫進唯讀的 register 時整個指令不做（`".dd` 不會刪）。`gi` 在 `vim.mlisp` 綁了，但 `keys.mlisp` 後載入，把 `gi` 綁給 `editor.goto_implementation`，所以預設設定下 `mode.insert_last` 沒有鍵，要不要換還沒決定。沒做的：`ctrl-r ctrl-r x` 這類照字面貼的變體；命令列等 register 名稱時不顯示 `"`。
- [x] **M2 `R`、`ctrl-a`、`gn` 和小移動**：D4、D5、D6。測試 5、6、7、8、23。做的時候跟計畫不一樣、或是多決定的事：
  - **`R`**：count 是取代不是插入。原本 D4 寫「再插入兩次」，用真的 vim 試過（`3Rab` 打在 `1234567890` 上是 `ababab7890`）才改的，D4 那一行也改了。`Mode::is_insert()` 是 Insert 或 Replace，引擎和 host 裡「正在打字」的判斷都改用它。backspace 用 `Vim.replaced` 這個堆疊，每打一步記「放進幾個字、蓋掉什麼」；堆疊空了就只往左走。方向鍵、滑鼠點擊會清掉堆疊，所以移動之後 backspace 不會還原。`ctrl-w` 和 `ctrl-u` 是一步一步還原到字首或行首。Enter 是插入換行加上那一行的縮排，backspace 可以整個拿掉。Tab 鍵照 `expand_tab` 變成空白，蓋掉一個字元。貼上、輸入法、`ctrl-r`、`ctrl-v` 的文字都是一個字元蓋一個字元。`ctrl-o` 做完一個指令回到 replace（`Vim.once` 改成 `Option<Mode>`）。replace 裡沒有自動括號、自動縮排，host 的補全、signature、snippet、linked editing 也都只在 insert 開。游標是字元下面 2px 的線，狀態列用 `danger` 色（`statusline.mlisp` 也加了）。
  - **`ctrl-a`**：十進位只有原本以 `0` 開頭的才保留寬度（`007` → `008`，但 `10` 減一是 `9` 不是 `09`）；`0x`、`0b` 一律保留寬度。hex 裡只要有一個大寫字母就整個寫成大寫。十進位停在 `i64` 的上下限，`0x` 和 `0b` 沒有負數，停在 `0` 和 `u64` 的上限。visual 裡改的是每一行「選到的那一段」裡的第一個數字，做完游標在選取的開頭；復原之後游標在選取時的位置。`foo-1` 照計畫是 `foo-2`（vim 是 `foo0`）。
  - **`gn`**：指令叫 `select.search_next` 和 `select.search_prev`。游標在 match 裡面（包含最後一個字元）就是那個 match，不然是下一個，到檔尾會繞回來；空的 match 跳過。visual 裡再按一次 `gn` 是延伸到下一個 match 的結尾。
  - **`&`**：`edit.repeat_substitute`、`edit.repeat_substitute_all`，命令列只有 `:&` 和 `:&&` 兩種（可以加範圍），`:&g` 這類後面再帶旗標的沒做。記的是真正用到的 pattern，所以 `:s//y/` 之後的 `&` 不受後來的搜尋影響。
  - **小移動**：`motion.last_non_blank`、`motion.prev_unmatched_paren`、`motion.next_unmatched_paren`、`motion.prev_unmatched_brace`、`motion.next_unmatched_brace`。找括號只數字元，字串和註解裡的括號也算。
  - **`ZZ`、`ZQ`**：只在 `vim.mlisp` 用 `bind-keys`，不在 `VIM_LAYOUT` 裡，所以 `Keymap::vim()` 沒有這兩個。`Z` 變成前綴之後，兩個原本拿 `Z` 當空鍵的測試改用 `Q` 和 `U`。
  - 測試 23 的 `(mode)` 是從綁在 `insert` 表的鍵問的，因為 replace 裡打不了 `:eval`。
  - 沒驗證的：沒有在真的視窗裡看過游標的底線，也沒試過 Rime 在 replace 裡組字。留到 M6 一起看。
- [x] **M3 引擎的 ex**：D7。測試 9、10、11、12、13。做的時候跟計畫不一樣、或是多決定的事：
  - **名稱**：只認寫死的名稱（`g`/`global`、`v`/`vglobal`、`norm`/`normal`、`m`/`move`、`t`/`co`/`copy`、`j`/`join`、`pu`/`put`、`sor`/`sort`、`k`/`mark`），不像 vim 任何前綴都可以。名稱是開頭的那串字母；後面接 `-` 或 `_` 再接字母的（`sort-lines`）當成 host 的指令。不收 `!` 的指令加了 `!` 也交給 host。
  - **`:g`**：要跑的行記在 `Vim.line_marks`，在 `sync` 裡用 `follow_line` 跟著每個 edit 移動；整行被刪掉、或是被接到上一行的，都算不見了，跳過。`:g` 會把 pattern 設成上一次的搜尋。沒有符合的行時狀態列會說。host 的指令在 `:g` 裡是每一行送一次 `Effect::Ex`，但它們要等引擎做完才跑，也還拿不到是哪一行，要等 M4 的範圍才真的是「在每一行上」。
  - **`:norm`**：要跑的行也用 `line_marks`，這跟 vim 不一樣（vim 照行號走）。所以 `:%norm dd` 在 med 是刪掉每一行，在 vim 是每隔一行刪一行；`:%norm ox` 不會跑到新加的行上。按鍵是一個一個獨立的指令，所以之後按 `.` 是重做按鍵裡最後一個改動，跟 vim 一樣；按鍵結束時還在 insert 的話，當成按了 `Esc`，`.` 也會帶上這個 `Esc`。其他沒做完的指令（`d`、`2`、`v`、開著的命令列）直接丟掉。命令列結尾的空白會留給 `:norm`（`:%norm I- `）。`:norm` 裡可以跑巨集和 `.`；一層套一層最多 16 層，超過會說，免得巨集自己叫自己停不下來。錄巨集時，`:norm` 裡的按鍵不會被錄進去（那一行命令列會）。在 `bind-keys` 裡要寫 `<lt>Esc>` 才是字面的 `<Esc>`。
  - **ex 指令本來就不能用 `.` 重做**（開命令列會設 `no_repeat`），`:g`、`:m`、`:sort` 這些也一樣，跟 vim 一樣。
  - **範圍**：`'a` 這類記號現在都能用（`RangeCtx.marks`），包括 `'.`、`'[`、`']`。`:m`、`:t` 的位址用新的 `parse_dest`，才分得出 `0` 和 `1`。
  - **`:m`**：搬到自己裡面時狀態列說 `Lines cannot move into themselves`；搬到原地（`:m .`）不做事。游標在搬過去的最後一行。
  - **`:j`**：只有一行的範圍是跟下一行接。`:j 3` 這種帶次數的沒做，會交給 host 然後說不認得。
  - **`:pu`**：`:0pu` 沒做，要放在最上面用 `:1pu!`。游標在放進去的最後一行。register 是空的會說。
  - **`:sort`**：有 pattern 但那一行沒有符合時，比的是空字串，所以排在最前面；`n` 時沒有數字的行排最前面；比起來一樣的行保持原本的順序；`u` 比的是「拿來排序的那一段」，不是整行。已經排好時不產生 edit。`x`、`o`、`b` 這幾個旗標沒做。
  - **`:d x`、`:y x`**：`:d 3` 這種帶次數的沒做。`:y` 照舊會把游標搬到那一行（vim 不會動）。
  - **`:k x`**：中間要有空白，`:ka` 沒做。只收字母和 `'`。
  - `no` 現在也補得到 `norm`、`normal`，所以命令列補全的一個舊測試跟著改了。多加了一個 app 的測試，從命令列跑 `:sort`、`:g`、`:m`、`:v`。
  - 沒驗證的：沒有在真的視窗裡試過。`docs/` 留到 M6。
- [x] **M4 範圍給 host、`defoperator`、`=`、`!`、`:r`**：D8、D9。測試 14、15、18、19、20、21。做的時候跟計畫不一樣、或是多決定的事：
  - **D9 的範例改了**：原本寫 `(run (str first "," last "sort"))`，但 `run` 只收 host 指令的名稱，不收範圍，`sort` 也是引擎的 ex。改成 `(feed-keys (str ":" first "," last "sort<CR>"))`，測試裡有照這樣跑過。
  - **`Effect::Operate`** 的 `start`、`end` 是文字的 offset，`end` 不算在內；整行時 `end` 是最後一行的行尾（不含換行）。給程式的兩個位置是 `(line column)`，`end` 一樣不算在內，所以 `(buffer-text start end)` 就是那段文字。visual block 給的是區塊所在的那幾行。
  - **`defoperator`** 登記在 `Commands` 裡，是新的 `Handler::Operator`，所以 `bind` 認得它、說明裡看得到它的描述。它不能當指令跑：`:user.x` 和 `(run "user.x")` 都會說它是 operator。名稱跟已有的指令一樣時會報錯。引擎那邊記在 `Shared.host_operators`，重跑 init 時一起忘掉。
  - **host 做的 operator 一律算「有改動」**（引擎自己沒改文字，但把 `cmd_changed` 設起來），`.` 才會重做。
  - **`=`**：整行時給語言伺服器的範圍包含最後一行的換行，跟 visual 選整行再按 `space =` 一樣。格式化完游標留在原本那個字元上（伺服器在前面插了字，游標跟著往後），不是回到範圍開頭。沒有伺服器能格式化一段時，狀態列是 `No language server formats a part of a file`。
  - **`!`**：完全在引擎裡，打開命令列填好 `{first},{last}!`，是數字，不是 vim 的 `.,.+2!`。
  - **`:{range}!cmd`**：在另一條 thread 跑，跑完才換文字；這中間文字被改過就不換，狀態列會說。stdout 和 stderr 分開收：成功時只用 stdout，失敗時狀態列顯示 stderr 第一行（沒有就顯示結束碼）。印出空的就是把那幾行拿掉。沒有範圍的 `:!cmd` 完全照舊。
  - **`:r`**：指令叫 `workspace.read`，ex 是 `r` 和 `read`。`:r !cmd` 一樣在另一條 thread 跑。檔案或輸出是空的時不改文字，狀態列會說。`:0r`（放在最上面）沒做。游標在放進去的第一行。
  - **`command-range`** 是第四個 invocation 變數，`(first last)` 從 1 算，沒有範圍是 `nil`。`(run ...)` 跑的指令看到的是 `nil`。
  - **`:g` 裡的 host 指令**：只有自己寫了範圍的（`:g/x/.fmt`）才帶那一行；沒寫的沒有範圍，跟 vim 的預設一樣。但範圍是 `:g` 跑的當下算好的，host 的指令要等引擎做完才一個一個跑，所以如果前面的 host 指令改了行數，後面的範圍就對不上。這個限制是 effect 延後處理帶來的，沒有解。
  - 測試 18 加在 `crates/med/tests/lsp_config.rs`（假伺服器那個），`:2,3format` 是直接帶 `Args.range` 呼叫 `editor.format`，`=` 是按 `gg=j`。
  - 沒驗證的：沒有在真的視窗裡試過。`docs/` 留到 M6。
- [x] **M5 `gq`、`gw`**：D10。測試 16、24。做的時候跟計畫不一樣、或是多決定的事：
  - **兩個 operator，不是一個帶旗標的**：`Operator::Reflow`（`operator.reflow`，`gq`）和 `Operator::ReflowKeep`（`operator.reflow_keep`，`gw`）。`gqq`、`gqgq`、`gww` 是整行。motion 只經過一行的一部分時也是整行。
  - **「同一種前綴」是字面上完全一樣**：一行開頭的縮排、註解的 token、`>` 跟段落第一行不一樣，就從那一行另起一段。所以註解裡縮排更深的程式碼不會被接進上面的文字，但連續幾行同樣縮排的程式碼自己會被接成一行。要保住它得用圍欄（下一點）。
  - **多加的「這一行不動」**：計畫只寫了空行。實作上，沒有字母也沒有數字的行（`---`、`=====`、`}`）、Markdown 標題（`# Title`）、表格的列（`|` 開頭）、和 ```` ``` ````／`~~~` 圍欄裡的每一行，都照原樣留著，也把段落分開。不加的話 `Title\n=====` 會被接成一行。
  - **註解的 token** 後面如果接著同一個字元或 `!`，也算在前綴裡：`///`、`//!`、`##`、`;;;`。
  - **清單**：`- `、`* `、`+ `、`1. `、`1) `（最多九位數字），後面要有空白才算。不看語言，哪種檔案都認。清單項目下面沒有縮排的那一行（Markdown 的 lazy continuation）也接進同一項。
  - **中日韓**：只在兩個中文或日文字之間斷，不在中文字和英文字之間斷（接回來時分不出原本有沒有空白）。韓文照空白斷，因為韓文的詞之間有空白。把兩行接起來時，兩邊都是中文或日文字就不加空白。不放在行首的標點是 `，。、；：？！）」』】》〉〕｝・ー々％` 這些，不放在行尾的是 `（「『【《〈〔｛`。
  - **寬度**是 `reflow.rs` 自己的表（東亞寬字元兩欄、組合用的符號零欄），不是引擎 `cell_width` 那個「0x1100 以上都算兩欄」的粗略版本，也沒有另外加 `unicode-width` 這個 dependency。
  - **`gw` 的游標**跟著文字走：原本在第幾個非空白的字上，做完還在那個字上。原本在前綴或空白上就到後面第一個字。
  - **`.`**：`gq` 就算這一段本來就排好了、文字沒變，也算一次改動，所以 `.` 可以拿去做下一段。
  - **`text-width`**：1 到 1000，預設 80。`set-option`、`set-buffer-option`、`reset-buffer-option` 都有。
  - 已知的限制，沒有做：
    - `/* ... */` 區塊註解裡每行開頭的 ` * ` 會被當成清單項目，所以每一行各自是一段，不會互相接起來；太長的那一行斷開後，後面的行開頭是空白，沒有 `*`。引擎只知道行註解的 token。
    - 段落只有第一行縮排（中文用兩個全形空白開頭也是）時，第一行會自己成一段。
    - 沒有 vim 的 `formatoptions`、`formatprg`、`joinspaces`。
  - 一個舊測試（`host_commands`）拿 `gq` 當「沒有綁的 `g` 組合」，改用 `gz`。
  - 沒驗證的：沒有在真的視窗裡試過。`docs/` 留到 M6。
- [x] **M6 文件與實測**：`docs/` 的兩個語言版本；§5 最後一段的 GUI 實測；測試 17 每個 milestone 都要過。做了什麼、看到什麼：
  - **文件**：`docs/keys.md` 和 `docs/keys.zh-TW.md` 加了一張「vim 的其他按鍵」的表、register 和記號各一段、一張 ex 指令的表（連同跟 vim 不一樣的三點）、`text-width` 一段、`command-range` 和 `defoperator`（兩個範例）。`docs/lisp.md` 和它的 zh-TW 版本：`(mode)` 多了 `'replace`，`:awaiting` 提到 `ctrl-r` 和 `ctrl-v`，加一段指到 `defoperator` 和 `command-range`。`mode.insert_last` 在文件裡寫成「這裡沒有鍵，要自己綁」。
  - **實測的做法**：用另一個 bundle id（`dev.med.editor.guitest`）的副本、自己的設定和狀態資料夾，在背景送按鍵、截圖。當時 Rime 是開著的。
  - **看到是對的**：`R` 之後狀態列是紅色的 `REPLACE`，游標是字元下面的一條線；打字母時 Rime 的組字顯示在游標的位置，按空白選字後一個中文字取代一個字元（`count` 變成 `c寫unt`），backspace 放回原本的 `o`。`ctrl-a` 到得了引擎（`9` 變成 `13`）。insert 裡 `dd` 之後 `ctrl-r 1` 把那一行打回來。`ctrl-o w` 游標往前一個字、還在 insert。`gqq` 把一百多欄的行斷在 80 欄，游標在最後一行。
  - **找到一個問題，修了**：開著 Rime 時，insert 裡 `ctrl-r` 後面的字母會先被輸入法拿去組字，要等輸入法把字母送回來才被當成 register 的名稱。現在 `Vim::awaits_register()` 是 true 時（insert 的 `ctrl-r` 之後、命令列的 `ctrl-r` 之後），`Editor::key_of` 把那個鍵當成 normal 模式的鍵直接交給引擎，`accepts_text_input` 也回 false。修完在視窗裡再試一次：`ctrl-r a` 馬上說 `Nothing in register a`，之後打的字母照常進 Rime。`ctrl-v` 後面的鍵沒有改，還是先進輸入法。
  - **沒驗證的**：`ctrl-x` 和 `ctrl-v` 沒辦法用真的按鍵試，因為控制視窗的工具不送會動到剪貼簿的組合鍵。這兩個鍵只有測試（`simulate_keystrokes`）驗過。`=` 沒有在視窗裡配真的語言伺服器試；`!`、`:r`、`:g` 這些要打 `:` 的也沒有，工具送不出 `:`。

M1、M2、M3 彼此沒有先後，可以換順序。M4 要在 M3 之後（`:g` 裡會用到 host 的指令）。

## 7. 已確認

四題都照建議決定了（2026-12-16）。

- **Q1** `=` 用語言伺服器的範圍格式化，沒有伺服器能格式化一段時不做事，狀態列會說。照 tree-sitter 算縮排要每個語言的 `indents.scm`，是另一份規劃。
- **Q2** `text-width` 預設 80，是自己的選項，不跟 `color-column` 綁在一起。
- **Q3** `R` 模式的按鍵查 `insert` 的表，不另外做一張 `replace` 表。使用者綁的 `jk` 離開 insert 在這裡也能用。
- **Q4** `:norm` 的 `keys` 用 `bind` 的寫法（`<Esc>` 是 escape）。要打出字面的 `<Esc>` 五個字元得寫 `<lt>Esc>`。
