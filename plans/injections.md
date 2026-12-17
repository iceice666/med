# Tree-sitter injection 規劃

> 狀態：草案（2026-12-16）。各 milestone 在 §6 的清單中，完成一個勾一個。
> 設計問題 Q1–Q4 已經確認，見 §7；其他決定見 §3。

## 1. 目標與不做的事

**目標**

- 一個檔案裡的另一種語言照它自己的語法上色：Markdown 的程式碼區塊（` ```rust `）、HTML 的 `<script>` 和 `<style>`、Svelte 和 Astro 的各個區塊、Markdown 開頭的 YAML/TOML。
- Markdown 段落裡的強調、行內程式碼、連結有顏色。現在只有標題和清單符號有。
- 可以一層包一層：Markdown 裡的 HTML 區塊裡的 `<script>`。
- 語法樹的其他用途在內嵌的程式碼裡也能用：`af` / `if`、`]f`、`]x` 擴大選取、flash 的 `S`、fold、sticky scroll。
- `gc` 用游標所在那段程式碼的註解符號：Markdown 裡的 Rust 區塊用 `//`。
- 沒有內嵌語言的檔案，速度和行為都不變。

**不做（至少第一版不做）**

- 在背景解析。照舊在 UI 的執行緒上同步解析，用上限擋住太大的情況（D5）。
- 內嵌的程式碼有自己的 tab 寬度、自動補括號、語言伺服器。`buffer-language` 還是檔案的語言。
- structural search 找內嵌的程式碼。它自己另外解析檔案，只認檔案的語言。
- 每個語言各一份的節點名稱表。`FUNCTIONS`、`TYPES` 照舊是全部語言共用的。
- 補上沒有 highlights 的語言（見 §2 最後一點）。那是另一件事。
- `locals` query（照變數的範圍上色）。

## 2. 現況

- 一個 buffer 一棵樹、一種語言。`Syntax`（`syntax.rs:360`）有 `grammar`、`parser`、`tree`、`version`、`reparsed`；`Grammar`（`syntax.rs:284`）只有 `language` 和一個 highlights 的 `query`。`Editor` 有一個 `syntax` 和一個 `lang`（`editor.rs:643`、`634`）。
- 文法的來源有兩個（`load_grammar`，`syntax.rs:289`）：`own_grammar`（`syntax.rs:184`）是 med 自己相依的 17 個；其他的從 gpui-component 的 `LanguageRegistry` 用名稱拿，只取 `config.language` 和 `config.highlights`（`syntax.rs:293`）。
- gpui-component 0.9.1 的 `LanguageConfig` 其實還有 `injections`、`injection_languages`、`locals` 三個欄位，med 沒有拿。它自己附了 markdown、html、rust、javascript（typescript 也用）、zig、php 的 `injections.scm`，elixir、lua、astro、svelte 用文法套件的。
  - markdown 的：`fenced_code_block` 用 info string 當語言；`html_block` 是 html；`minus_metadata` 是 yaml、`plus_metadata` 是 toml；`(inline)` 是 `markdown_inline`，而且是 `injection.combined`。
  - html 的：`script_element` 的 `raw_text` 是 javascript，`style_element` 的是 css。
- med 自己那 17 個裡，套件有匯出 injections query 的是 nix、haskell、elm、dockerfile（`tree-sitter-containerfile`）。
- gpui-component 也有一個做了 injection 的 `SyntaxHighlighter`（有層數、大小、每次 20ms 的上限），Markdown 預覽裡的程式碼區塊就是它上色的。med 的編輯器沒有用它（Q1）。
- 上色（`Syntax::captures`，`syntax.rs:554`）：對畫面上的行跑 highlights query，給回 `Capture { range, index }`，`range` 是 byte，`index` 是這個文法的 query 裡第幾個 capture 名稱。排序是開頭在前、外層在前，後畫的蓋掉先畫的。沒有快取，每次畫都重跑。
- `Editor::layout_frame`（`editor.rs:6695` 一帶）每一幀用 `capture_names()` 做出一個照 `index` 查的樣式表，語言伺服器的 semantic token 接在這個表後面。所以 `index` 現在是「一個文法裡的編號」。
- 重新解析（`Syntax::update`，`syntax.rs:524`）：對每個 `Edit` 做 `tree.edit`，再用舊的樹增量解析。同步、在 UI 的執行緒上、沒有時間或大小的上限。`after_change`（`editor.rs:4125`）每次編輯都呼叫。
- Markdown 現在的樣子：只解析 block 的文法。程式碼區塊整塊是 `text.literal`，裡面的 `code_fence_content` 被標成 `@none`，所以程式碼沒有任何語法顏色。inline 的文法（`markdown_inline`）從來沒有被解析，所以段落裡的強調、行內程式碼、連結都沒有顏色。HTML 區塊也沒有。
- 用到樹的其他地方都是拿那一棵樹：
  - 文字物件和移動：`impl med_vim::SyntaxTree for Syntax`（`syntax.rs:831`），三個函式 `object`、`enclosing`、`neighbor`（trait 在 `med-vim/src/vim.rs:172`）。
  - fold：`Syntax::folds`（`syntax.rs:628`），走整棵樹。
  - sticky scroll：`Syntax::scopes`（`syntax.rs:589`）。
  - Lisp 的 `(highlight text language)`（`script.rs:3008`）：建一個暫時的 `Syntax` 再 `captures`。
- 不用樹的：`gc` 用 `Lang.line_comment`（`vim.rs:3532`），一個 buffer 一個值；縮排看上一行最後一個字元。
- structural search（`structural.rs`）自己另外解析，不碰 `Syntax`。
- tree-sitter 是 0.26.13，而且要跟 gpui-component 的文法用的版本一樣（`crates/med/Cargo.toml` 的註解）。
- 測試的寫法（`syntax.rs:914` 的 `names_at`、`1030` 的 `painted`）：給一段文字和裡面的一小段，問它被標成什麼。`every_language_has_a_working_grammar`（`syntax.rs:942`）走過 `LANGS` 的每一個。
- 順便發現的：gpui-component 給 swift、csharp、graphql、proto、cmake 的 highlights 是空字串，med 編出一個什麼都不符合的 query，所以這五種語言現在應該完全沒有顏色。這是讀程式碼得到的結論，還沒有實際開檔案確認，也不在這份規劃裡修。

## 3. 設計決定

### D1. `Syntax` 多一串 layer

不換掉 med 自己的 `Syntax`（Q1），在它上面加：

```rust
struct Grammar {
    language: tree_sitter::Language,
    query: Query,
    /// 這個語言裡哪些地方是別的語言。
    injections: Option<Query>,
}

/// 內嵌在別的語言裡的一段（或幾段）程式碼，有它自己的樹。
struct Layer {
    grammar: Arc<Grammar>,
    /// 語言的名稱，給 `language_at` 用；不是 med 認得的檔案語言時是 None。
    lang: Option<&'static LangInfo>,
    parser: Parser,
    tree: Tree,
    /// 它在檔案裡佔的範圍，照順序。combined 的有好幾段。
    ranges: Vec<tree_sitter::Range>,
    /// 在哪一層裡面：0 是直接在檔案的語言裡。
    depth: u8,
    /// 它是從上一層的哪個 layer 找出來的（None 是從主要的樹）。
    parent: Option<usize>,
}

pub struct Syntax {
    // 現有的欄位…
    layers: Vec<Layer>,
    /// 每個用到的文法的 capture 名稱接在一起（D3）。
    names: Vec<&'static str>,
}
```

`layers` 照 `ranges` 的開頭排，同一個地方外層在前。

### D2. 找出內嵌的地方

每次主要的樹解析完，對它跑 `injections` query。照 tree-sitter 的慣例讀：

- `@injection.content`：內容的節點。
- 語言：`@injection.language` 節點的文字，或 pattern 上的 `(#set! injection.language "x")`。
- `(#set! injection.combined)`：這個 pattern 找到的所有內容接成一個 layer，用 `set_included_ranges` 一次解析。Markdown 的 inline 是這樣：整個檔案的段落是一個 `markdown_inline` 的 layer。
- `(#set! injection.include-children)`：內容包括節點的子節點。沒有的話，子節點佔的地方要從範圍裡挖掉。
- 內容是空的就跳過。

語言的名稱怎麼找到文法，依序：

1. 轉成小寫，去掉頭尾的空白；Markdown 的 info string 只取第一個詞（` ```rust,ignore ` 是 `rust`）。
2. `lang_named`（包括 `deflanguage` 定義的）。
3. 當成副檔名：`lang_for_path("x.<名稱>")`。所以 `rs`、`py`、`js`、`ts`、`sh`、`yml`、`md` 不用另外列表。
4. 一小張別名表給剩下的：`shell`、`zsh`、`console` 是 bash，`c++` 是 cpp，`jsonc` 是 json，`golang` 是 go，`viml` 沒有。
5. 直接用名稱問 `LanguageRegistry`：`markdown_inline` 這種不是檔案語言的文法走這裡。
6. 都找不到：沒有 layer，那一段照舊。

每個新的 layer 解析完之後，如果它的文法也有 `injections`，就對它的樹再跑一次，最多三層（`depth` 0、1、2）。

### D3. 上色

- `captures(buf, range)` 除了主要的樹，也對範圍碰到的每個 layer 跑它自己的 highlights query。
- `Capture.index` 改成編在 `Syntax.names` 裡的編號：每個用到的文法各佔一段，文法第一次被用到時把它的 capture 名稱接到 `names` 後面。`capture_names()` 給回 `names`。`Editor::layout_frame` 每一幀都是從 `capture_names()` 重做樣式表、semantic token 接在後面，所以它那邊不用改。
- 排序多一個最前面的鍵：`depth`。外層的先畫，內嵌的後畫蓋上去。所以 Markdown 的 `text.literal` 在底下，Rust 的顏色在上面；內嵌的程式碼沒有標到的地方（空白、沒有 capture 的符號）露出外層的樣式。
- `@none` 照舊沒有樣式。
- layer 的 capture 只取落在它的 `ranges` 裡面的。

### D4. 編輯之後

`Syntax::update` 裡，主要的樹增量解析完之後：

1. 每個 layer 的樹也做同樣的 `tree.edit`，它的 `ranges` 用 `Edit` 移到新的位置。
2. 對主要的樹重跑 injections query，得到新的一組（語言、範圍）。
3. 跟舊的 layer 配對：語言一樣、而且移過之後的範圍有重疊的，就是同一個。配到的用舊的樹增量解析（範圍換成新的）；沒配到的舊 layer 丟掉；沒配到的新範圍從頭解析。
4. 內嵌的 layer 再照 D2 往下一層做同樣的事。

沒有 `injections` 的文法在第 2 步就結束，跟現在一樣快。

`ensure_current`（整個重新解析）也把 layer 全部重做。

第 2 步是對整棵樹跑 query。之後可以只看 `changed_ranges`，但第一版先量再說（M2）。

### D5. 上限

同步解析，所以要有上限，超過的部分就不當成內嵌（照舊沒有顏色），而且不報錯：

| 上限 | 值 |
| --- | --- |
| 一個 buffer 的 layer 數 | 512 |
| 一個 layer 的大小 | 512 KiB |
| 層數 | 3 |
| 語言名稱的長度 | 64 byte |
| 每個段落一個的小 layer（M3 加的） | 一棵樹 4096 |

值是照 gpui-component 的 `SyntaxHighlighter` 訂的。超過 layer 數時，留下檔案前面的。

M2 要量：med 自己的 `README.md`、`CHANGELOG.md`、`docs/lisp.md`，以及一個做出來的一萬行、五百個程式碼區塊的 Markdown，每打一個字 `update` 花多久。目標是跟現在同一個檔案比，多出來的時間在 1ms 以內；做不到就先做第 2 步的 `changed_ranges`。

### D6. 語法樹的其他用途

一個共用的函式：

```rust
/// 包含這個 byte 的樹，最裡面的在前，最後是主要的樹。
fn trees_at(&self, byte: usize) -> impl Iterator<Item = (&Tree, Option<&Layer>)>;
/// 這個 byte 所在的語言：最裡面那個 med 認得的 layer 的，沒有就是檔案的。
pub fn language_at(&self, byte: usize) -> Option<&'static LangInfo>;
```

- **文字物件**（`object`）：先在最裡面的樹找；找不到（程式碼區塊裡游標不在任何函式裡）就往外一層找。
- **擴大選取**（`enclosing`，`]x` 和 flash 的 `S`）：最裡面的樹裡包住選取的節點，由小到大；到了那棵樹的根之後，接著是外層的樹裡包住這個 layer 的節點。所以在 Markdown 的 Rust 區塊裡一路擴大是：運算式、敘述、函式、整段程式碼、程式碼區塊、章節。
- **下一個、上一個**（`neighbor`，`]f` `[f` `]t` `]a` `]c`）：主要的樹和每個 layer 裡的都算，照位置排在一起。
- **fold**：主要的樹的，加上每個 layer 裡的（除了 combined 的 layer，它的節點跨好幾段，折起來沒有意義）。同一行開頭的只留最外面的，跟現在的規則一樣。
- **sticky scroll**（`scopes`）：最裡面的樹裡的範圍，再接外層的。Svelte 的 `<script>` 裡的函式會停在上面。
- **`gc`**：`med_vim::SyntaxTree` 多一個函式 `fn line_comment_at(&mut self, buf: &Buffer, pos: usize) -> Option<String>`，由 `language_at` 的 `line_comment` 回答。`toggle_comment` 先問它（用範圍第一行第一個不是空白的位置），沒有 layer 時用 `Lang.line_comment`。範圍跨了兩種語言時用第一行的。
- **Lisp**：新的 `(language-at [line column])`，給那個位置的語言名稱，沒給位置就是游標；沒有內嵌時跟 `(buffer-language)` 一樣。`(highlight text language)` 用的是 `Syntax::new`，所以自動就有內嵌的顏色，git 分頁裡 Markdown 的 diff 也會有。

### D7. 開哪些語言

`injections` 的來源：

- 從 gpui-component 拿的文法：`config.injections`（不是空字串時）。
- `own_grammar` 的：套件有匯出的就用（nix、haskell、elm、dockerfile）。

不是每一個都值得開。M1 先只開 **markdown** 和 **html**，M3 開 **svelte**、**astro**、**php**。其他的（rust、javascript、typescript、zig、lua、elixir、nix、haskell、elm、dockerfile）在 M5 一個一個看它的 query 實際上內嵌了什麼再決定（Q2）：例如 rust 的可能是把巨集的引數再當成 Rust 解析，一個檔案有幾百個巨集呼叫時會撞到 layer 數的上限。

開或不開寫在 `Grammar` 載入的地方：一張「這些語言用它的 injections」的清單。

新的選項 `injections`（預設 `true`，分頁可以有自己的）：`false` 時完全不找內嵌，跟現在一樣。

## 4. 影響的檔案

| 檔案 | 改什麼 |
| --- | --- |
| `crates/med/src/syntax.rs` | `Grammar.injections`；`Layer`；找內嵌和語言名稱（D2）；`captures` 和 `names`（D3）；`update`、`ensure_current`（D4）；上限（D5）；`trees_at`、`language_at`；`object`、`enclosing`、`neighbor`、`folds`、`scopes`、`line_comment_at`（D6）；開哪些語言的清單（D7）；測試 |
| `crates/med-vim/src/vim.rs` | `SyntaxTree::line_comment_at`；`toggle_comment` 先問它 |
| `crates/med/src/editor.rs` | `injections` 選項關掉時建不找內嵌的 `Syntax`；選項改了之後重建 |
| `crates/med/src/script.rs` | `injections` 選項（`set-option`、`set-buffer-option`）；`(language-at)` |
| `crates/med/src/lib.rs` | `Settings.injections` |
| `crates/med/src/tests.rs` | 見 §5 |
| `docs/keys.md`、`docs/lisp.md`（含 zh-TW）、兩份 README | 選項、`language-at`、內嵌的程式碼裡文字物件和 `gc` 怎麼算 |

`med-core` 不動。不加新的相依套件。

## 5. 測試

`syntax.rs`，照 `names_at` 和 `painted` 的寫法：

1. Markdown 的 ` ```rust ` 區塊裡 `fn` 是 `keyword`；` ```rs `、` ```rust,ignore `、` ```Rust ` 也是；` ```nope ` 和沒有 info string 的照舊沒有顏色、不出錯。
2. HTML 的 `<script>` 裡 `const` 是 `keyword`，`<style>` 裡的屬性名稱有它的 capture。
3. Markdown 段落裡的 `*強調*`、`` `code` ``、`[連結](url)` 各有 inline 文法的 capture；跨好幾個段落也對（combined）。
4. Markdown 開頭的 `---` YAML 區塊裡的鍵有顏色。
5. 一層包一層：Markdown 的 HTML 區塊裡的 `<script>` 裡的 `const`。第四層不解析。
6. 外層的樣式在底下：程式碼區塊裡沒有 capture 的地方是 `text.literal`；圍欄的符號還是 `punctuation.delimiter`。
7. 編輯之後：在程式碼區塊裡打字，顏色跟著；把 ` ```rust ` 改成 ` ```python `，區塊換一種語言；刪掉結尾的圍欄，後面的文字變成程式碼；在區塊上面加十行，區塊裡的顏色位置還是對的。每一步都跟「同樣的文字從頭建一個 `Syntax`」的結果比，要一模一樣。
8. 多 byte 的文字：程式碼區塊前面和裡面都有中文字時，範圍還是對的。
9. 上限：513 個程式碼區塊時前 512 個有 layer；一個超過 512 KiB 的區塊沒有 layer；都不 panic。
10. `language_at`：區塊裡是 `rust`，外面是 `markdown`，圍欄那一行是 `markdown`。
11. `object`：Markdown 的 Rust 區塊裡 `af` 是那個函式；游標在區塊裡但不在函式裡時找不到（不會選到整份文件）。
12. `enclosing`：從區塊裡的識別字一路擴大，會經過函式、`code_fence_content`、`fenced_code_block`、`section`。
13. `neighbor`：`]f` 從文件開頭依序走到每個區塊裡的函式。
14. `folds`：HTML 的 `<script>` 裡的函式可以折；Markdown 的 inline layer 沒有多出 fold。
15. `scopes`：Svelte 的 `<script>` 裡，函式的第一行在範圍裡。
16. `every_language_has_a_working_grammar` 照常通過；另外一個新的測試走過 D7 清單裡的每個語言，確認它的 injections query 編得過。
17. 沒有 injections 的語言（rust 在 M1 時）：`layers` 是空的，`captures` 的結果跟改之前一樣。

`med-vim/src/tests.rs`：

18. `toggle_comment` 在 `line_comment_at` 給 `//` 時用 `//`，給 `None` 時用 `Lang.line_comment`。

`crates/med/src/tests.rs`：

19. Markdown 檔案裡，游標在 Rust 區塊，`gcc` 加上 `// `；在區塊外面，Markdown 沒有行註解，`gcc` 照舊什麼都不做。
20. `(language-at)` 在區塊裡是 `"rust"`，`(buffer-language)` 還是 `"markdown"`。
21. `(set-buffer-option 'injections false)` 之後區塊裡沒有 Rust 的顏色，設回來又有。
22. `(highlight "```rust\nfn a() {}\n```" "markdown")` 的結果裡 `fn` 有顏色。

另外在真的 GUI 裡看一次：med 自己的 `README.md` 和 `docs/lisp.md`（很多程式碼區塊）捲動和打字順不順；一個有 `<script>` 和 `<style>` 的 HTML；一個 Svelte 檔案；深色和淺色的佈景主題下，程式碼區塊的底色和文字顏色疊起來好不好讀。

## 6. Milestones

- [x] **M1 找出內嵌並上色**：`Grammar.injections`、`Layer`、D2（不含 combined 和多層）、D3。只開 markdown 和 html。編輯之後先整個重做 layer（不增量）。測試 1、2、6、8、10、17。做完這一步，Markdown 的程式碼區塊和 HTML 的 script、style 就有顏色了。（2026-12-17 完成）
  - 跟上面寫的不一樣的地方：
    - **挖掉的只有有名稱的子節點**（D2 的 `include-children`）。Markdown 的文法把程式碼內容裡的每個標點都當成一個沒有名稱的子節點，全部挖掉的話 Rust 會被切成碎片、解析不出來。有名稱的子節點是引言和清單裡每一行開頭的 `block_continuation`，這個才要挖掉。Neovim 也是這樣做。挖完之後相鄰的範圍接成一段。
    - **`Grammar` 不放在 `Arc` 裡**，載入一次就一直留著（`&'static Grammar`）。`Layer` 沒有自己的 `parser`，`Syntax` 有一個給所有 layer 共用的；`Layer` 也還沒有 `parent`（多層是 M3）。`Layer.lang` 和 `language_at` 給的都不是 `Option`：M1 的 layer 一定是 med 認得的語言，M3 加 `markdown_inline` 時再改。
    - **`names` 的編號**：`Layer.base` 記這個文法的名稱在 `names` 裡從哪裡開始。一個文法用過之後，它的名稱就一直留在 `names` 裡（區塊刪掉也不拿掉），所以編號不會變。
    - **測試 6**：程式碼區塊裡沒有 Rust capture 的地方，最上面的是 Markdown 自己的 `@none`（蓋在 `text.literal` 上面），所以編輯器裡是一般文字的顏色，跟以前一樣。測試確認的是順序：`text.literal`、`none`、`keyword`。
    - **語言名稱**：`deflanguage` 定義的語言還找不到。它們存在 `lsp_config` 的 global 裡，`Syntax` 拿不到；之後要有人把查名稱的函式傳進來。D2 的第 5 步（直接問 `LanguageRegistry`）留到 M3。語言名稱的 64 byte 上限已經有了（讀 `@injection.language` 的文字時）。
    - **順便就有的**：Markdown 開頭的 YAML（`---`）、TOML（`+++`）和 HTML 區塊不是 combined，所以現在就有 layer 和顏色（用暫時的測試看過），但還沒有留下來的測試（測試 4、5 在 M3）。HTML 區塊裡的 `<script>` 還沒有（多層）。
    - 兩個 pattern 找到同一段文字時，留下開頭在前面的那一個。
  - 還沒做：在 GUI 裡看（M5）。沒有正式量速度（M2）；debug 版粗略看了一下，`docs/keys.md` 每打一個字多大約 1ms，大部分是對整棵樹跑 injections query。
  - 發現的事：med 自己的文件有 73 個 ` ```lisp ` 區塊，但 med 沒有叫 `lisp` 的語言（只有 `mlisp`），所以這些區塊現在還是沒有顏色。要不要把 `lisp` 當成 `mlisp` 還沒決定。
- [x] **M2 增量和上限**：D4、D5，以及 D5 說的量測，把數字記在這份文件裡。測試 7、9。（2026-12-17 完成）
  - 量測（`cargo test -p med --lib measure_layers -- --ignored --nocapture`，dev profile：med 是 `opt-level = 1`，tree-sitter 和文法是 2；M 系列的 Mac）。每個位置連打 200 個字，取 `update` 的中位數；「沒有」是同一個檔案不找內嵌：

    | 檔案 | layer | 在段落裡打字 | 沒有 | 在程式碼裡打字 | 沒有 |
    | --- | --- | --- | --- | --- | --- |
    | `README.md`（262 行） | 6 | 82µs | 77µs | 85µs | 78µs |
    | `CHANGELOG.md`（362 行） | 0 | 40µs | 35µs | | |
    | `docs/lisp.md`（868 行） | 1 | 277µs | 269µs | 262µs | 252µs |
    | 一萬行、500 個 Rust 區塊 | 500 | 437µs | 308µs | 422µs | 307µs |
    | 12052 行、600 個區塊（超過上限） | 512 | 463µs | 357µs | 492µs | 351µs |

    多出來的時間：med 自己的檔案 10µs 以內，一萬行的 0.13ms，都在 1ms 的目標裡。
  - 跟上面寫的不一樣的地方：
    - **D4 第 2 步只對有變的地方跑 query**，不是整棵樹。先照計畫做了整棵樹的版本來量：一萬行的檔案每個字多 17ms，`CHANGELOG.md`（沒有任何 layer）也多 0.3ms，所以直接做了。「有變的地方」是 `old.changed_ranges(new)` 加上每個 edit 的範圍，前後各多一個 byte。新的樹和舊的樹（已經 `tree.edit` 過）都對這些地方跑一次 query：舊的樹找到的 match 的 layer 不留，新的樹找到的是新的 layer，其他的 layer 原封不動。這樣不用知道一個 match 的根節點在哪裡。
    - **沒被編輯碰到、範圍也沒變的 layer 不重新解析**，直接用 `tree.edit` 移過的樹。被碰到的用舊的樹增量解析。「碰到」是 edit 在 layer 的內容節點裡面或貼著它。
    - **`Layer` 多了 `pattern`、`content`、`touched`**：哪個 pattern 找到的、內容節點的範圍（用來認出舊的樹裡的同一個 match）、有沒有被編輯碰到。
    - **兩個例外要對整棵樹重跑**，各用一個旗標記著：`whole` 是兩個 pattern 找到同一段文字的時候（留哪一個要看全部的 match）；`cut` 是超過 512 個的時候（最後一個 layer 之後還有什麼不知道）。`cut` 的時候，如果有變的地方加上留下來的還是有 512 個、而且都不比原本最後一個 layer 後面，就不用重跑；所以超過上限的檔案平常打字也是快的（上表最後一列），只有 layer 變少時才重跑一次。
    - **上限裡的「層數 3」還沒有**：M1、M2 只有一層，M3 做多層時加。「一個 layer 的大小」算的是內容節點的大小。
  - 發現的事：
    - 在 Rust 裡把一個關鍵字打壞（`fn` 變成 `fxn`），13 行的程式碼每個字要 1.1ms。一個單獨的 13 行 `.rs` 檔案也是 1.1ms，所以這是 Rust 文法錯誤復原的時間，不是 layer 多出來的。
    - 上表的「最多」（沒有列出來）在一萬行的檔案是 33ms，有沒有 layer 都一樣：是建好之後第一次增量解析主要的樹。
  - 測試：`layers_follow_edits`（測試 7，每一步都跟從頭建的比）、`layers_are_as_new_after_many_edits`（300 次隨機的小編輯，Markdown 和 HTML 各一次，每一步都比）、`one_text_has_one_layer`（`whole`）、`layers_have_their_limits`（測試 9，加上超過上限時的編輯）。
- [x] **M3 combined 和多層**：Markdown 的 inline、開頭的 YAML/TOML、HTML 區塊再往下。開 svelte、astro、php。測試 3、4、5。（2026-12-17 完成）
  - 量測（跟 M2 同樣的方法）。現在每個段落有一個 inline 的 layer，所以 layer 多很多：

    | 檔案 | layer | 在段落裡打字 | 沒有 | 在程式碼裡打字 | 沒有 |
    | --- | --- | --- | --- | --- | --- |
    | `README.md`（262 行） | 58 | 126µs | 63µs | 91µs | 72µs |
    | `CHANGELOG.md`（362 行） | 267 | 84µs | 29µs | | |
    | `docs/lisp.md`（868 行） | 99 | 354µs | 242µs | 277µs | 245µs |
    | 一萬行、500 個 Rust 區塊 | 1500 | 540µs | 245µs | 522µs | 241µs |
    | 12052 行、600 個區塊 | 1718 | 585µs | 284µs | 590µs | 284µs |
    | 5000 個段落（一萬行） | 4096 | 14.2ms | 12.0ms | | |

    多出來的時間：med 自己的檔案 0.11ms 以內，一萬行的 0.3ms，在 1ms 的目標裡。最後一列超過了（多 2.2ms），但那個檔案不找內嵌本來就要 12ms：5000 個段落平平地排在一個 section 裡，Markdown 的 block 文法每個字都重新解析一大片，有變的範圍也就很大。
  - 跟上面寫的不一樣的地方：
    - **Markdown 的 inline 不是一個 combined 的 layer，是每個段落一個 layer**（`EACH`、`Pattern::each`）。先照計畫做成一個 layer，量出來在 `README.md` 的段落裡每打一個字要 3.8ms。原因是 `markdown_inline` 這個文法從舊的樹重新解析時什麼都不沿用：8KB 的文字，從頭解析 3.9ms，給它舊的樹也是 4.0ms。就我記得的，Neovim 和 Zed 的 query 沒有把它寫成 combined（這一點這次沒有查證），是 gpui-component 的 query 這樣寫。這種 layer 另外算，一棵樹最多 4096 個（`MAX_EACH`），不佔 512 個的額度，所以段落不會把程式碼區塊的額度用掉。
    - **layer 是一層包一層存的**：`Layers { single, each, combined, whole, cut, cut_each }`，每個 `Layer` 有自己的 `inner: Layers`。沒有 D1 寫的 `parent` 編號。`Layer.lang` 是 `Option`（`markdown_inline` 不是檔案的語言），`language_at` 給最裡面那個 med 認得的語言。
    - **真正 combined 的**（PHP 的 HTML、Svelte 和 Astro 的各個 pattern）：一個 pattern 找到的、同一種語言的全部內容是一個 layer，`contents` 記每一個內容節點和它的範圍。編輯之後每個內容各自移動、各自記有沒有被碰到，所以還是只對有變的地方跑 query。內容加起來超過 512 KiB 時 layer 留著但沒有樹（`tree: None`），之後變短了再解析。
    - **512 個的上限怎麼算**：一棵樹自己的單獨 layer 最多 512 個（M2 的做法）；layer 裡面的 layer 用剩下的額度（512 減掉最外層的），照文件裡的順序，超過的拿掉（`Layers::trim`）。拿掉過的時候記在 `Syntax::over`，下一次編輯就把 layer 裡面的 layer 全部重找。combined 的和每個段落一個的不算在 512 裡。
    - **有文字 predicate 的 injections query 每次都對整棵樹跑**（`Injections::plain`）：舊的樹配上新的文字，`#eq?` 這種 predicate 的結果不能信。現在開的五個 query 都沒有這種 predicate。
    - **D2 的第 5 步做了**（`grammar_named`）：med 不認得的名稱直接問 `LanguageRegistry`，找到的文法留著，找不到的不記（名稱是從文字裡來的）。
    - **留下來的 layer 不重建**：M2 是把每個留下來的 layer 抄成 `Found` 再建一次，1500 個 layer 時太慢，改成直接搬過去，新的再照位置插進去（`Syntax::class`）。
    - 內嵌的顏色照 `depth` 一層一層蓋上去；`captures` 只看畫面那一段碰得到的 layer（二分搜尋）。
  - 發現的事：
    - PHP 的 heredoc（`<<<SQL`）有 layer 但裡面是空的：query 沒有寫 `include-children`，而 `heredoc_body` 的文字全在它的子節點 `string_content` 裡，挖掉之後只剩換行。`phpdoc` 沒有文法，所以 PHP 的註解照舊。
    - Svelte 的 `<script>`、`{運算式}`、`<style>` 各是一個 pattern，所以是三個 layer：全部的運算式接在一起當成一份 TypeScript。Astro 是五個。
    - Markdown 開頭的 `---` 和 `+++` 是 `minus_metadata` 和 `plus_metadata`，M1 就有 layer 了，這次補上測試。
  - 測試：`marks_in_markdown_text_are_highlighted`（測試 3）、`what_starts_a_markdown_file_is_highlighted`（測試 4）、`code_in_code_is_highlighted`（測試 5，含第四層不解析）、`svelte_astro_and_php_have_their_code_highlighted`、`layers_in_layers_have_their_limit`、`text_too_long_for_one_layer_has_none`、`the_first_paragraphs_have_layers`。`layers_are_as_new_after_many_edits` 現在是 Markdown、HTML、Svelte、Astro、PHP 各 300 次隨機編輯。
- [x] **M4 其他用途**：D6 全部。測試 11–15、18、19、20、22。（2026-12-17 完成）
  - 做了的：`trees_at`（包含某個 byte 的樹，最裡面的在前）和 `trees`（主要的樹加上每個 med 認得語言的 layer 的樹）。`object`、`enclosing`、`scopes` 用前者，`neighbor`、`folds` 用後者。`SyntaxTree::line_comment_at`；Lisp 的 `(language-at [line column])`。
  - 跟上面寫的不一樣的地方：
    - **`line_comment_at` 給的是 `Option<Option<String>>`**，不是 `Option<String>`。`None` 是「這裡是檔案自己的語言，用 `Lang.line_comment`」；`Some(None)` 是「這裡是另一種語言，而它沒有行註解」。不分開的話，PHP 檔案裡的 HTML、HTML 裡的 `<style>` 按 `gcc` 會加上外層語言的 `//`。
    - **combined 的 layer 也可以折，但只折落在同一段內容裡的節點**。D6 寫的是 combined 的整個不算，這樣 Svelte 和 Astro 的 `<script>` 裡的函式都不能折（它們的 pattern 全是 combined）。從一段跨到下一段的節點還是不折：PHP 檔案裡包住 `<?php ?>` 的 `<div>`。
    - **`gq` 也用游標所在程式碼的註解符號**（跟 `gc` 同一個函式 `line_comment`），所以 Markdown 的 Rust 區塊裡重排 `//` 註解會保留開頭。D6 只寫了 `gc`。
    - **`markdown_inline` 的 layer 不參與 `neighbor` 和 `folds`**（`Layers::code` 只拿 `lang` 不是 `None` 的）：段落裡沒有函式、型別、註解，而一個檔案最多有 4096 個這種 layer。`object`、`enclosing`、`scopes` 還是會看它（只看游標所在的那一個）：在段落的 `*強調*` 裡按 `]x` 會先選到 `*強調*` 整個（含兩邊的符號），再來是整個段落。
    - `(language-at)` 只給一個引數時是錯誤；位置超出文字時取最近的位置（跟 `set-cursor` 一樣）。它會先讓樹跟上文字（`Syntax::language_now_at`），所以程式改了文字之後馬上問也對。
    - `docs/lisp.md` 和 `docs/lisp.zh-TW.md` 的 `(language-at)` 那一列這次就加了；`docs/keys.md` 和 README 留給 M5。
  - 確認過的行為：
    - `enclosing` 在 Markdown 的 Rust 區塊裡從名稱一路擴大：名稱、運算式、函式的 body、函式、整段程式碼、程式碼區塊、章節。選取從程式碼裡跨到外面的文字時，直接用外層的樹。
    - 文字物件在最裡面的樹找不到時往外找（Q3）：PHP 函式裡的 HTML 上按 `af` 是那個 PHP 函式。區塊裡不在函式裡的地方、Markdown 的段落裡，`af` 找不到，不會選到整份文件。
    - sticky scroll 的順序是外層的在前：Markdown 的章節，再來是區塊裡的函式。
    - `(highlight text "markdown")` 本來就用 `Syntax::new`，不用改就有內嵌的顏色。
  - 測試：`syntax.rs` 的 `text_objects_are_found_in_code_of_other_languages`（11）、`a_selection_grows_from_code_to_the_text_around_it`（12）、`the_next_function_can_be_in_code_of_another_language`（13）、`code_of_other_languages_can_be_folded`（14）、`a_line_is_in_the_scopes_of_code_of_other_languages`（15）、`code_of_other_languages_has_its_own_comments`；`med-vim` 的 `comments_are_those_of_the_language_of_the_code`（18）；`tests.rs` 的 `code_in_a_file_is_of_its_own_language`（19、20、22）。
- [x] **M5 其他語言、選項、文件**：D7 剩下的語言一個一個決定（Q2）；`injections` 選項；`docs/` 和 README 的兩個語言版本；§5 最後一段的 GUI 實測。測試 16、21。（2026-12-17 完成）
  - 每個語言的決定（Q2）。看的是 query 實際的內容，和 med 有沒有它指到的文法：

    | 語言 | query 內嵌什麼 | 決定 |
    | --- | --- | --- |
    | javascript、typescript | `/** */` 註解 → `jsdoc`；`css`、`sql`、`gql`、`graphql`、`json`、`yaml`、`js`、`ts` 的樣板字串；regex（med 沒有文法） | 開 |
    | tsx | gpui-component 沒有給它 query | 開，借用 typescript 的（節點名稱一樣） |
    | nix | `*Phase`、`*Hook`、`*Script`、`writeShellScript`、`runCommand` 之類的字串 → bash；前面有註解的字串用註解當語言名稱 | 開 |
    | dockerfile | `RUN` 的指令和 heredoc → bash；`COPY <<EOF /a.json` 依副檔名 | 開 |
    | haskell | quasiquote：quoter 的名稱當語言，另外有 `hamlet` → html、`aesonQQ` → json 等 | 開 |
    | elm | `[glsl\|…\|]` → glsl | 開 |
    | lua | `ffi.cdef[[…]]` → c | 開 |
    | rust | 巨集的 token tree 再當成 Rust | **不開**。一個檔案的巨集比 512 個 layer 多（`tests.rs` 有幾千個 `assert_eq!`），前面的巨集有顏色、後面的沒有；巨集裡的巨集是同一段文字被找到兩次，每次編輯都要查整棵樹 |
    | zig、vhdl | 註解 → `comment` 文法 | **不開**。med 沒有這個文法，開了什麼都不會發生 |
    | elixir | sigil：`~H` → heex、`~r` → regex、`~VUE` → vue，另外有 SQL、MD、PY、JS | **不開**。主要的三個 med 都沒有文法；而且全部寫成 combined，檔案裡所有 `~SQL` 會接成一份 |
  - 跟上面寫的不一樣的地方：
    - **有文字 predicate 的 query 也只查有變的地方**。M3 是整棵樹重查（`Injections::plain`），但新開的 query 幾乎都有 `#eq?` 或 `#match?`。現在另外編一份拿掉 predicate 的 query（`Injections::bare`、`without_predicates`），只用來問舊的樹「有變的地方原本可能有哪些內嵌」：它找到的比實際多，多拿掉的 layer 會被新的樹的 query 找回來。`plain` 拿掉了。
    - **`markdown_inline` 一律從頭解析，不給舊的樹**（`Grammar::anew`）。這是 M3 就有的問題，M5 加了新的隨機編輯片段才撞到：給了舊的樹，這個文法有時會漏掉一個強調。M3 已經量過它從舊的樹解析不會比較快。
    - **語言名稱取第一個有字母或數字的字**，去掉頭尾的符號：`/* python */`（Nix 的註解）和 `{.python}`（Pandoc）是 `python`。原本只取第一個空白前的字。
    - **`lisp` 不當成 `mlisp`**。M5 先做成了當成 `mlisp`，同一天依決定拿掉：` ```lisp ` 區塊跟 med 沒有文法的其他語言一樣，沒有顏色。要有顏色的區塊寫 ` ```mlisp `。
    - 選項在三個地方生效：畫面重畫、按鍵交給 vim 引擎之前、`(language-at)`。所以 `set-option` 之後不用等重畫，下一個按鍵就照新的值。開檔時依選項決定要不要找（`Syntax::new_with`），關著的時候不會先找再丟掉。
    - 隨機編輯的測試：有語法錯誤的樹，tree-sitter 從舊的樹解析和從頭解析可以得到不同的結果（它自己的 fuzz 也只在把編輯還原之後才比）。所以先嚴格比，不一樣時只接受差異都在有錯誤的樹裡，而且一個檔案 300 步裡最多 9 步。現在 11 個檔案 3300 步裡只有 1 步走到這裡。
  - 量測（新增的兩個檔案，方法同前）：

    | 檔案 | layer | 位置 | 有 | 沒有 |
    | --- | --- | --- | --- | --- |
    | 400 個函式的 JS（4000 行，JSDoc 加 css 樣板，超過 512 個） | 512 | 註解裡 | 218µs | 98µs |
    | | | 程式碼裡 | 198µs | 98µs |
    | 300 個 package 的 Nix（2103 行，300 段 `buildPhase` 是一個 bash layer） | 1 | Nix 裡 | 181µs | 71µs |
    | | | 指令稿裡 | 1.12ms | 73µs |

    最後一格超過 1ms 的目標：Nix 的 query 把所有指令稿寫成 combined，在其中一段打字會把 300 段一起重新解析。一般的 Nix 檔案只有幾段。Markdown 的數字跟 M3 一樣。
  - 發現的事（都是 query 本身的限制，跟 PHP 的 heredoc 同一類）：
    - JS 的 `` html`…` `` 沒有顏色：query 抓的是整個 `template_string` 又沒寫 `include-children`，挖掉子節點後只剩兩個反引號。
    - JS 的樣板字串裡有 `${}` 時，前後兩段各是一個 layer，各自解析，所以 `` css`a { color: ${c}; b: 1 }` `` 的顏色不完整。
    - Haskell 的 `[sql|…|]` 同時符合兩個 pattern，所以有這種 quasiquote 的檔案每次編輯都查整棵樹（`whole`）。
  - GUI 實測（測試用的副本，深色是 med 自己的主題，淺色是 Catppuccin Latte）：`README.md` 的 `sh` 區塊和行內標記、`docs/lisp.md` 的 `lisp` 區塊（當時還當成 `mlisp`，之後拿掉了）、HTML 的 `<script>` 和 `<style>`、Svelte、Nix（shell、`/* python */`、一般字串不變）、JS（JSDoc、css、sql）顏色都對，兩種底色下都好讀。主題沒有給程式碼區塊另外的底色，所以沒有底色和文字疊起來的問題。`(language-at)` 在 Nix 的指令稿裡是 `bash`；`(set-option 'injections false)` 之後整段變回字串的顏色，再打開又回來。**沒有看的**：捲動和打字順不順（只有上面的量測）、sticky scroll、med 自己的淺色主題、Catppuccin Mocha。
  - 測試：`a_language_with_no_injections_has_no_layers` 加上「`INJECTING` 裡每個語言都有編得過的 query」（16）；`a_query_can_be_without_its_predicates`；`more_languages_have_code_of_other_languages`；`layers_of_a_query_with_predicates_follow_edits`；`layers_are_as_new_after_many_edits` 加了 JS、TSX、Nix、Dockerfile、Haskell、Lua；`tests.rs` 的 `code_in_a_file_can_be_left_as_the_text_of_the_file`（21）。

## 7. 已確認

四題都照建議決定了（2026-12-16）。

- **Q1** 自己在 `Syntax` 上加 layer，不換成 gpui-component 的 `SyntaxHighlighter`。文字物件、fold、sticky scroll 都要直接拿樹，而且 med 的 buffer 是自己的 rope。
- **Q2** rust、javascript 這些語言自己的 injections 預設不開，M5 看過每個 query 的內容再一個一個決定。
- **Q3** 文字物件在最裡面的樹找不到時，往外一層找（D6），跟擴大選取一致。
- **Q4** `gc` 的範圍跨了兩種語言時，用第一行的語言。
