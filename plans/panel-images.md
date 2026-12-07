# Panel 圖片節點規劃

> 狀態：草案（2026-12-07）。各 milestone 在 §6 的清單中，完成一個勾一個。
> §7 的問題都已確認（2026-12-07），決定寫在 §3。

## 1. 目標與不做的事

**目標**

- layout 可以用 `(image src styles...)` 畫一張圖，跟 `text`、`markdown` 一樣是一種節點，可以放進 `row`、`col`、`rows`，也可以有 `:on-click`、`:hover`。
- 有了它，看圖的工具可以完全用 Lisp 寫成插件：縮圖列表用 `rows`，一張圖開成一個 panel tab（arg 是路徑），左右分割就能比較兩張圖。
- 可以設定 `:e foo.png` 這類非文字檔交給插件開啟，不再只顯示「not a UTF-8 text file」（M3，可選）。

**不做（至少第一版不做）**

- 影片、音訊。GPUI 沒有這種元件，要接 ffmpeg 或 gstreamer，代價太大。
- 拖曳或捲動看放大後比 pane 還大的圖。panel 沒有可以上下左右捲動的節點，`clip` 只會把超出的部分切掉。第一版的縮放只有「縮到放得下」和指定寬高。
- 編輯圖片（裁切、旋轉、存檔）。
- 讓 panel 在 layout 參數沒變時重用上一次的 `Node`（見 D6）。
- 還原 session 時重新打開看圖的 tab：panel tab 本來就不存（panel-tabs D7）。

## 2. 現況

- panel 的節點是 `panel::Content`（`panel.rs:53`）：`Row`、`Col`、`Text`、`Rows`、`Input`、`Markdown`、`Caret`。每種節點由 `define_functions` 裡的一個 native 函式做出來，樣式和 `:hover`、`:on-click` 由 `Node::take_styles` 處理，自己的選項（例如 `markdown` 的 `:scroll`）由傳給它的 closure 處理。
- 畫的時候走 `build`：先依內容做出元素，再交給 `finish` 套樣式、hover、on-click（M1 之前這些寫在 `build` 裡，只能用在 `Div`）。`Input` 和 `Rows` 會提早 return，不經過 `finish`。
- **`PanelView::render`（`user_panel.rs:1121`）每畫一次都會呼叫 Lisp 的 layout**，`Node` 也每次重新做。所以掛在 `Node` 上的快取都留不住。
- Markdown 預覽的圖片來源由 `PreviewImages`（`preview_images.rs`）決定：相對路徑從 `.md` 檔所在的資料夾算，`file:` 是本機檔案，`data:` 在這裡解碼一次後放進快取，其他 URL 交給 GPUI 用 curl（`curl_http.rs`）抓。只有 `Editor` 的預覽用它（`editor.rs:1359` 的 `TextView::image_source`）；**panel 的 `markdown` 節點沒有設定 `image_source`**，所以裡面的相對路徑圖片找不到。
- GPUI 的 `img`（gpui-pre 0.3.12 的 `elements/img.rs`）：
  - 格式有 png、jpeg、gif、webp、svg、bmp、tiff、ico、avif 等（`Img::extensions()`）。
  - `ObjectFit` 有 `Fill`、`Contain`（預設）、`Cover`、`ScaleDown`、`None`。
  - `with_loading`、`with_fallback` 可以指定載入中和載入失敗時畫什麼。不指定的話，載入失敗就是一塊空白。
  - 沒給寬高時，元素的大小就是圖片原本的大小。
  - 有多格的圖（GIF、動態 WebP）會一直呼叫 `window.request_animation_frame()` 來播放下一格（`reduce_motion` 時不播）。
  - `ImageSource::Resource`（路徑、URL）預設放進 GPUI 全域的 asset 快取，**一直不會釋放**，檔案在硬碟上改了也還是顯示舊的。另外可以用 `img(...).image_cache(&entity)` 指定一個 `RetainAllImageCache`，entity 被釋放時，裡面的圖也一起釋放。
- 開檔走 `Workspace::read_file`（`workspace.rs:1153`）：不是 UTF-8 的檔案會在狀態列顯示「not a UTF-8 text file」，然後回傳 `None`。沒有 hook 可以讓插件接手。
- `Cargo.lock` 裡已經有 `imagesize` 0.13 和 0.14（別的套件間接用到的），它只讀檔案開頭就能知道圖片的寬高。

## 3. 設計決定

### D1. 新增 `Content::Image`

```rust
enum Content {
    // ...
    /// A picture: from a file, a `data:` URL or the web.
    Image { src: SharedUri, fit: Fit },
}

/// contain、cover、fill、scale-down、none，畫的時候換成 GPUI 的 ObjectFit。
#[derive(Clone, Copy)]
enum Fit { Contain, Cover, Fill, ScaleDown, None }
```

`Fit` 是自己定義的：GPUI 的 `ObjectFit` 沒有 `Copy`，而解析選項用的 `panel::choice` 需要 `Copy`。

Lisp 那邊叫 `image`，不叫 `img`：其他節點都用完整的英文字（`markdown`、`input`）。目前沒有任何 builtin 或 example 用到 `image` 這個名字。

```lisp
(image "shots/a.png" :fit 'cover :width 120 :height 80 :rounded 4
       :on-click (fn () (open-panel-tab 'viewer "shots/a.png")))
```

- `src` 用 `display()` 轉成字串，跟 `text`、`markdown` 一樣。空字串是錯誤。
- 自己的選項只有 `:fit`，值是 `'contain`（預設）、`'cover`、`'fill`、`'scale-down`、`'none`，用 `panel::choice` 解析。其他的 `:name value` 都是樣式。
- 樣式、hover、on-click 由 `panel::finish` 處理，`Div` 和 `Img` 共用，這樣點縮圖才有用。`image` 節點一定有 id（見 D6）。
- 順便補兩個本來就該改的地方：`Node::inputs` 的 match 加上 `Image`；`describe` 的錯誤訊息（「a layout gives back a row, col, text, rows, input or caret」）補上 `markdown` 和 `image`。

### D2. 載入中和載入失敗

- 載入中：`with_loading` 畫一個什麼都沒有的 div。它會套用節點的寬高，所以位置會先留好，載入完不會讓整個版面跳動。
- 失敗：`with_fallback` 畫一行字，顏色是 `danger`，例如「cannot load shots/a.png」，跟 `panel::problem` 的樣子一樣。GPUI 的 fallback 拿不到錯誤原因，所以只寫哪一張圖載入失敗。檔案不存在、格式不支援、網路錯誤都顯示這一行。

### D3. 相對路徑從專案根目錄算

panel tab 的 `:file` 是 `nil`，側欄的 `:file` 會隨著作用中的 tab 改變，都不適合當基準。所以相對路徑一律從 `:root`（workspace 的根目錄）算，絕對路徑、`file:`、`data:`、`http(s):` 跟 Markdown 預覽的規則一樣。

做法：把 `PreviewImages::of(file)` 拆成 `PreviewImages::from_dir(dir)`（`of` 改成呼叫它），panel 用根目錄建立一個。`place`、`file_path`、`data_image` 都不用改，原本的測試照用。根目錄換了（`:cd` 到別的專案）就重建一個。

同一個來源也給 panel 的 `markdown` 節點用：`TextView::markdown(...).image_source(...)`，這樣 panel 裡 Markdown 的相對路徑圖片也找得到（目前找不到，見 §2）。

### D4. 快取放在 `PanelView`，關掉就釋放

`Node` 每畫一次就重做（§2），所以快取要放在 `PanelView`：

- `sources: Option<Arc<PreviewImages>>`：`data:` 解碼後的快取、D3 的根目錄，和 D5 的修改時間。第一次畫時建立。
- `images: Entity<RetainAllImageCache>`：這個 panel 載入過的圖。`PanelView::render` 用 GPUI 的 `image_cache(...)` 元素把整個 panel 包起來，所以裡面每個 `img` 都用它，包括 `markdown` 節點裡的圖，不用每個節點各自設定。

結果是：看圖的 tab 關掉、側欄 panel 被重設，它載入的圖就跟著釋放，不會像全域 asset 快取那樣越看越多。代價是兩個 panel 顯示同一張圖會各載入一次，可以接受。

`RetainAllImageCache` 本身不會自己丟掉圖，一個 panel 只要開著，看過的圖都會留著。一張一張翻幾百張照片的情況，靠「一張圖一個 tab，看完就關」來處理。第一版就這樣做；M4 的範例實際用起來，如果記憶體太高，再換成有上限的 LRU。GPUI 沒有現成的 LRU，要自己實作 `ImageCache` trait。（Q3，已確認）

### D5. 檔案改了要重新載入

GPUI 用路徑當快取的 key，檔案改了還是顯示舊的。`Workspace::files_changed`（`workspace.rs:658`，也是 `files-changed` hook 的來源）只說「硬碟上有東西變了」，**不會說是哪些檔案**。所以：

- `PreviewImages::source` 第一次看到一個本機檔案時，記下它的修改時間。記在 `PreviewImages` 裡而不是 `PanelView`，因為 `markdown` 節點的 `image_source` 是一個 `'static` 的 closure，只拿得到 `Arc<PreviewImages>`。
- `files_changed` 時，workspace 對每個 `PanelView`（側欄、bar、popup 和所有 panel tab）呼叫 `forget_changed_images`。它用 `PreviewImages::changed_files` 找出修改時間跟記下的不一樣（或檔案不見了）的檔案，從記錄裡拿掉，放進 `stale_images`，然後 `cx.notify()`。
- 真正從快取拿掉是在下一次 `render`：`RetainAllImageCache::remove` 需要 `&mut Window`，而 `files_changed` 只有 `&Window`。改用 `cx.drop_image(image, None)` 也不行，因為它不會處理目前正在更新的視窗。
- med 沒有 file watcher。`files_changed` 只在三種時候發生：視窗回到前景、`workspace.sync`、med 自己寫了檔案（`:w`、取代）。跟其他開著的檔案一樣。網路上的圖和 `data:` 不處理。

### D6. 動畫照常播放

GIF、動態 WebP 交給 GPUI 的 `img` 照常播放，med 不另外處理。系統設定「減少動態效果」時 GPUI 本來就不播（`reduce_motion`）。

代價：`PanelView::render` 每次都會呼叫 Lisp 的 layout（§2），而播動畫時每一格都會要求重畫。所以畫面上有一張 GIF 時，插件的 layout 一秒會被呼叫大約 60 次。layout 簡單的話可以接受；看圖的 tab 一次通常只有一張圖。（Q2，已確認）

**M1 量到的結果（2026-12-07，debug build，真的 GUI）**：layout 每次都把呼叫次數加一。畫面上有一張 GIF 時，5 秒內被呼叫 499 次，大約每秒 100 次；換成 PNG 之後，5 秒內只呼叫 1 次。所以代價確實存在，大小跟螢幕的更新頻率一樣，跟 GIF 自己每格的時間無關（測試用的 GIF 每格 100ms）。

另外兩點：GPUI 只有在 `img` 有 id 時才會播動畫，所以 `image` 節點一定會有 id（`panel.rs` 的 `build`）；視窗不是作用中的視窗時，也不會播。

如果實際用起來太耗 CPU，之後的做法是讓 `PanelView` 在 layout 的參數沒變時重用上一次的 `Node`。這件事對所有 panel 都有好處，但不在這份規劃裡。

### D7. `(image-size src)`

縮放（例如「原尺寸」「200%」）需要知道圖片原本多大。新增 `(image-size src)`：回傳 `(寬 高)`，失敗時回傳 `nil`。

- 只看本機檔案和 `data:`，用 `imagesize` 讀檔案開頭，不解碼整張圖，同步回傳。網路上的圖回傳 `nil`。
- `imagesize` 用 `Cargo.lock` 裡已經有的 0.14，不會多編譯新的東西。
- 相對路徑的規則跟 D3 一樣，從根目錄算（`script::project_root`；沒有專案時從目前的資料夾算）。
- `imagesize` 不認得 SVG，所以 SVG 回傳 `nil`。

### D8. 在 `rows` 裡要給高度

`uniform_list` 用第一列的高度當所有列的高度。`image` 沒給大小時，大小就是圖片原本的大小，而且載入前是 0，這樣列表的高度會算錯。規則：在 `rows` 裡的 `image` 要給 `:height`（或包在有高度的 `row`、`col` 裡）。這條規則寫進文件，不在程式裡檢查：一張圖只要外面那層有高度就沒問題，在解析時判斷不出來。

### D9. 開啟非文字檔交給插件（M3，可選）

新增 `(open-with extensions function)`：

```lisp
(open-with '("png" "jpg" "jpeg" "gif" "webp")
           (fn (path) (open-panel-tab 'viewer path :title (path-name path))))
```

- `Workspace::open_path`（`workspace.rs:1125`）在 `read_file` 之前，先看副檔名（不分大小寫）有沒有登記。有的話就呼叫函式並傳入絕對路徑，不建立 editor。`:e`、picker、tree、oil、dired 最後都經過 `open_path`，所以都適用（M3 要逐一確認）。
- 只看副檔名，不看內容是不是 UTF-8。所以 SVG 這種是文字的檔案也可以登記給看圖的插件。
- 同一個副檔名登記第二次就取代前一次。函式給 `nil` 就取消登記。重載 init 時清空，跟 `defpanel` 一樣。
- 函式出錯時，在狀態列顯示錯誤，不建立 editor。
- 檔案已經在某個 editor tab 裡開著（例如先用 `open-as-text` 開過）時，切到那個 tab，不呼叫函式。
- 函式是延後呼叫的（`script::call_later`，跟 hook 一樣用 `start`），因為 `open_path` 執行時 workspace 正被借用，函式裡的 `open-panel-tab` 不能馬上動它。`open-file` 在交給函式時回傳 `true`。
- 每個副檔名記成一個 `Thing::Opener`，所以兩個插件登記同一個副檔名時，`plugin.check` 會列出衝突；`plugin-info` 的 `:did` 裡是 `(:kind opener :extension "png")`。

另外新增 `(open-as-text path)` 函式和 `workspace.open_as_text` 指令，用 editor 打開檔案，跳過 `open-with`（Q4，已確認）：

- 函式要給路徑。指令有給參數時，用參數當路徑；沒給的話，在看圖的 panel tab 裡用 tab 的 arg（如果 arg 是字串），否則什麼都不做並在狀態列說明。
- 做法：`open_path` 多一個參數（或拆出 `open_path_as_text`），跳過 `open-with` 的檢查，直接走 `read_file`。
- 不是 UTF-8 的檔案照樣顯示「not a UTF-8 text file」。這個指令是給 SVG 這種本來就是文字的檔案用的。
- 檔案已經在某個 editor tab 裡開著時，就切到那個 tab，跟 `open_path` 一樣。

## 4. 影響的檔案

| 檔案 | 改什麼 |
| --- | --- |
| `crates/med/src/panel.rs` | `Content::Image`、`Fit`；`finish`（`Div` 和 `Img` 共用的樣式、hover、on-click）；`image` native 函式和 `:fit`；`build` 畫 `img`，加上 loading、fallback、`image_cache`；`inputs()` 的 match；`describe` 的錯誤訊息；`markdown` 節點用 `image_source` |
| `crates/med/src/user_panel.rs` | `PanelView` 加 `sources`、`images` 和修改時間表；根目錄換了就重建；D5 的 `forget_changed_images` |
| `crates/med/src/preview_images.rs` | `from_dir`；`of` 改成呼叫它 |
| `crates/med/src/workspace.rs` | `files_changed` 時通知各個 `PanelView`（D5）；`open_path` 先查 `open-with`，以及跳過它的 `workspace.open_as_text`（D9） |
| `crates/med/src/script.rs` | `image-size`（D7）；`open-with` 和重載時清空、`open-as-text`（D9） |
| `crates/med/Cargo.toml` | `imagesize = "0.14"` |
| `crates/med/src/tests.rs` | 見 §5 |
| `docs/lisp.md`、`docs/lisp.zh-TW.md` | Layouts 表格加 `image`；`:fit`；相對路徑從根目錄算；`rows` 裡要給高度；動畫會讓 layout 一直被呼叫（D6）；`image-size`；`open-with`、`open-as-text` |
| `examples/images.mlisp` | 看圖的插件（M4） |

## 5. 測試

`tests.rs` 照 `the_user_defines_panels` 的寫法：

1. `(image "x.png" :fit 'bogus)` 回錯誤，訊息列出五個 `:fit` 的值；`(image "")` 回錯誤；`:fit` 之外的名字當樣式處理，不認得的樣式照常報錯。
2. 一張用 `data:` 給的小 PNG：等載入完（`run_until_parked`）之後，畫面上沒有錯誤文字；不存在的檔案顯示「cannot load …」。
3. 有 `:on-click` 的 `image` 點下去會呼叫函式（確認沒有像 `Input` 一樣提早 return）。
4. 相對路徑從根目錄算：根目錄裡放一張圖，用 `"a.png"` 可以載入；`preview_images` 加上 `from_dir` 的單元測試。
5. panel tab 關掉之後，它的 `RetainAllImageCache` 被釋放（用 weak handle 檢查）。
6. 改寫圖片檔（修改時間變了），呼叫 `files_changed` 之後快取裡沒有那個路徑了；沒改的圖還在（D5）。
7. `(image-size "a.png")` 回傳正確的寬高；`data:` 的也可以；不存在的檔案和 `https:` 回傳 `nil`。
8. D6：一張兩格的 GIF 可以載入，畫面上沒有錯誤文字。layout 被呼叫的次數記下來就好，不當成測試條件（每秒幾次跟測試環境的時鐘有關）。
9. （M3）`open-with` 登記 `png` 之後，`:e a.png` 呼叫函式並傳入絕對路徑，沒有開出 editor；`A.PNG` 也算；重載 init 之後 `:e a.png` 回到「not a UTF-8 text file」。登記 `svg` 之後，`(open-as-text "a.svg")` 開出 editor，函式沒有被呼叫；同一個檔案再開一次，切到同一個 tab。
10. panel 裡的 `markdown` 節點用相對路徑的圖不會出錯（D3）。

另外照記憶 driving-med-gui 的方式，用 `bundle.sh` 和 scratch init 在真的 GUI 裡看一次：縮圖列表捲動時圖有沒有閃、`:fit` 各個值的樣子、網路上的圖、分割兩個 tab 比較兩張圖、大張照片的記憶體在關掉 tab 之後有沒有降下來、GIF 播放時的 CPU 用量（D6）。

## 6. Milestones

- [x] **M1 `image` 節點**：`Content::Image`、`:fit`、loading 和 fallback、經過共用的 hover 和 on-click（`panel::finish`，`Div` 和 `Img` 共用）；`inputs()` 和 `describe` 的錯誤訊息；量 D6 的 layout 呼叫次數，寫進 D6。這一步先用全域的 asset 快取。M2 的一部分提前做了：`PreviewImages::from_dir`、相對路徑從根目錄算，`PanelView::sync_sources` 在每次畫之前比對根目錄，換了就重建。測試 1、2、3、8 在 `panels_draw_images`，`from_dir` 的單元測試在 `preview_images.rs`。
- [x] **M2 來源與快取**：（`from_dir` 和相對路徑在 M1 做了）`PanelView` 自己的 `RetainAllImageCache`，包住整個 panel；檔案改了要重新載入（D5，下一次 render 才拿掉）；panel 的 `markdown` 用同一個來源；`image-size` 和 `imagesize` 相依套件（`Cargo.lock` 只多一行，沒有新的 crate）。測試 4、5、6、7、10 在 `a_panels_images_are_its_own`；「只有改過的檔案會被拿掉」和 `size` 的單元測試在 `preview_images.rs`。
- [x] **M3（可選）`open-with` 和 `open-as-text`**：D9。`Workspace::open`（`open_path`、`open_at`、`open_as_text` 共用）回傳 `Opened::{Editor, ByProgram, Failed}`。`:e`、`open-file`（picker、tree、oil、dired 都用它）、跳到定義都經過它。測試 9 在 `programs_open_files_of_their_own`。
- [x] **M4 文件與範例**：`docs/lisp.md`、`docs/lisp.zh-TW.md`；`docs/plugins.md`、`docs/plugins.zh-TW.md` 的 `:did` 種類加上 `opener`；`examples/images.mlisp`：一個側欄 panel 用 `rows` 列出專案裡的圖片和縮圖，enter 或點一下開成 tab，v 開在右邊的 pane；tab 裡用 `+`、`-`、`0` 縮放（D7 的 `image-size` 加上 `:width`、`:height`）；有 M3 的話，再用 `open-with` 讓 `:e` 打開圖片。GUI 實測（§5 最後一段）。範例需要的 API 如果不夠，在這一步補上並記錄下來，跟 panel-tabs 的 M5 一樣。
  - 完成時補上的 API：`plugin-owner` 也接受 `'opener`（副檔名前面的點會去掉、轉成小寫），這樣才查得到哪個插件註冊了某個副檔名的 opener。
  - 範例另外列在 README、`docs/examples.md`（含 zh-TW）、`examples/init.mlisp` 的註解和預設 init 的文字裡；`med:init` 不會自動載入它，要自己 `(use "med:images")`。
  - 測試：`the_image_viewer_example` 走過 space i、enter、`1`、`=`、`-`、`0`、`q`、`:e c.svg`、`t`；`the_examples_load_together` 也載入 `med:images`。
  - GUI 實測（副本 app，`MED_EXAMPLES_DIR` 指到 checkout）：側欄縮圖（PNG、SVG、子資料夾裡的 PNG）都畫得出來；tab 的 fit（scale-down）、`1` 變 100% 都正常；點側欄的一列會開成新的 tab；標題列和狀態列在加了 `image_cache` 外層後也正常。`=`、`-` 背景送不進去，由測試涵蓋。
  - 記憶體：只開幾張圖看不出問題，所以 D4 維持 `RetainAllImageCache`，暫時不做 LRU。

## 7. 已確認（2026-12-07）

- **Q1** 相對路徑從哪裡算？→ 從專案根目錄算（D3）。沒有選的做法：只接受絕對路徑，讓插件自己用 `:root` 組出來。
- **Q2** GIF、動態 WebP 怎麼處理？→ 照常播放，接受畫面上有動畫時 layout 一直被呼叫（D6）。沒有選的做法：只畫第一格；或先做「layout 參數沒變時重用 `Node`」再播。
- **Q3** 記憶體？→ 第一版每個 panel 用 `RetainAllImageCache`，看過的圖都留著；M4 用起來太高再換成有上限的 LRU（D4）。
- **Q4** 登記給插件的 SVG 這類文字檔，要怎麼用 editor 開？→ 新增 `open-as-text` 函式和 `workspace.open_as_text` 指令（D9）。
