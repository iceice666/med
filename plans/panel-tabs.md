# Panel tab 規劃

> 狀態：草案（2026-12-07）。各 milestone 在 §6 的清單中，完成一個勾一個。
> §7 有幾個還沒確認的設計問題（Q1、Q2、Q4）；其他決定見 §3。

## 1. 目標與不做的事

**目標**

- 插件可以把 `defpanel` 定義的畫面開成 pane 裡的 tab，和檔案 tab、終端機 tab 一樣可以切換、分割、移動、關閉。
- 同一個 panel 可以開好幾個 tab，每個 tab 顯示不同的東西（例如兩個 PR、兩次 build 的結果），所以可以左右分割來比較。
- key 綁定的指令知道自己是在哪個 tab 被按下的。

**不做（至少第一版不做）**

- 把 Markdown preview 改成 panel tab。preview 需要 vim 游標在原始文字裡移動，現在「Editor 加 `preview` 欄位」的做法比較適合。
- 重開 med 時還原 panel tab（見 D7）。
- 同一個 tab 同時顯示在兩個 pane（跟檔案 tab 的規則一樣：一個 tab 只在一個 pane）。

## 2. 現況

- tab 的內容是 `Item`（`workspace.rs:108`），只有 `Editor` 和 `Terminal` 兩種。大部分程式碼透過 `Item::editor()`、`Item::terminal()`、`Item::view()`、`Item::focus_handle()` 這些方法取用，而 `active_editor()` 本來就回傳 `Option`，所以「沒有 editor 的 tab」這條路已經由 live terminal 走過了。直接寫出 `Item::Editor` / `Item::Terminal` 的 match 只有十幾處（`impl Item` 以外在 450、1332、1348、1489、1775、1797、2048 行附近）。
- panel 只能放在 `At::{Left, Right, Bottom, Popup, Full, Status, Title}`（`user_panel.rs:52`）。workspace 用 `user_panels: HashMap<SharedString, Entity<PanelView>>` 存 view，**一個名字只有一個 view**。
- `PanelView`（`user_panel.rs:488`）本身已經是獨立的 view：有自己的 focus handle、key 處理（`on_key_down` 查 panel 自己的表或 `:contexts`）、input、list 捲動位置。layout 函式拿到的 `panel` 有 `:name :file :root :focused`（`PanelView::vars`）。
- panel 的狀態是插件用 `def` 存的全域值。key 綁定的指令經 `workspace.run_command` 執行，**不知道是哪個 panel 觸發的**；`on-click` 的 closure 則可以從 layout 的 `panel` 參數拿到資料。
- scratch tab（`open-scratch`）用名字判斷是不是同一個 tab；已經在別的 pane 的 tab，開啟時會移到目前的 pane。
- session（`session.rs`）只存有路徑的檔案 tab；終端機和 scratch tab 都不存。
- 重載 init 時 `user_panel::reset` 清掉 panel 定義和 `Layouts`，但開著的 tab（例如 oil、dired 的 scratch tab）保留，舊的 closure 在新 interpreter 裡照常可用。

## 3. 設計決定

### D1. 新增 `Item::Panel`

```rust
pub(crate) enum Item {
    Editor(Entity<Editor>),
    Terminal { view: Entity<TermView>, normal: Option<Entity<Editor>> },
    Panel(Entity<PanelView>),
}
```

`PanelView` 多一個欄位 `tab: Option<PanelTab>`：

```rust
pub(crate) struct PanelTab {
    /// 程式用來指這個 tab 的編號：view 的 entity id，跟 terminal_id 一樣。
    pub id: u64,
    /// 開啟時給的值，layout 從 (panel :arg) 讀。
    pub arg: Value,
    pub title: SharedString,
}
```

tab 用的 `PanelView` 由 `Item` 擁有，不放進 `user_panels`。`user_panels` 照舊只放側欄、popup、bar 這些。

`Item` 的各個方法：`editor()`、`terminal()` 回傳 `None`；`title()` 讀 `PanelTab.title`；`is_dirty()`、`is_pristine()` 回傳 `false`；`focus_handle()`、`view()` 用 panel 的；`close()` 不做事（hook 在 `close_tab` 裡發，見 D6）；`PartialEq` 比 entity。其他直接 match 的地方，compiler 會因為 match 不完整而報錯，一處一處補就好。

### D2. 用 `defpanel :at 'tab` 宣告

只有 `:at 'tab` 的 panel 能開成 tab，`show-panel`、`focus-panel` 對它回錯誤，並提示改用 `open-panel-tab`。反過來，側欄 panel 也不能開成 tab。

理由：tab panel 的 layout 會讀 `(panel :arg)`，側欄沒有 arg；`:width` 對 tab 也沒有意義。分開宣告，錯誤可以在 `defpanel` 時就報出來。（見 §7 Q1）

### D3. tab 的身分是 `(名字, arg)`

`(open-panel-tab 'pr 123)` 開過一次之後再開，就切到原本那個 tab；如果那個 tab 在別的 pane，就移到目前的 pane（跟 `open-scratch` 的規則一樣）。arg 用 `Value` 的 `PartialEq` 比較，所以 list、字串、數字都可以當 arg。沒給 arg 就是 `nil`，也就是這個 panel 只會有一個 tab。

### D4. 給程式的 API

| 函式 | 做的事，或回傳的值 |
| --- | --- |
| `(open-panel-tab name [arg] [:title t] [:split 'right\|'down])` | 開啟或切到這個 tab，回傳它的 id。`:title` 預設是 panel 名稱；`:split` 會把 tab 開在分割出來的新 pane |
| `(panel-tab)` | 目前正在編輯的 tab（遵守 `with-pane`）如果是 panel tab：`(:id :name :arg :title)`；否則 `nil` |
| `(panel-tabs)` | 所有 panel tab，從左上的 pane 開始 |
| `(set-panel-tab-title id title)` | 改 tab 標題 |
| `(close-panel-tab id)` | 關掉它；沒有這個 tab 就回傳 `false` |

- layout 的 `panel` 多兩個欄位：`:arg` 和 `:tab`（id）。在 panel tab 裡 `:file` 是 `nil`，因為正在編輯的 tab 就是 panel 本身。
- `(panes)` 的每一項多一個 `:panel`，值是該 pane 顯示的 panel tab id，或 `nil`。
- key 綁定的指令用 `(panel-tab)` 知道是哪個 tab：按鍵只會送到有鍵盤的 tab，所以按鍵當下它一定就是正在編輯的 tab。

標題在開啟時給，之後用 `set-panel-tab-title` 改，而不是像 layout 一樣用函式算。原因：`Item::title` 只拿到 `&App`，每次畫 tab bar 都要呼叫 Lisp 不划算，而且做法和 `open-scratch` / `rename-scratch` 一致。

### D5. 鍵盤

- panel tab 成為作用中的 tab 時就拿到鍵盤，跟終端機一樣，不需要 `focus-panel`。如果 panel 有 input，鍵盤交給 input，跟 `take_focus` 的 `wants_input` 規則相同。
- 查表順序：先查 panel 自己的表（或 `:contexts`），再查共用的 `panel-tab` 表，最後查所有 panel 共用的 `panel` 表（見 D9）。`examples/keys.mlisp` 在 `panel-tab` 表裡綁 `<C-w>h/j/k/l…`，讓使用者不用離開 tab 就能換 pane；在 `panel` 表裡綁 `:`，打開命令列（D9）。
- 要特別測試：panel 有 input 時，ctrl-a/c/e/f/h/v/x/y/z 會被 input 吃掉（見記憶 panel-input-steals-ctrl-keys）；另外 Root 會吃掉測試抓不到的按鍵，所以要在 GUI 裡實際按過。

### D9. panel 拿到鍵盤時的 `:` 命令列

原本的 `:` 是 vim 的 `cmdline.ex`，命令列存在某個 editor 的 vim 狀態裡，狀態列畫的也是作用中 editor 的 `vim.cmdline()`。panel tab 沒有 editor，`focus-panel` 拿到鍵盤的全螢幕或側欄 panel 也不是 editor，所以 `:` 在那裡什麼都做不了。

**做法：workspace 自己有一個只有命令列的 editor。**

- 新指令 `workspace.command_line`：如果鍵盤在作用中的 editor 裡，就打開那個 editor 自己的命令列（它知道自己的行號和選取範圍，`:'<,'>s` 之類照常可用）。否則打開 workspace 的命令列，並且把鍵盤交給它，記下鍵盤原本在哪裡。
- workspace 的命令列是一個 `Editor::line_only` 做出來的 editor：buffer 是空的，畫面上什麼都不畫，只負責接按鍵和輸入法的文字。所以歷史紀錄（vim 的歷史本來就是所有 editor 共用的）、`Tab` 補完、輸入法、游標左右移動，都跟一般的 `:` 一模一樣，不用另外寫一份。
- 它只有在命令列打開時才畫進畫面（狀態列裡一個大小為 0 的 div）。GPUI 只把按鍵和輸入法的文字送給有畫出來、並且 `track_focus` 的元素，所以一定要畫。
- 狀態列、`Tab` 補完的選單、`bar_vars`（自己畫狀態列的程式讀的 `:cmdline` 等欄位）、歡迎視窗，都改成看「打開中的命令列」：workspace 的命令列打開時看它，否則看作用中的 editor。workspace 的命令列打開時，`mode` 是 `command`。
- 打完按 Enter：先把鍵盤還給原本的地方，再交給 `run_ex` 執行。順序很重要：指令要作用在原本那個 pane 上，而且像 `:e` 這種會把鍵盤移到新開的檔案的指令，要在還鍵盤之後才執行，才不會被搶回來。Escape、在空的命令列按 Backspace、或用滑鼠點到別的地方，也都會關掉命令列；只有在鍵盤還在命令列上時才還鍵盤。
- 開著 workspace 的命令列時，Escape 先給命令列，不會先拿去關 popup。

**指令作用在正在編輯的 pane 上。** `run_ex` 本來就是對焦點所在的 pane 和它作用中的 tab 執行，所以：

- 在 panel tab 裡 `:q` 關掉那個 tab，`:e a.txt` 在同一個 pane 開檔案。
- 在全螢幕或側欄 panel 裡，`:q` 關掉的是它後面那個作用中的 tab，不是 panel 本身。panel 不是 tab，要收起它還是用它自己的鍵（例如 `q`）或 `hide-panel`。
- vim 自己處理的 ex 指令（`:d`、`:s`、`:10` 這類行號）會作用在 workspace 命令列那個空的 buffer 上，所以什麼事都不會發生。panel 沒有文字可以改，這是可以接受的。

**`panel` 共用表。** `panel-tab` 表只有 panel tab 會查，`<C-w>` 也只適合 tab（側欄拿著鍵盤時用 `<C-w>l` 換 pane 會很奇怪）。所以另外加一個 `panel` 表：所有拿到鍵盤的 panel 最後都會查它，tab 是在 `panel-tab` 之後查。popup 不查：popup 是在問使用者一件事，問完就收起來，在那裡打 `:` 不合適。`panel` 和 `panel-tab` 一樣不能拿來當 panel 的名字。

**input 保留它打的字。** panel 的表是在 capture 階段查的，比 input 先看到按鍵。`<C-w>` 沒有人會當成文字打，但 `:` 會（commit 訊息的 `fix:`、picker 的搜尋字串）。所以規則是：panel 的某個 input 拿著鍵盤時，會打出字的鍵（沒有 ctrl、alt、cmd 的單一字元）不查 `panel-tab` 和 `panel` 這兩個共用表，留給 input。panel 自己的表照查，那是插件自己決定的。已經打了一半的按鍵序列不算（`<C-w>l` 的 `l`），所以 input 拿著鍵盤時 `<C-w>l` 還是可以換 pane。

**沒有選的做法**

- 把 `:` 這個鍵送進某個 editor 裡：med 本身不綁任何鍵，沒載入 `med:vim` 時 `:` 什麼都不是。所以改成在 vim 加一個 `open_prompt`，直接打開命令列。
- 在 workspace 另外寫一個命令列（自己存文字、游標、歷史、補完、輸入法）：跟 vim 的命令列重複一大份，而且兩邊會慢慢變得不一樣。

### D6. 關閉與 hook

關掉 panel tab 時發出 `panel-tab-closed` hook，參數是 `(id name arg)`，讓插件釋放自己為這個 tab 存的狀態。`close_tab`（`:q`、`close-panel-tab`）和 `close_other_tabs` 都經過 `Workspace::close_item`，由它發 hook。關掉整個視窗或結束程式時不發：那時 workspace 正在消失，插件也沒有需要釋放的東西。panel tab 永遠不會是「未儲存」，所以關閉時不會跳確認。`:w` 在 panel tab 裡會說它沒有東西可寫。

### D7. session 不存 panel tab

和終端機、scratch tab 一樣，`saved_layout` 跳過 panel tab。要還原得把 arg 序列化，而且還原時插件可能還沒載入（plugin manager 有延遲載入），第一版不處理。做法和終端機一樣：`saved_layout` 裡 `Item::Panel(_) => None`，存成路徑空白的 `SavedTab` 佔位，這樣 `active` 的索引才不會錯位，還原時再跳過。

### D8. 重載與插件停用

- 重載時開著的 panel tab 保留，`arg` 也保留。layout 用名字查，插件重新定義之後就恢復正常；沒有重新定義的話，tab 顯示 `panel::problem` 的錯誤，使用者可以自己關掉。
- 停用插件不會自動關掉它開的 tab（plugin manager 的 D2 說 ownership 只用來顯示和偵測衝突，不用來撤銷）。`plugin.check` 可以提一句「有 N 個 tab 的 panel 已經不存在」，這件事列為可選項目。

## 4. 影響的檔案

| 檔案 | 改什麼 |
| --- | --- |
| `crates/med/src/workspace.rs` | `Item::Panel` 和它的各個方法；`open_panel_tab`、`panel_tabs`；`close_tab` 發 hook；`PaneInfo.panel`；`saved_layout` 把 panel tab 存成空白佔位；workspace 的命令列和 `workspace.command_line`（D9） |
| `crates/med/src/user_panel.rs` | `At::Tab`；`PanelTab`；`vars` 加 `:arg :tab`；查表時最後查 `panel-tab` 和 `panel`，input 拿著鍵盤時打字的鍵不查（D9）；`show-panel`、`focus-panel` 遇到 tab panel 時回錯誤 |
| `crates/med/src/editor.rs`、`crates/med-vim/src/vim.rs` | `Editor::line_only`；`Vim::open_prompt`（D9） |
| `crates/med/src/script.rs` | `open-panel-tab`、`panel-tab`、`panel-tabs`、`set-panel-tab-title`、`close-panel-tab`；`(panes)` 加 `:panel`；`panel-tab-closed` hook |
| `crates/med/src/tests.rs` | 見 §5 |
| `docs/lisp.md`、`docs/lisp.zh-TW.md` | Panels 底下新增「Panels in tabs」一節；hook 列表；`(panes)` 的欄位 |
| `examples/keys.mlisp` | `panel-tab` 表的 `<C-w>`；`panel` 表的 `:` |

## 5. 測試

`tests.rs` 照 `the_user_defines_panels` 的寫法，用 `:eval` 和點擊來測：

1. 同一個 panel 用兩個 arg 開兩個 tab，各自點擊，畫面上顯示各自的計數（每個 tab 有自己的資料）。
2. `:split 'right` 開出第二個 pane，兩個 tab 同時可見。
3. 用同一個 `(名字, arg)` 再開一次，回傳同一個 id，而且 tab 移到目前的 pane。
4. key 綁定的指令裡，`(panel-tab)` 回傳被按下的那個 tab 的 arg；換到另一個 tab 再按，回傳另一個 arg。
5. 自己的表裡沒有的鍵，會落到 `panel-tab` 表（`<C-w>l` 換 pane）。
6. 關掉 tab 會發出 `panel-tab-closed`，參數正確；`:w` 說沒有東西可寫；`(current-file)` 是 `nil`。
7. 重載 init 之後 tab 還在，arg 不變；panel 沒有重新定義時，tab 顯示錯誤，不會 crash。
8. 存 session 時跳過 panel tab；pane 裡只有 panel tab 時不會出錯。
9. `show-panel` 對 tab panel、`open-panel-tab` 對側欄 panel 都回錯誤。
10. （`panels_open_the_command_line`）在 panel tab 裡按 `:` 打開命令列，狀態列看得到，`mode` 是 `command`；Escape、空行按 Backspace 會關掉並還鍵盤；`:e b.` 加 `Tab` 補成 `b.txt`，Enter 之後在同一個 pane 開檔，鍵盤在那個檔案上；`:q` 只關掉 panel tab；有 input 的 tab 打 `a:b`，input 拿到 `a:b`，命令列沒有打開；`panel` 不能當 panel 名字；全螢幕 panel 也能用 `:`，用完鍵盤回到 panel。

另外照記憶 driving-med-gui 的方式，用 `bundle.sh` 和 scratch init 在真的 GUI 裡按一次：兩個 tab 分割比較、`<C-w>` 換 pane、panel 有 input 時的 ctrl 鍵、panel tab 裡的 `:`（特別是 `Tab` 補完，真的 app 外面包了 `Root`，它的 `tab` 綁定可能先吃掉按鍵）。

## 6. Milestones

- [x] **M1 `Item::Panel` 和開關 tab**：`At::Tab`、`PanelTab`、`Item::Panel`，補齊所有 match；`open-panel-tab`（含 `(名字, arg)` 判斷是否同一個 tab 和 `:split`）、`close-panel-tab`；layout 拿到 `:arg :tab`；session 跳過。測試 1、2、3、8、9。
- [x] **M2 鍵盤與查詢**：（tab 成為作用中時拿到鍵盤，M1 的 `activate` 已經做到）panel 有 input 時把鍵盤交給 input（`activate` 不經過 `take_focus`，所以 `wants_input` 沒被設）；`panel-tab` 共用表，在那之前 panel tab 裡沒有 vim 鍵能離開（`<C-w>`、`:` 是 editor 的綁定）；`(panel-tab)`、`(panel-tabs)`、`(panes)` 的 `:panel`；`set-panel-tab-title`。測試 4、5。另外：M1 讓 `input-text`、`set-input` 對 tab panel 回錯誤（它們用名字找 view，tab panel 一個名字有好幾個 view），M2 要讓它們也能用 tab 的 id。
- [x] **M2b panel 裡的 `:` 命令列**（D9）：`workspace.command_line`、workspace 的命令列、`panel` 共用表、input 保留打字的鍵；`examples/keys.mlisp` 綁 `(bind 'panel ":" "workspace.command_line")`。測試 10。還沒在真的 GUI 裡按過。
- [x] **M3 生命週期**：`panel-tab-closed` hook；重載時的行為。測試 6、7。
- [x] **M4 文件與範例**：`docs/lisp.md` 和 `docs/lisp.zh-TW.md`；GUI 實際測試；`(panes)` 的範例要加上 `:panel`（`docs/lisp.md` 約第 429 行）。（`examples/keys.mlisp` 的 `panel-tab` 表在 M2 已經加了。）GUI 實測時發現：開著輸入法（使用者用 Rime）時，panel 的 input 持有鍵盤期間打的字母會先交給輸入法，panel 的表看不到，所以 `<C-w>h` 的 `h` 被打進 input。修法：按鍵組合等下一個鍵時，panel 先把鍵盤從 input 拿回來，組合結束再還給 input（`PanelView::typing_in`）。單一字母的綁定在有 input 的 panel 裡仍然會被打進 input，這是輸入法的行為，側欄和 popup 也一樣，已寫進 `docs/lisp.md` 的「The keyboard」。
- [x] **M4b 合併命令列之後的文件**：`docs/lisp.md` 和 `docs/lisp.zh-TW.md` 加上共用的 `panel` 表和 `workspace.command_line`（D9），並拿掉「分頁中打 `:` 不會開啟命令列」。（GUI 中按 `:` 尚未手動驗證，由 `panels_open_the_command_line` 測試涵蓋。）
- [x] **M5（可選）一個用到比較的範例**：`med:git` 的 commits 中，enter 或 o 把 commit 的變更開成 tab，v 開在右邊的 pane，就能並排比較兩個 commit。API 夠用；只補了一處：`open-panel-tab` 的 `:split nil` 等於沒給，讓同一段程式可以選開在哪裡。

## 7. 待確認

- **Q1** 要用專門的 `:at 'tab`（D2，建議），還是讓任何 panel 都能開成 tab？後者比較彈性，但 layout 得自己處理「沒有 arg」的情況。
- **Q2** session 第一版不存 panel tab（D7）可以嗎？如果需要，比較可行的做法是 `defpanel :restore true`，讓 arg 必須是可以序列化的值，並且在插件載入之後才還原。
- **Q3** 共用的 `panel-tab` 表（D5）要放在 `examples/keys.mlisp`，還是讓 med 內建幾個鍵？已決定：放在 examples（M2）。
- **Q4** D9（`:` 命令列）裡有幾個是我自己決定的，請確認：
  - popup 不查 `panel` 表，所以 popup 裡不能用 `:`。建議維持：popup 是在問一件事，問完就收起來。
  - 在全螢幕或側欄 panel 裡 `:q` 關掉的是後面那個 tab，不是 panel。建議維持：所有 ex 指令都作用在正在編輯的 pane 上，規則才一致；收起 panel 用它自己的鍵。
  - `panel` 變成保留名稱：`defpanel 'panel` 和 `defkeys 'panel` 現在會報錯，以前用這個名字的 init 檔會壞掉。目前 examples 和 docs 都沒有用到。如果不想保留這麼常見的字，可以改叫 `panels` 之類。
  - panel tab 的 input 拿著鍵盤時，打 `:` 只會打進 input，沒辦法打開命令列，也沒有鍵能把鍵盤移出 input（`<C-w>` 換 pane 例外）。建議先這樣；之後如果需要，可以讓 Escape 把鍵盤從 input 移回 panel 本身。
