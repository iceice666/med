# 補完來源規劃

> 狀態：草案（2026-12-16）。各 milestone 在 §6 的清單中，完成一個勾一個。
> 設計問題 Q1–Q4 已經確認，見 §7；其他決定見 §3。

## 1. 目標與不做的事

**目標**

- 程式可以提供補完的項目，跟語言伺服器給的放在同一個選單裡，用同樣的方式比對、選取、放進文字。
- 沒有語言伺服器的檔案（設定檔、純文字、`.mlisp`、沒裝伺服器的語言）也有補完。
- 用這個 API 寫一個範例插件，裡面有三個來源：開著的檔案裡的字、檔案路徑、使用者自己的 snippet。
- 語言伺服器的補完行為不變。沒有任何來源登記時，一切跟現在一樣。

**不做（至少第一版不做）**

- 要等的來源（先回傳、之後才交出項目）。第一版的來源函式直接回傳項目，而且要快（Q2）。
- 讀 VS Code 格式的 snippet 檔（JSON）。程式現在沒有讀檔案內容和解析 JSON 的函式。
- 不經過選單、打一個縮寫再按 `Tab` 就展開的 snippet。
- 改選單的按鍵（`ctrl-n`、`ctrl-p`、`Tab`、`Enter`、`ctrl-e` 是寫死的）或選單的樣子（顯示項目的種類）。
- vim 的 `ctrl-x` 子模式（`ctrl-x ctrl-f`、`ctrl-x ctrl-l`）。
- 行內的灰色建議（ghost text）和 AI 補完。那是另一份規劃。
- 命令列（`:`）的補完。它是另一套機制（`cmdline.rs`），不動。

## 2. 現況

- 補完只來自語言伺服器。`Editor::request_completion`（`editor.rs:5796`）在沒有 `lsp`、沒有 `path`、或沒有伺服器可以問時直接結束，所以沒有伺服器的檔案選單永遠不會出現。唯一另一條路是測試用的 `show_completions`（`editor.rs:5944`，`#[cfg(test)]`）。
- 選單是 `CompletionMenu`（`editor.rs:360`）：`items: Vec<lsp::CompletionItem>`、`servers`、`ranks`（每個項目是第幾個伺服器給的）、`filtered`、`selected`、`start`（正在補的字從哪裡開始）、`docs`、`doc_asked`。項目的型別就是 LSP 的。
- 觸發（`Editor::type_text`，`editor.rs:3651`）：打了伺服器的觸發字元就關掉選單重新問；打了識別字的字元（`is_ident`：字母、數字、`_`）就重新比對並且再問一次；其他字元關掉選單。沒有延遲，每個字元都問；舊的請求因為 task 被丟掉而取消。
- 答案回來時（`editor.rs:5810` 一帶）：buffer 的版本變了或不在 insert 模式就丟掉；否則**整個選單換成新的**。所以選單裡永遠只有最近一次回答的項目。
- 比對（`refresh_completion`，`editor.rs:6013`）：用 `frizbee` 模糊比對，比對的文字是 `filterText` 或 `label`；排序是分數、第幾個伺服器、`sortText`、原本的順序；只留前 200 個。游標離開那個字、或打的字裡有不是識別字的字元時關掉選單。
- 放進文字（`accept_completion`，`editor.rs:6086`）：從 `textEdit` 的開頭（或 `menu.start`）到游標換成新的文字；`insertTextFormat` 是 snippet 時用 `snippet::expand` 和 `snippet::reindent`（`snippet.rs:38`、`84`），有好幾個位置就開始一個 `SnippetSession`，`Tab` / `shift-Tab` 在位置之間走。之後跑項目的 `command`，以及晚到的 `additionalTextEdits`。
- `snippet.rs` 認得 `$1`、`${1:預設}`、同一個編號的鏡像、`$0`；`${1|a,b|}` 只取第一個；變數（`$TM_FILENAME`）沒有值，只用它的預設。
- 畫出來的每一列（`render_completion`，`editor.rs:7524`）：`label`，後面是 `labelDetails.detail`，再後面灰色的是 `labelDetails.description` 或 `detail`。不畫種類。旁邊的說明是 `documentation`（Markdown），沒有的話向伺服器 resolve。
- `Editor` 裡沒有任何呼叫 Lisp 的地方。它要 Lisp 做事都是發 `EditorEvent`，由 `Workspace` 處理。
- 從 Rust 呼叫 Lisp 的函式都是晚一點才執行的：`script::start`（`script.rs:686`，私有）用 `cx.defer`，所有的 hook 和指令都走它。唯一同步、拿得到回傳值的是畫面板用的 `call_to_draw`（`script.rs:578`），直譯器正在忙時會失敗。`start` 收的 closure 裡面可以呼叫 Lisp 函式並拿到它的回傳值，只是整件事是晚一點才發生。
- 程式登記的函式都放在 `Script` 這個 global 裡，登記時 `note_owner` 記下是哪個插件的；`:workspace.reload_init` 時 `reset_all`（`script.rs:495`）全部清掉。hook 的名稱限於 `HOOKS` 那張表，沒有跟補完有關的。
- `set-option` 和 `set-buffer-option` 沒有跟補完有關的選項，程式看得到的函式裡也沒有。
- 測試：`tests.rs` 用 `show_completions` 直接把項目放進選單再按鍵（`a_snippet_goes_in_as_its_text`，`tests.rs:1966`）。跟伺服器一起的在 `crates/med/tests/lsp_config.rs`，用 `fake_lsp.py` 開兩個假伺服器。

## 3. 設計決定

### D1. 選單裡的項目分來源，各自更新

`CompletionMenu` 的 `servers` 和 `ranks` 換成來源的清單：

```rust
/// 選單裡的項目是誰給的。
enum Origin {
    Server(ServerName),
    /// 程式登記的來源，用它的名稱。
    Source(Arc<str>),
}

struct CompletionMenu {
    items: Vec<lsp::CompletionItem>,
    /// 給了項目的來源：先是伺服器，照問的順序；再是程式的來源，照登記的順序。
    origins: Vec<Origin>,
    /// 每個項目是 `origins` 裡第幾個給的。
    ranks: Vec<usize>,
    // filtered、selected、start、docs、doc_asked 照舊
}
```

- 項目的型別還是 `lsp::CompletionItem`。程式給的項目在進來時轉成它（D4），所以比對、畫、放進文字、snippet 都走現有的程式，不用寫第二套。
- 一個來源的答案回來時，只換掉**那個來源**的項目，其他來源的留著。現在「整個換掉」的做法改成：語言伺服器的答案換掉所有 `Origin::Server` 的項目。
- resolve 和 `command` 只對 `Origin::Server` 的項目做。
- 兩個來源給了 `label` 和放進去的文字都一樣的項目：只留 `ranks` 最小的那個。語言伺服器已經給了 `buffer_words`，就不再多一列檔案裡的字 `buffer_words`；但同名的函式和 snippet 放進去的文字不一樣，兩個都留著（Q4）。

### D2. 一次補完是一個 session

現在「正在補哪個字」的狀態只存在選單裡，選單要等第一個答案回來才有。來源的答案是晚一點才到的，到的時候使用者通常已經多打了幾個字，所以不能像伺服器的答案那樣用 buffer 的版本來認。新增：

```rust
/// 正在補的那個字。
struct CompletionSession {
    id: u64,
    /// 那個字從哪裡開始；跟著文字移動。
    start: usize,
    /// 是使用者自己要的（`editor.complete`），不是打字帶出來的。
    asked: bool,
}
```

- 開始：在 insert 模式打了一個識別字的字元，而游標所在的字的開頭（`word_start`）跟現在的 session 不一樣；或打了某個來源或伺服器的觸發字元；或執行 `editor.complete`。
- 結束：離開 insert 模式、游標離開那個字、打了不是識別字又不是觸發字元的字元。跟現在選單關掉的條件一樣。
- 來源在 session 開始時被問**一次**。之後在同一個字裡繼續打，只是重新比對已經拿到的項目。語言伺服器照舊每個字元都問。
- 來源的答案帶著 session 的 `id`；到的時候 session 已經不是那一個就丟掉。
- 沒有伺服器、也沒有 `path`（還沒存過的新檔案、程式的文字分頁）時 session 照樣開始，`request_completion` 不再因此提早結束。

### D3. 登記來源

```lisp
(completion-source 'words
  (fn (context)
    (map (fn (word) (list :label word :detail "word"))
         (buffer-words (get context :prefix) 200)))
  :min 3)
```

`(completion-source name function [:min n] [:languages list] [:triggers text])`

| 引數 | 是什麼 |
| --- | --- |
| `name` | 來源的名稱。同名的再登記一次就取代 |
| `function` | `(fn (context) items)`：session 開始時呼叫，回傳項目的 list，或 `nil` |
| `:min` | 打了這麼多個字元之後，它的項目才出現在選單裡，預設 1。使用者自己執行 `editor.complete` 時不管這個 |
| `:languages` | 只在這些語言的檔案裡問它（名稱跟 `buffer-language` 給的一樣）；沒有就是全部 |
| `:triggers` | 一個字串，裡面的每個字元打出來時都開始一個新的 session（路徑的來源是 `"/"`）。只問有列這個字元的來源 |

`(completion-source name nil)` 拿掉一個來源。`(completion-sources)` 列出登記的名稱。

`context`：

| 名稱 | 是什麼 |
| --- | --- |
| `:prefix` | 游標前面那個字已經打的部分（session 開始時通常是一個字元；觸發字元開始的是空字串） |
| `:before` | 游標所在的行，從行首到游標 |
| `:line`、`:col` | 游標的位置，從 1 |
| `:start` | 那個字的開頭，`(line column)` |
| `:trigger` | 開始這個 session 的觸發字元，或 `nil` |
| `:language` | 檔案的語言 |
| `:path` | 檔案的路徑，或 `nil` |
| `:asked` | 是不是使用者自己執行 `editor.complete` 要的 |

怎麼呼叫：`Editor` 發 `EditorEvent::CompletionWanted { session, context }`，`Workspace` 交給 `script` 裡新的 `run_completion_sources`。它跟 hook 一樣經過 `start`（晚一點、直譯器空了才執行），在裡面依登記的順序呼叫每個符合語言和觸發字元的來源，把回傳值轉成項目，交給 `Editor::set_source_items(session, name, items)`。

- 來源函式出錯：狀態列顯示錯誤（跟其他程式出錯一樣），那個來源這一次沒有項目，其他來源照常。
- 每次呼叫有步數的上限，跟畫面板的 `DRAW_STEP_LIMIT` 同樣的機制，另一個常數。超過就當成出錯：來源函式是在 UI 的執行緒上跑的，不能讓一個寫壞的來源把打字卡住。
- 登記的來源放在 `Script` 裡，`note_owner` 記下插件，`reset_all` 時清掉。

### D4. 項目

來源回傳的每個項目是一個 plist：

| 欄位 | 是什麼 | 變成 `lsp::CompletionItem` 的 |
| --- | --- | --- |
| `:label` | 選單上顯示的字。一定要有 | `label` |
| `:insert` | 放進文字的內容，沒有就是 `:label` | `insert_text` |
| `:snippet` | `true` 的話 `:insert` 是 snippet 的寫法（`${1:name}`、`$0`），跟語言伺服器給的一樣展開 | `insert_text_format` |
| `:detail` | 列的右邊灰色的字（`"word"`、`"snippet"`、資料夾的名稱） | `detail` |
| `:doc` | 旁邊的說明，Markdown | `documentation` |
| `:filter` | 拿來跟打的字比對的文字，沒有就是 `:label` | `filter_text` |
| `:sort` | 分數一樣時照它排 | `sort_text` |
| `:start` | 要換掉的文字從哪裡開始，`(line column)`；沒有就是 `context` 的 `:start`。要在游標的行上、游標之前 | `text_edit` 的範圍開頭 |

- 沒有 `:label` 或欄位的型別不對：是程式的錯，那個來源這一次沒有項目，狀態列說是哪個來源。
- 一個來源一次最多 2000 個項目，多的丟掉。
- `:start` 是給檔名這類有 `-` 或 `.` 的東西用的：`is_ident` 不把這些字元當成字的一部分，所以只靠 `word_start` 會只換掉最後一小段。

`refresh_completion` 現在在打的字裡有不是識別字的字元時關掉選單。有 `:start` 的項目要能留著：比對時，每個項目用「它自己的開頭到游標」的文字去比，關不關選單只看 session 還在不在（D2）。

### D5. 比對和排序

`refresh_completion` 照舊，多三件事：

- 來源的 `:min`：打的字比它短時，那個來源的項目不進 `filtered`（除非 `asked`）。
- D1 的重複只留一個。
- 排序的鍵不變（分數、`ranks`、`sortText`、原本的順序）。`ranks` 是伺服器在前、來源在後，所以分數一樣時伺服器的項目在上面。

選單在第一個有項目的答案到的時候出現，不等其他來源；晚到的項目加進去時，選著的那一列如果還在就繼續選著它（照 `label` 和來源認），不跳回第一列。

### D6. 給來源用的函式

| 函式 | 給什麼 |
| --- | --- |
| `(buffer-words [prefix [limit]])` | 視窗裡開著的檔案裡的字（三個字元以上的識別字），不重複。先是現在這個檔案的，離游標近的在前；再是其他分頁的。游標正在打的那個字不算。有 `prefix` 時只給「依序包含它的每個字元」的（不分大小寫）；`limit` 預設 500。用 Rust 寫，不在 Lisp 裡掃文字 |

超過 1 MiB 的檔案不掃。

路徑的來源用現有的 `list-dir`、`path-parent`、`path-join`、`regex-match`、`current-file`、`project-root` 就能寫，不用新的函式。

### D7. `completion.mlisp`

新的範例插件，`init.mlisp` 不載入（Q3）。三個來源：

- **`words`**：`(buffer-words prefix 200)`，`:detail "word"`，`:min 3`。
- **`paths`**：`:triggers "/"`。用 `regex-match` 從 `:before` 取出游標前面像路徑的一段（`./`、`../`、`~/`、`/` 開頭，或裡面有 `/`）；相對的路徑從檔案所在的資料夾算，找不到再從專案的根算。`list-dir` 列出那個資料夾，每個項目的 `:label` 是名稱（資料夾後面加 `/`），`:start` 是最後一個 `/` 之後，`:detail` 是 `"file"` 或 `"dir"`。前面不像路徑時回傳 `nil`。
- **`snippets`**：插件匯出 `defsnippet`：

  ```lisp
  (import completion :only (defsnippet))
  (defsnippet 'rust "fn" "fn ${1:name}(${2}) {\n\t$0\n}" "function")
  (defsnippet '(javascript typescript tsx) "log" "console.log($0)")
  (defsnippet nil "todo" "TODO($1): $0")          ; 每個語言
  ```

  來源照 `:language` 挑出來，每個項目是 `:label` 縮寫、`:insert` 內容、`:snippet true`、`:detail` 說明或 `"snippet"`、`:doc` 是內容放在程式碼區塊裡。`:min 1`。插件自己附幾個常用語言的少量 snippet 當例子，不求完整。

### D8. 選項

`completion-sources`（預設 `true`，分頁可以有自己的）：`false` 時不問任何程式的來源，只有語言伺服器的。

要關掉單一來源，用 `(completion-source 'words nil)`，或在登記時用 `:languages` 限制。

## 4. 影響的檔案

| 檔案 | 改什麼 |
| --- | --- |
| `crates/med/src/editor.rs` | `Origin`；`CompletionMenu` 的 `origins`；`CompletionSession`；`type_text`、`request_completion` 照 D2 開始 session 並發事件；答案只換掉自己來源的項目；`set_source_items`；`refresh_completion`（D4、D5）；`accept_completion` 對程式的項目不 resolve、不跑 command；`EditorEvent::CompletionWanted`；給 `buffer-words` 用的掃字函式 |
| `crates/med/src/workspace.rs` | 處理 `CompletionWanted`；`buffer_words`（走過每個分頁） |
| `crates/med/src/script.rs` | `Script.sources`；`completion-source`、`completion-sources`；`run_completion_sources`、項目的轉換、步數上限；`reset_all`；`completion-sources` 選項 |
| `crates/med/src/buffer_api.rs` | `(buffer-words)` |
| `crates/med/src/lib.rs` | `Settings.completion_sources` |
| `examples/completion.mlisp` | 新增（D7） |
| `crates/med/src/tests.rs`、`crates/med/tests/lsp_config.rs` | 見 §5 |
| `docs/lisp.md`、`docs/examples.md`、`docs/keys.md`（含 zh-TW）、兩份 README | `completion-source`、項目的欄位、`buffer-words`、選項、`completion.mlisp` |

`lsp.rs`、`snippet.rs`、`med-vim` 不動。不加新的相依套件。

## 5. 測試

`tests.rs`，直接呼叫 `Editor` 的函式（照 `show_completions` 的寫法）：

1. 兩個來源各給項目：選單裡兩邊都有；其中一個再給一次，只有它的換掉。
2. 伺服器的項目和程式的項目 `label` 和放進去的文字都一樣：只剩伺服器的。`label` 一樣但程式的是 snippet：兩個都在。
3. session：打 `f` 開始一個；接著打 `o` 還是同一個；打空白結束；到下一個字是新的。舊 session 的答案到了之後選單不變。
4. `:min 3` 的來源：打兩個字元時它的項目不在，第三個字元時出現；`asked` 時一個字元就有。
5. 晚到的項目加進來時，選著的列還是原本那一列。
6. 有 `:start` 的項目：打 `my-f` 之後選 `my-file.rs`，文字是 `my-file.rs`，不是 `my-my-file.rs`；打了 `-` 選單沒有關。
7. 程式的 snippet 項目放進來：文字和游標位置對，`Tab` 走到下一個位置（跟 `a_snippet_goes_in_as_its_text` 一樣的檢查）。
8. 沒有語言伺服器、沒有路徑的分頁：程式的項目照樣出現。
9. 程式的項目被選時不 resolve、不跑 command，不出錯。

`tests.rs`，用 `:eval` 登記來源再打字：

10. `(completion-source 'x (fn (context) ...))`：函式被呼叫一次，`context` 的 `:prefix`、`:before`、`:line`、`:col`、`:start`、`:language` 都對；同一個字裡再打字不再呼叫。
11. `:languages '("rust")` 的來源在 Markdown 檔案裡不被呼叫。
12. `:triggers "/"`：打 `/` 時呼叫，`:trigger` 是 `"/"`，`:prefix` 是空的；沒有列 `/` 的來源不被呼叫。
13. 來源回傳 `nil`、空的 list：沒事。回傳沒有 `:label` 的項目：狀態列有訊息說是哪個來源，其他來源的項目還在。
14. 來源函式出錯、或跑不完（無窮迴圈）：狀態列有訊息，打字沒有卡住，其他來源照常。
15. `:workspace.reload_init` 之後來源沒有了；`(completion-source 'x nil)` 拿掉；`(completion-sources)` 列出名稱。
16. `(set-buffer-option 'completion-sources false)` 之後不呼叫任何來源。
17. `(buffer-words)`：現在的檔案離游標近的在前；另一個分頁的字也在；不重複；不到三個字元的不算；游標正在打的字不算；`prefix` 和 `limit` 有效。
18. `completion.mlisp`：`words` 補得到檔案裡別處的字；`paths` 在 `./sr` 之後列出 `src/`，選了之後是 `./src/`，在有 `-` 的檔名上也對；`defsnippet` 的 snippet 只在它的語言出現，放進來可以走位置。
19. `the_examples_load_together` 照常通過（加上 `completion.mlisp`）。

`crates/med/tests/lsp_config.rs`：

20. 兩個假伺服器加一個程式的來源：三邊的項目都在選單裡，伺服器的排在分數一樣的程式項目前面；伺服器每個字元重新回答時，程式的項目沒有消失。

另外在真的 GUI 裡看一次：在 med 自己的 Rust 原始碼裡開著 `completion.mlisp` 打字，選單會不會太吵（`words` 的 `:min 3` 夠不夠）；在 `README.md` 和 `init.mlisp` 這種沒有伺服器的檔案裡補字；路徑；開著 Rime 打中文時選單不要跳出來擋住選字窗。

## 6. Milestones

- [ ] **M1 選單收好幾個來源**：D1、D2、D5 裡不需要 Lisp 的部分；`set_source_items`。行為還沒變，因為還沒有人呼叫它。測試 1、2、3、5、8、9。`lsp_config.rs` 現有的補完測試照常通過。
- [ ] **M2 登記來源**：D3、D4、`:min`；事件到 `Workspace` 到 `script` 這條路；步數上限；`completion-sources` 選項。測試 4、6、7、10–16、20。
- [ ] **M3 `buffer-words` 和 `words`、`paths`**：D6；`completion.mlisp` 的前兩個來源。測試 17、18 的前半。
- [ ] **M4 snippet**：`defsnippet` 和 `snippets` 來源。測試 18 的後半、19。
- [ ] **M5 文件與實測**：`docs/` 和 README 的兩個語言版本；§5 最後一段的 GUI 實測。

## 7. 已確認

四題都照建議決定了（2026-12-16）。

- **Q1** 「檔案裡的字」是 Lisp 的來源加上 Rust 寫的 `(buffer-words)`，不做成內建的選項。跟 picker 用 `grep` 和 `fuzzy` 的做法一樣。
- **Q2** 第一版的來源函式只能直接回傳項目，不能先回傳、之後才交。`context` 裡的欄位留著之後加 `give` 的空間。
- **Q3** `completion.mlisp` 不讓 `init.mlisp` 載入。§5 的 GUI 實測用過、覺得 `words` 不會太吵之後，再考慮改成預設載入。
- **Q4** `label` 和放進去的文字都一樣才算重複（D1）。同名的函式和 snippet 兩個都留著；`words` 的項目兩者都一樣，還是會被去掉。
