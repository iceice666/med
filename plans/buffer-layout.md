# 文字分頁的排版引擎規劃

> 狀態：草案，寫於 2026-12-15。各 milestone 在 §5 的清單中，待決定的事在 §6。
> Q2 已決定（2026-12-15）：多欄用 pane。

## 1. 目標與不做的事

**目標**

- 程式可以像寫 HTML/CSS 或 Typst 一樣描述一個畫面：row、col、grid、padding、邊框、對齊、會長大的欄。引擎把它排成**字元格**，結果就是分頁裡真正的文字。
- vim 照常能用：移動、`/`、`y`、選幾行再 `s`/`u`/`x` 都不受影響。這是 32745bc 把 git 從 panel 搬到文字分頁的原因，不能丟。
- 中文、全形字佔兩格，欄位不會歪。
- 排版跟著分頁的寬度走：視窗變寬變窄，畫面重新排過。
- 程式不必自己算「游標在哪一行、那一行是什麼東西」：引擎記得每一格屬於哪個 box、哪個項目。
- git 分頁改用這個引擎畫，做出真正的多欄（例如左邊清單，右邊游標所在項目的 diff 或 commit）。

**不做（至少第一版不做）**

- pixel 層級的排版：不同字型、字級、圖片。那是 panel 的事。
- 同一個分頁裡的 box 各自捲動（lazygit 那種整個畫面固定、每格自己捲）。M1–M3 是「文件」式：分頁跟內容一樣長，整頁一起捲。多欄怎麼捲見 D7、Q2。
- 改 vim 的移動，讓游標被關在 box 裡。第一版靠對照表解讀游標和選取，見 D6、Q1。
- 讓使用者在排出來的畫面裡打字編輯。

## 2. 現況

- **panel 已經有排版語言。** `panel.rs` 的 `row`、`col`、`text`、`rows`、`input`、`markdown`、`image` 做出 `Node` 樹，交給 GPUI 的 flex 排成 pixel（`docs/lisp.md` 的 Layouts）。`Node` 在 lisp 裡是 `Value::Foreign(Rc<Node>)`。樣式有 `width` `height` `grow` `shrink` `padding-*` `gap` `align` `justify` `bg` `color` `border*` `bold` `nowrap` `clip` 等。
- **git 分頁是自己拼出來的。** `examples/git.mlisp` 用 `git-row` 組出每一行（`:text :item :color :spans :note`），`git-marks` 換成 `decorate`，`git-render` 用 `open-scratch` 放上去，並靠 item key 讓游標留在原本的項目上，`git-item-at` 用行號查項目。blame（`git-blame-render`）又各自做了一遍。欄位對齊靠空白，用 `length` 算，中文會歪。
- **`decorate`**（`buffer_api.rs`）能上字色、底色、行號旁的記號、行尾的字。沒有粗體。
- **scratch 分頁**：`open-scratch`、`rename-scratch`、`scratch-name`、`set-buffer-keys`、`forget-undo`（`script.rs:2513` 一帶）。git 靠 `git-intact` 比對文字，被改了就重畫。
- **分頁的寬度程式拿不到。** `Editor::layout_frame` 算得出 `text_width` 和 `char_width`，但沒有給 lisp 的 API，也沒有「寬度變了」的 hook。現有 hook：`buffer-entered`、`buffer-changed`、`cursor-moved`、`mode-changed`、`diagnostics-changed`。
- **可用的套件。** `taffy` 0.15（gpui 用的 flex/grid 排版，gpui 已經開了 `grid`、`flexbox`、`block_layout` 等 feature）和 `unicode-width` 0.2 都已經在 `Cargo.lock` 裡，加成直接依賴不會多編新東西。
- **panel 的樣式存的是原本的數字。** `panel.rs` 的 `Style` 裡 `width`、`padding_*`、`gap`、`border*` 都是 `f32` 或 `Size::Pixels(f32)`，還沒換成 gpui 的單位，所以同一棵樹可以直接當格數讀，不用重構 `panel.rs`。
- **vim 的「目標欄」算的是字元，不是格。** `med-vim` 的 `goal_col`（`vim.rs:1701`）是 `point.col`。中文一個字元佔兩格，所以 `j`/`k` 經過有中文的行時，游標在畫面上會左右偏移。
- **還沒 commit 的 `:columns`。** 工作目錄裡有一份 `decorate` 的 `:columns`（把字畫在視窗右緣，不是文字），git 的日期、作者原本用了它，M3 之後沒有人用了，已經丟掉（Q3）。

## 3. 設計決定

### D1. 結果是分頁裡的文字，排在字元格上

引擎的輸出是：

- 一行一行的文字（每行的寬度不超過分頁的格數）。
- 顏色區段：哪一行、從哪格到哪格、字色、底色。交給 `decorate`。
- box 對照表：每個 box 佔的長方形（行、格），它的 id 和程式給的項目。

只用等寬字型、一種字級。邊框用 box-drawing 字元（`─│┌┐└┘├┤`）。

引擎內部的位置都是**格**，但 `decorate` 和 buffer 的位置是**字元**。`render-view` 交給 `decorate` 之前，要把每個區段的格位換成那一行的字元位置；`view-item` 查游標時反過來，把游標的字元位置換成格位。

### D2. 跟 panel 同一套語言，單位換成格

不另外發明一套函式。`row`、`col`、`text`、`rows` 和樣式名稱沿用 panel 的；同一棵 `Node` 樹可以交給兩個後端：panel 排成 pixel，文字分頁排成格。在文字分頁裡：

- 數字是**格數**（寬）和**行數**（高），不是 pixel。
- 用不到的樣式（`rounded`、`size`、`hover`、`on-click`、`image`、`input`）忽略，不報錯。
- 新增文字分頁也用得到、panel 也合理的東西：
  - `(grid :columns (list 8 'auto '(grow 1) 12) rows...)`：欄寬是格數、`'auto`（內容多寬就多寬）或 `'(grow n)`（剩下的空間分 n 份）。grid 的內容是一列一列的（`(grid-row :item commit cells...)`），每一列可以有自己的 `:item`，游標在那一列的任何地方（包括欄和欄之間的空白）都算那個項目。commit 清單就是一張 grid：hash、refs 加標題、作者、日期。
  - `:item value`：這個 box 代表什麼，查游標時拿得回來。
  - `:key value`：重畫時讓游標留在同一個 box 上，代替 `git-item-key`。
  - `:truncate true`：太長的字截斷，結尾加 `…`；不加就換行。

### D3. 引擎是不依賴 gpui 的獨立 crate

新增 `crates/med-layout`：輸入是自己的格子樹（box、樣式、文字片段），輸出是 D1 的三樣東西。用 `taffy` 算 flex 和 grid（座標四捨五入到整數格），用 `unicode-width` 算字寬。`panel.rs` 負責把 `Node` 轉成格子樹。

不依賴 gpui，所以可以在一般的 unit test 裡測：給一棵樹和寬度，比對排出來的文字。

### D4. 分頁的寬度和重排

- `(view-size)`：分頁文字區的 `(格數 行數)`，`floor(text_width / char_width)`。
- ~~hook `view-resized`~~（M2 改了做法）：`render-view` 把轉好的格子樹留在 `Editor` 上，分頁寬度變了（停下來 120 ms 後）就在 Rust 裡直接重排，不用叫程式。`rows` 在 `render-view` 時就展開了，所以重排不必呼叫 lisp。第一次畫出來之前不知道寬度，先用 100 格排，畫出來後再照實際寬度重排。
- 有行號時，行號佔的寬度已經不在 `text_width` 裡，不用另外扣。

### D5. 放進分頁：`render-view`

```lisp
(render-view tree)          ; 在目前的 scratch 分頁，以它的寬度排 tree，換掉文字
(view-item)                 ; 游標所在最小的 box 的 :item，沒有就 nil
(view-items '(3 1) '(9 1))  ; 一段範圍裡碰到的項目，在游標那一欄裡
```

- 文字用 `Buffer::set_text` 換（只改真的不一樣的部分），接著 `forget-undo`。
- 顏色放在一個固定的 `decorate` 群組（例如 `view`），程式自己的群組不受影響。
- 對照表存在 `Editor` 上（Rust），不經過 lisp，查詢才快。
- 重畫前記下游標所在 box 的 `:key` 和它在 box 裡的相對位置，重畫後放回去；找不到那個 key 就留在原本的行。這就是現在 `git-render` 做的事，改成內建。
- 跟 `git-intact` 一樣：文字被改過就整個重畫。之後可以把它也做成內建，見 Q4。

### D6. 游標和選取跨欄：先用對照表解讀，不改 vim

兩欄並排時，一條螢幕列裡有兩欄的字。第一版不改 vim：

- `j`/`k` 本來就記得游標的格位，在左欄往下走會留在左欄。
- `view-item`、`view-items` 只看游標所在的那一欄（box）。在右欄 diff 用 `V` 選了幾行再按 `s`，只算右欄裡的那幾行，不會連到左欄的 commit。
- 會跨欄的是 `$`、`w` 走到行尾、`y` 複製整行、`/` 搜到另一欄。第一版接受，Q1 決定要不要改。
- 上面「`j`/`k` 會留在左欄」有例外：`goal_col` 算字元（§2），左欄有中文時，游標在畫面上的格位會偏，可能偏進右欄。要嘛 `goal_col` 改成算格（也是 vim 本來的行為，算是修 bug），要嘛多欄改用 pane（D7）就不會遇到。

### D7. 文件式，整頁一起捲；多欄要另外處理

分頁的行數就是內容排出來的行數，跟現在一樣用 vim 捲動。**單欄（M1–M3）這樣沒問題，多欄不行。** 例如左邊 60 行的 commit 清單，右邊 300 行的 diff：

- 分頁變成 300 行長。
- 游標在第 40 個 commit 時，畫面顯示的是 diff 的第 20–60 行，不是 diff 的開頭。
- 想往下看 diff 就得捲動，左邊的清單也跟著捲走。

這跟 lazygit 的感覺正好相反。所以 M4 的多欄不能直接用文件式，有兩條路（Q2）。**決定用第 1 條，pane。**

1. **pane**：左右兩個 split，各放一個 scratch 分頁，兩個都用引擎畫。每欄自己捲、自己有完整的 vim，D6 的跨欄問題在這裡都不存在。引擎只管一欄裡面的排版（grid 對齊、截斷、中文）。缺點是兩欄之間不能一起排（例如共用一條邊框），而且是兩個分頁，關的時候要一起關。
2. **畫面式**：一個分頁，固定跟視窗一樣高，每個 box 自己記捲動位置，捲動時引擎重畫那一塊。外觀最像 lazygit，但 `<C-d>`、`gg`、搜尋都要改成以 box 為單位，等於要改 `med-vim`。

也要說清楚：**只做完 M1–M3，看起來會跟 `:columns` 的截圖差不多**，只是對齊、截斷、中文都做對了。真正的多欄感覺來自 M4。

### D8. git 改用引擎，鍵不變

git 分頁的樣子和鍵維持現在的（`s` `u` `x` `tab` `cc`……），只是畫的方法換掉：

- section 是 `col`，標題和按鍵提示是一個 `row`（提示用 `grow` 推到右邊）。
- 檔案、stash、branch、tag、commit 都是 grid，欄寬由引擎算，中文對齊。
- 太長的 commit 標題截斷加 `…`，作者和日期永遠看得到。這也解決了 `:columns` 在長行被擠出畫面的問題。
- `git-row`、`git-marks`、`git-item-at`、`git-item-key` 拿掉，改用 `:item`、`:key`、`view-item`、`view-items`。

## 4. 測試

- `med-layout`：純 unit test，給樹和寬度，比對整段輸出文字、顏色區段、box 的位置。要有中文、截斷、邊框、grid 的 `'auto` 和比例欄。
- `med`：`render-view` 放上去的文字和顏色；`view-item` 在不同欄；重畫後游標回到同一個 key；`view-size` 和 `view-resized`（測試裡改視窗寬度）。
- git 現有的整合測試（`tests.rs` 裡 `*_from_the_git_tab`）要全部照樣過。它們比對的文字會因為排版改變而要更新，但行為不變。
- 照 memory 的方法在 app 裡看一次：窄視窗、寬視窗、中文 commit、長 branch 名稱。

## 5. Milestones

- [x] **M1 引擎**（2026-12-15）：`crates/med-layout`。`row`、`col`、`grid`（一列一列，每列可以有項目）、`text`；寬度用格數、`'auto`、`grow`；`padding`、`gap`、`align`、`justify`、邊框；換行和 `:truncate`；輸出文字、顏色區段、box 對照表。只有 unit test。2000 行、120 格寬排一次約 25–45 ms；每格一個 `String`，太慢再改。
- [x] **M2 放進分頁**（2026-12-15）：`Node` 轉格子樹（`panel.rs` 的 `text_tree`）；`grid`、`grid-row`、`:item`、`:key`、`:truncate`；`render-view`、`view-item`、`view-items`、`view-size`（`text_view.rs`）；寬度變了自動重排（D4）；重畫時保留游標；文件寫進 `docs/lisp.md` 和 `docs/lisp.zh-TW.md` 的「A layout as text」。小 example 沒做，M3 的 git 就是第一個用的。panel 裡的 `grid` 先畫成 `grid_cols_max_content`，`:columns` 的寬度在 panel 裡不算數。在 app 裡看到中文字的 glyph 比兩格窄（fallback 字型），後面的欄位會往左偏：view 分頁的每一行 shape 完後用 `on_cells`（`editor.rs`）把 glyph 搬到格子上，寬字置中；游標和點擊都跟著。一般檔案不這樣做（Q6）。
- [x] **M3 git 改用引擎**（2026-12-15）：§3 D8。git 分頁用 `render-view` 畫（`git-layout`）：標題和按鍵提示是一個 `row :justify 'between`，提示 `:truncate`；stash、branch、remote、tag、commit 各是一個 grid；檔案和 diff 的每一行是一個有 `:item`、`:key` 的 box。`git-row`、`git-marks`、`git-item-at`、`:items` 拿掉，改用 `view-item`、`view-items`、`view-place`（新的，把游標放到某個 key 上：第一次打開放在第一個檔案、收起 diff 回到檔案那行）。`git-intact` 改成跟 render-view 後的 `(buffer-text)` 比，視窗寬度變了之後的第一個按鍵會先重畫一次。blame 是一個兩欄的 grid，程式碼那欄有左邊框，作者和 commit 說明照舊是行尾的裝飾。
  - 引擎加了 `Wrap::Overflow`（`:nowrap`）：一行就是一行，超出分頁的右緣也照畫，給 diff 和 blame 的程式碼用，這樣 `y`、`/`、`git-item-line` 看到的都是整行；在右緣以外找 box 時當成右緣那一格。tab 跳到下一個 4 格。
  - 速度：blame 9000 行的檔案（release）原本 38 ms，現在約 130 ms，其中排版 82 ms（taffy 44 ms）。改了兩個地方才到這裡：canvas 每格不再是一個 `String`，每行只畫到有東西的地方；新開的 scratch 分頁先用它蓋過的那個分頁的大小排，不用先照 100 格排一次再重排。
  - 測試：git 的整合測試行為都沒改，只是比對行的方法改成「左邊的字，後面接兩個以上的空白或什麼都沒有」（`is_line`、`left_sides`）；`column_widths` 那個檢查拿掉。
- [x] **M4 多欄的 git**：右邊一個 split pane，放用引擎畫的 scratch 分頁，顯示左邊游標所在項目的 diff 或 commit，跟著左邊的游標換；`s`/`u`/`x` 在右邊的 pane 照樣作用在選的行上。關 git 分頁時一起關。
  - 做完（2026-12-15）。右邊的 pane 依游標所在的東西顯示：檔案的 diff、commit / tag / 分支 / remote 分支（`git show`）、stash（`stash show`）。游標停 60 ms（`git-side-delay`）才換，只畫最後一次問的；同一個檔案裡移動只捲到那個 hunk。
  - diff 的每一行帶著它算位置的那份 diff（`:diff`），所以右邊的 `s`/`u`/`x` 不靠 `:diffs`。檔名那行是整個檔案。
  - Rust 只改了一處：`with-pane` 裡面發生的改變不再觸發 hook。不然 `cursor-moved` 的 hook 在別的 pane 畫東西，回來時又觸發自己，會無限循環。
  - `q` 只關右邊；`space g`、`q`（分頁）、`:q` 都會一起關掉右邊。`git-side` 設 false 就不開。

## 6. 待決定

- **Q1** 要不要讓 vim 的移動和選取被關在游標所在的 box 裡（`$` 停在欄的右緣、`y` 只複製這欄的字）？要改 `med-vim`，第一版不做；Q2 選 pane 的話大多用不到。
- ~~**Q2** 多欄用 pane 還是畫面式？~~ 決定用 pane（2026-12-15），見 D7。
- ~~**Q3** 工作目錄裡還沒 commit 的 `decorate :columns` 要留著（當成小功能，跟引擎無關）還是丟掉？~~ 決定丟掉（2026-12-15）：git 改用引擎後沒有人用它，已經從程式碼、測試和文件拿掉。
- **Q4** `git-intact` 那種「文字被改了就重畫」要不要變成 `render-view` 內建：排出來的分頁乾脆不能改？
- **Q5** `decorate` 要不要加 `:bold`，讓標題可以用粗體？
- **Q6**（決定：先只用在 view，2026-12-15）一般檔案要不要也把寬字畫在兩格上？vim 的欄位、`wrap_breaks` 都已經用格子算，但這會改變中文檔案的樣子。
