# Lisp core 效能規劃

> 狀態：完成（2026-12-16）。M0–M5 都做完了，結果記在 §2 最後兩段和 §6 各項底下。
> §7 的 Q1–Q4 都已經決定；其他決定見 §3。
> M0 量了真實的面板（§2 最後一段）：瓶頸不在求值器。照 M0 說的，這份規劃已經依那些數字改過（§6、§7）。

## 1. 目標與不做的事

**目標**

- 同樣的程式跑得更快，先從不改語意的地方下手：每次呼叫的記憶體配置、名稱查找。
- 每一步都有前後對照的數字：repo 裡有 benchmark，也看得到一次回呼用了幾步、多久。
- 語言的行為、錯誤訊息、錯誤的位置（span 和 trace）都不變。`crates/med-lisp/src/tests.rs` 和 `crates/med/src/tests.rs` 照舊全過。
- `med-lisp` 維持沒有相依套件。

**不做（至少這一版不做）**

- Bytecode 或 JIT。
- 重寫 reader：128 KB 的 `git.mlisp` 讀一次 1.0 ms，不是瓶頸。
- 把 plist 換成雜湊表：`get` 在 6 個鍵和 20 個鍵之間幾乎沒差（§2）。
- 把 `Pair` 的 `span` 搬出去。一個 cons 會從 80 bytes 降到 64，但省下的是記憶體，速度上的收益不清楚。
- Macro。D7 是它日後自然的位置，但這份規劃不加語言功能。
- 重用面板上次畫出來的節點樹（Q3：M0 量過，不值得）。
- `render-view` 在 host 那一邊的成本（把版面排成文字、放進 buffer、上色）。M0 量到它是 git 分頁重畫時間的七到八成，比 Lisp 大，但不在這份規劃的範圍：要做的話另寫一份。

## 2. 現況

- 求值器直接走 reader 產生的 cons（`eval.rs` 的 `eval_loop`、`step`、`special`）。特殊形式每次求值都重新檢查語法（`required`、`name_of`）。
- 每次呼叫的配置：
  - `step`（`eval.rs:799`）為引數新建一個 `Vec`。
  - `Lambda::bind`（`eval.rs:219`）把引數再搬進一個 `Vec<(Symbol, Value)>`，外加一個 `Rc<Scope>`。第 222 行每次呼叫都取函式的名字（thread-local 的 borrow 加一次 `Rc` clone），只有引數個數不對時才用得到。
  - `Call::apply`（`eval.rs:257`）先 `args.to_vec()`；`map`、`filter`、`reduce`、`find-index` 每一項都付一次。呼叫的是 host 的函式時，這份複製完全用不到。
  - `ordered`（`builtins.rs:106`）每次比較都先 collect 成 `Vec<Number>`：`< > <= >=` 都走這裡。
  - `str`（`builtins.rs:325`）、`join`（`builtins.rs:367`）、`error` 每個引數各配置一個 `String`。
  - `length`（`builtins.rs:217`）為了數個數，用 `to_vec()` clone 整個 list。
- 名稱查找（`eval.rs:537` 的 `lookup`）：區域的 scope 一層一層線性比對；找不到就查模組的 `defs`、`imported`，再查 `globals`。三個都是預設雜湊（SipHash）的 `HashMap<Symbol, _>`，所以每次用到 `+` 這種 builtin 要算三次 SipHash。
- 寫成 `mod/name` 的名字（`eval.rs:585` 的 `qualified`）每次求值都取出字串、`split_once('/')`、把兩段各 intern 一次、查 alias、查 exports。
- 型別大小：`Value` 24 bytes（`Rc<str>` 和 `Rc<dyn Any>` 是兩個字寬的指標）、`Pair` 64、`Error` 64，所以 `Result<Value>` 也是 64。
- 編輯器那一邊：layout 的函式每次畫面板都重跑（`script.rs` 的 `call_to_draw`，上限 `DRAW_STEP_LIMIT` 20 萬步）。以下面每步約 40 ns 估，頂到上限大約 8 ms，是 60 fps 一幀的一半。真實的面板一次用幾步，見本節最後的表（M0）。
- ~~repo 裡沒有 benchmark。`Interp` 的 `steps` 是私有的，host 看不到。~~ M0 加了 `examples/bench.rs` 和 `Interp::steps()`。

**量到的數字**（2026-12-16，release，一台機器；工具是暫時寫的，M0 把它收進 repo）

| 項目 | 結果 |
|---|---|
| `(fib 25)`，約 24 萬次呼叫 | 53 ms，約 220 ns 一次呼叫 |
| `while` 100 萬圈，每圈 `<`、`set!`、`+` | 122 ms，約 40 ns 一個 form |
| 同上，寫成 `core/<`、`core/+` | 188 ms（慢 54%，一次查找多約 33 ns） |
| 同上，外面多包 6 層 `let` | 148 ms |
| 尾呼叫的迴圈 100 萬圈 | 197 ms |
| `map` 一個 `fn` 過 1 萬項 | 約 115 ns 一項 |
| `str` 接 5 段 | 約 240 ns 一次 |
| `append` 一次加一項，加到 2000 項 | 40 ms（O(n²)） |
| `nth` 從頭走到 2000 | 3.2 ms（O(n²)） |
| plist `get` 最後一個鍵，6 個鍵 / 20 個鍵，各 10 萬次 | 20 ms / 23 ms |
| `read` `git.mlisp`（128 KB） | 1.0 ms |

取樣 `fib` 和 `while` 兩種負載，時間落在：

| 去處 | `fib` | `while` |
|---|---|---|
| 配置器（`malloc`、`free`、清零、`Vec` 長大） | 47% | 50% |
| SipHash | 7% | 7% |
| `lookup` 和 `Scope::get` 本身 | 9% | 7% |

配置占一半，所以 D2–D4 全做完的上限大約是兩倍；實際多少要量。

**真實的面板**（M0，2026-12-16，release，同一台機器）

量法：`crates/med/src/tests.rs` 的 `measure_example_panels`（`#[ignore]`，要自己跑：`cargo test -p med --release --lib -- --ignored --nocapture measure_example_panels`）。它 clone 這個 repo（310 個 commit，改一個檔案），載入 git、tree、dired、which-key、statusline、titlebar 六個範例，打開各個面板和分頁，印出 `:lisp-stats` 的表和下面的時間。

每次繪製時跑的 layout（`call_to_draw`）：

| 面板 | layout 的步數 | 時間 | 列（`rows`） | 列的步數 | 列的時間 |
|---|---|---|---|---|---|
| statusline | 70 | 0.008 ms | 0 | 0 | 0 |
| titlebar | 25 | 0.004 ms | 0 | 0 | 0 |
| tree（repo 的根目錄） | 29 | 0.004 ms | 21 | 551 | 0.040 ms |
| which-key（按 `g` 之後） | 628 | 0.055 ms | 0 | 0 | 0 |

git 和 dired 的分頁不是每幀重跑的 layout：它們是在資料變了時由程式呼叫 `render-view`（git）或 `open-scratch`（dired）畫一次。

| 項目 | 全部 | 其中 Lisp 的部分（只量了這一個函式） |
|---|---|---|
| `git-render`，列 100 個 commit | 3.9 ms | 只算 `git-layout`：1.1 ms（29%） |
| `git-render`，列 310 個 commit | 10.2 ms | 只算 `git-layout`：2.2 ms（22%） |
| `dired-render`，`crates/med/src`（44 項） | 1.8 ms | 只算 `dired-text`：0.5 ms（28%）。`dired-decorate` 也是 Lisp（每一項跑一圈 `while`），M0 沒有分開量，所以 dired 的 Lisp 比例是低估的 |
| 六個範例整個再跑一次（讀加執行，像啟動時） | 4.4 ms | 幾乎全是 |

結論：

- 每幀的 layout 離上限很遠：最多 628 步、0.06 ms，是一幀的 0.3%。§2 開頭擔心的「頂到上限 8 ms」在現在的範例裡不會發生。
- 會讓人感覺到的是 git 分頁的重畫：commit 一多就是 10 ms，但 Lisp 只占兩到三成，其餘在 host 的 `render-view`（§1 不做）。
- 所以瓶頸不在求值器。M1–M3 照樣做：它們不改行為、測試已經先寫好、每一步都小，而且 Lisp 的部分快兩倍，git 分頁的重畫就能少一到一成半，啟動也會快一點。但期待的收益是這個量級，不是「每幀省下幾 ms」。D7 和 Q3 不做（§7）。

**M1–M4 之後**（M5，2026-12-16，同樣的量法，跑兩次取平均。clone 的時候 repo 多了幾個 commit，所以是 323 個，不是 310 個）

| 項目 | M0 | M5 |
|---|---|---|
| 只算 `git-layout`，100 個 commit | 1.07 ms | 0.89 ms（−17%） |
| 只算 `git-layout`，全部的 commit | 2.25 ms（310 個） | 1.66 ms（323 個，−26%） |
| `git-render` 全部，100 個 / 全部的 commit | 3.9 / 10.2 ms | 3.6 / 10.0 ms |
| 只算 `dired-text` | 0.51 ms | 0.48 ms |
| `dired-render` 全部 | 1.8 ms | 1.2 ms |
| tree 的列（21 列，551 步） | 0.040 ms | 0.027 ms |
| which-key（628 步） | 0.055 ms | 0.036 ms |
| 六個範例整個再跑一次 | 4.4 ms | 4.4 ms |

- bench 上求值器快了一倍左右（`fib 25` 55.6 → 28.1 ms，`while` 127 → 56 ms），真實的程式只快兩到三成五：它們的時間大多花在 host 的函式（`get`、`str`、`regex-match`、`highlight`）和做出新的 list，這些 M1–M3 沒有碰。
- 啟動（六個範例再跑一次）沒有變：時間在 reader 和定義命令、綁按鍵這些 host 的函式。這份規劃沒有去量它是哪一個。
- `dired-render` 少了 0.6 ms，`dired-text` 只少了 0.03 ms。另一段 Lisp `dired-decorate` M0 沒有分開量，M5 單獨跑它是 1.18 ms，比整個 `dired-render` 還多（單獨跑時它和 host 的 `decorate` 做的事可能和在 `dired-render` 裡不一樣），所以拆不出這 0.6 ms 是 Lisp 還是 host 省下的。不管是哪邊，dired 是按了才畫，1.2 ms 夠快，D7、Q3 的決定不變。
- Lisp 在 git 分頁的重畫裡從兩到三成降到一成七到兩成五。剩下的成本在 `render-view`，要再快就是另一份規劃（§1）。D7 和 Q3 維持不做。

## 3. 設計決定

### D1. 量測：`examples/bench.rs` 和 `Interp::steps`

`med-lisp` 沒有相依套件，所以不用 criterion。新增 `crates/med-lisp/examples/bench.rs`，和 `repl.rs` 一樣是個小程式：

```text
direnv exec . cargo run -p med-lisp --release --example bench
```

每個項目先跑一次暖身，再跑幾次取平均，印出一行名字和毫秒。項目就是 §2 那張表，加上 M0 從真實面板找到的片段。它不是測試，不設門檻：數字是給人在每個 milestone 前後比的，寫進 commit 訊息。

`Interp` 加一個公開的 `steps()`，回傳這次執行到目前為止的步數。`call_to_draw` 在呼叫前後各讀一次，連同花掉的時間，記成那個面板最近一次的繪製成本。怎麼讓人看到這些數字見 Q1。

（做了：`begin()` 在 host 開始一次呼叫時就把步數歸零，所以呼叫完讀一次就是這次的成本。layout 和 `rows` 的列分開記：列是 `uniform_list` 在畫的時候才一批一批呼叫的，不在 layout 的呼叫裡。一個面板記「layout」一份，「這次 layout 之後畫的列」加總一份。按鍵時決定按鍵表的 `:contexts` 函式也走 `call_to_draw`，但不是繪製，不記。）

### D2. 引數的 `Vec` 重用，`apply` 收 slice

`Interp` 多一個 `spare: Vec<Vec<Value>>`，放用完清空的 `Vec`。

- `step` 要引數的 `Vec` 時從 `spare` 拿一個（沒有就新建），求值時往裡面 push。
- 呼叫 host 的函式：把它當 slice 傳進去，回來後 `clear()`，放回 `spare`。這條路不再配置。
- 呼叫 Lisp 的函式：`bind` 用 `drain(..)` 把值搬走，空的 `Vec` 一樣放回 `spare`。
- 出錯就讓那個 `Vec` 直接丟掉：`spare` 少一個沒關係，下次再新建。
- 函式裡面再呼叫（host 的函式呼叫 `Call::apply`、引數裡還有呼叫）會再拿一個，所以 `spare` 是當堆疊用的。它的長度不會超過巢狀的深度，上限是 `max_depth`。

`Interp::apply` 和 `Call::apply` 改成收 `&[Value]`，不先 `to_vec()`：host 的函式直接拿那個 slice；Lisp 的函式由 `bind` 一個一個 clone 進 scope，這是本來就要的。`bind` 改成收 `impl Iterator<Item = Value>` 和個數。

這一步之後，呼叫 host 的函式不配置，呼叫 Lisp 的函式從三次降到兩次（scope 的 `Vec` 和 `Rc<Scope>`）。剩下的兩次留給 D7。

### D3. `bind` 出錯時才取名字

`Arity::check` 拆成兩步：先用已經有的 `allows(count)` 判斷，不行才取名字、組訊息。`Lambda::bind` 和 `run_native` 都這樣用。訊息的文字不變（`tests.rs:182`、`186`、`188` 守著）。

### D4. builtin 裡的配置

- `ordered`：不 collect，直接一對一對比。型別錯誤要和現在一樣：現在是先把每個引數都轉成數字，所以 `(< 1 2 "x")` 是型別錯誤，即使前面已經分得出結果。改寫後要維持這一點：先掃一遍確認都是數字，再比。
- `str`、`join`、`error`：加一個把值的 `display` 寫進現有 `String` 的函式，三個都往同一個 `String` 寫。`Value::display` 留著，給 host 用。
- `length`：用 `iter()` 數，數完確認 `rest()` 是 `nil`，不是就照舊報「expected a list」。
- `map`、`filter`、`reduce`、`find-index`、`apply`：跟著 D2 的 `apply` 改，不再為每一項做一個 `Vec`。

### D5. `Symbol` 當鍵的表不用 SipHash；`mod/name` 在 intern 時拆好

**雜湊。** `value.rs` 加一個十行左右的 `Hasher`，只實作 `write_u32`：把 id 乘上一個奇數常數（`0x9E37_79B9_7F4A_7C15`，和 FxHash 同一個做法）。`Module` 的 `defs`、`exports`、`aliases`、`imported`，以及 `Interp` 的 `globals`、`by_name` 都換成它。

不用恆等雜湊（直接拿 id 當雜湊值）：標準庫的 `HashMap` 拿雜湊值最高的 7 個 bit 當每一格的標記，id 都是小整數，最高的 bit 全是 0，每一格的標記都一樣，查的時候同一組裡的每一格都要再比一次鍵。乘過之後高位才有東西。

這些表的鍵是程式裡寫的名字，不是外面來的資料，不需要 SipHash 防的那種攻擊。

**`mod/name`。** `Symbols` 在 intern 一個名字的時候就看它是不是 `前段/後段`（兩段都不是空的，從第一個 `/` 切，和現在的 `split_once` 一樣），是的話把兩段也 intern，記下兩個 id。`Symbol` 加一個 `qualified()` 回傳這一對。`Interp::qualified` 改用它，不再碰字串。`core` 和 `&` 一樣，在符號表開頭先 intern 好，做成常數 `Symbol::CORE`，比 id 就好。

要守著的邊界：`/`（除法）、`a/`、`/b` 都不是 `mod/name`；`a/b/c` 是模組 `a` 的 `b/c`。這些現在的行為要先用測試釘住，再改。

alias 和 exports 還是每次查，因為它們會變（模組重跑、`import`）。換了雜湊之後這兩次查找很便宜。

### D6. `Error` 放進 `Box`（先量，沒有收益就不做）

`Error` 現在 64 bytes，求值器裡每一層回傳的 `Result<Value>` 和 `Result<Step>` 都跟著是 64 bytes 以上。改成：

```rust
pub struct Error(Box<ErrorData>);

pub struct ErrorData {
    pub kind: ErrorKind,
    pub message: String,
    pub span: Option<Span>,
    pub trace: Vec<Span>,
}
```

加上 `Deref` 和 `DerefMut`，`error.kind`、`error.message` 這些讀法照舊能用。`med` 那一邊只有讀欄位，沒有用 `Error { .. }` 建構或解構的地方（2026-12-16 查過），所以不用改。`med-lisp` 自己的 `Error::new` 是唯一建構的地方。

出錯時多一次配置，這是罕見的路。

這一項的收益是猜的。做法：改完跑 D1 的 bench，`fib` 和 `while` 都沒有快 3% 以上就整個退回去，在這裡記一句「量過，沒有用」。

### D7. 先編譯再執行（做完 M1–M3 再決定）

讀進來的 form 先轉成一棵內部的樹，再執行那棵樹：

- 特殊形式的語法只檢查一次。
- 區域的名字解析成（往外幾層，第幾個），不用一個一個比 `Symbol`。scope 的內容變成 `Vec<Value>`，可以直接用 D2 那個引數的 `Vec`，Lisp 函式的呼叫從兩次配置降到一次。
- 模組和 `core` 的名字，查到之後可以記在節點上。

這是大改動，而且有幾件事不能壞：

- 錯誤的 `span` 和 `trace`：現在是從 `Pair::span` 來的，樹的節點要帶著。
- body 裡的 `def` 會在執行時替目前的 scope 多加一個名字（`define_in`）。要先掃過 body 找出所有的 `def`，替它們留位置；在 `if` 裡面才 `def` 的名字，沒跑到之前要當成沒有定義。
- `quote` 出來的資料還是 cons，`Value` 不變。
- 模組的檔案重跑後，舊的函式要看到新定義的名字：記在節點上的查找結果要能作廢（例如模組記一個版本號）。
- `Lambda` 會活過建立它的 `Interp`，被另一個 `Interp` 呼叫（`module_for`）。記在節點上的東西不能假設還在原來的 `Interp` 裡。
- `Header::read` 不執行任何東西就能讀 `module` form，這條照舊。

所以這一項不排進現在的 milestone 細節：M1–M3 做完、M0 的真實數字也有了之後，如果一次繪製還是太慢，再把這一節展開成自己的規劃（Q2）。

### D8. 資料結構（先看外掛怎麼用）

list 是唯一的容器。`examples/` 裡 `nth` 有 109 處、`append` 有 37 處、`length` 有 97 處，每一個都是 O(n)；放在迴圈裡就是 O(n²)（§2：`append` 累加到 2000 項要 40 ms）。

先不決定加什麼。M4 做的是調查：找出 `examples/` 裡在迴圈或 layout 函式裡用 `nth`、`append`、`length` 的地方，分成「改寫外掛就好」（例如先 `reverse` 再 `cons`、用 `map` 取代 `nth` 加計數器）和「語言缺東西」兩類。第二類有東西才提案（Q4）。

**M4 的清單**（2026-12-16）。找法：讀進每個範例，列出在 `while`、`map`、`filter`、`reduce`、`find-index` 裡面的 `nth`、`append`、`length`、`last`，共 86 處；`nth` 的位置是常數的（`(nth 1 pair)`）不算。剩下的一處一處看。

改寫外掛就好，而且是隨資料變大的 O(n²)，M4 已經改掉：

| 地方 | 原本 | 改成 | n 是 |
|---|---|---|---|
| `tree.mlisp` `tree-rows` | `reduce` 每一項 `append` 到已有的列後面 | 往前 `cons`，最後 `reverse` 一次（`tree-rows-onto`） | 樹上展開的列數 |
| `git.mlisp` `git-tree-level` | `dirs`、`files` 每一項 `append` 一個 | `cons`，跑完 `reverse` | 一層裡改了的檔案數 |
| `git.mlisp` `git-split-rows` | 刪掉、加入的行每行 `append` 到 `removed`、`added` | `cons`，`pair` 開頭 `reverse` | 連續刪掉或加入的行數 |
| `git.mlisp` `git-split-grid` | 每列 `(nth o old-colors)`，`o` 每列加一 | 跟著列往下走的 `old-left`、`new-left` | 並排 diff 的行數 |
| `dired.mlisp` `dired-next-dir` | 每經過一行 `(length entries)` 加 `(nth ...)` | `map` 走一次，記下要的那一行 | 目錄的項目數 |
| `dired.mlisp` `dired-mark-lines` | 每一行 `(length entries)` 加 `(nth ...)` | 先走到游標那一行，再一行一行往下 | 項目數乘上次數 |
| `structural.mlisp` `structural-toggle-all`、`structural-replace-checked` | 每圈 `(length structural-items)`，後者再 `(nth index ...)` | `length` 算一次；`map` 走一次 | 找到的地方數 |

看過、不用改（n 有上限，或迴圈只跑幾圈）：

- `git.mlisp` `git-pad`：字串的 `length`，寬度只有幾個字。
- `git.mlisp` hunk 預覽的 `(length new)`：上限是 `git-hunk-lines`。
- `git.mlisp` `git-read-diffs`、`oil.mlisp` `oil-live`、`dired.mlisp` `dired-learn-from`：`append` 一個短 list 在前面，等於 `cons`。
- `oil.mlisp` `oil-plan`、`which-key.mlisp` `which-key-next`：`reduce` 加 `append`，但 n 是開著的目錄數、按鍵表的數目，都只有幾個。
- `dired.mlisp` `dired-typed`：去掉結尾空行，通常一兩圈。
- 單獨一次的 `(nth 游標那一行 ...)`（`dired-current`、`tree-entry`、`picker`、`structural-go` 等）：一次 O(n)，不在迴圈裡。

「語言缺東西」那一類：沒有。上面每一處都能用 `cons` 加 `reverse`，或用 `map` 走一次取代下標，改完不會更難讀。唯一稍微繞的是 `dired-mark-lines` 要先手寫一個迴圈跳過前面的項目；有 `drop`（或 `nthcdr`）會短一點，但只有這一處，不值得為它加 builtin。

## 4. 影響的檔案

| 檔案 | 改什麼 |
|---|---|
| `crates/med-lisp/examples/bench.rs` | 新檔（D1） |
| `crates/med-lisp/src/eval.rs` | `steps()`；`spare`、`step`、`apply`、`bind`、`run_native`（D2、D3）；各個表的型別、`qualified`（D5） |
| `crates/med-lisp/src/value.rs` | `Arity::check`（D3）；寫進 `String` 的 display（D4）；`Hasher`、`Symbols` 記拆好的名字、`Symbol::CORE`（D5）；`Error`（D6） |
| `crates/med-lisp/src/builtins.rs` | `ordered`、`str`、`join`、`error`、`length`、`map` 那一組（D4） |
| `crates/med-lisp/src/tests.rs` | §5 的測試 |
| `crates/med-lisp/src/lib.rs` | 公開的名字有變的話（`ErrorData`） |
| `crates/med/src/script.rs` | `call_to_draw` 記步數和時間（D1） |
| `crates/med/src/panel.rs`、`user_panel.rs` | 記在哪個面板上、怎麼給人看（D1、Q1） |
| `docs/lisp.md`、`docs/lisp.zh-TW.md` | Q1 決定加指令或函式的話 |

`Call::apply` 的簽名對呼叫的人來說不變（本來就收 `&[Value]`），`med` 裡用到它的地方不用改。

## 5. 測試

現有的測試是底線：每個 milestone 做完，CI 的三項都要過：`cargo fmt --all --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace`。

新加的（都在 `crates/med-lisp/src/tests.rs`）：

1. host 的函式在裡面呼叫 `Call::apply`，被呼叫的函式又呼叫 host 的函式：每一層拿到的引數都對（D2 的 `spare` 沒有拿錯）。
2. 引數求值到一半出錯之後，同一個 `Interp` 再跑別的程式，結果正確（D2）。
3. 引數個數不對的訊息：有名字的函式、沒有名字的 `fn`、host 的函式、`& rest` 的函式（D3；前三個已經有，補第四個）。
4. `(< 1 2 "x")`、`(< 2 1 "x")` 都是型別錯誤；`(<)` 的引數個數錯誤照舊（D4）。
5. `(str)` 是空字串；`(str "a" 1 :k 'sym nil '(1 "b"))` 的結果和現在一樣；`join` 遇到不是 list 的東西照舊報錯（D4）。
6. `(length (cons 1 2))` 報「expected a list, got (1 . 2)」；`(length "字串")` 數的是字元（D4）。reader 不讀 `.`，所以不是完整 list 的東西要用 `cons` 做。
7. `/`、`a/`、`/b`、`a/b/c` 當名字時的行為，改之前先寫下來（D5）。
8. 模組重跑之後不再 export 某個名字，別的模組用 `mod/name` 取它會報「does not export」（D5：alias 和 exports 沒有被記死）。
9. `map`、`filter`、`reduce`、`find-index`、`apply` 傳 Lisp 的函式和 host 的函式各一次（D2、D4）。

效能不寫成測試（機器不同，數字不能比）。每個 milestone 的 commit 訊息附上 bench 前後的數字。

## 6. Milestones

- [x] **M0 量測**：`examples/bench.rs`（D1），項目是 §2 的表；`Interp::steps()`；`call_to_draw` 記每個面板最近一次繪製的步數和時間（給人看的方式照 Q1）。用它實際開 git、dired、tree、which-key 幾個面板，把一次繪製的步數和時間記進 §2。如果真實的數字顯示瓶頸不在求值器（例如大部分時間在 host 的函式裡），在這裡停下來改這份規劃。
  - 結果（2026-12-16）：瓶頸不在求值器（§2 最後一段）。改了這份規劃：M1–M4 照做，理由改成「腳本整體快一些、啟動和 git 分頁的重畫少一到一成半」；D7、Q3 現在就決定不做；M5 只剩再量一次、把數字記下來。
- [x] **M1 呼叫時的配置**：D2、D3、D4。測試 1–6、9。bench 的 `fib`、`while`、`map`、`str` 前後對照。
  - 結果（release，同一台機器，ms）：`fib 25` 55.6 → 38.5；`while` 127.0 → 79.7；`core/` 200.8 → 158.9；6 層 `let` 142.3 → 103.6；尾呼叫 201.8 → 127.0；`map` 一個 `fn` 1.25 → 0.88；`map` host 的函式 0.38 → 0.22；`str` 38.3 → 21.3；面板的列 1.63 → 1.19。`length`、`append`、`nth` 沒變（花在走 list）。
- [x] **M2 名稱查找**：D5。測試 7、8。bench 的 `while`、`core/` 那一項、6 層 `let` 那一項前後對照。
  - 結果（release，ms，M1 → M2）：`while` 79.7 → 62.4；`core/` 158.9 → 69.3；6 層 `let` 103.6 → 73.9；`fib 25` 38.5 → 30.7；尾呼叫 127.0 → 100.6；plist `get` 6 / 20 個鍵 13.6 / 16.1 → 9.5 / 12.3；面板的列 1.19 → 1.05。
- [x] **M3 `Error` 放進 `Box`**：D6。有 3% 就留，沒有就退回並記下來。
  - 結果：留下。各跑五次取中位數（release，ms，M2 → M3）：`fib 25` 29.9 → 28.1（−6%）；`while` 63.0 → 56.0（−11%）。只放進 `Box` 時，6 層 `let` 反而慢了 9%（74.9 → 81.8）；把 `Error::new` 標成 `#[cold]` 之後變成 70.0，整張表一起跑時是 73.9 → 74.0，算沒變。
  - 和 D6 寫的不一樣的地方：`med` 有三處把 `error.message` 搬出來（`plugins/mod.rs` 兩處、`plugins/commands.rs` 一處），`Deref` 搬不出來，所以加了 `Error::into_data()`。
- [x] **M4 調查 list 的用法**：D8。產出是 §3 D8 底下的一張清單，和（有的話）Q4 的提案；順手改掉 `examples/` 裡明顯 O(n²) 的寫法。
  - 結果：清單在 D8 底下；改了 4 個範例裡的 8 個函式。`dired.next_dir`、`prev_dir` 和有次數的 `m` 原本沒有測試，補了一個（舊的 `dired.mlisp` 也通過）。Q4：不加。
- [x] **M5 回頭看**：用 M0 的方法再量一次真實的面板，把前後的數字記進 §2。D7 和 Q3 已經在 M0 之後決定不做（§7）；如果 M1–M3 之後 Lisp 在 git 分頁裡的比例反而變大，再回頭看。
  - 結果：數字在 §2 最後一段。Lisp 的比例變小了（git 分頁的一成七到兩成五），D7、Q3 維持不做。

## 7. 待確認

- **Q1** 一次繪製的步數和時間怎麼給人看？建議：一個 `:lisp-stats` 指令，列出每個面板最近一次繪製的步數和毫秒，不加 Lisp 的函式，平常不顯示。另一個做法是超過某個時間就在訊息裡說一聲，但那會打擾正常使用。
  - **決定**：照建議，M0 做了 `:lisp-stats`（`workspace.lisp_stats`），在一個叫 `lisp stats` 的分頁裡列出表格。
- **Q2** D7 要不要做？建議：M5 再決定。M1–M2 之後如果真實面板一次繪製在 1 ms 以下，就不值得冒那些風險。
  - **決定：不做。** 這個門檻在 M1 之前就已經達到：每幀的 layout 最多 0.06 ms。git 分頁的重畫雖然到 10 ms，Lisp 只占兩成多，D7 再快也省不到 host 那一塊。
- **Q3** 面板的輸入沒變時，要不要重用上次的節點樹，不重跑 layout 的函式？這要先弄清楚 layout 讀了哪些東西（選項、buffer、git 的狀態），才知道什麼時候算「沒變」。建議：等 M0 的數字，值得的話另寫規劃。
  - **決定：不做。** 每幀的 layout 加起來不到 0.1 ms，省下來的不值得「什麼時候算沒變」的風險。真正花時間的 git 分頁本來就只在資料變了時才重畫。
- **Q4** 語言要不要加 vector，或是加一個累加用的 builtin？建議：等 M4 的清單。只有幾處的話改外掛就好。
  - **決定：不加。** M4 的清單裡沒有一處是語言做不到的，全都改外掛就好（D8）。
