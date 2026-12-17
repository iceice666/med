[English](lisp.md) | 繁體中文

# 腳本

## 面板

程式可以加入面板：編輯器左右兩側的側邊欄、視窗底部的長條、浮在編輯器上的彈出視窗，以及取代編輯器的整個畫面。

```lisp
(def notes '("call Ada" "ship it"))

(defpanel 'notes :at 'right :width 240
  (fn (panel)
    (col :width 'full :height 'full :bg 'sidebar
      (text "Notes" :bold true :padding-x 12 :height 32)
      (rows notes :grow true
        (fn (note)
          (row :width 'full :height 24 :padding-x 12
               :hover (list :bg 'list-hover)
               :on-click (fn () (set! notes (filter (fn (n) (not (= n note))) notes)))
            (text note)))))))

(defcommand "user.notes" "Show or hide my notes" (fn () (toggle-panel 'notes)))
(bind 'normal "<Space>n" "user.notes")
```

`defpanel` 接受一個名稱、選項 `:at`（`'left`、`'right`、`'bottom`、`'popup`、`'full`、用於[狀態列與標題列](#狀態列與標題列)的 `'status` 和 `'title`，或用於[分頁](#分頁中的面板)的 `'tab`）、`:width`、`:shown`（一開始就顯示）和 `:contexts`（見下文），以及一個版面。`show-panel`、`hide-panel` 和 `toggle-panel` 顯示與收起面板，`panel-shown?` 則查詢它是否顯示中。彈出視窗的高度等於其內容的高度，點擊它旁邊或按 escape 會將它收起。底部面板的高度同樣等於其內容的高度，橫跨整個視窗、位於狀態列上方，並在 `'full` 面板之下仍然保留；它不會搶走上方內容的按鍵與點擊，因此適合用來顯示輸入命令時的資訊。`set-layout` 可替已定義的面板換上另一個版面。

### 狀態列與標題列

狀態列與標題列由視窗自己繪製，直到有程式為其中之一提供版面：位於 `'status` 的面板會取代狀態列繪製，位於 `'title` 的面板則畫在標題列中；標題列仍可拖曳來移動視窗、雙擊來縮放，在 macOS 上則從視窗按鈕之後開始。這樣的面板一經定義就會顯示；`hide-panel` 會讓視窗恢復自己的列，版面出錯時也會如此（狀態列會提示錯誤），直到該面板再次被賦予版面。同時有多個顯示時，繪製最後定義的那一個。視窗自己的標題列顯示專案目錄，點擊它會執行 `workspace.switch_project`：載入了 `picker.mlisp` 時列出開過的專案，否則請你選擇一個目錄。

```lisp
(defpanel 'mine :at 'status
  (fn (panel)
    (row :width 'full :height 24 :padding-x 8 :gap 12 :align 'center :bg 'status-bar
      (text (or (get panel :cmdline) (get panel :path) "") :grow true)
      (text (str (get panel :line) ":" (get panel :col))))))
```

除了每個面板都有的內容之外，列的 `panel` 還包含視窗的列會顯示的資訊，沒有東西可顯示時為 `nil`：

| 名稱 | 內容 |
| --- | --- |
| `:title` | 視窗標題，例如 `"src/main.rs — med"` |
| `:directory` | 專案目錄，家目錄寫成 `~`，例如 `"~/code/med"` |
| `:mode`、`:mode-label` | 模式，分別是 `(mode)` 給出的形式與狀態列顯示的名稱：`'normal`、`"NORMAL"` |
| `:path`、`:scratch` | 正在編輯的檔案（相對於專案根目錄）；非檔案分頁的名稱 |
| `:modified` | 是否有尚未寫入的變更 |
| `:line`、`:col` | 游標位置，從 1 開始計算 |
| `:language` | `"rust"`，或 `"text"` |
| `:cmdline` | 輸入中的命令列，例如 `":wq"` 或 `"/foo"` |
| `:cmdline-before`、`:cmdline-after` | 命令列游標前後的文字，例如 `":w"` 和 `"q"`；兩者合起來就是 `:cmdline` |
| `:cmdline-preedit` | 輸入法正在游標處組字、尚未送出的文字 |
| `:message` | 最後一則訊息，直到下一次按鍵 |
| `:diagnostic` | 游標處診斷的第一行 |
| `:pending` | 目前已輸入的命令按鍵，例如 `"2d"` |
| `:recording` | 正在錄製巨集的暫存器 |
| `:errors`、`:warnings` | 所有檔案中各類診斷的數量 |
| `:lsp` | 檔案的語言伺服器正在做什麼 |
| `:branch` | 專案目前所在的分支 |

沒有開啟任何檔案時，會有一個空的 `[No Name]` 分頁，下一個開啟的檔案會取代它：它有 `:mode`，但沒有任何來自檔案的資訊。省略 `:cmdline` 的狀態列會讓 `:` 的輸入看不見。要畫出命令列的游標，把 `(caret)` 放在 `:cmdline-before` 與其餘部分之間：它沒有寬度，但輸入法會把候選視窗放在它所在的位置；沒有 `(caret)` 時，候選視窗會在列的角落。範例見英文版文件或 [`examples/statusline.mlisp`](../examples/statusline.mlisp)。[`examples/statusline.mlisp`](../examples/statusline.mlisp) 就是視窗原本的狀態列，各列的顏色是 `'status-bar`、`'title-bar`、`'title-bar-border` 和 `'tab-bar`。

### 版面

面板的外觀就是它的版面：一個在每次繪製面板時被呼叫、用來描述面板的函式。

| 函式 | 產生 |
| --- | --- |
| `(row styles... children...)`、`(col ...)` | 子元素排成的一列或一欄 |
| `(text value styles...)` | 文字 |
| `(grid :columns list styles... rows...)`、`(grid-row styles... cells...)` | 排成欄的一列列方框：每一列是一個 `grid-row`，每欄一個方框；見「以文字呈現的版面」一節 |
| `(rows list styles... function)` | 可捲動的清單；函式描述每一列 |
| `(input name styles...)` | 一行輸入框 |
| `(markdown value styles...)` | 以 Markdown 解讀的文字：標題、清單、程式碼、表格、連結 |
| `(image src styles...)` | 一張圖片：見「圖片」一節 |
| `(caret styles...)` | 列畫出命令列游標的位置，供輸入法使用 |

樣式是 `:name value` 成對的值：`width` 和 `height`（像素或 `'full`）、`grow`（`true`，或與其他同樣會伸展的元素分配剩餘空間時的比例）、`shrink`、`padding-x` `padding-y` `padding-left` `padding-right`、`offset-x` 和 `offset-y`（把元素從排版位置向右、向下移動的像素，周圍的元素不受影響）、`gap`、`align` 和 `justify`（`'start` `'center` `'end`，以及 `'between`）、`bg`、`color`、`border` `border-top` `border-right` `border-bottom` `border-left`、`border-color`、`rounded`、`size`（文字大小）、`bold`、`underline`、`mono`、`nowrap`、`clip`、`truncate`（在文字分頁中：只排一行，太長就截斷並加上 `…`）；`hover`，滑鼠懸停時套用的樣式清單，例如 `(list :bg 'list-hover)`；`on-click`，一個命令名稱或函式；以及 `on-scroll` 和 `on-drag`，以 `dx` `dy` 呼叫的函式：滑鼠滾輪或觸控板捲動這個框的像素，或按住按鍵拖曳時指標自上次呼叫以來移動的像素。顏色可以是主題中的顏色（`'sidebar`、`'muted-foreground`、`'list-active`、`'warning`…）或 `"#rrggbb"`。

主題的顏色有 `accent` `accent-foreground` `background` `border` `danger` `foreground` `info` `link` `list-active` `list-hover` `muted` `muted-foreground` `popover` `popover-foreground` `primary` `selection` `sidebar` `sidebar-border` `sidebar-foreground` `status-bar` `success` `tab-bar` `title-bar` `title-bar-border` `warning`，以及主題檔的 `base.*` 顏色：`red` `green` `blue` `yellow` `magenta` `cyan`，每個都另有一個 `-light`（例如 `'red-light`）。med 自己的顏色有 `cursor-inactive`（鍵盤不在的窗格中，游標的外框）、`color-column` `indent-guide` `indent-guide-active` `whitespace` `fold` `search` `flash-target` `flash-label` `flash-label-foreground` `git-added` `git-modified` `git-deleted` `diff-added` `diff-added-word` `diff-removed` `diff-removed-word` `diff-filler`（diff 各行的背景、改動的字詞，以及一邊沒有對應行的地方）`diagnostic-error` `diagnostic-warning` `diagnostic-info` `diagnostic-hint` `terminal-foreground` `terminal-background` `terminal-cursor` `terminal-selection` `popup-overlay`（popup 面板後方的遮罩），以及 terminal 的 16 色：`terminal-black` `terminal-red` `terminal-green` `terminal-yellow` `terminal-blue` `terminal-magenta` `terminal-cyan` `terminal-white`，每個另有 `bright-` 版本（例如 `'terminal-bright-red`）；主題檔也可以指定這些顏色（見 `docs/keys.zh-TW.md`）。版面用名字指定的顏色會隨主題改變。程式也可以讀取這些顏色，或用自己的顏色取代：

```lisp
(theme-color 'red)                    ; "#f38ba8"，目前主題的顏色
(theme-color 'selection)              ; "#9399b24d"：半透明
(set-theme-color 'accent "#cba6f7")   ; 從現在起蓋過每個主題
(set-theme-color 'accent 'magenta)    ; 或主題的另一個顏色
(set-theme-color 'accent nil)         ; 改回主題自己的
```

程式設定的顏色會一直蓋過之後套用的主題，直到程式把它拿掉，或 init 檔重新執行為止。程式若存下了 `theme-color` 的結果，可以用 `theme-changed` hook 得知主題帶來了不同的顏色；這個 hook 會收到主題的名稱，也適合用來只為某個主題設定顏色。init 檔選的主題在任何視窗開啟前就已套用，那次不會觸發這個 hook，所以請在設定主題之後先讀一次顏色。

值為 `nil` 的樣式會被忽略，`nil` 子元素也等於沒有子元素，所以依值而定的內容可以用 `if`、`when` 和 `cond` 撰寫。子元素也可以是字串，或像 `map` 產生的子元素清單。

版面的 `panel` 包含 `:name`、`:file`（正在編輯的檔案，或 `nil`）、`:root` 和 `:focused`。面板顯示的其他任何內容都屬於程式自己：用 `def` 保存、用 `set!` 修改的值。每當任何程式執行完畢，面板都會重繪，所以點擊後改變的值會立即顯示。

`rows` 只繪製可見範圍內的列，而這些列必須等高。它的函式會以清單中的一個值被呼叫；若函式接受第二個引數，還會傳入該值在清單中的位置。`:reveal` 指定要保持在可見範圍內的列，`:top` 指定要位於頂端的列：兩者任一改變時，清單就會捲動。

`input` 自行保存它的文字。`:placeholder` 在內容為空時顯示，`:on-change` 在每次輸入時以文字被呼叫，`:on-submit` 則在按下 enter 時被呼叫。`(input-text panel name)` 讀取文字，`(set-input panel name text)` 寫入文字。`set-input` 不會呼叫 `:on-change`。這兩個函式都是在按鍵之後稍晚才被呼叫，拿到的是那時輸入框裡的文字：如果程式在這之間設定了文字，它們拿到的就是程式設定的文字。

`markdown` 的高度與它顯示的內容相同，除非給它 `:scroll true`：此時它的高度由樣式決定（`:grow true` 或 `height`），放不下的部分可以捲動。

版面只負責描述：繪製期間它不能綁定按鍵或執行命令，不過它交給 `on-click`、`on-scroll`、`on-drag` 和輸入框的函式在被呼叫時可以。出錯的版面會以其錯誤訊息的形式繪製。版面在面板每次繪製時都會執行，所以能用的步數比其他程式少得多（20 萬步，`rows` 的每一列也各有這麼多）。`:lisp-stats` 會列出每個面板最近一次繪製的成本：版面用了幾步、多久，以及它的列表中顯示出來的列加起來用了幾步、多久。

### 鍵盤

`(focus-panel name)` 顯示面板並把鍵盤交給它，若面板有輸入框則交給輸入框；`(panel-focused? name)` 查詢面板是否持有鍵盤，`(focus-editor)` 則把鍵盤交還給編輯器。點擊面板不會改變鍵盤所在的位置。持有鍵盤的面板被收起時，鍵盤會交還給它原本的來處。

持有鍵盤的面板會在以自己名稱命名的表中查找按鍵：

```lisp
(defcommand "user.close-notes" "Put my notes away" (fn () (hide-panel 'notes)))
(bind 'notes "q" "user.close-notes")
```

`:contexts` 指定其他的表，最具體的放在最前面：可以是一個清單，或回傳清單的函式，適用於按鍵依顯示內容而定的面板。插件畫面的是 `(fn () (list (str "plugins." plugins-tab) "plugins"))`。查完這些表之後，除了彈出視窗以外的面板都會再查 `panel`，這是所有面板共用的表：範例按鍵在那裡把 `:` 綁到 `workspace.command_line`，它會開啟正在編輯的窗格的命令列（`(run "workspace.command_line" "e ")` 開啟時命令列上已經有 `e `）。面板的輸入框持有鍵盤時，會打出字元的按鍵不查 `panel`，所以在輸入框中打的 `:` 會留在輸入框裡。沒有任何表認得的按鍵會交給面板的輸入框。開著輸入法（例如中文或日文）時，輸入框持有鍵盤期間打的字母，macOS 會先交給輸入框，任何表都看不到：有輸入框的面板，按鍵最好用 ctrl 鍵，或不會打出字的鍵（`<Up>`）。像 `<C-w>h` 這種以 ctrl 鍵開頭、要再等下一個鍵的組合仍然會送到表：在它按完之前，面板會把鍵盤從輸入框拿回來。輸入法正在組字時（文字有底線），所有按鍵都歸輸入法，ctrl 鍵也是。

### 分頁中的面板

以 `:at 'tab` 定義的面板會像檔案一樣，開在窗格的分頁裡，而不是放在編輯器旁邊。它可以有很多個分頁，每個分頁開啟時都帶著自己的值，版面以 `:arg` 讀取。因此同一個面板可以把兩樣東西並排顯示。

```lisp
(defpanel 'pr :at 'tab
  (fn (panel)
    (col :width 'full :height 'full :padding-x 12
      (text (str "Pull request " (get panel :arg)) :bold true :height 32))))

(open-panel-tab 'pr 12 :title "#12")                ; 開在這裡的分頁
(open-panel-tab 'pr 15 :title "#15" :split 'right)  ; 開在旁邊新的窗格
```

| 函式 | 做的事，或回傳的值 |
| --- | --- |
| `(open-panel-tab name [arg] [:title t] [:split 'right\|'down])` | 切換到這個面板以 `arg` 開啟的分頁，沒有就開一個，開在正在編輯的窗格，或往右、往下分割出的新窗格：回傳分頁的編號 |
| `(panel-tab)` | 正在編輯的分頁若是面板的分頁：`(:id :name :arg :title)`，否則為 `nil` |
| `(panel-tabs)` | 所有面板的分頁，從左上角的窗格開始，不論是否顯示 |
| `(set-panel-tab-title id title)` | 把分頁改名為 `title`，給 `nil` 則改回面板的名稱；沒有這個分頁時為 `false` |
| `(close-panel-tab id)` | 關閉分頁；沒有這個分頁時為 `false` |

以同一個面板和相等的值再次開啟時（`'(2 "b")` 等於 `(list 2 "b")`），會是同一個分頁，並像檔案的分頁一樣移到正在編輯的窗格。沒給標題時，分頁以面板的名稱命名；沒給值時，一個面板只有一個分頁。`:title nil` 和 `:split nil` 等於沒給。分頁中的版面會拿到 `:arg`，以及分頁的編號 `:tab`；`:file` 為 `nil`，因為分頁不是檔案，在裡面 `workspace.save`（範例按鍵中的 `cmd-s`）也沒有東西可寫。`show-panel` 和 `focus-panel` 不能用在分頁用的面板上，`open-panel-tab` 則只能用在這種面板上；`input-text` 和 `set-input` 可以用分頁的編號取代名稱。`(panes)` 以 `:panel` 給出窗格所顯示的分頁編號。

分頁顯示在正在編輯的窗格時會持有鍵盤；若有輸入框，則交給輸入框。它先在自己的表（或它的 `:contexts`）中查找按鍵，再查所有分頁共用的 `panel-tab` 表，最後查 `panel`。範例按鍵在 `panel-tab` 綁了 `<C-w>`，用來在窗格之間移動；在 `panel` 綁了 `:`：在這個命令列上打的命令作用於分頁所在的窗格，所以 `:q` 會關閉分頁，`:e` 會在它旁邊開啟檔案。命令可以用 `(panel-tab)` 知道按鍵是在哪個分頁按下的：

```lisp
(defcommand "user.pr-refresh" "Fetch the pull request again"
  (fn () (message (str "Fetching #" (get (panel-tab) :arg)))))
(bind 'pr "r" "user.pr-refresh")
(add-hook 'panel-tab-closed
  (fn (id name arg) (when (= name "pr") (message (str "#" arg " closed")))))
```

分頁關閉時（`close-panel-tab`、`:q`、關閉其他分頁）會以分頁的編號、面板的名稱和它的值呼叫 `panel-tab-closed` hook，讓程式釋放為它保存的東西；關閉視窗時則不會呼叫。面板的分頁不會保留到下次開啟。重新執行 init 檔時分頁會留著：重新定義的面板會畫出它們，面板沒有重新定義的分頁則會說明原因。

### 圖片

`(image src styles...)` 畫出一張圖片。`src` 可以是檔案（相對於專案資料夾的路徑，或從 `/` 開始的路徑）、`file:` 或 `data:` URL，或網路上的圖片（用 curl 下載）。格式可以是 png、jpeg、gif、webp、svg、bmp、tiff、ico 或 avif。除了樣式之外，它還接受 `:fit`，決定圖片放進形狀不同的框時怎麼填：`'contain`（整張圖，放得下的最大尺寸；預設）、`'cover`（填滿整個框，裁掉放不下的部分）、`'fill`（拉伸）、`'scale-down`（跟 `'contain` 一樣，但不會比原圖大）或 `'none`（原本的大小）。沒給 `:width` 和 `:height` 時，大小就是圖片原本的大小；在 `rows` 裡每一列都一樣高，所以要給高度。載入完成前框是空的，載入失敗會顯示原因。`:hover` 和 `:on-click` 跟其他節點一樣。

```lisp
(defpanel 'shots :at 'right :width 220
  (fn (panel)
    (col :gap 8 :padding-x 8
      (image "docs/shot.png" :width 'full :height 120 :fit 'cover)
      (image "https://example.com/logo.svg" :height 32))))
```

`(image-size src)` 回傳檔案或 `data:` URL 中圖片的 `(寬 高)`，只讀檔案開頭；網路上的圖片，或不是圖片的檔案回傳 `nil`。SVG 的大小就是它畫出來的大小，取自 `width` 和 `height`，沒有的話取自 `viewBox`。版面可以用它縮放圖片，例如 `(image src :width (* 2 (first size)) :height (* 2 (nth 1 size)))`。

面板會保留它載入過的圖片，直到面板關閉；分頁的則保留到分頁關閉。med 重新讀取硬碟時（視窗回到前景、`workspace.sync`、med 寫入檔案），檔案有變動的圖片會重新載入。會動的圖片（gif、webp）在視窗位於前景時會播放，而且每播一格就會呼叫一次面板的版面，大約每秒一百次：這種面板的版面要寫得快。面板中 `markdown` 的圖片也從專案資料夾找起。

`(open-with extensions function)` 把這些副檔名的檔案（一個字串或字串清單，大小寫不拘，有沒有點都可以）交給函式，以完整路徑呼叫它，而不是開成編輯器：`:e`、`open-file`、檔案樹和 picker 都會用它開啟。函式給 `nil` 則交還給編輯器。已經在編輯器中開啟的檔案會留在那裡。`(open-as-text path)` 和 `workspace.open_as_text` 命令則照樣用編輯器開啟檔案，例如要修改的 SVG。命令沒給檔名時，會開啟執行它的面板分頁當初開啟時所帶的值（如果那是一個路徑）。

```lisp
(open-with '("png" "jpg" "svg")
  (fn (path) (open-panel-tab 'viewer path :title (path-name path))))
```

[`examples/images.mlisp`](../examples/images.mlisp) 就是這樣的看圖工具：側欄列出專案的圖片，每張圖開成一個分頁，用 `+` 和 `-` 縮放，用 `h` `j` `k` `l` 或滑鼠移動。

### 程式可以查詢的資訊

需要時間的操作會接受一個函式，用答案呼叫它，並立即回傳。

| 函式 | 給出 |
| --- | --- |
| `(current-file)`、`(project-root)` | 編輯器目前的位置 |
| `(recent-projects)` | 開過視窗的目錄，最近的在前，只列出仍存在的 |
| `(open-project dir)` | 叫出某個目錄的視窗：已開在該目錄上的那個，或開一個新的 |
| `(recovery-files)` | 專案裡留有 med 停下時未存檔修改的檔案：`((:path :time :stale)...)`，路徑相對於根目錄，保留的時間是 1970 年起的秒數，`:stale` 表示檔案在那之後變了，只有 `:recover` 會套用 |
| `(save-files)` | 把視窗裡有修改的檔案照文字原樣存檔，不像 `:w` 那樣排版；硬碟上已經變了的檔案、insert 打到一半的檔案和沒有檔案的分頁不存。不在狀態列說話，回傳存了的路徑 |
| `(buffer-language)` | 目前顯示的分頁的語言，名稱與狀態列相同：`"rust"`，沒有語言時為 `"text"` |
| `(open-file path [line [column]])` | 在分頁中開啟檔案，並跳到某個位置（從 1 開始計算） |
| `(set-locations places [:title text] [:replace true])` | 把這些位置變成 `]q` 和 `:cn` 走的那份清單，游標不動。每個位置至少要有 `:path` 和 `:line`；沒有 `:col` 就是第 1 欄，沒有 `:text` 就用那一行的文字，其他欄位原樣保留。有 `:replace` 時，現在用的清單如果名稱相同就被取代。回傳位置的個數 |
| `(locations)` | 現在用的清單：`(:title :index :count :list :lists :places)`。`:index` 是上次去的位置（從 0 起算），還沒去過是 `nil`；`:list` 和 `:lists` 是它在保留的清單中是第幾份、共幾份（從 1 起算）；位置的格式同 `grep` 的，行和欄是現在的，每個帶有自己的 `:index`。沒有清單時是 `nil` |
| `(location-go n)` | 前往清單的第 `n` 個位置（從 0 起算），和 `:cc` 一樣；回傳有沒有那個位置 |
| `(list-dir path [all])` | 目錄的內容：`((:name :path :dir)...)`，除非指定 `all`，否則不含 git 忽略的項目 |
| `(path-name p)`、`(path-parent p)`、`(path-join a b...)` | 路徑的各部分 |
| `(file-exists? path)`、`(dir? path)` | 該處是否存在任何東西；是否為目錄 |
| `(file-info path)` | 該處的資訊，若為連結則是連結本身而非其指向的目標：`(:name :path :kind :dir :size :modified :mode :links :uid :gid :target)`，或 `nil` |
| `(regex-match pattern text)` | 第一個符合項及各群組的符合內容，或 `nil` |
| `(regex-replace pattern text replacement)` | 取代每個符合項，`$1` 與 `${name}` 代表群組 |
| `(spawn program arguments dir function)` | 在 `dir`（`nil` 表示專案目錄）中、以專案環境執行程式；函式會收到 `(:status :out :err)` 和 `nil`，或 `nil` 和無法執行的原因 |
| `(walk-files function)` | 專案的每個檔案，以相對於根目錄的路徑表示 |
| `(fuzzy query list limit [fields])` | 幾個字母所能代表的文字，最佳者優先，以路徑的方式比對。給了 `fields`（一個名稱或一串名稱）時，`list` 是像 `(:label "a" :detail "b")` 這樣的列，回傳的是在那些名稱後面的值裡依序含有這些字母的列。最符合的排在前面，一樣符合的維持原本的順序。query 裡用空白分開的每個字都要找得到，大寫字母只符合大寫字母。沒有 query 時，照原樣回傳前 `limit` 個 |
| `(grep query limit function)` | 符合的行：`((:path :file :line :col :text)...)` |
| `(workspace-symbols query limit function)` | 執行中的語言伺服器找到的專案符號，格式同 `grep` 的位置，`:text` 是種類和名稱 |
| `(structural-search pattern language limit [replacement] function)` | 結構符合 pattern 的程式碼，格式同 `grep` 的位置，另有 `:end-line :end-col :match :captures`，給了 replacement 時還有 `:replacement`：見[依結構找程式碼](#依結構找程式碼) |
| `(structural-check pattern language [replacement])` | 輸入中的 pattern 或 replacement 哪裡有問題；沒有問題時是 `nil` |
| `(structural-replace pattern replacement language [places] function)` | 把每個符合處換成 replacement，或只換 `places` 中的那些，在分頁裡和磁碟上：`(:changes :files :skipped)` |
| `(git what arguments... function)` | 存放庫：見 `crates/med/src/host.rs` |
| `(bindings table [keys])` | 在模式或面板的表中，可接在 `keys` 之後的按鍵 |
| `(commands)` | 每個命令：`((:name :description :ex :keys :argument :engine)...)`，見[正在輸入的按鍵](#正在輸入的按鍵) |
| `(tabs)` | 視窗的每個分頁：`((:pane :tab :shown :focused :path :file :scratch :terminal :panel :title :modified :used)...)`，見[正在編輯的檔案](#正在編輯的檔案) |
| `(show-tab pane tab)` | 讓窗格顯示它的某個分頁，並把鍵盤焦點給它；回傳有沒有這個分頁 |
| `(after milliseconds function)` | 在那麼多毫秒後呼叫，並回傳一個計時器，可用 `(cancel timer)` 取消 |
| `(add-hook name function)` | 某事發生時呼叫 |

程式也能更改磁碟上的內容。以下每個函式完成後回傳 `nil`，否則回傳出錯的原因；不是從根目錄開始的路徑以專案為基準：

| 函式 | 作用 |
| --- | --- |
| `(rename-file from to)` | 移動檔案或目錄，絕不覆蓋其他檔案；開著它的分頁會一起跟過去，有要求的語言伺服器會一併修改其他要跟著改的地方（例如 import 它的那幾行） |
| `(copy-file from to [function])` | 複製檔案，或連同所有內容複製目錄，連結以連結形式複製，絕不覆蓋其他檔案；給了函式時在背景執行，函式會收到 `copy-file` 本來會回傳的值 |
| `(delete-file path [forever])` | 把檔案或目錄移到垃圾桶，或永久刪除 |
| `(make-dir path)` | 建立目錄，以及它所在的各層目錄 |
| `(make-file path)` | 建立空檔案，絕不覆蓋已存在的東西 |
| `(make-link target path [hard])` | 在 `path` 建立指向 `target`（照原樣寫入）的符號連結，或硬連結 |
| `(set-file-mode path mode)` | 權限，如同 chmod：`493` 或 `"755"` |

每個視窗就是一個專案。`:project dir`（`workspace.open_project`）會在新視窗中開啟另一個專案；如果已經有視窗開在那個目錄上，就把它叫到前面；點擊標題列上的目錄（`workspace.switch_project`）也可以切換專案。在最後一個分頁上 `:q`、`:qa`（`workspace.quit_window`），或關閉視窗，都只會關掉那一個視窗；`cmd-q`（`workspace.quit_all`）則會結束所有視窗，並保存每個視窗的 session。哪些 panel 開著由各個視窗各自決定；init 檔開啟的 panel 會出現在每個視窗。開過的專案列在 `MED_STATE_DIR` 底下的 `projects`。所有視窗共用同一個直譯器，所以程式中的名稱在每個視窗裡都相同：要保存某個專案的資料，應以 `(project-root)` 區分，就像 `tree.mlisp` 和 `picker.mlisp` 那樣。命令、hook 與點擊都在它們來自的視窗中執行；layout 則從 `:root` 得知所屬視窗的專案。

hook 有 `opened`（視窗已開啟，且有專案）、`files-changed`（有檔案被儲存、視窗回到前景，或執行了 `workspace.sync`）、`locations`（一份可供選擇的位置清單，例如某個名稱的參照、它的實作，或檔案中的符號；清單有留下來給 `]q` 走時，每個位置帶有 `:index`，可以交給 `(location-go index)`）、`locations-changed`（位置清單換了一份，或前往了清單的另一個位置；沒有引數，清單用 `(locations)` 讀）、`keys-pending`（見下文）、`terminal-exited`（見 Terminal 一節）、`theme-changed`（見「版面」一節）、`panel-tab-closed`（見「分頁中的面板」一節）、`window-blurred` 和 `window-focused`（視窗不再接收按鍵，或再次接收按鍵；`auto-save.mlisp` 在前者時存檔）、`git-mark-clicked`（點了行號旁 git 的標記：以該行的行號（從 1 起算）呼叫，游標會移到那一行），以及與正在編輯的檔案相關的 hook（見後文）。

### 依結構找程式碼

`structural-search` 和 `structural-replace` 依程式碼的結構來找，而不是依文字，就像 IntelliJ IDEA 的 structural search。pattern 是該語言的程式碼，在可以是任何東西的地方寫 `$name$`：`$x$.unwrap()` 就是每一個 `unwrap` 呼叫，不管是對什麼呼叫。

- `$name*$` 是並排的任意多個東西，零個也可以，例如呼叫的參數：`go($args*$)`。
- `$_$` 是任何東西，不會保留下來。
- 同一個名稱用兩次，兩處必須是相同的文字：`$x$ == $x$`。
- 空白、換行、註解，以及東西之間的逗號都不算。
- `$name$` 代表程式碼中完整的一部分，不會是一個字或字串的一小段。

language 是 `(buffer-language)` 給的那種名稱，`nil` 表示目前分頁的語言。只會搜尋專案中該語言的檔案；開在分頁裡的檔案以分頁中的內容為準，包含還沒寫入的修改。每個符合處的格式同 `grep` 的位置，另外加上結束的位置、符合的文字（`:match`），以及每個名稱在那裡代表的文字（`:captures`，例如 `(:x "first()")`）。符合處可以在另一個符合處裡面。和 `grep` 一樣，搜尋會先等一下，而且 `grep`、`workspace-symbols` 和 `structural-search` 之中只有最後一次要求的會得到回答。

replacement 是含有 pattern 中那些名稱的文字，每個名稱代表在那裡找到的東西。第一行之後的每一行，會加上符合處起始那一行的縮排。把 replacement 給 `structural-search` 時，每個位置會用 `:replacement` 告訴你它會被換成什麼。開在分頁裡的檔案在分頁中修改、不會寫入；其他檔案直接在磁碟上修改，無法復原。把 `structural-search` 給的位置交給 `structural-replace`，就只會換那些，程式可以藉此逐一詢問。在另一個符合處裡面的符合處，留給下一次取代。

有些符合處會保持原樣，並算進 `:skipped`：在尋找期間有變動的檔案中的那些，以及裡面有註解、而那個註解不在任何 `$name$` 之內的那些，因為取代會把註解弄丟。`structural-search` 給這種符合處的 `:replacement` 是 `nil`。

```lisp
(structural-search "$x$.unwrap()" 'rust 100
  (fn (places) (message (length places) " calls of unwrap")))
(structural-replace "$x$.unwrap()" "$x$?" 'rust
  (fn (done) (message (get done :changes) " changed")))
```

不是該語言程式碼的 pattern，以及含有 pattern 裡沒有的名稱的 replacement，都算是程式的錯誤，程式會立刻停下；`structural-check` 則只說出哪裡有問題，不會停下。[`examples/structural.mlisp`](../examples/structural.mlisp) 就是用這些做成的彈出視窗。

### 正在輸入的按鍵

程式可以追蹤正在輸入的命令，以顯示接下來可以按什麼。每當目前已輸入的按鍵所等待的東西改變時，`keys-pending` hook 就會被呼叫：當它們不再等待任何東西時以 `nil` 呼叫，在那之前則以下列內容呼叫

| 名稱 | 內容 |
| --- | --- |
| `:tables` | 下一個按鍵會在其中查找的按鍵表，第一個認得該鍵的表決定結果：分頁自己的表，然後是它所在模式的表，例如 `("normal")` 或 `("listing.insert" "insert")`，或面板的表，例如 `("plugins.installed" "plugins")` |
| `:keys` | 目前已輸入的綁定開頭，例如 `"<Space>"`；在次數或運算子之後為 `""`，此時表中任何綁定都可以接著輸入 |
| `:typed` | 命令目前為止的每個按鍵，例如 `"2dg"` |
| `:awaiting` | 當下一個按鍵不經查找而照原樣取用時（在 `"` 或 `ctrl-r`、`f` 或 `r` 或 `ctrl-v`、`di`、`m`、`s` 之後），為 `'register`、`'char`、`'text-object`、`'mark` 或 `'flash` |

`(bindings table keys)` 依按鍵記法的順序列出可以接續的內容，每項為 `(:key :keys :command :description :to :prefix)`：該按鍵（`"f"`）與包含它的完整按鍵（`"<Space>f"`）、它們綁定的命令及其自我描述（vim 引擎自己的命令只有名稱，所以為 `nil`），或者它們所代表的按鍵（`:to`），以及是否有更長的綁定從那裡繼續。不給 keys 時，會列出每個綁定的第一個按鍵。`app` 表無法列出。

`(commands)` 則是反過來，從命令查它的按鍵。它列出每個命令：先是 `run` 和命令列可以執行的，依名稱排序，然後是 vim 引擎自己的。每項為 `(:name :description :ex :keys :argument :engine)`。`:ex` 是命令列認得它的各個名稱，最短的在前（`("w" "write")`）。`:keys` 是綁定到它的每個按鍵，每個是 `(:table "normal" :keys "<Space>w")`，涵蓋各模式的表、分頁的表、面板的表與 `app`。命令列會替它補完引數時（例如 `:e` 之後的檔案），`:argument` 是 `'file` 或 `'command`，否則為 `nil`。vim 引擎自己的命令 `:engine` 為 true：它們只能由按鍵執行，也沒有描述。這和 `:help` 顯示的是同一份資料，`picker.mlisp` 用它列出命令，讓人打幾個字母選一個來執行。

```lisp
(def timer nil)
(add-hook 'keys-pending
  (fn (pending)
    (cancel timer)                      ; nil 是從未存在的計時器
    (when pending
      (set! timer (after 300 (fn () (message (get pending :typed) " …")))))))
```

## 正在編輯的檔案

程式可以讀取目前顯示的分頁中的檔案、編輯它並加上標記。位置是 `(line column)`，兩者都從 1 開始計算；範圍的結尾是緊接在範圍之後的位置。

| 函式 | 給出或作用 |
| --- | --- |
| `(cursor)`、`(set-cursor line column)` | 游標的位置；將它移到別處 |
| `(language-at [line column])` | 某個位置的文字的語言，沒給位置就是游標所在的地方，名稱和 `(buffer-language)` 給檔案的一樣。檔案裡有另一種語言的程式碼時，是那個位置所在的程式碼的語言：Markdown 檔案的 Rust 區塊裡是 `"rust"`，HTML 檔案的 `<script>` 裡是 `"javascript"` |
| `(mode)` | `'normal` `'insert` `'replace` `'visual` `'visual-line` `'visual-block` `'command` |
| `(selection)` | `(:start :end :text :kind)`，或 `nil` |
| `(line-count)`、`(buffer-line n)` | 行數；某一行的文字 |
| `(modified?)` | 是否有尚未寫入的變更 |
| `(buffer-text [start end])` | 全部文字，或兩個位置之間的文字 |
| `(visible-lines)` | 畫面上的第一行與最後一行 |
| `(insert text)` | 在游標處插入文字 |
| `(edit start end text)` | 以文字取代兩個位置之間的內容：一次復原即可撤銷 |
| `(feed-keys keys)` | 如同鍵盤一般輸入按鍵：`"ciwfoo<Esc>"` |
| `(diagnostics)` | 此檔案的診斷：`((:line :col :end-line :end-col :severity :message :source :code :href :tags :related)...)`。`:source` 與 `:code` 是來源和它在那裡的代碼（`"rustc"`、`"E0308"`），`:href` 是說明它的網頁，沒有時為 nil；`:tags` 在伺服器有標示時含有 `unnecessary` 與 `deprecated`；`:related` 是它提到的其他位置，每個是 `(:path :line :col :text)` |
| `(all-diagnostics)` | 所有檔案的診斷，以位置表示：`((:path :file :line :col :text :severity :source :code)...)`。開在分頁裡的檔案，位置是診斷現在在文字中的位置，有還沒寫入的修改時也一樣 |
| `(decorate group decorations)` | 以新的裝飾取代該群組在檔案上原有的裝飾 |
| `(buffer-hunks)` | 行號旁標記所顯示、相對於 HEAD 的變更（需開啟 `git-gutter` 選項）：`((:kind :from :to :old-text)...)`，`:kind` 為 `added`、`modified` 或 `deleted`，行的範圍從 `:from` 到 `:to`（不含 `:to`；刪掉的行沒有行，它們原本在 `:from` 之前），`:old-text` 是被取代的那幾行 |
| `(buffer-hunk [line])` | 該行所標記的那一塊變更，預設為游標所在行：該行在其範圍內的，或該行正上方、正下方被刪掉的行；沒有則為 nil |
| `(revert-hunk [line])` | 把那一塊變更的行還原成 HEAD 的樣子，一次就能復原（undo）；回傳是否有那一塊 |

裝飾是一份名稱與值的清單。帶有 `:line` 時是針對某一行的裝飾：`:sign` 在行號旁放一個字元，`:text` 在行尾之後加上文字，`:bg` 是整行的背景色。帶有 `:start` 與 `:end` 時是針對該段文字的裝飾，可使用 `:bg` 和 `:color`。`:color` 也是標示或文字的顏色。周圍的行增減時，裝飾會留在它們的文字上。

```lisp
(decorate 'review
  (list (list :line 12 :sign "?" :color 'warning)
        (list :line 12 :text "is this still needed" :color 'muted-foreground)
        (list :start '(14 5) :end '(14 11) :bg 'warning)))
(decorate 'review nil)                  ; 全部清除
```

程式也能透過 `add-hook` 得知發生了什麼：

| Hook | 時機，以及函式被呼叫時收到的內容 |
| --- | --- |
| `buffer-entered` | 換成編輯另一個檔案：它的路徑，或 `nil` |
| `buffer-changed` | 它的文字改變了 |
| `buffer-written` | 它寫入了：它的路徑 |
| `cursor-moved` | 游標移到了別處 |
| `mode-changed` | 編輯器進入另一個模式：該模式 |
| `diagnostics-changed` | 語言伺服器有某個檔案的新消息：該檔案的路徑 |

`(on-filetype types function)` 是只針對某些類型檔案的 `buffer-entered`：類型為副檔名或語言，見 [keys.zh-TW.md](keys.zh-TW.md)。

`(defoperator name description function)` 讓一個按鍵成為程式自己的運算子：函式會拿到文字所在的兩個位置，以及 `'chars` 或 `'lines`，可以交給 `edit` 和上面的其他函式。命令則可以用 `command-range` 讀取它的範圍（`:2,4user.note`）所指的行。兩者也都寫在 [keys.zh-TW.md](keys.zh-TW.md)。

[`examples/todo.mlisp`](../examples/todo.mlisp) 就是由這些組成的簡短程式：文字改變後讀取它，在含有 TODO 的行上加上標示，並提供兩個移動游標的命令。

程式也可以擁有一個不是檔案的文字分頁，使用它自己取的名稱：

```lisp
(open-scratch "notes")                       ; 切換過去，或建立它
(open-scratch "notes" "one\ntwo")            ; 使用這段文字，照原樣寫入
(open-scratch "notes" nil (fn (text) (message (length (lines text)) " lines")))
(scratch-name)                               ; 它顯示時為 "notes"，否則為 nil
(rename-scratch "memo")                      ; 顯示中的分頁改名為 "memo"，位置與文字都不變
(forget-undo)                                ; 清除顯示中分頁的復原紀錄，例如它改顯示別的內容時
(panes)                                      ; ((:focused true :scratch "notes" :path nil :terminal nil :panel nil)...)
(scratch-tabs)                               ; 每個這樣的分頁，不論是否顯示：((:name "notes" :modified false :text "one\ntwo\n")...)
(tabs)                                       ; 每個分頁，不論種類：((:pane 0 :tab 0 :shown true :focused true :scratch "notes" :title "notes" :used 0 ...)...)
(show-tab 1 0)                               ; 第二個窗格顯示它的第一個分頁，鍵盤焦點也過去
(with-pane 1 (fn () (scratch-name)))         ; 在第二個窗格中，按鍵焦點不動
```

給了函式時，`:w` 會以該分頁的文字呼叫它，如同一個命令（`:w!` 時可用 `command-bang`），而文字會維持未儲存，直到程式再次給分頁設定文字。沒給函式時，分頁中沒有會遺失的東西，也沒有可寫入的地方。在那裡 `(current-file)` 為 `nil`，而 `:w name` 會把分頁變成檔案，同時不再使用該分頁自己的按鍵。[`examples/dired.mlisp`](../examples/dired.mlisp) 在這樣的分頁中列出目錄，對檔案做 Emacs 的 dired 會做的事，並依照寫入的內容重新命名檔案。

一個分頁只存在於一個窗格中，所以一個檔案只有一個緩衝區：開啟另一個窗格已有的分頁（`open-scratch`、`open-file`、`:e`）會把它移過來，原本的窗格則顯示它之前的那個分頁。`(panes)` 從左上角開始說明每個窗格顯示什麼，`(with-pane n f)` 則把第 `n` 個窗格（從 0 開始）當作正在編輯的窗格來呼叫 `f`，而按鍵焦點維持原處：dired 用它重新讀取每個顯示中的清單。`f` 在那裡做的改變不會通知 hook：`cursor-moved` 的 hook 可以在另一個窗格畫東西，而不會再觸發自己。

`(tabs)` 列出視窗的每個分頁，從左上角的窗格開始，一個窗格接一個窗格，每項為 `(:pane :tab :shown :focused :path :file :scratch :terminal :panel :title :modified :used)`。`:pane` 是它所在窗格的編號（和 `with-pane` 的算法相同），`:tab` 是它在那個窗格裡的編號，都從 0 開始。`:shown` 是它的窗格是否正顯示它，`:focused` 是它是否為正在編輯的分頁。`:path` 是檔案的完整路徑，`:file` 是從專案根目錄算起的路徑；`:scratch`、`:terminal` 和 `:panel` 與 `(panes)` 的相同。`:title` 是分頁上顯示的名稱。`:used` 是分頁依上次取得鍵盤焦點的先後排出的順序：正在編輯的分頁是 0，前一個是 1，依此類推。從來沒有取得過鍵盤焦點的分頁排在其他分頁之後，依分頁的順序。程式在 `with-pane` 裡顯示的分頁不算用過。這個順序不會存進 session。`(show-tab pane tab)` 用同樣的編號讓那個窗格顯示那個分頁，並把鍵盤焦點給它；沒有這個分頁時回傳 `false`。

### 以文字呈現的版面

版面也可以是程式分頁（`open-scratch`）的文字，像終端機程式畫畫面那樣排在分頁的字元格上。游標可以在上面移動，`/` 可以搜尋，`y` 可以複製，就跟一般文字一樣。

| 函式 | 做什麼，或傳回什麼 |
| --- | --- |
| `(render-view layout)` | 把 `layout` 顯示成目前分頁的文字，該分頁必須是程式的分頁；傳回 nil |
| `(view-item)` | 游標所在方框代表的東西，也就是它的 `:item`，沒有則為 nil |
| `(view-items from to)` | 從一個位置到另一個位置之間的行上，游標所在那一欄的方框代表的東西 |
| `(view-place key)` | `:key` 是這個值的方框從哪裡開始，`(行 欄)` 從 1 算起，沒有這個方框則為 nil：給 `set-cursor` 用 |
| `(view-size)` | 目前分頁容得下的 `(欄數 行數)`，還不知道時為 nil |
| `(highlight text language)` | 文字語法的顏色，給 `:spans` 用：每一行一個清單；language 是語言名稱，或用來判斷語言的檔案路徑；med 沒有該語言的語法時為 nil |
| `(diff-words old new)` | 一行改成另一行時改了哪些部分：`(olds news)`，兩邊各自不在另一邊的字元，為 `(start end)` 的清單 |
| `(conflict-lines text ours theirs)` | 有衝突的文字每一行旁邊，兩邊的檔案該顯示哪一行，跳過任一邊沒有衝突的改動：`(ours theirs)`，兩個從 1 起算的行號清單，長度跟文字的行數一樣 |
| `(conflicts text [ours theirs])` | git 留在文字裡的衝突區塊：`((:start :base :middle :end :ours-label :theirs-label :ours :theirs)...)`，記號所在的行（從 1 起算；沒有 `\|\|\|\|\|\|\|` 時 `:base` 是 nil）、git 寫在 `<<<<<<<` 與 `>>>>>>>` 後面的字，以及給了兩邊的檔案時，區塊的那一邊在該檔案中的位置，`(start end)` 從 1 起算，end 是最後一行的下一行 |

```lisp
(open-scratch "log")
(render-view
  (col
    (row :justify 'between (text "Commits" :color 'info) (text "enter show"))
    (grid :columns (list 8 '(grow 1) 'auto 'auto) :gap 1
      (map (fn (c)
             (grid-row :item c
               (text (get c :hash) :color 'warning)
               (text (get c :subject) :truncate true)
               (text (get c :author))
               (text (get c :date) :color 'muted-foreground)))
           commits))))
```

寫法跟面板的版面一樣，差別在於：

- 寬度、高度、padding 和 gap 的單位是格，不是像素：一格和一個英文字母一樣寬，中文、日文、韓文的字佔兩格。邊框用 `─│┌┐└┘` 畫。
- grid 的 `:columns` 決定每一欄多寬：格數、`'auto`（跟欄裡最寬的內容一樣寬），或 `'(grow n)`（剩下的空間分 `n` 份；`'grow` 是一份）。
- 文字在字與字之間換行，除非它是 `:clip`（切在方框的邊緣）、`:nowrap`（不管多長都排在一行，必要時超出分頁的右緣：給程式碼用，要放在一行的最後），或 `:truncate`，空間不夠時它最先讓出寬度。tab 會跳到下一個 4 格的位置。
- 文字的 `:spans` 為其中幾段上色：一個 `(start end color [bg])` 的清單，以字元計、從 0 起算，不含 end。幾段重疊時，最後一個有給顏色的勝出，背景色也一樣；`nil` 保留文字原本的顏色。這樣差異就能用語法的顏色顯示（`highlight`），改動的字詞（`diff-words`）再以較亮的背景標出。分頁有多寬就排多寬，寬度改變時會重新排版。
- 方框上的 `:item` 表示它代表什麼，供 `view-item` 和 `view-items` 使用；放在 `grid-row` 上時，整列都代表它，欄與欄之間的空白也是。重新繪製時，游標會留在 `:key` 相同（沒有 `:key` 就用 `:item`）的方框上，在方框裡的位置也不變。
- `rows` 會把每一列都排出來，一列接一列。輸入框、圖片和 caret 是空的方框，`markdown` 顯示原本的文字。文字大小、`bold`、`rounded` 以及滑鼠的操作都會被忽略。

顏色是 `render-view` 這一組的裝飾，跟程式自己的分開。每個字都畫在它的格子上，寬字畫在兩格的正中間，所以不管用什麼字型，欄位都對得齊。在面板裡，grid 的每一欄跟裡面的內容一樣寬，`:columns` 只在分頁中有作用。`open-scratch` 給了自己的文字時，分頁就回到程式自己的文字。

## Terminal

程式可以在 terminal 中啟動另一個程式並與它互動；terminal 開在下方分割出的窗格中，並取得鍵盤焦點。每個 terminal 以一個數字識別：

| 函式 | 做什麼，或給出什麼 |
| --- | --- |
| `(open-terminal [command [dir]] [:split 'down\|'right\|nil])` | 開一個新的 terminal 執行 `command`（透過 shell，即 `$SHELL -c`），或執行 shell 本身，工作目錄為 `dir` 或專案根目錄，並使用專案環境：回傳它的編號。它開在從目前窗格分割出的窗格中；`:split` 為 `nil` 時則開成目前窗格的一個分頁；沒給 `:split` 時依選項 `terminal-split`。command 與 dir 都沒給時，若有仍在執行的 terminal，就回到那一個 |
| `(terminals)` | 每個 terminal，從左上角的窗格開始：`((:id :title :command :running :exit)...)`；shell 的 `:command` 為 `nil`，`:exit` 是程式結束後的結束碼，結束前或被強制終止時為 `nil` |
| `(terminal-send id text)` | 把 `text` 送給程式，如同打字輸入（`"\r"` 是 enter）；程式已結束時為 `false` |
| `(terminal-keys id keys)` | 把按鍵送給程式，寫法同 `bind`：`"<C-c>"`、`"q<CR>"`；程式已結束時為 `false` |
| `(terminal-text id)` | 先前的輸出與目前畫面上的內容，以文字表示，每列一行 |
| `(close-terminal id)` | 關閉它的分頁並掛斷程式；沒有這個 terminal 時為 `false` |

程式結束時會以 terminal 的編號與結束碼（程式被強制終止時為 `nil`）呼叫 `terminal-exited` hook。`(panes)` 以 `:terminal` 給出窗格所顯示的 terminal 編號。

一個類似 `:make` 的命令：在專屬的 terminal 中建置專案，先關掉上一次的，鍵盤焦點回到檔案，完成時顯示訊息。

```lisp
(def make-terminal nil)
(defcommand "user.make" "Build the project in a terminal of its own"
  (fn ()
    (when make-terminal (close-terminal make-terminal))
    (set! make-terminal (open-terminal "cargo build" nil :split 'down))
    (run "workspace.prev_pane")))
(add-hook 'terminal-exited
  (fn (id code)
    (when (= id make-terminal)
      (message (if (= code 0) "Built" (str "The build failed: " code))))))
(bind 'normal "<Space>b" "user.make")
```

## 腳本語言

`med-lisp` 是一個小型 Lisp，是初始化檔與 `:eval` 使用的語言。程式可以修改按鍵與選項、定義命令與面板（皆見上文）、以 `(load "file")` 載入另一個程式，並用 `(message ...)` 顯示訊息。整個工作階段共用一個直譯器，所以 `init.mlisp` 定義的東西可以在 `:eval` 中使用。永不結束的程式會在執行一千萬步後被停止，而不會讓視窗卡住。

`load` 會在呼叫它的檔案旁邊找相對路徑，`~/` 代表家目錄；也可以載入 GitHub 上的檔案：

```lisp
(load "gh:owner/repo/lib/tree.mlisp@v1")  ; 指定 tag、分支或 commit
(load "gh:owner/repo/init.mlisp")         ; 預設分支
```

第一次會用 `curl` 下載並存在 med 狀態目錄（`$MED_STATE_DIR`，否則為 `$XDG_STATE_HOME/med`，再否則為 `~/.local/state/med`）下的 `github/`，之後直接讀這份快取，不需要網路。這個檔案裡的相對路徑 `load` 會從同一個 repo、同一個 ref 載入。要重新下載，加上 `:fetch`，例如 `:eval (load "gh:owner/repo/init.mlisp" :fetch)`；它載入的其他 GitHub 檔案也會一併重新下載。只支援公開的 repo。

被載入的檔案裡發生錯誤時，只會停止那個檔案，不會停止載入它的檔案：錯誤會以訊息顯示，附上檔案與行號，`load` 則回傳 `nil`。所以一個壞掉的程式不會讓 `init.mlisp` 其餘部分無法執行。找不到或讀不到的檔案，仍然是呼叫 `load` 那裡的錯誤。

### Module

程式可以把自己的名稱留給自己：以 `module` 開頭的檔案就是一個 module，它定義的名稱屬於它自己。其他程式只碰得到它 export 的名稱，寫成 `module/name`：

```lisp
; which-key.mlisp
(module which-key :export (help-key delay))

(def delay 300)                       ; which-key 自己的 delay，不是別人的
(defn table-rows (table) ...)         ; 沒有 export：別人看不到
(defn help-key (table keys) ...)
```

```lisp
; init.mlisp
(load "which-key.mlisp")
(which-key/help-key 'oil "g?")
(set! which-key/delay 500)            ; export 的變數可以設定
(import which-key :as wk)             ; wk/help-key
(import which-key :only (help-key))   ; 直接寫 help-key
```

- `module` 必須是檔案的第一個形式，否則就是錯誤。檔案裡在它之後的都屬於這個 module。它的選項有 `:export`（別人碰得到的名稱），以及說明 module 本身的 `:description`、`:requires` 和 `:med`；這些選項都不會被求值。
- 沒有 `module` 的檔案屬於載入它的那個 module，所以一個 module 可以拆成好幾個互相 `load` 的檔案。初始化檔和 `:eval` 在 `user` 這個 module 裡，沒有宣告 module 的程式也是：這些程式和以前一樣共用名稱。
- 查找名稱的順序：所在的函式或 `let`，接著是 module（自己定義的，再來是用 `:only` import 進來的），最後是 `core`，也就是語言和編輯器提供的函式。module 可以 `def` 一個和 `core` 同名的名稱，只有自己看得到；`core/str` 仍然是原本的那個。`set!` 不能改 `core` 的名稱。
- 函式永遠在它被寫下的那個 module 裡找名稱，不管是誰呼叫它：hook、命令、點擊，或另一個 module。在 init 檔重新執行之前就留下來的函式（例如程式的分頁裡 `:w` 要做的事）會用名稱找它的 module；那個 module 已經沒有載入的話，呼叫它會回報這件事。
- 重新載入的檔案會再次宣告它的 module，並重新定義它定義的名稱。其他檔案不能宣告同名的 module。
- 在最上層寫 `(in-module name)`，之後到這次求值結束的形式都在那個 module 裡，看得到它所有的名稱：用來以 `:eval` 檢查一個 module。

### 插件

插件是一個放程式的目錄，init 檔用 `use` 載入它，可以在這台電腦上，也可以在 GitHub 上；`:plugin.install` 安裝、`:plugin.update` 更新：見[插件](plugins.zh-TW.md)。

不開編輯器也能試用這個語言本身：

```sh
cargo run -p med-lisp --example repl
```

```lisp
(defn leader-key (key command)       ; 詞法作用域
  (bind (str "<Space>" key) command))
(map (fn (n) (* n n)) '(1 2 3))      ; => (1 4 9)
```

特殊形式：`quote if def defn fn let do set! and or cond when unless while module import in-module`。`nil`（也就是空串列）和 `false` 是唯二的假值。尾端位置的呼叫不佔用堆疊。錯誤會附上發生錯誤的形式及其外層形式的行號與欄號。函式列於 `crates/med-lisp/src/builtins.rs`；目前還沒有巨集。
