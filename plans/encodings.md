# 檔案編碼規劃

> 狀態：草案（2026-12-08）。各 milestone 在 §6 的清單中，完成一個勾一個。
> §7 有幾個還沒確認的設計問題（Q1–Q4）；其他決定見 §3。

## 1. 目標與不做的事

**目標**

- 不是 UTF-8 的文字檔（Big5、Shift_JIS、GBK、UTF-16、Windows-1252 等）可以打開、編輯，存檔時用原本的編碼寫回去。
- 沒有改過的檔案，打開再存檔之後，每個 byte 都跟原本一樣（包括 BOM 和換行）。
- 猜錯編碼時可以指定：`:e ++enc=big5`。
- 可以把檔案換成另一種編碼（例如 Big5 轉成 UTF-8）。
- 絕不悄悄弄壞檔案：解碼有損失的檔案不能直接存，目前編碼表示不了的字元存檔時會被擋下來。
- UTF-8 的檔案行為和速度都不變。

**不做（至少第一版不做）**

- 二進位檔的十六進位檢視。二進位檔照舊拒絕，或交給 `open-with` 登記的插件。
- 一個檔案裡混用兩種換行。照舊：有 `\r\n` 就整個檔案當成 CRLF。
- 讀 `.editorconfig` 的 `charset`（見 Q4）。
- 選編碼的畫面。要的話可以用 Lisp 寫成插件，用 D7 的 API。
- 專案搜尋和 structural search 去搜不是 UTF-8 的檔案（見 D6）。

## 2. 現況

- 開檔走 `Workspace::read_file`（`workspace.rs:1211`）：`std::fs::read` 之後用 `String::from_utf8`，失敗就在狀態列顯示「not a UTF-8 text file」並回傳 `None`。在這之前，`open-with` 登記的副檔名會先交給插件（panel-images D9）。
- 文字放在 `med_core::Buffer`：一個 rope 加上 `line_ending`（`Lf` 或 `CrLf`，`buffer.rs:153`，載入時看有沒有 `\r\n` 來決定）。`Buffer::to_disk_string()` 把換行換回去，回傳 `String`。`med-core` 沒有任何跟編碼有關的東西。
- 存檔是 `Editor::save`（`editor.rs:1542`）：`std::fs::write(&path, self.buf.to_disk_string())`，一定是 UTF-8。
- 其他直接讀寫專案檔案的地方：
  - `Editor::reload_if_changed`（`editor.rs:1566`）：`read_to_string`。失敗時什麼都不做，但 `self.mtime` 已經更新了，所以之後也不會再試。
  - `Workspace::apply_workspace_edit`（`workspace.rs:2534`）：LSP 要改沒開著的檔案時，`read_to_string` 之後 `std::fs::write`。
  - `structural.rs:574`、`structural.rs:704`：`read_to_string`，失敗就跳過那個檔案。
  - `host::location`（`host.rs:177`）：讀一行當成標籤，失敗就是空字串。
  - git gutter 的基準文字來自 `med_git` 的 `head_text`（`lib.rs:359`），`git` 的輸出一律用 `String::from_utf8_lossy` 轉成字串。
- BOM：程式碼裡沒有任何地方處理 BOM。照 `String::from_utf8` 的行為，UTF-8 BOM 會變成文字開頭的一個 U+FEFF 字元留在 buffer 裡（這是讀程式碼得到的結論，還沒有實際開一個有 BOM 的檔案確認，M1 要先做這件事）。
- 專案搜尋（`search.rs:119`）用 `grep-searcher`，設了 `BinaryDetection::quit(0)`，遇到 NUL 就放棄那個檔案。
- `Cargo.lock` 裡已經有 `encoding_rs` 0.8.44（別的套件間接用到的）。`chardetng` 沒有。
- 復原紀錄檔（`undo_file.rs`）用 buffer 裡文字的長度和 hash 來認檔案，跟硬碟上的 byte 無關，所以編碼不影響它。
- LSP 收到的文字永遠是 buffer 裡的 UTF-8 字串，位置用 UTF-16 算（`Buffer::offset_to_utf16`），也跟硬碟上的編碼無關。
- 狀態列和標題列能讀的值（`docs/lisp.md` 的表格）有 `:path`、`:modified`、`:language` 等，沒有編碼，也沒有換行種類。buffer 選項（`set-buffer-option`）有 `tab-width`、`wrap` 等十二個，沒有編碼。
- `:e` 把整個參數當成路徑（`workspace.edit`，`workspace.rs:3537`）。session 的 `SavedTab` 只有 `path`、`line`、`col`。

## 3. 設計決定

### D1. 編碼記在 `Editor`，轉換放在新的 `encoding.rs`

`med-core` 不動，保持沒有相依套件。新增 `crates/med/src/encoding.rs`：

```rust
/// 一個檔案在硬碟上是怎麼寫的。
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct FileEncoding {
    pub encoding: &'static encoding_rs::Encoding,
    /// 開頭有 BOM，存檔時要寫回去。
    pub bom: bool,
}

pub struct Decoded {
    pub text: String,
    pub encoding: FileEncoding,
    /// 編碼是怎麼決定的。
    pub how: How,           // Bom、Utf8、Forced、Listed、Guessed
    /// 有 byte 解不出來，換成了 U+FFFD。
    pub lossy: bool,
}

pub fn decode(bytes: &[u8], forced: Option<&'static Encoding>, cx: &App) -> Result<Decoded, Refused>;
pub fn encode(text: &str, to: FileEncoding) -> Result<Vec<u8>, Unmappable>;
```

`Editor` 多三個欄位：`encoding: FileEncoding`（新檔案是 UTF-8、沒有 BOM）、`lossy: bool`、`encoding_changed: bool`（D4）。

換行不變：`decode` 給的文字照舊交給 `Buffer::new`，由它決定 `line_ending`；存檔時 `to_disk_string()` 的結果交給 `encode`。

### D2. 怎麼決定編碼

依照順序，第一個成立的就用：

1. **有指定**（`++enc`，D3）：就用它，不猜。
2. **BOM**：`EF BB BF` 是 UTF-8，`FF FE` 是 UTF-16LE，`FE FF` 是 UTF-16BE。BOM 從文字裡拿掉，記成 `bom: true`。
3. **整個檔案是合法的 UTF-8**：UTF-8，沒有 BOM。這就是現在的路，絕大多數檔案到這裡就結束，只多一次 BOM 的比對。
4. **看起來是二進位檔**：前 8 KB 裡有 NUL。照舊拒絕，訊息改成「a binary file」。
5. **`fallback-encodings` 選項列的編碼**（D5）：依序試，第一個能完整解碼、沒有任何錯誤的就用。
6. **用 `chardetng` 猜**（Q1）：只有猜的結果能完整解碼時才採用。
7. **都不行**：拒絕，訊息是「`a.txt`: not UTF-8, and its encoding could not be told (`:e ++enc=name a.txt`)」。

第 5、6 步決定的編碼，開檔後在狀態列說明：「"a.txt" read as Big5」。猜錯時使用者看得到，可以用 `++enc` 重開。

**往返檢查**：第 2、5、6 步決定的編碼，還要確認 `encode(decode(bytes)) == bytes`。不成立的話（有些編碼裡，不同的 byte 會解成同一個字元），照樣打開，但標成 `lossy`（D4）。這條保證了 §1 的「沒有改過的檔案存檔後每個 byte 都一樣」。

### D3. 指定編碼：`:e ++enc=name`

跟 vim 一樣的寫法：

- `:e ++enc=big5 a.txt`：用 Big5 打開 `a.txt`。
- `:e ++enc=big5`（沒有路徑）：目前的檔案用 Big5 重新讀一次。有還沒存的修改時拒絕，加 `!` 才丟掉修改重讀。

名稱交給 `Encoding::for_label`，所以 WHATWG 列的名稱都可以用（`big5`、`shift_jis`、`sjis`、`gbk`、`gb18030`、`euc-kr`、`windows-1252`、`latin1`、`utf-16le`…）。不認得的名稱是錯誤，訊息裡不列出全部名稱（太多），只說去看文件。

用指定的編碼解碼時有 byte 解不出來：照樣打開，換成 U+FFFD，標成 `lossy`，狀態列說「"a.txt" read as Big5, with bytes that are not Big5」。

Lisp 的 `open-file` 加上 `:encoding "big5"`，做一樣的事。

`:e ++enc` 指定過的編碼記在 session 的 `SavedTab` 裡（新欄位 `encoding: Option<String>`，`#[serde(default)]`，沒指定過就不寫）。重開 med 時用同一個編碼打開，不用再指定一次。欄位是可有可無的，所以 session 的 `VERSION` 不用加一；M2 要確認舊版的 med 讀到多一個欄位的 session 不會出錯。

### D4. 存檔

`Editor::save` 改成 `encode(self.buf.to_disk_string(), self.encoding)`，有 BOM 就寫在最前面。

三種會擋下來的情況，都不寫檔案，buffer 維持未存檔：

- **有字元是這個編碼表示不了的**（在 Big5 的檔案裡打了 emoji）：訊息說出是哪個字元、在第幾行第幾欄，以及怎麼辦：「Cannot write a.txt: "😀" at 12:5 is not in Big5 (`:editor.set_encoding utf-8` to change the file's encoding)」。用 `Encoder::encode_from_utf8_without_replacement` 來發現；`encoding_rs` 預設的做法是把這種字元換成 `&#128512;`，絕對不能用。
- **`lossy` 的檔案**：解碼時已經丟了資訊，存檔會把原本解不出來的 byte 變成 U+FFFD 的編碼。`:w` 拒絕並說明原因；`:w!` 才寫。
- 見 Q2：表示不了的字元要不要也讓 `:w!` 通過。

**UTF-16 要自己編碼。** 照 Encoding Standard，`encoding_rs` 給 UTF-16LE 和 UTF-16BE 的 encoder 其實是 UTF-8 的。所以 `encode` 對這兩種編碼不用 `encoding_rs`，自己用 `str::encode_utf16` 排成 LE 或 BE 的 byte。這一點要有測試守著。

**換編碼**：新的 buffer 選項 `encoding`（字串）和 `bom`（布林）：

```lisp
(set-buffer-option 'encoding "utf-8")
(set-buffer-option 'bom false)
```

另外給一個指令 `editor.set_encoding`（`:editor.set_encoding utf-8`），做的事跟設定 `encoding` 選項一樣；BOM 用得少，只有選項。換了之後文字不變，但檔案算是有修改（`encoding_changed`，`Editor::is_dirty` 把它算進去），下一次 `:w` 就用新的編碼寫。換成表示不了現有文字的編碼時不會馬上擋，等存檔時才擋（上面第一點）。

換編碼不會讓 `lossy` 消失：已經變成 U+FFFD 的字元救不回來，只有重新用對的編碼打開才行。

### D5. `fallback-encodings` 選項

```lisp
(set-option 'fallback-encodings '("big5" "shift_jis"))
```

預設是空的。使用者知道自己常遇到哪些編碼時，這比猜的準：Big5、GBK、Shift_JIS 的 byte 範圍重疊很多，短的檔案用統計的方法猜不準。清單裡的順序就是優先順序。清單裡的名稱在 `set-option` 時就檢查，不認得的是錯誤。

### D6. 其他讀寫檔案的地方

- `reload_if_changed`：用 editor 現在的編碼重新解碼。解不出來（檔案被別的程式換了編碼）就從 D2 的第 2 步重新決定一次。不管成不成功，結果都要說出來；現在失敗時不說話而且不再重試的行為要修掉。
- `apply_workspace_edit` 對沒開著的檔案：用 D2 決定編碼（不猜：只到第 5 步），改完用同一個編碼寫回去。決定不了的檔案不改，回報失敗，跟現在讀不到檔案時一樣。
- git gutter：`med-git` 加一個回傳 byte 的 `head_bytes`，`Editor` 用自己的編碼解碼。不這樣做的話，Big5 的檔案每一行都會被標成有修改。
- `structural.rs`、`host::location`、專案搜尋：**不改**，照舊只看 UTF-8。開著的 tab 本來就是從 buffer 取文字（`open.get(&path)`），所以開著的非 UTF-8 檔案搜得到。文件要寫清楚這個限制。

### D7. 給程式和狀態列的值

- 狀態列、標題列能讀的值加上 `:encoding`（`"utf-8"`、`"big5"`、`"utf-16le"`，用 `Encoding::name()` 轉成小寫）、`:bom`、`:line-ending`（`"lf"` 或 `"crlf"`）。
- 新增 `(buffer-encoding)`：回傳 `(:name "big5" :bom false :lossy false :line-ending "lf")`。
- `examples/statusline.mlisp`：不是 UTF-8、或有 BOM、或是 CRLF 時，在語言旁邊顯示出來；是 UTF-8、沒有 BOM、LF 時什麼都不顯示，跟現在的樣子一樣。

### D8. 相依套件

- `encoding_rs = "0.8"`：改成直接相依。`Cargo.lock` 裡已經有，不會多編譯東西。
- `chardetng = "0.1"`：新的（Q1 決定要的話）。Firefox 用的偵測器，跟 `encoding_rs` 是同一位作者，純 Rust。授權是 Apache-2.0 或 MIT，在 `about.toml` 的清單裡。

## 4. 影響的檔案

| 檔案 | 改什麼 |
| --- | --- |
| `crates/med/src/encoding.rs` | 新增：`FileEncoding`、`decode`、`encode`、BOM、二進位檔的判斷、往返檢查（D1、D2、D4） |
| `crates/med/src/editor.rs` | `encoding`、`lossy`、`encoding_changed` 欄位；`Editor::new` 多收編碼；`save`（D4）；`is_dirty`；`reload_if_changed`（D6）；buffer 選項 `encoding`、`bom`；git 基準文字的解碼 |
| `crates/med/src/workspace.rs` | `read_file` 改用 `encoding::decode`，各種訊息（D2）；`workspace.edit` 解析 `++enc`（D3）；`editor.set_encoding`；`apply_workspace_edit`（D6）；session 存和還原編碼 |
| `crates/med/src/session.rs` | `SavedTab.encoding`（D3） |
| `crates/med/src/script.rs` | `fallback-encodings` 選項（D5）；buffer 選項；`(buffer-encoding)`；`open-file` 的 `:encoding`；`:encoding`、`:bom`、`:line-ending`（D7） |
| `crates/med/src/lib.rs` | `Settings.fallback_encodings` |
| `crates/med-git/src/lib.rs` | `head_bytes`（D6） |
| `crates/med/Cargo.toml` | `encoding_rs`、`chardetng`（D8） |
| `crates/med/src/tests.rs` | 見 §5 |
| `examples/statusline.mlisp` | D7 |
| `docs/keys.md`、`docs/lisp.md`（含 zh-TW）、兩份 README | `++enc`、選項、指令、新的值和函式、D6 的限制 |

## 5. 測試

`encoding.rs` 的單元測試：

1. UTF-8、有 BOM 的 UTF-8、UTF-16LE、UTF-16BE（都有 BOM）：`decode` 得到對的文字、編碼、`bom`；`encode` 回去每個 byte 都一樣。
2. UTF-16 的 `encode` 真的寫出 UTF-16，不是 UTF-8（D4）。包括 BMP 以外的字元（surrogate pair）。
3. 有 NUL 的 byte：拒絕，說是二進位檔。UTF-16 的檔案（有 BOM，一定有很多 NUL）不會被當成二進位檔。
4. Big5 的 byte，`fallback-encodings` 是空的、不猜：拒絕，訊息裡有 `++enc`。清單裡有 `big5`：解成對的文字，`how` 是 `Listed`。清單是 `("shift_jis" "big5")` 而 byte 不是合法的 Shift_JIS：跳過第一個，用 Big5。
5. 指定 `big5` 去解不是 Big5 的 byte：`lossy` 是 `true`，文字裡有 U+FFFD。
6. `encode("😀", big5)`：`Unmappable`，給出字元和它的位置；輸出裡沒有 `&#`。
7. 往返檢查：找一個解碼再編碼後 byte 不一樣的例子（M1 時找一個實際的），確認被標成 `lossy`。

`tests.rs` 照現有測試的寫法，用暫存的專案資料夾：

8. 打開 Big5 的檔案（`++enc=big5`），改一行，`:w`：硬碟上是 Big5，只有改的那一行不一樣。
9. 打開有 BOM 的 UTF-8 檔案：第一行開頭沒有 U+FEFF；不改就 `:w`，每個 byte 跟原本一樣。這是行為改變（§2），要有測試。
10. CRLF 的 UTF-16LE 檔案：打開、`:w`，每個 byte 一樣。
11. 在 Big5 的檔案裡打 emoji，`:w`：檔案沒有被寫，訊息說出字元和位置，tab 還是未存檔。`:editor.set_encoding utf-8` 之後 `:w`：寫成 UTF-8。
12. `:editor.set_encoding` 之後 tab 算是有修改；`:w` 之後不算。
13. `lossy` 的檔案 `:w` 被擋，`:w!` 才寫。
14. `:e ++enc=big5`（沒有路徑）：重讀目前的檔案；有修改時拒絕，加 `!` 才行。`++enc=nope`：錯誤。
15. 檔案在硬碟上從 UTF-8 被換成 UTF-16（有 BOM）之後 `workspace.sync`：重新載入，編碼變成 UTF-16LE，狀態列有說。
16. session：`++enc=big5` 開的 tab 存進 session 再還原，還是 Big5。沒有 `encoding` 欄位的舊 session 讀得進來。
17. `apply_workspace_edit` 改一個沒開著的 UTF-16 檔案：寫回去還是 UTF-16。
18. `(buffer-encoding)` 和狀態列的 `:encoding`、`:line-ending` 給出對的值；`the_examples_load_together` 照常通過。

另外在真的 GUI 裡看一次：一個真的 Big5 檔案（不是測試裡自己編出來的）、一個 Windows 記事本存的 UTF-16 檔案；狀態列顯示的樣子；git gutter 在 Big5 的檔案上只標出真的改過的行。

## 6. Milestones

- [ ] **M1 `encoding.rs`、BOM 與 UTF-16**：先實際確認 §2 裡 BOM 的現況。`FileEncoding`、`decode`（D2 的第 2、3、4 步）、`encode`（包括自己做的 UTF-16）、往返檢查；`Editor` 的欄位；`read_file`、`save`、`reload_if_changed` 改用它。這一步還不能開 Big5：沒有 BOM 又不是 UTF-8 的檔案照舊拒絕。測試 1、2、3、9、10、15。
- [ ] **M2 指定與轉換**：`:e ++enc`、`open-file` 的 `:encoding`（D3）；`lossy` 和表示不了的字元在存檔時擋下來（D4）；`encoding`、`bom` 兩個 buffer 選項和 `editor.set_encoding` 指令；session 的欄位。測試 5、6、7、8、11、12、13、14、16。做完這一步，Big5 的檔案就能用了，只是要自己指定編碼。
- [ ] **M3 自動決定**：`fallback-encodings`（D5）；`chardetng`（D2 第 6 步，看 Q1）；「read as …」的訊息。測試 4。
- [ ] **M4 其他地方**：`apply_workspace_edit`、git gutter 的 `head_bytes`（D6）；`:encoding`、`:bom`、`:line-ending`、`(buffer-encoding)`、`statusline.mlisp`（D7）。測試 17、18。
- [ ] **M5 文件與實測**：`docs/` 和 README 的兩個語言版本；§5 最後一段的 GUI 實測。

## 7. 待確認

- **Q1** 要不要用 `chardetng` 猜？建議：要，放在 `fallback-encodings` 之後。不用的話，沒有設定清單的使用者遇到 Big5 的檔案只會看到「用 `++enc` 指定」，要自己知道是什麼編碼。代價是多一個相依套件，而且短的檔案可能猜錯（猜錯時狀態列有說，往返檢查保證不改就存檔不會弄壞檔案）。
- **Q2** 表示不了的字元，`:w!` 要不要讓它過（換成 `?`）？建議：不要，只能換編碼或把字元拿掉。換成 `?` 是悄悄丟資料。
- **Q3** `++enc` 指定過的編碼只記在 session 裡（D3），所以用 `med a.txt` 直接開檔案時不會記得。要不要另外用一個檔案記「這個路徑上次用什麼編碼」？建議：第一版不要，`fallback-encodings` 加上猜測應該夠用。
- **Q4** 要不要讀 `.editorconfig` 的 `charset`？med 目前完全不讀 `.editorconfig`（縮排寬度也沒有），所以這應該是另一份規劃。
