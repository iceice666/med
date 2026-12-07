# Panel tab 規劃

> 狀態：草案（2026-12-07）。各 milestone 在 §6 的清單中，完成一個勾一個。
> §7 有三個還沒確認的設計問題；其他決定見 §3。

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
- 查表順序：先查 panel 自己的表（或 `:contexts`），最後查共用的 `panel-tab` 表。`examples/keys.mlisp` 在 `panel-tab` 表裡綁 `<C-w>h/j/k/l…`，讓使用者不用離開 tab 就能換 pane。`:` 沒有放進去：命令列是 editor 裡 vim 的 `cmdline.ex`，沒有 editor 的 tab 開不了，現有的全螢幕 panel 拿到鍵盤時也一樣。要支援得另外做一個 workspace 層級的命令列，不在這次範圍。
- 要特別測試：panel 有 input 時，ctrl-a/c/e/f/h/v/x/y/z 會被 input 吃掉（見記憶 panel-input-steals-ctrl-keys）；另外 Root 會吃掉測試抓不到的按鍵，所以要在 GUI 裡實際按過。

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
| `crates/med/src/workspace.rs` | `Item::Panel` 和它的各個方法；`open_panel_tab`、`panel_tabs`；`close_tab` 發 hook；`PaneInfo.panel`；`saved_layout` 把 panel tab 存成空白佔位 |
| `crates/med/src/user_panel.rs` | `At::Tab`；`PanelTab`；`vars` 加 `:arg :tab`；查表時最後查 `panel-tab`；`show-panel`、`focus-panel` 遇到 tab panel 時回錯誤 |
| `crates/med/src/script.rs` | `open-panel-tab`、`panel-tab`、`panel-tabs`、`set-panel-tab-title`、`close-panel-tab`；`(panes)` 加 `:panel`；`panel-tab-closed` hook |
| `crates/med/src/tests.rs` | 見 §5 |
| `docs/lisp.md`、`docs/lisp.zh-TW.md` | Panels 底下新增「Panels in tabs」一節；hook 列表；`(panes)` 的欄位 |
| `examples/keys.mlisp` | `panel-tab` 表的 `<C-w>` |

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

另外照記憶 driving-med-gui 的方式，用 `bundle.sh` 和 scratch init 在真的 GUI 裡按一次：兩個 tab 分割比較、`<C-w>` 換 pane、panel 有 input 時的 ctrl 鍵。

## 6. Milestones

- [x] **M1 `Item::Panel` 和開關 tab**：`At::Tab`、`PanelTab`、`Item::Panel`，補齊所有 match；`open-panel-tab`（含 `(名字, arg)` 判斷是否同一個 tab 和 `:split`）、`close-panel-tab`；layout 拿到 `:arg :tab`；session 跳過。測試 1、2、3、8、9。
- [x] **M2 鍵盤與查詢**：（tab 成為作用中時拿到鍵盤，M1 的 `activate` 已經做到）panel 有 input 時把鍵盤交給 input（`activate` 不經過 `take_focus`，所以 `wants_input` 沒被設）；`panel-tab` 共用表，在那之前 panel tab 裡沒有 vim 鍵能離開（`<C-w>`、`:` 是 editor 的綁定）；`(panel-tab)`、`(panel-tabs)`、`(panes)` 的 `:panel`；`set-panel-tab-title`。測試 4、5。另外：M1 讓 `input-text`、`set-input` 對 tab panel 回錯誤（它們用名字找 view，tab panel 一個名字有好幾個 view），M2 要讓它們也能用 tab 的 id。
- [x] **M3 生命週期**：`panel-tab-closed` hook；重載時的行為。測試 6、7。
- [x] **M4 文件與範例**：`docs/lisp.md` 和 `docs/lisp.zh-TW.md`；GUI 實際測試；`(panes)` 的範例要加上 `:panel`（`docs/lisp.md` 約第 429 行）。（`examples/keys.mlisp` 的 `panel-tab` 表在 M2 已經加了。）GUI 實測時發現：開著輸入法（使用者用 Rime）時，panel 的 input 持有鍵盤期間打的字母會先交給輸入法，panel 的表看不到，所以 `<C-w>h` 的 `h` 被打進 input。修法：按鍵組合等下一個鍵時，panel 先把鍵盤從 input 拿回來，組合結束再還給 input（`PanelView::typing_in`）。單一字母的綁定在有 input 的 panel 裡仍然會被打進 input，這是輸入法的行為，側欄和 popup 也一樣，已寫進 `docs/lisp.md` 的「The keyboard」。
- [ ] **M5（可選）一個用到比較的範例**：例如把兩個 git commit 的變更開成兩個 tab 並排比較，驗證 API 夠不夠用。

## 7. 待確認

- **Q1** 要用專門的 `:at 'tab`（D2，建議），還是讓任何 panel 都能開成 tab？後者比較彈性，但 layout 得自己處理「沒有 arg」的情況。
- **Q2** session 第一版不存 panel tab（D7）可以嗎？如果需要，比較可行的做法是 `defpanel :restore true`，讓 arg 必須是可以序列化的值，並且在插件載入之後才還原。
- **Q3** 共用的 `panel-tab` 表（D5）要放在 `examples/keys.mlisp`，還是讓 med 內建幾個鍵？已決定：放在 examples（M2）。
