# 位置清單規劃

> 狀態：草案（2026-12-16）。各 milestone 在 §6 的清單中，完成一個勾一個。
> 設計問題 Q1–Q4 已經確認，見 §7；其他決定見 §3。

## 1. 目標與不做的事

**目標**

- 一串位置（一個名稱的參照、專案搜尋的結果、專案的診斷、編譯的錯誤）在選完第一個之後還留著，可以用 `]q` / `[q` 一個一個走過去，像 vim 的 quickfix。
- 清單裡的位置跟著文字移動：在同一個檔案上面加了三行，下面的位置還是指到原本那段文字。
- 清單放在核心，畫面放在 Lisp。沒有任何程式載入時，`locations.next` 也能用。
- 程式可以放一份清單進去、讀出現在的清單、走到其中一個，並在清單改變時被通知。
- 舊的清單留著幾份，可以回到上一份（`:colder`）。
- 每個視窗（專案）有自己的清單。

**不做（至少第一版不做）**

- 每個 pane 自己的清單（vim 的 location list）。只有視窗的那一份。
- 常駐的清單畫面（vim 的 quickfix 視窗、VS Code 的 Problems 面板）。第一版用 picker 看清單（D7）；要常駐的畫面可以用 D5 的 API 寫成插件。
- 把清單當成文字來編輯再寫回各個檔案，以及 `:cdo`。專案的文字搜尋後取代是下一份規劃，會建在這份上面。
- 自己更新的診斷清單。`picker.diagnostics` 給的是當下的診斷；要跟著更新的話，程式可以在 `diagnostics-changed` 時用 `:replace` 再放一次（D5）。
- 把清單存進 session。
- 沒開著的檔案被別的程式改了之後修正位置。跟 vim 一樣，位置是清單建立時的。

## 2. 現況

- 核心已經有「一串位置給人選」的事件：`EditorEvent::Locations { what, places }`（`editor.rs:281`）。發出它的有七處：參照（`editor.rs:4657`）、定義等不只一個結果時（`4384`）、呼叫與被呼叫（`4691`）、型別階層（`4717`）、檔案的符號（`4746`）、診斷的相關位置（`4831`）、inlay hint 指到的位置（`2930`）。`Workspace::recover_list`（`workspace.rs:2280`）也走同一條路。
- `Workspace` 收到之後（`workspace.rs:3040`）把每個位置用 `host::location`（`host.rs:241`）做成 `(:path :file :line :col :text)`，交給 `locations` hook。有程式掛了 hook 就由它處理；沒有的話開第一個，狀態列說「The first of 5 references」，其他四個就拿不到了。
- `picker.mlisp:200` 掛了 `locations` hook，把位置放進 picker 的 `'list` 模式。選了一個之後 picker 關掉，清單就沒了：要看下一個參照只能再按一次 `gr`。
- `grep`、`workspace-symbols`、`structural-search`、`all-diagnostics`（`buffer_api.rs:409`）都給同樣形狀的位置，所以程式之間已經有共通的格式。
- 沒有任何「目前在第幾個」的狀態，也沒有 `:cn`、`:cp`、`]q`。`defaults.rs` 的 `EX` 表裡沒有 `c` 開頭的指令。
- 位置跟著文字移動的做法已經有了：`Editor::after_change`（`editor.rs:4104`）對 `buf.take_edits()` 的每個 `Edit`，把診斷、inlay hint、code lens、decoration、fold 都移過去；`med_core::Edit::map_char`（`buffer.rs:101`）就是給「一個字元上的記號」用的。
- jump list（`workspace.rs:58`）存的是 `(PathBuf, usize)`，不跟著文字移動。這份規劃不改它。
- 欄的單位不一致：語言伺服器給的位置，`character` 是 UTF-16 的，`host::location` 原樣加一當成 `:col`；`grep` 的 `Hit.column` 和 `open-file` 的欄則是字元（`Editor::goto_line_col`，`editor.rs:2453`）。只有該行前面有 BMP 以外的字元（emoji）時才有差別。核心自己開位置時走 `goto_position`，是對的。
- 編譯的輸出程式拿得到：`spawn` 給 `(:status :out :err)`，`terminal-text` 給終端機裡的文字（一列一行，太長而折行的會被切成兩行）。`docs/lisp.md` 有一段用終端機做的 `:make`，但只說成功或失敗。
- `space q` 已經是關閉分頁；`space x`、`space X`、`]q`、`[q` 和 picker 的 `<C-q>` 都還沒有人用。

## 3. 設計決定

### D1. 清單放在 `Workspace`，邏輯放在新的 `places.rs`

新增 `crates/med/src/places.rs`，裡面沒有 UI，可以單獨測：

```rust
/// 一串可以逐一走過的位置。
pub struct PlaceList {
    pub id: u64,
    /// 是什麼的清單，複數：「references」、「grep foo」。給訊息用。
    pub title: String,
    pub items: Vec<PlaceItem>,
    /// 現在在第幾個。還沒去過任何一個時是 None。
    pub index: Option<usize>,
}

pub struct PlaceItem {
    pub path: PathBuf,
    /// 從 0 算。
    pub line: usize,
    pub col: usize,
    /// `col` 是 UTF-16 的（語言伺服器給的），不是字元。
    pub utf16: bool,
    pub text: String,
    /// 程式給的其他欄位（:severity、:code…），原樣還回去。
    pub extra: Vec<(String, Value)>,
}

/// 一個視窗的清單：最多十份，一份是現在的。
pub struct Places { /* lists, current */ }

impl Places {
    pub fn push(&mut self, title: String, items: Vec<PlaceItem>) -> u64;
    /// 現在這份的名稱一樣就取代它，否則 push。
    pub fn replace(&mut self, title: String, items: Vec<PlaceItem>) -> u64;
    pub fn step(&mut self, by: isize) -> Result<&PlaceItem, AtEnd>;
    pub fn go(&mut self, index: usize) -> Option<&PlaceItem>;
    pub fn older(&mut self) -> bool;
    pub fn newer(&mut self) -> bool;
}
```

`Workspace` 多一個欄位 `places: Places`。一個視窗一份，剛好就是一個專案一份。

超過十份時丟掉最舊的。用 `older` 回到舊的清單之後再 `push`，比它新的清單會被丟掉，新的接在它後面：vim 的 quickfix 和這裡的 jump list（`push_jump`）都是這樣。

### D2. 位置跟著文字移動

`Editor` 多一個欄位：

```rust
/// 清單裡在這個檔案的位置，跟著文字移動。
place_anchors: Vec<PlaceAnchor>,   // { list: u64, item: usize, offset: usize }
```

- `after_change` 裡對每個 `Edit` 做 `anchor.offset = edit.map_char(anchor.offset)`，跟 decoration 放在同一個迴圈。復原（`u`）也走這條路，所以也跟著。
- 放進一份清單時，`Workspace` 幫每個開著的、清單裡有的檔案算出 offset 並交給它的 `Editor`。`utf16` 的用 `offset_from_lsp`，其他的用 `point_to_offset`。
- 開一個檔案時（`Workspace::open` 建立 `Editor` 之後），把十份清單裡在這個路徑上的位置都交給它。
- 要讀位置時（走到某一個、`(locations)`），開著的檔案從 anchor 讀；讀出來的行和欄寫回 `PlaceItem`，`utf16` 變成 `false`。
- 關掉分頁之前，把 anchor 寫回 `PlaceItem`。
- 一份清單被丟掉時，各個 `Editor` 裡它的 anchor 也拿掉。
- `reload_if_changed` 從硬碟重讀時，先把 anchor 換成行和欄，讀完再換回 offset，超過檔案結尾的放在最後一行。

十份清單都跟，不只現在這一份：程式是同一段，而且 `:colder` 回去的清單位置才會對。`grep` 的上限是 500 個，十份最多幾千個 anchor，每次編輯多幾千次加減法。

位置所在的那一行被整個刪掉時，`map_char` 會把它放到刪除開始的地方。這個位置留在清單裡，不拿掉。

### D3. 指令

都是 `Workspace` 的指令，登記在 `Commands` 裡：

| 指令 | ex 名稱 | 做什麼 |
| --- | --- | --- |
| `locations.next` | `:cn`、`:cnext` | 下一個；有 count 就走那麼多個（`3]q`） |
| `locations.prev` | `:cp`、`:cprevious`、`:cN` | 上一個 |
| `locations.first` | `:cfir`、`:cfirst`、`:crew` | 第一個 |
| `locations.last` | `:cla`、`:clast` | 最後一個 |
| `locations.go` | `:cc` | 現在這個；`:cc 5` 或 count 是第五個 |
| `locations.older` | `:col`、`:colder` | 換成上一份清單 |
| `locations.newer` | `:cnew`、`:cnewer` | 換成下一份清單 |

- 走到一個位置：先 `push_jump`（`ctrl-o` 回得來），再開檔案、把游標放過去，狀態列說「3 of 12 references: 那一行的文字」。
- 清單剛放進來、還沒去過任何一個時，`locations.next` 去第一個。
- 到了最後一個再 `locations.next`：不動，說「The last of 12 references」。不繞回開頭（§7 Q3）。
- 沒有清單：說「There is no list of places」。
- 檔案已經不在了：說出來，`index` 照樣移過去，下一次 `next` 會跳過它繼續。
- `locations.older` / `newer` 只換清單，不移動游標，說「references, 3 of 12 (list 2 of 4)」。
- `locations.next` 不看游標在哪裡，只看 `index`，跟 vim 的 `:cnext` 一樣。

### D4. 核心的清單哪些留下來

`EditorEvent::Locations` 多一個欄位 `keep: bool`。`keep` 的會 `push` 成新的清單，然後照舊執行 `locations` hook。

- 留下來：參照、不只一個的定義／宣告／實作、呼叫與被呼叫、型別階層、診斷的相關位置。
- 不留：檔案的符號、inlay hint 指到的位置、`recover_list`。這些是選單，選一個就結束了，不是要逐一處理的東西；讓它們把搜尋結果擠到後面去只會礙事（§7 Q2）。

交給 `locations` hook 的每個位置，在清單有留下來時多一個 `:index`（從 0），程式選了之後用 `(location-go index)` 去，清單的 `index` 才會跟著。沒有 `:index` 的照舊用 `open-file`。

沒有程式掛 hook 時的行為：照舊去第一個，訊息改成「1 of 5 references」，之後 `locations.next` 能去第二個。

### D5. 給程式的函式和 hook

| 函式 | 做什麼、給什麼 |
| --- | --- |
| `(set-locations places [:title text] [:replace true])` | 放一份清單進去，變成現在的那份；不移動游標。每個位置至少要有 `:path` 和 `:line`（從 1）；`:col` 沒有就是 1，`:text` 沒有就讀那一行；其他欄位原樣留著。`:title` 沒有就是 `"places"`。`:replace` 時，現在那份的名稱一樣就取代它，不多一份。給清單裡有幾個 |
| `(locations)` | 現在這份：`(:title :index :count :list :lists :places)`，`:index` 是現在在第幾個（從 0，還沒去過是 `nil`），`:list` 和 `:lists` 是第幾份和共幾份，`:places` 的每個位置跟 `grep` 給的一樣，行和欄是現在的。沒有清單時是 `nil` |
| `(location-go n)` | 去第 `n` 個（從 0），跟 `locations.go` 一樣；有沒有那一個 |

新的 hook `locations-changed`：清單換了一份（不論是誰放的）、`index` 動了、或換到另一份清單時呼叫，沒有引數。畫面用它來重畫。位置只是跟著文字移動時不呼叫。

`set-locations` 不執行 `locations` hook：那個 hook 的意思是「核心有一串位置要人選」，程式自己放的清單不用再問一次。

`set-locations` 裡的路徑不是絕對路徑時，是專案的，跟 `open-file` 一樣。`:line` 不是從 1 起算的整數、或沒有 `:path`，是程式的錯，當場停下。

`:replace` 取代時，如果舊清單現在的那個位置（同一個路徑、行、文字）在新清單裡也有，`index` 就指到它；沒有就設成 `nil`。重新編譯之後還在的那個錯誤，游標不會跳掉。

### D6. 按鍵

`examples/keys.mlisp`：

```lisp
(bind '(normal visual) "]q" "locations.next")
(bind '(normal visual) "[q" "locations.prev")
(bind '(normal visual) "]Q" "locations.last")
(bind '(normal visual) "[Q" "locations.first")
```

### D7. picker

`examples/picker.mlisp`：

- `'list` 模式的列帶著位置的 `:index`；`picker-confirm` 遇到有 `:index` 的列就 `(location-go index)`。
- `picker.locations`（`space x`）：把現在的清單放進 picker，選在現在的那一個。沒有清單時在狀態列說。這也就是「回到上一次的結果」。
- `picker.diagnostics`（`space X`）：`(all-diagnostics)` 用 `(set-locations ... :title "diagnostics" :replace true)` 放進清單，再開 picker。錯誤排在警告前面。
- 搜尋模式（`space /`）裡按 `<C-q>`：畫面上的結果用 `(set-locations ... :title (str "grep " query))` 放進清單，關掉 picker，去選著的那一個。`ctrl-q` 不在有輸入欄的面板會吃掉的那幾個 ctrl 鍵裡面，但 M3 要在真的 GUI 裡按一次確認。
- 搜尋模式裡直接按 enter 照舊只開那一個，不動清單。

### D8. `make.mlisp`

新的範例，`init.mlisp` 不載入（§7 Q4）：

```lisp
(use "med:make" :config (fn () (set! make/command "cargo build")))
```

- `:make`（`make.run`）：用 `(spawn "sh" (list "-c" (str command " 2>&1")) nil f)` 在專案的環境裡執行，`2>&1` 讓 stdout 和 stderr 照順序排在一起。`:make cargo clippy` 這一次用另一個指令。執行時狀態列說「make: cargo build…」。
- 做完之後逐行找位置：一行裡有 `路徑:行` 或 `路徑:行:欄`，而且那個路徑在專案裡真的有檔案（`file-exists?`），就是一個位置。gcc、clang、go、tsc、eslint、verilator 的輸出都是這個樣子。
- 文字是那一行位置後面的部分。那一行以 `-->` 開頭時（rustc），文字是前面最近一行以 `error` 或 `warning` 開頭的。
- 結果用 `(set-locations ... :title "errors" :replace true)` 放進清單，狀態列說「make: 3 errors」或「make: done」。有位置時去第一個。
- `:make.output`：整份輸出放在 `(open-scratch "make output" text)` 的分頁裡。
- 不用終端機：`terminal-text` 一列一行，長的路徑會被切斷。代價是做完之前看不到輸出；要邊跑邊看的人照舊用 `:terminal cmd`。

找位置的規則寫在 Lisp 裡，`make/patterns` 是匯出的，使用者可以加自己的。

## 4. 影響的檔案

| 檔案 | 改什麼 |
| --- | --- |
| `crates/med/src/places.rs` | 新增：`PlaceList`、`PlaceItem`、`Places` 和它的單元測試（D1） |
| `crates/med/src/editor.rs` | `place_anchors` 欄位；`after_change` 裡移動它；設定和讀出 anchor 的函式；`reload_if_changed`（D2）；`EditorEvent::Locations` 的 `keep`，七個發出的地方各自填上（D4） |
| `crates/med/src/workspace.rs` | `places` 欄位；七個 `locations.*` 指令（D3）；`Locations` 事件的處理和 `recover_list`（D4）；開檔和關分頁時交接 anchor（D2） |
| `crates/med/src/defaults.rs` | `EX` 表的 `c` 開頭指令（D3） |
| `crates/med/src/script.rs` | `locations-changed` hook；`set-locations`、`locations`、`location-go`（D5） |
| `crates/med/src/host.rs` | `location` 多收一個 `index`（D4） |
| `crates/med/src/lib.rs` | `mod places` |
| `crates/med/src/tests.rs` | 見 §5 |
| `examples/keys.mlisp` | D6 |
| `examples/picker.mlisp` | D7 |
| `examples/make.mlisp` | 新增（D8） |
| `docs/keys.md`、`docs/lisp.md`、`docs/examples.md`（含 zh-TW）、兩份 README | 按鍵、指令、函式、hook、picker 的新按鍵、`make.mlisp` |

`med-core`、`med-vim` 不動。

## 5. 測試

`places.rs` 的單元測試：

1. `push` 三份，`older` 兩次、`newer` 一次，現在的是第二份；每份的 `index` 各自留著。
2. `push` 十一份：最舊的不見了，回報被丟掉的 `id`。
3. `step(1)` 從 `None` 到 0；在最後一個 `step(1)` 是 `AtEnd`，`index` 不變；`step(3)` 超過結尾時停在最後一個。`step(-1)` 在第一個也一樣。
4. `replace`：名稱一樣就取代，份數不變；名稱不一樣就多一份。舊清單現在的位置在新清單裡有時 `index` 指到它，沒有時是 `None`。
5. `older` 之後 `push`：比它新的清單不見了，新的是最後一份，回報被丟掉的 `id`。

`tests.rs` 照現有測試的寫法，用暫存的專案資料夾和 `fake_lsp.py`：

6. 沒有載入任何程式，`gr` 找到三個參照：游標在第一個，訊息是「1 of 3 references」；`locations.next` 兩次到第三個；再一次不動，訊息說是最後一個；`ctrl-o` 回到上一個。
7. 載入 picker，`gr`：hook 收到的位置有 `:index`；`(location-go 1)` 之後 `(locations)` 的 `:index` 是 1。
8. 檔案的符號（`space s`）不會多一份清單。
9. 同一個檔案裡有兩個位置，在第一個上面加兩行：`locations.next` 去到的是原本那段文字；`u` 之後也對。
10. 位置所在的檔案關掉再打開：位置還是編輯之後的。
11. 位置所在的行被整個刪掉：`locations.next` 不出錯，去到刪除的地方。
12. `(set-locations (list (list :path "a.rs" :line 3)) :title "mine")`：`(locations)` 給回 `:title "mine"`、`:count 1`、`:index nil`，`:text` 是第三行的文字；多給的 `:severity` 原樣回來。沒有 `:path` 是錯誤。
13. `locations-changed` hook：`set-locations`、`locations.next`、`locations.older` 各呼叫一次；只是打字不呼叫。
14. `:cc 2`、`3]q`、`:colder`、`:cnewer` 做對的事。
15. 清單裡的檔案被刪掉：說出來，下一次 `next` 到下一個。
16. 兩個視窗各有自己的清單。
17. 有 emoji 在前面的那一行，語言伺服器給的位置：游標在對的字元上（`utf16`），編輯過之後 `(locations)` 給的欄是字元的。
18. picker：`space /` 搜尋、`<C-q>`，清單的名稱是「grep …」，個數和畫面上的一樣；`picker.locations` 重開時選在現在的那一個；`picker.diagnostics` 兩次，清單還是一份。
19. `make.mlisp`：用一個印出固定幾行的假指令，gcc 樣子的和 rustc 樣子的各一個；不存在的路徑不算位置；跑兩次清單還是一份。
20. `the_examples_load_together` 照常通過。

另外在真的 GUI 裡看一次：`gr` 之後用 `]q` 走完；`space /` 再 `<C-q>`（確認 `ctrl-q` 到得了 picker）；在 med 自己的專案上故意弄一個編譯錯誤再 `:make`；開著 Rime 時這些按鍵照常。

## 6. Milestones

- [x] **M1 清單和指令**：`places.rs`；`Workspace.places`；`EditorEvent::Locations` 的 `keep`；七個指令和 `EX` 表；`keys.mlisp` 的 `]q` `[q` `]Q` `[Q`。位置還不跟著文字移動。測試 1–6、8、14、15、16。做完這一步，沒有 picker 也能走完所有參照。和 D1 寫的不同的地方：`step` 回傳 `Option<Step>`（`Moved`、`First`、`Last`），由 `Workspace` 讀 `current()` 拿到位置；`push` 和 `replace` 回傳被丟掉的清單的 id；`PlaceItem.extra` 留到 M3；`replace` 要到 M3 才有人呼叫。沒有位置的結果不會存成清單。
- [x] **M2 跟著文字移動**：`place_anchors`、`after_change`、開檔關檔的交接、`reload_if_changed`、`utf16`。測試 9、10、11、17。和 D2 寫的不同的地方：從硬碟重讀時，`set_text` 只改頭尾之間不一樣的那一段，所以只有落在那一段裡面的位置留在原本的行和欄，在它後面的位置照樣跟著文字走。開著的檔案只在關分頁時把位置寫回 `PlaceItem`，走到某一個時直接讀 anchor；M3 的 `(locations)` 要先對每個開著的檔案呼叫 `note_places`。測試 17 還沒有 `(locations)`，改成直接看 `PlaceItem`。沒存檔就關掉的檔案，寫回去的是沒存檔時的位置。
- [x] **M3 給程式的 API 和 picker**：`set-locations`、`locations`、`location-go`、`locations-changed`、hook 的 `:index`；picker 的 `picker.locations`、`picker.diagnostics`、`<C-q>`。測試 7、12、13、18、20。做的時候定下來的細節：`<C-q>` 的指令叫 `picker.keep`，任何來源只要畫面上每一列都有 `:path` 和 `:line` 就能用，不只是搜尋；清單的名稱是「grep 打的字」，其他來源是「來源名稱 打的字」。`picker.locations` 只顯示留下來的清單，hook 給的、沒留下來的位置（檔案的符號）只顯示那一次。來源交的列有 `:selected` 時，還沒打字前選在那一列，`picker.locations` 用它選在現在的位置。語言伺服器給的位置，檔案沒開著時在放進清單當下就照硬碟上那一行把欄換成字元的，所以 `(locations)` 給的欄都是字元的。在 picker 裡選了清單的一個位置之後，`]q` 從那一個接著走。`set-locations` 會略過位置裡的 `:file` 和 `:index`，讀回來時重新算。**還沒做**：D7 說要在真的 GUI 裡確認 `ctrl-q` 到得了 picker，這次只有測試裡模擬的按鍵，留到 M5 的實測。
- [x] **M4 `make.mlisp`**：D8。測試 19。和 D8 寫的不同的地方：程式沒有辦法幫指令加命令列的別名，所以指令本身就叫 `make` 和 `make.output`，沒有 `make.run`。`make/patterns` 是一串正規表示式，每個的四個 group 是路徑、行、欄（可以沒有）、那一行後面的字；預設兩個：`路徑:行[:欄]` 和 tsc 的 `路徑(行,欄)`。eslint 預設的輸出格式不是這個樣子，要 `-f unix` 才認得。位置後面沒有字的那一行（不只是 `-->` 開頭的）用前面最近的 error 或 warning 那一行當文字。重新建置之後，原本所在的錯誤還在就留在那一個，不在了才去第一個。同一個專案的上一次還在跑時不再開始一次。建置失敗但沒有任何位置時，狀態列請使用者看 `:make.output`。
- [x] **M5 文件與實測**：`docs/` 和 README 的兩個語言版本；§5 最後一段的 GUI 實測。實測用一個改了 bundle id 的 debug 副本、一個故意有兩個編譯錯誤的 cargo 專案和真的 rust-analyzer。確認了：`:make` 跑真的 `cargo build` 得到兩個位置；`]q`、`[q` 和到尾端的訊息；picker 的輸入框有焦點時 `ctrl-q` 送得到（M3 留下的確認），留下的清單 `]q` 接著走；`space x` 列出清單並選在目前那一個；加了一行沒存檔之後位置跟著文字；`space X` 列出 rust-analyzer 的診斷。實測找到並修掉一個 bug：檔案有沒存檔的修改時，`gr` 的位置行號是對的，文字卻是磁碟上那一行的。沒有實測到的：`:colder` / `:cnewer`、`:cc`（背景送不出 `:`）、Rime 開著時在 picker 輸入框打字、修正後 `gr` 的文字（螢幕鎖住了，只有測試）。實測時看到、不屬於這份 plan 的事：加了一行沒存檔之後，rust-analyzer 的幾個診斷留在舊的行號上。之後查清楚了：編輯器裡的診斷本來就會跟著文字移動，是 rust-analyzer 在每次修改之後把 cargo check 的診斷（`source` 是 `rustc`）用存檔時的行號重新送一次，蓋掉移動過的位置，存檔後才更新；直接問 rust-analyzer 確認過，med 這邊沒有可靠的辦法分辨。med 自己的問題只有一個，已修：`all-diagnostics` 用的是伺服器上次說的位置，開在分頁裡的檔案現在改用分頁裡跟著文字移動過的位置。

## 7. 已確認

四題都照建議決定了（2026-12-16）。

- **Q1** 名稱：指令叫 `locations.*`，函式叫 `set-locations` / `locations` / `location-go`，跟著現有的 `locations` hook；ex 名稱用 vim 的（`:cn`、`:cc`）。不用 `quickfix.*`。
- **Q2** 檔案的符號不留成清單（D4）。它是用來跳到某個符號的選單，留成清單只會把正在處理的搜尋結果或參照擠到後面。
- **Q3** `]q` 在最後一個不繞回第一個。清單是要逐一處理的，知道「處理完了」比較重要；vim 的 `:cnext` 也不繞。
- **Q4** `make.mlisp` 不讓 `init.mlisp` 載入，跟 `auto-save.mlisp` 一樣由使用者自己 `use`。
