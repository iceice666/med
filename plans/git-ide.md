# git：往 JetBrains 等級的 UI/UX 前進

> 狀態：草案，寫於 2026-12-15。各 milestone 在 §5，待決定的事在 §6。
> 接在 `plans/buffer-layout.md`（M1–M4）之後：版面用 `render-view`，多欄用 pane。
> Q1–Q4 已決定（2026-12-15）：勾選就是暫存區；diff 第一版唯讀；log 取代 git 分頁的 Commits 區塊；合併用 `co`/`ct`/`cb`。

## 1. 目標與不做的事

**目標**：JetBrains 的 git 有四塊是 med 現在沒有的，這次四塊都做：

1. **Diff 檢視器**：左右並排、語法上色、行內標出改了哪幾個字；每一塊可以「接受左邊／右邊」。
2. **Log 與 commit 圖**：彩色的分支線、依作者／路徑／文字篩選；右邊是選到的 commit 改了哪些檔案，選檔案就看它的 diff。
3. **三方合併**：有衝突的檔案開成 ours／結果／theirs 三欄，一塊一塊接受左邊或右邊，結果可以直接編輯。
4. **Commit 視窗與編輯器**：變更以目錄樹列出，檔案和 hunk 都能勾選，旁邊是訊息；在檔案裡，行號旁的變更標記可以預覽、暫存、還原那一塊。

**原則**（跟 buffer-layout 一樣）：

- 都是文字分頁，vim 的移動、`/`、`y`、選取照常能用。
- 一個鍵只做一件事，跟現在 git 分頁的鍵相容。
- 畫面用 `render-view` 排在字元格上，中文佔兩格。

**做不到、也不做的**（字元格的限制，要先說清楚）：

- JetBrains 在兩欄之間畫的彎曲色帶。字元格裡改成中間一欄用 `│`、`┐`、`┘` 和顏色標出對應的區塊。
- 滑鼠 hover 提示、拖拉、比例字型、像素級的平滑捲動。點擊可以用（已經能點）。
- 右邊直接編輯的 diff（JetBrains 的 diff 右邊是真檔案）。第一版的 diff 是唯讀的，`o` 跳到檔案那一行去改；三方合併的「結果」那欄才是真檔案，可以編輯（D5）。

## 2. 現況

- `med-git`：`log` 只有 hash、作者、日期、refs、標題，**沒有 parents**，畫不了圖。`diff_file`、`show`、`stash_show`、`apply_lines`（暫存部分行）、`line_hunks`（行號旁標記用的）都有。沒有讀衝突的三個版本（`:1:` `:2:` `:3:`）的函式，但 `file_at` 可以用。
- 編輯器：行號旁已經有變更標記（`editor.rs` 的 `git_hunks`，背景算，**跟 HEAD 比**，不是跟暫存區比），`]h`/`[h` 會跳到下一塊／上一塊。但 **lisp 拿不到**這些塊，也沒有預覽、暫存、還原。
- 語法上色：tree-sitter 跑在編輯器的 buffer 上（`syntax.rs`）。**view 分頁的文字不是檔案，沒有語言**，所以 diff 裡的程式碼現在沒有顏色。
- 衝突：git 分頁會列出有衝突的檔案，`enter` 打開檔案、`O`/`T` 整個檔案取一邊。沒有逐塊合併。
- 版面：`render-view`、`grid`、`:item`、`:key`、`view-place`；M4 的右側 pane 會跟著游標。

## 3. 設計決定

### D1. Diff 是一個分頁，左右兩欄排在同一份文字裡

兩個做法：

1. **一個 view 分頁，兩欄的 grid**：左右兩邊對齊成同樣的行數，沒有對應的地方用空白行補。整份一起捲，兩邊永遠對齊。vim 的 `j`/`k`、`/`、`]h` 都能用；`w`、`e` 會跨到另一欄（buffer-layout 的 D6，可以接受）。
2. **兩個 pane 同步捲動**：每邊是真的編輯器，但要在 Rust 加「虛擬的補白行」和同步捲動，等於改 vim 的捲動，工作量大很多。

**決定用 1。** D7（buffer-layout）說多欄不適合放在同一份文字，是因為兩欄長度無關；diff 的兩欄本來就要一行對一行，正好適合。

- 寬度不夠時（`view-size` 小於約 100 格）改成上下的 unified diff，鍵一樣。
- 中間一欄（3 格）標出區塊：改了的是 `│` 加顏色，刪掉的、加上的各有記號。
- 行號兩邊各一欄，`:nowrap` 的程式碼往右超出時跟現在一樣截掉（`Overflow`）。

### D2. 語法上色和字詞差異由 Rust 算，給 lisp 一個函式

新增兩個 native：

- `(highlight text language)`：用 tree-sitter 把文字上色，回傳 `((line start end color) ...)`，color 是主題的顏色名稱（跟編輯器用的同一份對照）。大檔案只算要顯示的範圍。
- `(diff-lines old new)`：用 `similar` 算行的對應，回傳一塊一塊的 `(:kind 'same/'changed/'added/'removed :old (from to) :new (from to) :words (...))`，`changed` 的塊附上行內改動的字的範圍。

引擎要能在一個 `text` 裡上好幾段顏色：`text` 加 `:spans`（`((start end color) ...)`），引擎輸出 paint 時照著切。這是 `med-layout` 唯一要改的地方。

### D3. Log 取代 git 分頁的 Commits 區塊，右邊 pane 是 commit 的檔案

- `med-git::log` 加上 parents（`%P`）。圖的「車道」由 Rust 算（`log-graph`），每一行給 lisp 一串格子：`│`、`├`、`╮`、`╯`、`●` 和車道編號（顏色用編號輪流）。幾千個 commit 在 lisp 裡算太慢，所以放 Rust。
- git 分頁的 Commits 區塊變成帶圖的 log：圖 | 標題和 refs | 作者 | 日期，一個 grid。預設看所有分支（`--all`），先讀 100 個，游標到區塊最後一行時再讀下一批。git 分頁每次重讀都會重排整頁，所以這一區的行數要有上限（先定 1000），超過就只留最後讀的那一段，標題寫出範圍。
- 篩選：`f` 在 git 分頁是 fetch，`/` 是 vim 的搜尋，所以篩選用 `F` 開始：`Fa` 作者、`Fp` 路徑、`Ft` 文字、`Fb` 分支（只看一個分支），`Fc` 清掉。條件寫在 Commits 標題那一行，例如 `Commits (author: Ada, path: src/)`。
- 右邊 pane（M4）：游標在 commit 上時，改成 commit 的訊息加改了的檔案（目錄樹），不再是整份 `git show`。在右邊對檔案按 `enter`，開 D1 的 diff 分頁。
- 原本 commit 上的鍵（`enter`、`a`、`rv`、`ri`、`rs`/`rm`/`rh`、`ct`、`cb`）都不變。

### D4. Commit 視窗：勾選就是暫存

JetBrains 的勾選跟 git 的暫存區（index）是兩回事：沒勾的檔案就算暫存了也不會 commit。在 med 裡有兩個做法：

1. **勾選就是暫存**：`[x]` = 已暫存，`[ ]` = 沒暫存，`[-]` = 部分暫存。`space` 切換。跟 git 的模型一致，現在 `s`/`u` 的程式都能用，命令列的 `git commit` 也看到一樣的東西。
2. **另外記一份勾選**：commit 時用一個暫時的 index 只放勾選的。比較像 JetBrains，但 med 和命令列看到的不一樣。

**決定用 1**（Q1，2026-12-15）。

- 版面：git 分頁的 Not staged／Staged 兩區，改成一個「變更」區，依目錄排成樹（`tab` 收合目錄），每個檔案前面一個勾選框，展開的 diff 每個 hunk 也有。
- 訊息：`cc` 開的訊息 pane 改成一直開在 git 分頁下面（可以關），寫好按 `:w` 或在 git 分頁按 `cc` 就 commit。上面一行是 `[ ] amend`，`ca` 切換。
- 原本的 `s`/`u`/`S`/`U` 照樣能用，只是畫面換成勾選框。

### D5. 三方合併：三個 pane，中間是真的檔案

- 在 git 分頁有衝突的檔案上按 `enter`（現在是打開檔案），改成開合併畫面：左 pane 是 ours（`:2:`，唯讀、有語言、有上色），中間是**檔案本身**（有 `<<<<<<<` 記號），右 pane 是 theirs（`:3:`）。
- 中間是真的檔案，所以 vim、undo、LSP 都照常。衝突塊用記號找（`<<<<<<<`、`=======`、`>>>>>>>`，有 `|||||||` 的 diff3 也認得）。
- 中間的鍵（只在合併時，這個分頁自己的鍵表）：`]n`/`[n` 下一個／上一個衝突，`co` 取 ours（左），`ct` 取 theirs（右），`cb` 兩邊都要，`u` 照常 undo。取了之後那塊的記號就消失。這組跟 nvim 的 git-conflict 一樣；`ct` 會蓋掉這個分頁裡 vim 的「改到某字之前」（Q4）。`<`/`>` 不能用：中間是真檔案，它們是縮排。
- 左右 pane 跟著中間的游標捲到對應的那塊（用 M4 的 `cursor-moved` + `with-pane`），對應的塊上色。
- 沒有記號了，按 `s`（或 `:w` 時問一次）把檔案標成已解決（`git add`），三個 pane 一起關。

### D6. 編輯器裡的 hunk：預覽、暫存、還原

- lisp 加 `(buffer-hunks)`：目前檔案的每一塊變更 `(:kind :from :to :old-text)`，就是行號旁標記用的那份。
- 鍵（在一般檔案）：`]h`/`[h` 已經有了。新增 `<Space>hp` 在 popup 裡預覽舊的內容和 diff，`<Space>hs` 暫存這一塊，`<Space>hr` 還原這一塊（改 buffer，可以 undo，不直接寫檔）。`<Space>h` 現在沒有人用。
- 點行號旁的標記 = `<Space>hp`。
- 標記照舊跟 HEAD 比。暫存一塊時，diff 改成暫存區對磁碟上的檔案算，再用跟 git 分頁一樣的 `apply_lines`；不然已經部分暫存的檔案會套不上。buffer 有沒寫的改動時先問要不要存。

## 4. 測試

- Rust：`log-graph` 的車道（分叉、合併、八爪魚合併、沒有 parent 的 commit）、`diff-lines` 的對齊和字詞範圍、`highlight` 的範圍、`med-layout` 的 `:spans`。都是 unit test。
- lisp 的畫面：跟 git 測試一樣，用真的 repo 開分頁、按鍵、比對文字和暫存結果。每個 milestone 至少一個。
- 每個 milestone 在 app 裡看一次（寬、窄、中文），截圖。

## 5. Milestones

順序的理由：D1 的 diff 會被 Log、Commit 視窗、合併都用到，所以先做；D6 最獨立、最常用，排第二。

- [x] **G1 Diff 檢視器**：`:spans`（med-layout）、`highlight`、`diff-lines`；diff 分頁（左右並排、補白、中間的記號、行號、字詞差異、窄的時候 unified）。git 分頁和 M4 右側 pane 的檔案 diff、commit／stash 的檔案改用它。`]h`/`[h` 跳塊（跟檔案裡一樣），`o` 到檔案那一行。
  - 做成的樣子（2026-12-15），跟 D1、D2 不同的地方：
    - 列從 git 的 unified diff 排出來，不另外算行的對應：連續的 `-` 和 `+` 一行配一行，成為 `changed` 的列，多的成為只有一邊的列。所以 `diff-lines` 換成 `(diff-words old new)`，只算一列兩邊改了哪些字；字詞差異在 `med-git::word_changes`。
    - `highlight` 回傳每一行一個 `((start end "#hex") ...)`，直接給 `:spans`；每邊把所有的行接起來一起上色，不是整個檔案，所以 hunk 中間被切開的語法（多行字串）可能不準。
    - 中間一欄是 1 格的 `│`，沒有另外的記號：改動由背景色表示（新的 med 顏色 `diff-added`、`diff-added-word`、`diff-removed`、`diff-removed-word`、`diff-filler`）。
    - 一列可以代表 diff 的兩行，所以 `(git 'apply diff lines how)` 也收一串行號。`s`/`u`/`x` 照舊：沒選取是整個 hunk，選取時是選到的列。
    - `]h`/`[h` 是 git 的命令，找 `@@` 那一行，在 git 分頁、右側 pane 和 commit 分頁都能用；不是編輯器的 `]h`（那個是跟 HEAD 比的 gutter）。
    - 分頁寬度變了不會在 split 和 unified 之間切換，要等下次重畫（右側 pane 跟著游標時、git 分頁讀取時）；commit 分頁開的時候決定。
- [x] **G2 編輯器的 hunk**：`buffer-hunks`；預覽 popup、暫存、還原（`<Space>hp`/`hs`/`hr`）；點標記開預覽。
  - 做成的樣子（2026-12-15）：
    - `med_git::Hunk` 多了 `old`（HEAD 那邊的行）。lisp 有 `(buffer-hunks)`、`(buffer-hunk [line])`、`(revert-hunk [line])`；還原在 Rust 做，因為要處理檔尾的換行，一次就能 undo。
    - 點 git 標記那一格（行號和文字之間）：游標移到那一行，執行 `git-mark-clicked` hook；git.mlisp 在那裡開預覽。沒載入 git.mlisp 時只移游標。
    - 預覽是 popup panel，舊的行在紅底、新的在綠底，沒有語法顏色（GPUI 的 panel 還不吃 `:spans`）。
    - 暫存：`git status` 找到檔案，拿暫存區對磁碟的 diff，挑出碰到這塊行號的那幾串 `-`/`+`，用 G1 的 `(git 'apply diff lines 'stage)`。沒寫入時用 git 分頁的 y/n popup 先問。
    - `buffer-hunks`、`buffer-hunk`、`revert-hunk` 在文字改過、背景的 diff 還沒算好時當場重算，所以剛打完字、剛存檔（格式化）後拿到的是現在的行。
    - 只認得專案那個 repository（跟 git 分頁一樣）。
- [x] **G3 Commit 視窗**：變更區的目錄樹和勾選框（檔案、hunk）；常駐的訊息 pane；amend 切換。
  - 做成的樣子（2026-12-15）：
    - Not staged／Staged 兩區換成一個 Changes 區：依資料夾排成樹，只有一個資料夾的資料夾合成一個名稱（`src/git/`）；`tab` 收合資料夾。檔案依路徑排序（`med-git` 的 `status` 現在照路徑排）。
    - 方框：`[x]` 全部暫存、`[ ]` 都沒有、`[-]` 一部分；資料夾的方框由底下的檔案算。`-` 切換（Q6）：還有沒暫存的就暫存，全部暫存了就取消暫存；在標題上是全部。`s`/`u`/`S`/`U` 照舊。
    - 檔案底下的 diff 是 HEAD 對磁碟的那一份（Q7），每個 hunk 有方框。新的 `(git 'changes file)` 一次讀三份 diff（HEAD→磁碟、暫存的、沒暫存的），`med_git::Changes` 算出 HEAD→磁碟 diff 的每一行在另外兩份 diff 的哪一行：拿掉的行看暫存 diff 的舊邊（HEAD 行號），加上的行看沒暫存 diff 的新邊（磁碟行號），都不是的就換算到暫存區的行號再找。每一行還帶著它那一串變更裡、HEAD→磁碟 diff 看不到的行（暫存後又在磁碟上改掉的那一行），所以暫存一行時暫存區裡中間那一版也會換掉。`s`/`u`/`x`/`-` 把選到的行換算過去，再用 G1 的 `(git 'apply diff lines how)`。
    - `x`：檔案和資料夾是所有變更（連暫存的），問的時候會說；hunk 和選取的行只丟掉沒暫存的部分。
    - 暫存後又在磁碟上改回原樣的變更，HEAD→磁碟的 diff 是空的；檔案是 `[-]`，底下寫「(staged, then put back as it was: u unstages it)」。
    - 改名的檔案：三份 diff 對不上時，那幾行沒有位置，選到也不會動。
    - 訊息 pane（Q8）：第一次 `cc` 在 git 分頁下面開；`:w` 或在分頁按 `cc`（已經有訊息時）就 commit，之後 pane 清空留著。第一行 `# [ ] amend`，`ca` 切換，訊息是空的時放入上一個 commit 的訊息。`q` 關 git 分頁時一起關，沒 commit 的訊息留到下次（amend 時不留，關掉後回到新的 commit）；`:q` 只關 pane。已暫存檔案的清單拿掉了，變更區就看得到。
- [x] **G4 Log**：parents、`log-graph`；Commits 區塊換成帶圖的 log、`F` 篩選、分批讀取；右側 pane 是 commit 的檔案樹，`enter` 開 G1 的 diff。
  - 做成的樣子（2026-12-16）：
    - `med_git::Commit` 多了 `parents`；`Repo::log_query(LogQuery)` 用 `--topo-order --parents`，預設是 `--branches --remotes --tags HEAD`（Q10，不含 stash 和 notes），篩選是 `--author`、`--grep`（照字面、不分大小寫）、分支、`-- path`，加上 `--skip`／`-n`。
    - 圖在 `med_git::graph`：每個 commit 一列，沒有另外的連接列；每條車道兩格（自己的符號和到下一條之間的線），合併、分出都畫在 commit 那一列（`●─╮`、`●─╯`、`├─●`，跨過別條時是 `┼`）。車道空出來就再用，所以前面的列不管後面讀了多少都一樣（有測試）。每條車道一個編號，lisp 用 `git-lane-colors` 輪流上色。
    - lisp 是新的 `(git 'log-graph options)`（`:graph` 每列的文字，`:lanes` 每段的車道），`'log` 和 `'overview` 照舊（`'log` 多了 `:parents`）。git 分頁讀 `'overview 0` 再讀 `'log-graph`，一起畫。
    - 分批：`git-log-limit` 改成一批幾個（100，原本是列出幾個、40）。游標到最後一個 commit 時讀下一批；超過 `git-log-most`（1000）時往後移，標題寫範圍（`Commits (101–1100)`）。每次多讀一個，才知道後面還有沒有（`Commits (100+)`）。往後移了的時候，host 讀前面 skip 加上要列的那些，從第一個算圖再丟掉前面的列，所以從上面進來的車道還在，列跟沒移時一樣（作者、文字篩選沒有圖，直接用 `--skip`）。重讀整個分頁時照目前的範圍和篩選讀。git 不接受的篩選（不存在的分支）列成沒有 commit，訊息是 git 說的。
    - 篩選：`Fa`、`Fp`、`Ft`、`Fb`、`Fc`，用 `ct` 那個 popup 問，預先填好游標那一行的東西（commit 的作者、檔案或資料夾的路徑、分支或 tag 的名稱），或目前的條件。篩到沒有時區塊還在，寫「No commit is like that: Fc lists them all」。作者、文字篩選時沒有線，只有 `●`（Q9）：git 不會改寫它們的 parents。
    - `ri` 不再用列出的 commit，改讀 HEAD 的 log（`git-log-most` 個）；游標上的 commit 不在這個分支上時說明。
    - 右側 pane：commit、分支、tag 都是訊息加檔案樹（Q11）：新的 `(git 'commit-files rev)`，跟第一個 parent 比（Q12，沒有 parent 時跟空的 tree 比），`-M -z`，所以改名和中文檔名都對。資料夾不能收合。檔案上 `enter` 開 `(git 'commit-diff rev file orig)` 的 diff 分頁（G1 的並排或 unified）。commit 的 `enter`（整個 `git show`）照舊。
- [x] **G5 三方合併**：三個 pane、衝突塊的記號、`co`/`ct`/`cb`、`]n`/`[n`、左右跟著捲、解決後 `git add`。
  - 做成的樣子（2026-12-16）：
    - `med_git::conflicts(text)` 找記號（`<<<<<<<`、`|||||||`、`=======`、`>>>>>>>`，七個字後面是空格或行尾；沒關上的區塊不算），`conflict_places(text, ours, theirs)` 再找出每塊的兩邊在 `:2:`、`:3:` 的哪幾行：中間的檔案在區塊之外是兩邊乾淨合併的結果，不等於任何一邊，所以先把每塊都換成那一邊，再用 `similar` 跟那一邊的檔案逐行比對。`Repo::stage_text(n, path)` 讀 `:1:`／`:2:`／`:3:`，沒有時是 `None`。
    - lisp：`(conflicts text [ours theirs])`（同步，給中間的檔案每次改動後重算），`(git 'conflict-sides file)` 讀一次三個版本。新的 hook `buffer-written`（Q14）：editor 每寫一次算一次，workspace 看到次數變了就呼叫，帶路徑。
    - 兩邊是 `render-view` 的 scratch 分頁（`ours: 檔名`、`theirs: 檔名`）：第一行是 `Ours: HEAD`／`Theirs: feature`（記號後面 git 寫的字），然後是整個檔案，有行號、`highlight` 的顏色；衝突塊襯綠（ours）、紅（theirs），游標所在那塊用 `-word` 的較亮顏色。按鍵表 `git-merge-side`：`q` 收起兩邊，vim 的編輯鍵說明這邊不能改。
    - 中間是真的檔案，`set-buffer-keys '(git-merge)`，`decorate 'git-merge` 標出記號行和兩邊的行。`co`/`ct`/`cb` 用一次 `edit` 換掉整塊（一次 `u` 復原），diff3 的祖先那段不要；在檔尾時連前面的換行一起處理。`]n`/`[n` 不繞回。表裡的 `c`、`]` 前綴不影響 `cw`、`]h`（有測試）。
    - 跟著捲：`cursor-moved` 時用 `with-pane` 把兩邊的游標放到對應的行：在塊裡是那一邊的第一行，塊外用 `(conflict-lines text ours theirs)`（Rust 裡同一份逐行比對），所以另一邊乾淨加減的行不會讓它偏掉；換了塊才重畫。文字改了等 `git-merge-delay`（150 ms）再重算、重畫。沒有真的捲動指令，靠 `set-cursor` 和 scroll-off。
    - 解決（Q14）：`:w` 時沒有記號了就用 git 分頁的 y/n popup 問，`y` 收起兩邊、拿掉按鍵表和標記、`git add`，寫好的檔案也關掉，回到 git 分頁和它右側的 pane。還有記號時只說還剩幾個。其他結束的方式也會收起合併：關掉一邊（`:q`）、中間換成別的檔案（`buffer-entered`）、重讀 git 時檔案已經不是衝突（`O`、`T`、`s`、`ra`、終端機）、關掉 git 分頁。打開時，之前開著這個檔案、現在空了的 pane 關掉。
    - 一邊沒有檔案（被刪掉）或不是文字（有 NUL）時（Q16），`enter` 照舊開檔案，訊息說 `O`／`T` 會怎麼做。

每個 milestone 做完：測試、fmt、clippy、在 app 裡看，然後問要不要 commit。

## 6. 待決定

- ~~**Q1** Commit 視窗的勾選：就是暫存區，還是另外記一份？~~ 決定：就是暫存區（2026-12-15）。
- ~~**Q2** Diff 檢視器第一版唯讀，`o` 到檔案去改？~~ 決定：唯讀（2026-12-15）。
- ~~**Q3** Log 開成另一個分頁，還是取代 Commits 區塊？~~ 決定：取代 git 分頁的 Commits 區塊（2026-12-15），見 D3。
- ~~**Q4** 合併用 `co`/`ct`/`cb`？~~ 決定：用（2026-12-15）。編輯器的 hunk 用 `<Space>hp`/`hs`/`hr`。
- ~~**Q6** git 分頁裡 `space` 是 leader（`space g`、`space b`），切換勾選用哪個鍵？~~ 決定：`-`，跟 vim-fugitive 一樣（2026-12-15）。`s`/`u`/`S`/`U` 照舊。
- ~~**Q7** 一個「變更」區時，檔案底下的 diff？~~ 決定：一份 HEAD 對磁碟的 diff，每個 hunk 有 `[x]`/`[-]`/`[ ]`，由暫存區的 diff 和沒暫存的 diff 算出來（2026-12-15）。
- ~~**Q8** 訊息 pane 什麼時候開？~~ 決定：第一次 `cc` 開，commit 之後還開著，直到關掉（2026-12-15）。
- ~~**Q9** 依作者、文字篩選時，git 不改寫 parents，線連不起來：畫什麼？~~ 決定：沒有線，每列只有 `●`（2026-12-16）。路徑、分支篩選照常畫。
- ~~**Q10** 預設列哪些 commit？~~ 決定：所有分支、remote 的分支、tag 和 HEAD，不含 stash 和 notes（2026-12-16）。
- ~~**Q11** 右側 pane 在分支、tag 上顯示什麼？~~ 決定：跟 commit 一樣，它所在 commit 的訊息和檔案（2026-12-16）。
- ~~**Q12** merge commit 的檔案？~~ 決定：跟第一個 parent 比（2026-12-16）。
- ~~**Q13** 三個 pane 開在哪？~~ 決定：蓋在 git 分頁上：ours 是 git 分頁那個 pane 的新分頁，檔案和 theirs 依序往右分出來；合併時右側 pane 關掉。做完 ours、theirs 關掉，回到 git 分頁（2026-12-16）。
- ~~**Q14** 怎麼標成已解決？~~ 決定：沒有記號了，`:w` 時問一次要不要 `git add`（新的 `buffer-written` hook）；git 分頁的 `s` 照舊（2026-12-16）。
- ~~**Q15** 加 `c0`（兩邊都不要）嗎？~~ 決定：不加，只有 `co`/`ct`/`cb`；這個檔案裡 vim 的 `ct{字}` 和 `cb` 被蓋掉（2026-12-16）。
- ~~**Q16** 一邊不在（被刪掉）或二進位檔？~~ 決定：`enter` 照舊打開檔案，訊息說為什麼，`O`/`T` 取一邊（2026-12-16）。
- ~~**Q5** 窄的時候改成 unified 的寬度門檻：先定 100 格，在 app 裡看過再調。~~ 決定：維持 100（2026-12-15）。1280px 的視窗裡右側 pane 約 70 格，所以照 git 的寫法顯示；寬的分頁才並排。
