[English](keys.md) | 繁體中文

# 按鍵與命令

## 按鍵

med 本身不綁定任何按鍵：沒有初始化檔時，除了 `:` 之外沒有任何按鍵有作用；只要 normal 模式中完全沒有綁定，`:` 就會開啟命令列。編輯器上方會出現一個彈出視窗說明這件事，以及要輸入什麼；命令列開啟時它會暫時讓開，按 escape 或點擊視窗外即可關閉，綁定按鍵後也會自動消失。在命令列中，`:install_default_config` 會在設定目錄寫一個 `init.mlisp`，用 [`examples/`](../examples) 裡的程式，每個都是 `med:` 插件，並寫入 `examples/themes/` 的主題；接著執行它，並列出這些插件，讓 `:plugin.install!` 從 GitHub 安裝，取執行中版本的 tag（例如 0.2.5 取 `v0.2.5`）。這需要網路、`curl` 與 `git`。已經存在的檔案會保留不動，並列出是哪些，`:install_default_config!` 則會覆寫它們。給定一個 ref 時改用該 ref 的範例：`:install_default_config main` 取最新的。

以下按鍵出自 [`examples/vim.mlisp`](../examples/vim.mlisp)（vim 的部分）與 [`examples/keys.mlisp`](../examples/keys.mlisp)（其餘部分），由初始化檔依序使用：

```lisp
; ~/.config/med/init.mlisp
(use "med:vim")
(use "med:keys")
```

編輯方式就是 vim：模式（`v`、`V` 與 `ctrl-v` 的區塊模式，區塊中每一行都可用 `I`、`A` 和 `c`）、次數、運算子（`d c y > < gu gU g~ gc = ! gq gw`）、移動、文字物件（`iw i" i( i{ ip` …）、暫存器、標記（`ma`、`'a`、`` `a ``、`''`）、巨集（`qa` … `q`、`@a`、`@@`）、`.`、`/ ? n N * #`、`:s`、`:w :q :wq :e :bn :bp :bd :wa :qa :mks :project :vs :sp :close :only`。無名暫存器就是系統剪貼簿。搜尋如同 vim 開了 `ignorecase` 與 `smartcase`：pattern 中沒有大寫字母時不分大小寫，有大寫字母時只比對原本的大小寫，也可以在 pattern 中用 `\c` / `\C` 指定；`*` 和 `#` 則不分大小寫地比對游標下的字。

vim 的其他按鍵：

| 按鍵 | 動作 |
| --- | --- |
| `R` | 取代模式：輸入的每個字元會取代游標下的字元，過了行尾則加在後面。Backspace 會把原本的字元放回來。`3Rab` 再按 escape 會寫出三次 `ab`。這個模式用的是 `insert` 按鍵表，游標是字元下方的一條線，`(mode)` 是 `'replace` |
| `ctrl-a` / `ctrl-x` | 把游標所在處或其後、同一行的第一個數字加 1（或加上次數）/ 減掉。認得十進位（數字前的 `-` 是負號，但前面是字母或數字時不算：`foo-1` 變成 `foo-2`）、`0x1f` 和 `0b101`；`007` 會保持三位數。有選取範圍時，是其中每一行的第一個數字 |
| `g ctrl-a` / `g ctrl-x`（visual） | 同上，但第一行加 1、第二行加 2，依此類推：一整欄的 `0` 會變成 `1`、`2`、`3` |
| `gn` / `gN` | 選取上一次搜尋的下一個 / 上一個符合處，游標已經在某個符合處裡面時就是那一個。在運算子之後，它就是運算子作用的範圍：`cgn`、輸入新的文字、escape，之後每按一次 `.` 就改下一個 |
| `&` / `g&` | 在游標所在行重做上一次的 `:s`，不帶旗標 / 在每一行重做，帶同樣的旗標 |
| `g_` | 這一行最後一個不是空白的字元 |
| `[(` `[{` / `])` `]}` | 往回 / 往前到包住游標、還沒配對的那個括號 |
| `g;` / `g,` | 到較早 / 較晚的一次修改發生的地方。最多記 100 個，同一行只記一個 |
| `ZZ` / `ZQ` | `:x` / `:q!` |
| `=` | 運算子：讓語言伺服器格式化它拿到的那幾行（`=ip`，`==` 是這一行），如同 `space =` 對選取範圍做的事 |
| `!` | 運算子：打開命令列，裡面已經填好那幾行的範圍和 `!`，接著輸入要把這些行交給它的命令：`!ip`，再輸入 `sort` 和 enter。`!!` 是這一行 |
| `gq` / `gw` | 運算子：重新斷行，讓每一行都不超過 `text-width`（見下文）。`gqq` 和 `gww` 是這一行。`gq` 做完後游標在最後一行；`gw` 做完後游標留在原本的文字上 |
| `ctrl-r`（insert、取代模式、`:`） | 再按一個暫存器的名稱：輸入它的文字。在 `:` 上是它的第一行，`ctrl-r ctrl-w` 則是游標下的字 |
| `ctrl-o`（insert、取代模式） | 執行一個 normal 模式的命令（連同它的次數和移動），然後回來 |
| `ctrl-v`（insert、取代模式） | 下一個按鍵照原樣輸入：`tab` 是真正的 tab 字元，不論檔案用什麼縮排；括號也不會自動補上另一半 |

刪除或修改掉的文字會像 vim 一樣進入編號的暫存器：整行、含有換行的文字，以及 `%`、`{`、`}`、`n`、`N` 或跳到標記的移動所經過的文字，會放進 `"1`，原本在 `"1` 到 `"8` 的則各往後移一格。不到一行的文字放進 `"-`。指定了暫存器（`"ad`）時只寫那一個。有四個只能讀：`".` 是上一次在 insert 模式輸入的文字，`":` 是上一次的命令列，`"/` 是上一次的搜尋，`"%` 是檔案從專案根目錄算起的路徑。`:reg`（`:registers`、`:di`、`:display`）把有內容的暫存器列在 `registers` 分頁裡；`:reg a b` 只列這兩個。

除了用 `m` 設的標記，還有：`'[` 和 `']` 是上一次修改或複製的開頭和結尾，`'<` 和 `'>` 是上一次選取範圍的兩端，`'.` 是上一次修改的位置，`'^` 是上一次離開 insert 模式的位置。`mode.insert_last`（vim 的 `gi`）會到那裡並進入 insert 模式。它在這裡沒有按鍵，因為 `gi` 給了「實作」，所以要自己綁一個：`(bind 'normal "gI" "mode.insert_last")`。

命令列也有這些 vim 的命令。範圍寫在名稱之前：行號、`.`、`$`、`%`、標記（`'a`）、`+2`，以及代表選取範圍的 `'<,'>`（在 visual 模式按 `:` 會自動填上）。沒寫範圍時，就是括號裡的。

| 命令 | 作用 |
| --- | --- |
| `:g/pat/cmd`、`:g!/pat/cmd`、`:v/pat/cmd`（整個檔案） | 在每一個符合 `pat` 的行上執行 `cmd`，`cmd` 可以是命令列接受的任何命令；`:g!` 和 `:v` 則是在每一個不符合的行上。一次復原即可撤銷：`:g/TODO/d`、`:v/x/norm A;` |
| `:norm keys`（游標所在行） | 在每一行的開頭、以 normal 模式輸入這些按鍵。按鍵的寫法和 `bind` 一樣：`:%norm Aend<Esc>`。`:normal` 相同 |
| `:m addr`（游標所在行） | 把這些行搬到第 `addr` 行的下面；`:m 0` 是最上面 |
| `:t addr`、`:co addr`（游標所在行） | 複製到那裡 |
| `:j`、`:j!`（游標所在行和下一行） | 把這些行接成一行；加 `!` 則中間不加空白 |
| `:pu x`、`:pu! x`（游標所在行） | 把暫存器 `x` 當成獨立的行放在這一行下面；加 `!` 則放在上面 |
| `:sort`（整個檔案） | 排序。`:sort!` 反向；後面可以加 `i`（不分大小寫）、`n`（依每行的第一個數字）、`u`（相同的行只留一行）、`/pat/`（依符合處之後的文字排序），再加 `r` 則依符合處本身排序 |
| `:d x`、`:y x` | 刪除、複製到暫存器 `x` |
| `:k x`、`:mark x` | 在這一行設標記 `x` |
| `:&`、`:&&` | 重做上一次的 `:s`；`&&` 帶上它的旗標 |
| `:format` | 有範圍時，語言伺服器只格式化那幾行：`:2,4format` |
| `:!cmd` | 有範圍時，把那幾行交給 `cmd` 讀取，再用它印出的內容取代它們，一次復原即可撤銷：`:%!sort`。命令失敗時文字不變，狀態列顯示它的錯誤訊息的第一行 |
| `:r file`、`:r !cmd`（游標所在行） | 把檔案的內容，或 `cmd` 印出的內容，放在這一行下面：`:r !date` |

和 vim 不同的地方：名稱是 `:norm` 或 `:normal`，但不能是 `:norma`。`:g` 和 `:norm` 會到一開始拿到的那些行上，不論它們那時在哪裡，所以 `:%norm dd` 會刪掉每一行，而其中一個命令新加的行不會被走到。`.` 不會重做命令列。

`:w` 寫檔案時要嘛整份寫完、要嘛完全不動（有不只一個名字〔hard link〕的檔案，以及在 med 不能建立檔案的資料夾裡的檔案除外，它們直接寫在原處）；檔案在 med 讀進來之後被別的程式改過時，`:w` 不會蓋掉它，而是在狀態列說明：`:w!` 照樣寫入，`:e!` 丟掉這裡的修改、重新讀檔案（按 `u` 可以拿回修改）。視窗回到前景時，沒有修改的分頁會讀進硬碟上的新版本；有修改的分頁保留修改，並說一次檔案已經變了。

還沒存檔的修改會保留在硬碟上：修改後約一秒寫一次，一直在打字的話最久 15 秒也寫一次，放在 med 狀態目錄的 `recovery/` 下。檔案沒有修改時（存檔、`u` 回到存檔時的樣子、用 `!` 關掉）就刪掉。所以 med 沒存檔就停了（當掉、被 kill、斷電），再打開檔案時修改會回來，算一個可以用 `u` 復原的步驟，前提是硬碟上的檔案還是修改時的那一份。檔案在那之後變了的話，狀態列會說明：`:recover` 照樣套用修改，`:recover!` 丟掉它們。另一個還在執行的 med 保留的修改不會被動到。打開專案時，med 會說有幾個沒開著的檔案留有修改；`:workspace.recover_list` 列出它們（有 `picker.mlisp` 時可以從中選一個），或打開第一個。超過 30 天的會被刪掉。`(set-option 'recovery false)` 不保留任何修改；`recovery-delay` 是等待的毫秒數（1000），`recovery-max-size` 是保留的檔案最大的大小，單位是 byte（32 MiB）；`MED_NO_RECOVERY` 讓這次執行不保留。沒有檔案的分頁不保留。想在離開視窗時存檔，可以用範例 `auto-save.mlisp`。

| 按鍵 | 動作 |
| --- | --- |
| `gd` / `gr` / `K` | 定義 / 參照 / 懸停說明 |
| `gD` / `gy` / `gi` | 宣告 / 型別定義 / 實作 |
| `space s` | 列出檔案中的符號，選一個前往 |
| `space c i` / `space c o` | 呼叫游標下函式的地方 / 它呼叫的函式 |
| `space c u` / `space c d` | 游標下型別的上層型別 / 由它衍生的型別 |
| `gx` | 前往游標下文字所指向的地方（依語言伺服器的判斷）：檔案會被開啟，網址在瀏覽器開啟 |
| `+` / `_`（visual） | 依語言伺服器對文字的理解，選取包住目前選取範圍的下一層：名稱、它所在的呼叫、陳述式、函式 / 回到前一次的選取 |
| `space l` | 列出檔案中的 lens（執行測試、它的參照等），選一個執行 |
| `space c m` | rust-analyzer：在獨立的分頁顯示游標下巨集展開的結果 |
| `space c p` | rust-analyzer：前往宣告游標所在模組的地方 |
| `space c r` | rust-analyzer：列出游標處可以執行的東西（測試、模組的測試、程式），選一個在終端機執行 |
| `space c k` | rust-analyzer：開啟說明游標下名稱的網頁（例如 docs.rs） |
| `space c s` | rust-analyzer：依 `:ssr` 後面輸入的規則，把某種形狀的程式碼改成另一種；有選取時只改選取範圍 |
| `space c h` | clangd：原始檔的標頭檔，或標頭檔的原始檔 |
| `]d` / `[d` | 下一個 / 上一個診斷 |
| `:editor.diagnostic_related` | 列出游標下的診斷提到的其他位置，選一個前往 |
| `:editor.diagnostic_help` | 開啟說明游標下診斷的網頁 |
| `]q` / `[q` | 位置清單的下一個 / 上一個位置（見下文）；加上次數就走那麼多個 |
| `]Q` / `[Q` | 位置清單的最後一個 / 第一個位置 |
| `]h` / `[h` | gutter 標出的下一個 / 上一個相對於 HEAD 的變更 |
| `za` / `zo` / `zc` | 切換 / 打開 / 摺起游標所在行的摺疊 |
| `zR` / `zM` | 打開 / 摺起所有摺疊 |
| `space r` | 重新命名：目前的名稱會放在 `:rename` 之後，直接修改 |
| `space a` | 針對游標或選取範圍的程式碼動作：`j` `k`、`enter` 或數字 |
| `space .` | 修正游標下或選取範圍的問題：伺服器標為首選的修正，或唯一的修正，會直接套用；否則列出所有修正 |
| `space =`、`:format` | 格式化檔案；有選取範圍且伺服器能格式化部分內容時，只格式化選取範圍；`:2,4format` 和運算子 `=` 格式化某幾行 |
| `ctrl-s`（insert） | 目前呼叫對象的簽章；輸入 `(` 之後會自動出現 |
| `ctrl-n` `ctrl-p` `tab` | 自動完成選單：下一個、上一個、接受 |
| `tab` / `shift-tab`（insert，在 snippet 中） | 補全內容中下一個 / 上一個要填的位置；在 placeholder 上輸入會取代它 |
| `tab` / `shift-tab`（在 `:` 中） | 補完命令名稱、`:e` `:w` 之後的檔案，或 `:h` 之後的主題；再按一次則切換到下一個 / 上一個符合項 |
| `ctrl-o` / `ctrl-i` | 跳回 / 跳往 |
| `gt` / `gT`、`⌘⇧]` / `⌘⇧[` | 下一個 / 上一個分頁 |
| `ctrl-^`（`ctrl-6`）、`:b#` | 回到此窗格先前顯示的那個分頁 |
| `space ,` | 有 `picker.mlisp` 時：列出視窗的分頁，上一個用的排最前面，選一個前往 |
| `⌘N`、`:tabnew` / `:enew` | 開一個新的空分頁，下一個開啟的檔案會取代它；`:tabnew file` 則開啟該檔案 |
| `⌘⌥T`、`:tabonly` | 關閉此窗格的其他分頁；有未存檔變更的會留下，除非用 `:tabonly!` |
| `ctrl-w v` / `ctrl-w s`、`:vs` / `:sp` | 分割窗格：在右側 / 下方開一個新窗格，內含空分頁 |
| `ctrl-w h j k l`、`ctrl-w w` / `ctrl-w W` | 左、下、上、右的窗格；下一個 / 上一個窗格 |
| `ctrl-w c` / `:close`、`ctrl-w o` / `:only` | 關閉此窗格 / 其他所有窗格：它們的分頁會移到保有鍵盤焦點的窗格 |
| `ctrl-w H J K L` | 把分頁移到左、下、上、右的窗格，鍵盤焦點跟著過去；那個方向沒有窗格時，就在那邊分割出一個新窗格。分頁移走後變空的窗格會關閉。這點跟 vim 不同：vim 是把整個視窗移到邊緣 |
| `ctrl-w x`、`ctrl-w r` / `ctrl-w R` | 和同一列或同一欄的下一個窗格交換（最後一個則和前一個交換）；把整列或整欄的每個部分往後 / 往前移一格。每個位置保留原本的大小，鍵盤焦點留在原窗格 |
| `ctrl-w +` / `ctrl-w -`、`ctrl-w >` / `ctrl-w <`、`ctrl-w =` | 把窗格加高 / 減高、加寬 / 減寬，每次是所在分割的二十分之一，可乘上 count（`3 ctrl-w >`），空間取自旁邊的窗格；`=` 讓每個窗格和旁邊的一樣大。也可以用滑鼠拖曳兩個窗格之間的分隔線。大小不會存進 session |
| `space w` / `⌘S`、`space q` / `⌘W` | 存檔、關閉分頁 |
| `space m`、`:preview` | 在右側分割出的窗格中渲染 Markdown 檔案，並隨輸入即時更新，鍵盤焦點留在原檔；再按一次則在預覽與原檔之間切換。圖片會顯示：路徑從檔案所在資料夾算起，`data:` URL 也可以，網路上的圖片則用 curl 下載 |
| `space t`、`:terminal` | 在下方分割出的窗格中開啟 shell，工作目錄為專案根目錄並使用專案環境；選項 `terminal-split` 可改變位置：`(set-option 'terminal-split 'right)` 開在右側，`nil` 則開成目前窗格的一個分頁；再按一次則回到它（若仍在執行）。`:terminal cmd` 在新的 terminal 中執行 `cmd`，`:terminal!` 另開一個 shell。在 terminal 中除了 ⌘ 組合鍵，所有按鍵都交給程式；滑鼠滾輪與 `shift-pageup` / `shift-pagedown` 可往回捲動先前的輸出，用滑鼠拖曳可選取文字（雙擊選詞、三擊選行），`⌘C` 複製。`ctrl-\ ctrl-n` 進入 normal mode：把先前的輸出複製到一個編輯器中，可移動、搜尋、yank，也可從這裡切到其他窗格；這份副本不會即時更新，對它的修改也不會保留。`i`、`a` 或其他進入插入模式的鍵會回到程式。程式結束後，按任意鍵關閉該分頁，仍可用 normal mode 閱讀它的輸出 |
| `:!cmd` | 用專案的 `$SHELL` 在專案根目錄與專案環境中執行 `cmd`，執行完後把輸出（stdout 與 stderr 依出現順序）和結束狀態放進目前窗格的 `shell output` 分頁。執行期間分頁會顯示正在執行，下一次 `:!` 會覆寫它。指令讀不到鍵盤輸入：需要輸入的程式，或想即時看輸出時，請用 `:terminal cmd` |

環繞，如同 nvim-surround：`ys` 加上一個移動或文字物件，再加上分隔符號（`ysiw)`；整行用 `yss"`），`ds"` 移除一組，`cs"'` 替換它，選取範圍上則用 `S`。閉括號，或 `b` `r` `B` `a`，代表原樣的那一對；開括號則會在內側兩邊各加一個空白。

要跳到畫面上的文字，如同 flash.nvim：按 `s`，再輸入一部分文字。每個含有該文字的位置都會被標記並分配一個字母，越近的位置分到越好按的字母，其餘文字則變暗。按下字母就跳到它的位置，`enter` 跳到游標之後的第一個位置；backspace 刪回一個字元，escape 放棄，輸入畫面上哪裡都沒有的文字也會放棄。可能成為文字後續的字母絕不會被當作標籤；在輸入大寫字母之前，小寫字母也會比對大寫。在 visual 模式中，選取範圍會延伸到那裡。在運算子之後要用 `z`，因為 `s` 是環繞的鍵，而範圍會包含找到位置的第一個字元：`dzfoa`。這個命令是 `motion.flash`；vim 原本的 `s`，仍可用 `cl` 達成。

flash.nvim 的其他功能也使用同樣的標記：

| 按鍵 | 動作 |
| --- | --- |
| `f` `F` `t` `T` | 在畫面上的每一行搜尋，而不只是游標所在行。其他可去的位置會被標記；標記還在時，再按同一個鍵前往下一個（如同 `;`），`f` 之後按 `F` 則往回（如同 `,`）；其他任何鍵則恢復它原本的作用 |
| `S` | 在游標周圍每個語法節點的前後放上標籤，最小的節點是 `a`。按標籤選取它的節點，`enter` 選取最小的；`]x` 與 `[x` 從那裡繼續。在運算子之後，該節點就是運算子作用的對象：`dSs` |
| 運算子之後的 `r` | 讓運算子到別處作用的 `s`：輸入文字和它的標籤，再在那裡輸入一個移動或文字物件，然後游標回到原處。`yrfoaiw` 會複製下方較遠處的一個詞 |

這些命令是 `motion.flash_find_forward` 及其他三個同類命令、`select.flash` 和 `motion.flash_remote`。vim 原本只在當行作用的 `f` 和 `t` 是 `motion.find_forward` 等命令；原本的 `S` 仍可用 `cc` 達成。

括號與引號在輸入時會自動補上另一半，輸入閉合的那一半時會直接跳過，在兩者之間按 backspace 會一起刪除；`(set-option 'auto-pairs false)` 可關閉此功能。

`Tab`、`>>` 與新行的縮排寬度依檔案的語言而定（med-lisp、Markdown、TOML、Nix、JavaScript 等為 2，Rust、Python 為 4），或依檔案既有的縮排而定。`(set-option 'tab-width 4)` 讓每個檔案都縮排 4 欄；設為 `nil` 則恢復原樣。以 tab 縮排的檔案仍使用 tab，顯示為該寬度。

`(set-option 'relative-number true)` 讓每一行的行號顯示它與游標所在行的距離，也就是用 `j` 或 `k` 到達那一行所需的次數，如同 vim 同時開啟 `relativenumber` 與 `number`：游標所在行仍顯示自己的行號。

畫面會在游標與上下邊緣之間保留 3 行，如同 vim 的 `scrolloff`；`H`、`L`、`ctrl-e` 與 `ctrl-y` 也遵守這個距離，只有在檔案開頭與結尾例外。`(set-option 'scroll-off 5)` 改成 5 行；設為 0 則游標可到達邊緣，設為 999 則讓游標保持在中間。

游標所在行會被標示出來，如同 vim 的 `cursorline`；`(set-option 'cursor-line false)` 讓它和其他行一樣。`(set-option 'color-column 80)` 會在畫面中標示第 80 欄，如同 vim 的 `colorcolumn`；給一個清單如 `'(80 120)` 會標示每一欄，設為 `nil` 則不標示，這也是預設值。

`gq` 和 `gw` 讓每一行最多 80 格寬，`(set-option 'text-width 100)` 改成 100，如同 vim 的 `textwidth`。輸入時不會自動斷行。一個段落是開頭相同的連續幾行：相同的縮排、行註解的符號（`//`、`///`、`#`）和引言的 `>`，斷出來的每一行也都這樣開頭。清單項目（`- `、`* `、`1. `）自成一段，它的後續行會對齊到文字下方。空行、沒有字母也沒有數字的行（`---`）、標題、表格的列，以及夾在兩行 `` ``` `` 之間的內容都維持原樣。中文和日文可以在任兩個字之間斷行，但不會斷在 `，`、`。` 這類標點之前；這些字每個算兩格。

`(set-option 'indent-guides true)` 會在每一層縮排畫一條細線（每層的寬度為檔案的 tab 寬度），如同 vim 的 indent-blankline；空白行沿用前後行的縮排，讓區塊的線條能連續穿過。游標所在區塊的那條線會畫得較深，貫穿整個區塊。也可以用 `set-buffer-option` 只對單一分頁設定。

`(set-option 'whitespace true)` 會用淡色的 `·` 標出每個空白，用 `→` 標出每個 tab（畫在 tab 的第一格），如同 vim 的 `list`，讓兩者分得出來。不換行空白（U+00A0，以及窄的 U+202F）標成 `␣`，全形空白（U+3000）標成 `□`。標記畫在文字底下，不佔任何寬度；顏色是主題的 `whitespace`。也可以用 `set-buffer-option` 只對單一分頁設定。

摺疊：`zc` 會摺起游標所在行所屬、尚未摺起的最內層摺疊，所以再按一次 `zc` 會摺起包住它的那一層；`zo` 打開游標所在行上已摺起的摺疊，`za` 視情況做其中一種，`zM` 摺起所有摺疊，`zR` 全部打開（`fold.close`、`fold.open`、`fold.toggle`、`fold.close_all`、`fold.open_all`）。可摺疊的範圍依語法樹而定：每個跨越多行的節點，同一行開始的只取最外層，連續多行的註解視為一個。沒有語法的檔案，在它的語言伺服器能說明時依伺服器所說的範圍摺疊，否則依縮排摺疊：一行，以及其後縮排更深的各行。摺起的摺疊只顯示第一行，行號旁有一個 `▸`，行尾會標出藏了幾行。`j`、`k`、`gj`、`gk`、`H`、`M`、`L`、翻頁與相對行號都把它當成一行，運算子之後的次數與移動也是：作用於整行的操作（`dd`、`yy`、`cc`、`>>`、`dj`、選取的行）若在摺起的摺疊上開始或結束，會包含整個摺疊；搜尋、跳轉或編輯到它裡面的某一行時，它會自動打開。摺疊會跟著文字的編輯移動。

`(set-option 'sticky-scroll true)` 會把畫面頂端所在的函式、型別與模組的第一行固定在畫面頂端，一層疊一層，如同 VS Code 的 sticky scroll；在 markdown 中則是各段落的標題。它依語法樹而定，沒有語法的檔案不會顯示；閉包不算在內。當某個範圍的結尾捲上來時，它的那一行會被推出畫面。最多佔畫面的三分之一、至多五行，且不會蓋住游標所在行。點一下會跳到該行。也可以用 `set-buffer-option` 只對單一分頁設定。

行號旁邊會用一條線標出與 HEAD（最後一次 commit）不同的行：綠色是新增的行，藍色是修改的行，紅色的短橫線則表示那裡有行被刪除。它會在打字停下片刻後跟著文字更新。已 stage 的變更仍然是相對於 HEAD 的變更，在 commit 之前都會保留標記。視窗回到前景時，以及執行 `workspace.sync` 之後（git 分頁每做完一件事都會執行它），會重新讀取 HEAD。git 沒有追蹤的檔案，或不在任何 repository 裡的檔案，不會有標記。`]h` 與 `[h`（`editor.next_hunk`、`editor.prev_hunk`）會跳到下一個與上一個變更的第一行，到檔案頭尾時會繞回另一端，並顯示目前是第幾個、共幾個。`(set-option 'git-gutter false)` 可以關閉；也可以只對單一分頁設定。

某個名稱的參照會留成一份位置清單。其他找到不只一個位置的指令也一樣：不只一個的定義、宣告或實作，呼叫函式的地方和它呼叫的函式，型別的上層和下層，以及診斷提到的其他位置。檔案中的符號不會留下來。`]q` 和 `[q`（`locations.next`、`locations.prev`）前往清單的下一個和上一個位置，狀態列會顯示這是幾個之中的第幾個。加上次數就走那麼多個（`3]q`）。到了清單的頭尾不會繞回另一端。`]Q` 和 `[Q`（`locations.last`、`locations.first`）前往最後一個和第一個。命令列用的是 vim 的名稱：`:cn`、`:cp`、`:cfirst`、`:clast`，以及 `:cc`：再去一次上次去的那個位置，後面加數字則去那一個（`:cc 3`）。每去一個位置都算一次跳躍，所以 `ctrl-o` 可以回來。位置會跟著文字移動：在某個位置上面加了幾行之後，那個位置還是在原本那段文字上。每個視窗保留最近的 10 份清單；`:colder` 和 `:cnewer`（`locations.older`、`locations.newer`）切換現在用的是哪一份。程式也可以放清單：見[腳本](lisp.zh-TW.md)的 `set-locations`，以及[範例](examples.zh-TW.md)的 `make.mlisp`。

`(set-option 'inlay-hints true)` 會在行內顯示語言伺服器提供的提示，以較淡的顏色顯示在對應的位置：例如變數的型別、引數所對應的參數名稱。文字停止變動片刻後才會向伺服器取得提示，伺服器表示有新提示時也會重新取得；在那之前，提示會隨著編輯的文字移動。換列時不顯示。也可以用 `set-buffer-option` 只對單一分頁設定。`:editor.inlay_hint_insert` 會把游標所在行最靠近游標的提示寫進文字裡（例如變數的型別），`:editor.inlay_hint_goto` 會跳到那個提示指的地方（例如型別的定義）。提示如果只帶了顯示的文字，會先向伺服器要完整的內容。

`(set-option 'code-lens true)` 會在行尾以較淡的顏色顯示語言伺服器在該行提供的 code lens：`Run`、`3 references`。`space l` 會列出它們，選一個執行。文字停下片刻後會去問，伺服器表示有變動時會再問一次。換行顯示（wrap）時不顯示。分頁可以用 `set-buffer-option` 設定自己的值。

語言伺服器能分辨每個 token 是什麼時（參數、型別、巨集等），會依它所說的上色，覆蓋語法樹的判斷。文字停止變動片刻後才會取得 token，伺服器支援時只取得變更的部分。`(set-option 'semantic-tokens false)` 讓顏色只由語法樹決定；分頁也可以有自己的值。伺服器能只回答檔案一部分的 token 時，超過 5000 行的檔案只會問畫面上的行和前後各一個畫面，捲到其他行時再問；只能回答部分範圍的伺服器則一律這樣問。

文字裡寫的顏色（例如樣式表裡的 `#ff8000`），在語言伺服器找得到的地方會直接以該顏色顯示。`(set-option 'document-colors false)` 則讓它和其他文字一樣。

`(set-option 'format-on-type true)` 會在輸入語言伺服器指定的字元之後，讓伺服器修正剛輸入的內容：例如 `}` 或換行之後那一行的縮排。只有在伺服器回覆之前沒有再輸入別的內容時，才會套用它的修改。

`(set-option 'linked-editing true)` 會在輸入語言伺服器認定應該相同的兩段文字之一時，讓另一段跟著改變：修改元素的開始標籤時，結束標籤會一起改。游標離開該段、結束輸入，或輸入的內容不再是該段能有的內容（例如標籤名稱裡的空白）時就停止。這三個選項分頁都可以有自己的值。

`(set-option 'theme "Catppuccin Mocha")` 讓視窗使用該主題的顏色（包括文字與語法上色），不論系統外觀為何；`'("Catppuccin Latte" "Catppuccin Mocha")` 指定一個淺色與一個深色主題，依系統外觀切換；設為 `nil` 則回到 med 內建的淺色與深色主題。主題來自設定目錄下 `themes/` 中的檔案，採用 gpui-component 的主題格式，在啟動時讀取，檔案變更時也會重新讀取。`examples/themes/catppuccin.json` 包含 Catppuccin 的 Latte 與 Mocha，依其調色盤製作（<https://github.com/catppuccin/palette>，MIT 授權），`:install_default_config` 會把它寫到該處。

編輯器與 terminal 自己的顏色由主題的顏色推算：color column 和縮排參考線是文字顏色的淡色，搜尋結果是主題的 warning 加上透明度，git gutter 用主題的 green、blue、red，terminal 則用 xterm 的 16 色。主題可以在 `"colors"` 旁加一個 `"med"` 區塊另外指定，名稱與程式使用的相同（見 `docs/lisp.zh-TW.md`）；med 沒有的名稱或讀不懂的顏色會被略過：

```json
{ "name": "Catppuccin Mocha", "mode": "dark",
  "colors": { "background": "#1e1e2e" },
  "med": { "search": "#f9e2af59", "terminal-red": "#f38ba8" } }
```

`(set-option 'undo-file true)` 會在存檔時保留每個檔案的復原紀錄，如同 vim 的 `undofile`；之後再開啟該檔案（不論在這次或之後的執行中）都會接續這份紀錄：`u` 可以越過存檔點往回復原，最多到最近的 1000 個變更。紀錄存放在 med 的狀態目錄（`$MED_STATE_DIR`，否則為 `$XDG_STATE_HOME/med`，再否則為 `~/.local/state/med`）下的 `undo/`。檔案若在之後被其他程式修改過，開啟時就沒有紀錄。這個選項適用於所有分頁，在開啟與儲存檔案時讀取。

`(set-option 'wrap true)` 讓比畫面寬的行接續到下一列顯示，而不是超出右邊緣，如同 vim 的 `wrap`：可以在任何字元處換列，寬字元或 tab 則整個移到下一列。只有第一列會顯示行號。畫面以列為單位捲動，`scroll-off` 也以列計算，點擊任何一列都會落在該處的字元上。`j` 和 `k` 仍然一次移動一行，`gj` 和 `gk`（`motion.row_down`、`motion.row_up`）則一次移動一列，並停在列中相同的格位；沒有換列時它們就等於 `j` 和 `k`。行尾之後的文字（診斷訊息或程式加上的文字）會在右邊緣被截斷，`color-column` 則標示畫面上的欄位，每一列都會標示。搭配 `set-buffer-option` 與 `buffer-language` 可以只對部分檔案開啟：在語言為 `"markdown"` 時使用 `(set-buffer-option 'wrap true)`。

檔案有語法樹時：

| 按鍵 | 動作 |
| --- | --- |
| `if` `af`、`it` `at` | 函式、型別：其本體，或整個 |
| `ia` `aa` | 一個引數或參數，連同它的逗號 |
| `ic` `ac` | 註解，連續的多行視為一個 |
| `]f` `[f`、`]t` `[t`、`]a` `[a`、`]c` `[c` | 上述各項的下一個 / 上一個 |
| `]x` / `[x` | 選取游標周圍的節點，再選取包住它的節點；以及反向 |

檔案裡可以有另一種語言的程式碼，它會用自己語言的顏色顯示：

- Markdown：圍欄程式碼區塊、檔案開頭 `---`（YAML）或 `+++`（TOML）之間的內容、HTML，以及文字裡的標記（強調、行內程式碼、連結）。區塊的語言可以寫成狀態列顯示的名稱（`rust`）、副檔名（`rs`），或其他常見的名稱（`sh`、`shell`、`c++`，`lisp` 則是 med 自己的 Lisp）。沒寫語言、或 med 沒有那個語言的語法時，區塊沒有顏色。
- HTML、Svelte 與 Astro：`<script>` 和 `<style>` 的內容，以及 Svelte 與 Astro 的 `{運算式}`。
- PHP：程式碼外面的 HTML。
- JavaScript 與 TypeScript：帶標籤的註解（`/** @param */`），以及 `css`、`sql`、`gql`、`graphql`、`json`、`yaml`、`js`、`ts` 後面的樣板字串。
- Nix：shell 指令稿（`buildPhase`、`shellHook`、`writeShellScript` 之類），以及前面有註解標明語言的字串（`/* python */`）。
- Dockerfile：`RUN` 的指令，以及 heredoc。
- Haskell：quasiquote（`[sql|…|]`、`[json|…|]`）。Elm：`[glsl|…|]`。Lua：`ffi.cdef` 裡的 C。

程式碼裡還可以再有程式碼，最多三層：Markdown 檔案的 HTML 裡的 `<script>`。一個檔案最多有 512 段這樣的程式碼，取最前面的（Markdown 文字裡的標記另外計算，最多 4096 個段落）；超過 512 KiB 的一段則維持原樣。

上表的按鍵、摺疊、sticky scroll 和註解都依游標所在的程式碼而定。在 Rust 區塊裡，`af` 是那裡的函式；游標周圍的程式碼裡沒有函式時，則是包住這段程式碼的檔案裡的函式。`]x` 會從程式碼往外擴大到它的區塊，再到檔案的章節。`]f` 會走到每個區塊裡的函式。`gc` 用那段程式碼的語言的註解符號，那個語言沒有行註解時什麼都不做；選到的行屬於兩種語言時，以第一行為準。`gq` 會在每一行開頭保留那個符號。程式可以用 `(language-at)` 得到游標所在處的語言。

`(set-option 'injections false)` 讓整個檔案都當成它自己的那一種語言，如同裡面沒有別種語言的程式碼。也可以用 `set-buffer-option` 只對單一分頁設定。


## 命令與按鍵綁定

沒有任何按鍵直接連到某個行為。編輯器能做的每件事都是一個具名命令，按鍵則在按鍵表中綁定到這些名稱：

- vim 引擎的命令（`motion.word_forward`、`operator.delete`、`insert.newline`…，見 `med_vim::command_names()`）。次數、暫存器以及運算子加移動屬於語法，不論綁定的是哪些按鍵都能運作。它的標準按鍵配置是 `examples/vim.mlisp`；`med-vim/src/keymap.rs` 中的 `Keymap::vim()` 是同一張表，為測試而保留。
- 應用程式的命令（`workspace.*`、`editor.*`），由各個 view 在 `Commands` 中註冊，以及程式定義的命令（`tree.*`、`git.*` 和 `picker.*` 屬於範例）。
- `examples/keys.mlisp`：作用超出緩衝區的編輯器按鍵（`gd`、`space` leader 鍵）、flash 的按鍵與 `⌘` 快捷鍵。
- `med/src/defaults.rs`：ex 命令對應的名稱（`:w` 即 `workspace.save`），這是唯一內建的表，以及 `:install_default_config` 寫的 init 檔所用的範例。

按鍵以 vim 記法書寫（`<C-w>`、`<Space>f`、`<CR>`）。任何命令也都能用全名執行，例如 `:workspace.find_file`。

`:help`（`:h`）說明命令的作用：`:help w` 或 `:help workspace.save` 會列出命令的自我描述、命令列認得它的各個名稱，以及綁定到它的每個按鍵，涵蓋各模式的表、分頁的表、面板的表與 `app`。其中沒有任何內容是手寫的：頁面在被要求時才產生，所以反映的是當下初始化檔中的按鍵與命令。單獨輸入 `:help` 會列出所有命令，vim 引擎的命令則附上它們在 normal 模式中的按鍵。這些頁面會出現在一個名為 `help` 的專屬分頁中，每次 `:help` 都會重複使用它。有 `picker.mlisp` 時，`space :`（`⌘⇧P`）在 picker 裡列出命令，打幾個名稱或說明裡的字母選一個來執行（見[範例程式](examples.zh-TW.md)）。

若命令是被載入的檔案定義的，或按鍵是它綁定的，頁面會說是哪個檔案，有 module 時也附上 module 名稱：描述下方是「Defined in」，按鍵後面是「bound in」。若較早的檔案先做過，「over」會一併列出那個檔案，方便看出哪個程式取代了另一個程式的設定。在 `:eval` 中輸入的東西不會列出檔案。

按鍵表可在啟動時執行的初始化檔 `<config>/init.mlisp` 中修改，或在命令列用 `:eval` 修改：

```lisp
(bind 'normal "<Space>n" "workspace.next_tab")
(bind 'insert "jk" "insert.escape")
(bind '(normal visual) "gh" "editor.hover")   ; 一次多個模式
(bind-keys 'normal "Y" "y$")                  ; 按下時改為輸入其他按鍵
(bind 'plugins.installed "x" "plugins.close") ; 面板的按鍵
(bind 'app "cmd-shift-t" "tree.toggle")       ; 視窗的快捷鍵
(unbind 'normal "gt")
(set-option 'font-size 16)                    ; 另有 font-family、下方的字型設定、
                                              ; terminal-split、lsp、key-timeout、
                                              ; auto-pairs、format-on-save、
                                              ; code-actions-on-save、format-on-type、
                                              ; tab-width、
                                              ; relative-number、scroll-off、cursor-line、
                                              ; color-column、wrap、text-width、
                                              ; inlay-hints、code-lens、
                                              ; semantic-tokens、document-colors、
                                              ; linked-editing、indent-guides、
                                              ; whitespace、sticky-scroll、
                                              ; injections、
                                              ; git-gutter、undo-file、theme、
                                              ; recovery、recovery-delay、
                                              ; recovery-max-size、
                                              ; project-env、med-examples-dir
```

編輯器與終端機的字型：

```lisp
(set-option 'font-family "JetBrains Mono")   ; nil 表示使用主題的字型
(set-option 'font-size 14)
(set-option 'ui-font-size 15)                ; nil 表示使用主題的
(set-option 'line-height 1.5)                ; 字級的倍數，1 到 4
(set-option 'font-weight 'medium)            ; 或 100 到 900
(set-option 'font-features '("ss01" ("cv01" 2)))   ; OpenType features
(set-option 'ligatures false)                ; 關閉 calt 與 liga
(set-option 'font-fallbacks '("PingFang TC"))      ; 字型缺字時依序使用
(set-option 'terminal-font-family "Iosevka Term")  ; nil 表示沿用編輯器的
(set-option 'terminal-font-size 13)                ; nil 表示沿用編輯器的
(set-option 'terminal-line-height 1.4)
```

終端機沿用編輯器的字重、features、連字與 fallback 字型。粗體文字不受字重影響，一律以 700 繪製。Popup、狀態列與面板中的等寬文字也使用編輯器的字型。

`font-size` 是檔案文字的字級：編輯器、Markdown 預覽，以及編輯器上的 popup（略小一些，隨它縮放）。`ui-font-size` 是其餘部分的字級：分頁、標題列與狀態列、面板，以及它們的間距。它就是主題的 `rem`，除非主題檔另有設定，否則為 16；視窗本身的文字在 16 時為 13。

模式有 `normal`、`visual`、`operator` 和 `insert`。面板的表以面板名稱命名，或以名稱加上面板的某個部分命名（`plugins.installed`）。`app` 是不論鍵盤焦點在哪裡都有效的快捷鍵表，以視窗系統的寫法書寫（`cmd-shift-p`）。`bind` 會拒絕不存在的命令。

分頁可以有自己的按鍵，放在程式用 `defkeys` 命名的表中。分頁會先在自己的表中查找按鍵，這些表都不認得的鍵，再到它所在模式的表中查找：

```lisp
(defkeys 'listing)
(bind 'listing "<CR>" "user.open")          ; normal 模式中
(bind 'listing.insert "<C-j>" "user.next")  ; 另有 .visual、.operator
(set-buffer-keys '(listing))                ; 目前顯示的分頁使用它，nil 表示不用
(buffer-keys)                               ; => ("listing")
```

分頁的表所綁定的鍵會立即執行，即使模式的表中有以它開頭的較長綁定。`:workspace.reload_init` 會重新執行該檔案；檔案中的錯誤會連同行號顯示在狀態列。重新執行之前，會先忘掉程式做過的一切：定義的名稱、指令、綁定的所有鍵、panel、hook、計時器、顏色和語言伺服器；選項也會回到程式設定之前的值。所以從檔案裡刪掉的一行，效果也會跟著消失。程式開出來的分頁會保留程式給它的東西（鍵表、`:w` 要做的事、自己的選項和標記），而且用到的是檔案重新定義之後的程式。

分頁也可以有自己的選項值：`tab-width`、`relative-number`、`format-on-save`、`code-actions-on-save`、`format-on-type`、`auto-pairs`、`scroll-off`、`cursor-line`、`color-column`、`wrap`、`text-width`、`inlay-hints`、`code-lens`、`semantic-tokens`、`document-colors`、`linked-editing`、`indent-guides`、`whitespace`、`sticky-scroll`、`injections`、`git-gutter` 與 `ligatures`（其他選項屬於視窗或整個應用程式）。分頁自己的值優先於 `set-option` 給所有分頁的值，直到被重設為止。搭配每個檔案出現時都會通知的 `buffer-entered`，以及 `buffer-language`，選項就能依語言而定：

```lisp
(set-buffer-option 'tab-width 8)            ; 目前顯示的分頁自己的值
(reset-buffer-option 'tab-width)            ; 回到 set-option 的值
(buffer-language)                           ; => "markdown"，沒有語言時為 "text"

(add-hook 'buffer-entered
  (fn (path)
    (when (= (buffer-language) "sql")
      (set-buffer-option 'format-on-save false))))
```

`on-filetype` 能更簡潔地做到同樣的事：每當某個類型的檔案出現時（在 `buffer-entered` 之後），就以檔案路徑呼叫函式。類型可以是副檔名（大小寫不拘，有沒有點都可以），連 med 沒有對應語言的檔案也適用；也可以是 `buffer-language` 所給的語言名稱：

```lisp
(on-filetype '("v" "sv")                    ; Verilog：<= 不顯示成 ≤
  (fn (path) (set-buffer-option 'ligatures false)))
(on-filetype 'sql
  (fn (path) (set-buffer-option 'format-on-save false)))
```

命令也可以寫在那裡。命令是一個不帶引數的函式，從此就是一個和其他名稱無異的名稱：可用於按鍵、命令列，以及 `run`，後者以命令列認得的任何名稱執行命令。

```lisp
(defcommand "user.save-and-close" "Write the file, then close its tab"
  (fn ()
    (run "workspace.save")
    (run "workspace.close_tab")))
(bind 'normal "<Space>x" "user.save-and-close")

(defcommand "user.note" "Open the note named on the command line"
  (fn () (run "workspace.edit" (str "notes/" command-arg ".md"))))
```

`:user.note today` 會開啟 `notes/today.md`。除了代表命令列其餘部分的 `command-arg`，還有 `command-bang`（是否有 `!`）和 `command-count`（按鍵前輸入的次數，或 `nil`），`run` 的第三個參數就是它：`(run "motion.down" "" 3)`。`command-range` 是名稱前的範圍所指的行：第一行和最後一行，從 1 開始計算，沒有範圍時是 `nil`；`:2,4user.note` 的話就是 `(2 4)`。不看它的命令照常執行。`(current-file)` 和 `(project-root)` 告訴你編輯器目前的位置。命令不能使用編輯器內建命令的名稱。

運算子也可以自己寫。`defoperator` 接受名稱、說明和一個函式。綁到這個名稱的按鍵就成為運算子，如同 `d`：它會等一個移動或文字物件、可以帶次數、在 visual 模式作用於選取範圍，再按一次綁定的最後一個鍵則是整行（`gss`）。函式被呼叫時會拿到文字的開頭和結尾（結尾是緊接在文字之後的位置），兩者都是從 1 開始計算的 `(line column)`，以及 `'chars` 或 `'lines`。運算子本身不改任何東西：函式所做的修改是一次可以復原的步驟，而 `.` 會從游標所在處再給函式同樣的範圍。

```lisp
(defoperator "user.bracket" "Put the text in brackets"
  (fn (start end kind)
    (edit start end (str "[" (buffer-text start end) "]"))))
(bind '(normal visual operator) "gb" "user.bracket")

(defoperator "user.sort-lines" "Sort the lines of what it is given"
  (fn (start end kind)
    (feed-keys (str ":" (nth 0 start) "," (nth 0 end) "sort<CR>"))))
(bind '(normal visual operator) "gs" "user.sort-lines")
```

`gbiw` 把游標下的字放進方括號，`gsip` 排序這個段落。運算子不是可以直接執行的命令，`:user.bracket` 會這樣告訴你。重新執行 init 檔時它會被忘掉，和命令一樣。

一個本身就有綁定、同時也是較長綁定開頭的按鍵（例如會向右移動的 `space`），會等待一秒讓你輸入其餘部分，然後才執行。`(set-option 'key-timeout 300)` 可設定另一個等待時間，單位為毫秒；設為 `nil` 則會一直等到下一個按鍵，不論多久。

## 語言伺服器

檔案由其語言的語言伺服器負責，只要能在專案的 `PATH` 中找到。med 為它認得的語言內建了伺服器（`rust-analyzer`、`clangd`、`basedpyright-langserver`，找不到時依序是 `pyright-langserver`、`pylsp`，以及 `typescript-language-server`、`gopls` 等），各以其程式名稱稱呼；`(lsp-servers)` 會全部列出。init 檔可以修改、關閉它們，也可以加入其他伺服器：

```lisp
; med 內建的：只改給出的部分，其餘不變。
(lsp-server "rust-analyzer"
  :settings '(:rust-analyzer (:check (:command "clippy") :cargo (:features "all"))))
(lsp-server "pylsp" :enabled false)

; 自己加的需要指令與它負責的語言。
(lsp-server "eslint"
  :command "vscode-eslint-language-server" :args '("--stdio")
  :languages '("javascript" "typescript" "tsx")
  :settings "{\"validate\": \"on\", \"run\": \"onType\", \"quiet\": false,
              \"useESLintClass\": false, \"experimental\": {}, \"nodePath\": \"\",
              \"problems\": {\"shortenToSingleLine\": false},
              \"rulesCustomizations\": [], \"onIgnoredFiles\": \"off\",
              \"codeActionOnSave\": {\"enable\": false, \"mode\": \"all\"},
              \"codeAction\": {\"disableRuleComment\": {\"enable\": true, \"location\": \"separateLine\"},
                             \"showDocumentation\": {\"enable\": true}},
              \"workingDirectory\": {\"mode\": \"auto\"}}")
```

有些伺服器（例如 eslint）不會自行補上沒給的設定：它們的設定要寫齊文件（或 nvim-lspconfig 對它們的設定）列出的所有項目。

`:settings` 是伺服器詢問設定時（`workspace/configuration`，一次一個 section，例如 `"python.analysis"`）得到的回答，伺服器啟動後也會送給它一次；`:init-options` 隨 `initialize` 送出。兩者都可以寫成 keyword 與值交錯的串列，`'(:a 1 :b (:c true))` 即 `{"a": 1, "b": {"c": true}}`，其他串列則是陣列；也可以直接寫成 JSON 字串，照抄伺服器文件上的寫法。`:enabled false` 讓伺服器不會啟動。

med 不認得的語言用 `deflanguage` 命名，讓這些檔案在 `buffer-language` 與伺服器眼中有了語言。除非用 `:grammar` 指定以 med 已有的某個語言（或其 grammar）來解析，否則沒有語法高亮：

```lisp
(deflanguage "gdscript" :extensions '("gd") :comment "#" :tab-width 4)
(lsp-server "godot" :command "nc" :args '("localhost" "6005")
  :languages '("gdscript"))
(deflanguage "jsonl" :extensions '("jsonl") :grammar "json")
```

選項有 `:extensions`、`:filenames`（`"Justfile"`）、`:lsp-id`（告訴伺服器的 `languageId`，預設為名稱）、`:comment`、`:tab-width`、`:expand-tab` 與 `:grammar`。若以 med 已有的語言命名，則是為該語言增加檔案，並保留其語法高亮。

檔案語言的每個伺服器都會負責它，順序依設定的先後；但 med 內建、彼此可替代的伺服器（例如 Python 的三個）只取第一個找到的。所有伺服器都會收到檔案的內容，所有伺服器的診斷、code action、補全與 hover 都會顯示，hover 依伺服器順序上下分開列出；code action 由提供它的伺服器執行。補全會問每個提供補全的伺服器，但打出觸發字元時只問登記了該字元的伺服器；比對分數相同時，排在前面的伺服器的項目先列出。其他功能（定義、參照、重新命名、signature help、inlay hint、格式化）交給第一個表示能做的伺服器。

伺服器會沿用啟動時的設定：修改 init 檔並重新執行（`:workspace.reload_init`）之後，`:workspace.reload_env` 會以新的設定重新啟動伺服器。

診斷會以對應嚴重程度的顏色加上底線，第一行訊息顯示在該行行尾。游標在那一行時，狀態列也會顯示它，後面接著來源，例如 `rustc(E0308)`。`K` 會顯示全部內容：完整訊息、說明該代碼的網頁連結（伺服器有提供時），以及它提到的其他位置，例如某個名稱最初定義的地方。伺服器標為沒有用處的文字（例如沒被讀取的變數）會變淡，標為不該再使用的名稱會加上刪除線。只表達這兩件事的 hint 不會加底線。

在補全選單裡，已經不建議使用的名稱會加上刪除線。選中項目的完整說明（文件）會顯示在清單旁邊；項目沒有附說明時會向它的伺服器要。補全附帶的指令會在放進文字之後執行，例如補完函式後要求顯示它的簽名。

`:rename` 後面不給名稱時，會先問伺服器游標所在位置會被重新命名的是什麼（`textDocument/prepareRename`），然後打開 `:` 列並填入目前的名稱供修改。如果那裡沒有東西可以重新命名，狀態列會說明，伺服器有給理由時就用它的說法。

伺服器的編輯可以包含建立和移動檔案，例如把函式搬到獨立檔案的 code action。分頁會跟著它的檔案走。不會建立或移動到已經有東西的位置，也不會刪除任何檔案：編輯會停在那一步，狀態列會說明原因。在 med 裡移動檔案或目錄時（程式裡的 `rename-file`，或 dired），有要求的伺服器會先被告知，它們說要跟著改的地方（例如 import 它的那幾行）會一併修改（`workspace/willRenameFiles`）。最多等兩秒，移動完成後會再通知一次。

有些伺服器只在被問到時才給檔案的診斷（`textDocument/diagnostic`）。med 會在開啟檔案、文字停下片刻、寫入檔案，以及伺服器表示答案已經不同的時候去問。如果伺服器對一個檔案的說法可能取決於另一個檔案，任何一個開著的檔案變動後，它所有開著的檔案都會重問。問來的診斷會和伺服器主動給的一起顯示。只會問開著的檔案：這類伺服器對專案其他檔案的診斷不會顯示。

程式碼動作的清單裡，伺服器標為首選的排在最前面。伺服器可能先給動作而不給它的編輯內容；選定動作時才向伺服器要，如果這期間文字變了，動作就不會執行。`(set-option 'code-actions-on-save '("source.organizeImports" "source.fixAll"))` 會在寫入檔案之前先套用這些種類的動作（`format-on-save` 開啟時，在格式化之前）：依照列出的順序，每個種類取檔案的伺服器提供的第一個動作。只會套用它對這個檔案的編輯，伺服器超過片刻沒回應就不等了。分頁可以用 `set-buffer-option` 設定自己的值。

伺服器要求顯示的訊息（`window/showMessage`）會顯示在狀態列，只顯示第一行。`:workspace.lsp_log` 會開一個分頁，列出 med 啟動以來伺服器說過的一切：這些訊息、只寫進 log 的訊息，以及寫到 stderr 的內容，每一行前面是伺服器的名稱。啟動失敗或自己結束的伺服器也會記在裡面。分頁的內容是開啟當下的內容；要看之後的內容，再執行一次指令。

伺服器也可以問問題並提供幾個答案讓人選（`window/showMessageRequest`），例如 rust-analyzer 想重新載入專案的時候。這時狀態列會顯示是哪個伺服器在問，以及問題的第一行。`:workspace.lsp_answer` 會在正在編輯的檔案上列出完整的問題和它的答案，最後多一項「以上皆非」（`None of these`）：`j`/`k` 移動，`Enter` 或該列的數字選擇，其他按鍵關閉清單。答案不會自己彈出來，這樣打字時按的鍵才不會誤選。問題在回答之前會一直等著，清單可以再打開。有多個伺服器在問時，先回答最早的問題，回答後才顯示下一個。

有些功能只問特定的伺服器，因為它們不屬於所有伺服器共通的協定。med 依伺服器自稱的名稱，或它的程式名稱、它在 `lsp-server` 裡的名稱來認它；檔案沒有這樣的伺服器時，狀態列會說明。rust-analyzer：`space c m` 在 `macro expansion` 分頁顯示游標下巨集展開的結果，下一次問的巨集會取代它；`space c p` 前往宣告游標所在模組的 `mod`；`space c r` 列出游標處可以執行的東西（像 `space l` 列出 lens 那樣），選定的會在終端機裡從它的 crate 目錄執行；`space c k` 在瀏覽器開啟游標下名稱的說明頁。`:ssr search ==>> replace` 會把整個專案裡某種形狀的程式碼改成另一種（開著的檔案改在分頁裡，其餘的直接寫入磁碟）：`:ssr foo($a, $b) ==>> ($a).foo($b)` 會把 `foo(y + 5, z)` 改成 `(y + 5).foo(z)`。`$name` 代表任何運算式、型別、pattern 或 item，`${name:kind(literal)}` 只代表字面值。規則裡的名稱必須是游標所在位置可以用的名稱：比對時看的是名稱的意義而不是寫法，寫入時會依所在位置改寫成可用的路徑。`:ssr!` 只改上一次選取的範圍，`space c s` 會依有沒有選取，開啟填好其中一種的 `:` 列。狀態列會顯示在幾個檔案裡改了幾處、沒有符合的地方，或 rust-analyzer 對規則的錯誤說明。開著的檔案裡的修改可以在該檔案用 `u` 復原；寫入未開啟檔案的修改無法在這裡復原。`:editor.open_cargo_toml` 前往檔案所屬 crate 的 `Cargo.toml`。`:editor.reload_project` 讓 rust-analyzer 重新讀取專案（例如它沒注意到 `Cargo.toml` 的變動時），`:editor.rebuild_macros` 讓它重新建置程序巨集。rust-analyzer 回報自己有問題時（`experimental/serverStatus`，例如專案讀不進來），問題的第一行會留在狀態列它的名稱後面，直到恢復正常為止，完整內容在 `:workspace.lsp_log`。clangd：`space c h` 前往原始檔的標頭檔，或標頭檔的原始檔，游標停在上次在那個檔案裡的位置。

伺服器可以要求在磁碟上的檔案變動時收到通知（`workspace/didChangeWatchedFiles`），例如 gopls 對 module 裡的檔案。這時 med 會監看專案目錄（`.git` 除外），不論是什麼改了檔案（`git checkout`、產生程式碼的工具），都會把伺服器問過的檔案告訴它。第一個伺服器提出要求時才開始監看。

已經沒有人在等答案的請求（例如剛才打的字的補全）會被取消（`$/cancelRequest`）。med 結束或重新啟動伺服器時，會先請每個伺服器自己結束（`shutdown`，再 `exit`），不肯結束的才強制終止。
