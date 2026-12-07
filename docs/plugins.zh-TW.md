# 插件

插件是一個放程式的目錄，在 init 檔裡用 `use` 宣告；可以是這台電腦上的目錄、GitHub 上的 repo，或 med 自己的[範例](examples.zh-TW.md)。寫插件用的語言和 module 見[腳本](lisp.zh-TW.md#腳本語言)。

## 使用插件

`use` 會當場執行插件的入口檔（預設是 `init.mlisp`，可用 `:entry` 指定別的），就像 `load` 一樣：

```lisp
(use "~/code/med-harpoon")                        ; 這台電腦上的目錄
(use "plugins/zen" :path "zen" :entry "zen.mlisp") ; 其中的 zen/zen.mlisp
(use "plugins/rss" :disabled true)                ; 在那裡，但不載入
(use "~/code/med-zen"
     :config (fn () (set! zen/width 100)))        ; 載入之後呼叫
```

- 插件的名稱是它入口檔宣告的 module 名稱；沒有宣告的話，就是目錄名稱去掉前面的 `med-`，而它的程式在 `user` 裡。`module` 形式會在檔案裡任何東西執行之前先被讀取。
- 相對路徑的找法和 `load` 相同。
- 插件裡發生錯誤時，只會停止那個插件，不會停止 init 檔：錯誤會以訊息顯示，`use` 回傳 `nil`。目錄不存在時也一樣。
- 插件已經載入之後，再 `use` 它一次只會呼叫它的 `:config`。同名的另一個插件是錯誤，不會載入。
- `(plugins)` 列出它們：見[給程式用的](#給程式用的)。
- `:plugin.reload` 會重新執行 init 檔，和 `:workspace.reload_init` 相同。

## GitHub 上的插件

GitHub 上的插件寫成 `gh:owner/repo`，`:ref` 指定 tag、分支或 commit（沒寫就是預設分支），`:path` 指定 repo 裡的目錄：

```lisp
(use "gh:someone/med-harpoon" :ref "v1.2")
(use "gh:someone/plugins" :path "zen" :entry "zen.mlisp")
```

- `use` 從不上網。它從 `plugins.lock` 記的 commit 載入插件，前提是這台電腦上已經有那個 commit 的 checkout；沒有的話，就說這個插件還沒安裝，然後繼續。
- `:plugin.install` 抓取 init 檔用到、但還沒安裝（或不是 `use` 指定的 ref）的插件（`:plugin.install harpoon` 只抓那一個），在一個分頁裡列出每個會裝在哪個 commit。這時還沒有安裝：插件能做 init 檔能做的任何事，所以先看過。之後 `:plugin.install!` 安裝列出的那些 commit，寫進 `plugins.lock`，然後重新執行 init 檔。一開始就加 `!` 的話，不列出直接安裝。`plugins.lock` 裡有、但這台電腦上沒有 checkout 的插件，直接照那個 commit 安裝，不用列出。
- `plugins.lock` 放在 init 檔旁邊，跟著它到另一台電腦。它記的是 commit，不是分支：分支往前走，在重新安裝之前什麼都不會變。
- `use` 指定的 ref 和已安裝的不同時，載入的是已安裝的 commit，並且會說出來：`:plugin.sync` 會換過去。
- `:plugin.sync` 讓這台電腦和 `plugins.lock`、`use` 一致，不先列出：這裡沒有的 commit 就 checkout（例如換新電腦時），`use` 改了 ref 的就換過去。lockfile 裡沒有的插件留給 `:plugin.install`。
- `:plugin.update`（或 `:plugin.update harpoon`）抓取並列出每個插件落後它的 ref 哪些 commit，和這些 commit 改了什麼。之後 `:plugin.update!` 換到列出的 commit（只換還停在列出時那個 commit 的插件），然後重新執行 init 檔。上次 `:plugin.update!` 之後沒有列出過的話，直接換到最新。
- `:plugin.rollback harpoon` 把插件換回之前的 commit；沒給名稱的話，換回上次 `:plugin.update!` 改的那些。每個插件記得最近五個 commit。
- `:plugin.disable harpoon` 在這台電腦上停止載入一個插件，`:plugin.enable harpoon` 重新載入；init 檔不變。本機目錄的插件也適用。
- `:plugin.remove harpoon` 把插件從 `plugins.lock` 拿掉並刪除它的檔案。init 檔裡的 `use` 留著，要自己刪。
- `:plugin.clean` 把 init 檔上次執行時沒有 `use` 的插件從 `plugins.lock` 拿掉，並刪除沒有任何插件在用的 commit 的檔案（包括 `:plugin.rollback` 會換回去的那些）。如果 init 檔中途停了，或有插件沒載入，lockfile 保持不變：它們可能用到更多。
- `:plugin.check` 在一個分頁裡一次列出啟動時只會說最後一則的事：init 檔是否中途停止、沒載入的插件和原因（錯誤、需要更新的 med、它需要的插件）、`:config` 失敗的、沒安裝的、`use` 和 `plugins.lock` 不一致的。另外列出、但不算成問題的：停用的插件和在哪裡停用、一個插件蓋掉另一個插件的鍵、指令、panel 或選項、插件建立但沒有以 module 名稱命名的指令和 panel（`harpoon` 的應該是 `harpoon.mark` 和 `harpoon`）、每個插件的載入耗時，以及 init 檔執行時說過的所有訊息。
- `:plugin.eject harpoon` 把已安裝的插件複製到設定目錄的 `plugins/harpoon/`，在那裡修改；之後要把它的 `use` 改成那個目錄。
- 插件的 `module` 表單可以寫它還需要什麼、需要哪個版本的 med：

  ```lisp
  (module harpoon
    :requires ("gh:someone/med-picker")   ; 寫法和 use 相同
    :med ">=0.3.0")                       ; 只認得 >=
  ```

  `use` 先載入它 `:requires` 的插件（和 `use` 一樣，用 `plugins.lock` 裡的 ref），已經載入的、或已經有同名插件載入的（例如目錄裡的副本）就不再載入；其中有一個載入不了，這個插件也不載入。所以互相需要、形成循環的插件都不會載入。需要更新版本 med 的插件完全不會執行。`:requires` 裡的目錄是從 init 檔找起，不是從插件。`:plugin.install`（和 `:plugin.update`）在列出要做的事時，也會抓取插件需要的插件，列出是誰需要它，並在 `plugins.lock` 裡標成 `"implicit"`；只會安裝列出過的。`:plugin.sync` 會說出插件需要、卻還沒安裝的插件，並在什麼都沒有的電腦上把 `"implicit"` 的插件也裝回來。init 檔自己也 `use` 它的話，等它載入之後只會呼叫那個 `use` 的 `:config`，之後保留的是那個 `use` 的 `:ref`。要用它的名稱，寫 `(import picker)`。
- `med:name` 是 med 自己的[範例](examples.zh-TW.md)：med repo 裡的 `examples/name.mlisp`，取執行中 med 版本的 tag（`v0.3.0`），除非 `:ref` 指定別的。它們共用一個 clone 和一個 checkout。升級 med 之後，會載入舊版本的範例並提醒，直到 `:plugin.sync`。設定 `MED_EXAMPLES_DIR`，或在它們之前 `(set-option 'med-examples-dir "~/code/med/examples")`，就直接從那個目錄載入，不安裝：方便修改範例本身。
- 只屬於這台電腦的東西（停用的插件、可以換回去的 commit、最近搜尋找到的）放在 `$MED_STATE_DIR/plugins/state.json`。
- repo 用 `git` clone（所以私有 repo 和平常用 git 一樣能用），放在 `$MED_STATE_DIR/plugins/github.com/<owner>/<repo>/git`，每個 commit 的 checkout 放在旁邊的 `worktrees/<sha>`。

## 需要時才載入插件

插件很多時，可以把一個插件延到需要時才載入：`use` 這時只檢查它在不在，不執行它的任何程式，在那之前先放一個替身。

```lisp
(use "gh:someone/med-rss" :on-command "rss.open")    ; 執行 :rss.open 時
(use "gh:someone/med-zig" :on-language "zig")        ; 進入 zig 檔時
(use "gh:someone/med-big" :on-key '(normal "<Space>B")) ; 按下這些鍵時
```

- `:on-command` 先替這個指令（或串列裡的每個指令）放一個替身：執行時載入插件，再用同樣的參數執行插件自己的指令。
- `:on-key` 把這些鍵（和 `bind` 一樣的按鍵表和按鍵，要加引號，或是這樣的串列）綁到一個載入插件的指令 `big.load`（好幾組鍵時是 `big.load_1`、`big.load_2`）；在編輯器的模式裡，之後會再按一次這些鍵，交給插件綁定的指令。
- `:on-language` 在進入那個語言（狀態列顯示的名稱）的檔案時載入它，如果已經開著這種檔案就立刻載入；插件加到 `buffer-entered` 的函式會收到那個檔案。
- 別的插件 `:requires` 它，或 `import` 它的 module 時，也會載入它。
- 替身算是這個插件的：`:help` 和 `plugin-owner` 會這樣說。`:plugin.check` 會列出延後載入的插件和在等什麼。延後載入時 `use` 回傳 `nil`，`:config` 等它載入之後才呼叫。
- init 檔在 `use` 之後做的事，會在插件載入之前就做完，插件載入時再蓋過去：想換掉它綁的鍵或設定它的選項，請寫在 `:config` 裡。
- 已經載入過的插件，重新載入時會立刻再載入，所以它做出的東西照樣能用；還沒用到的則會再延後。
- 再 `use` 一次時，這次指定的指令、語言和鍵也會替它放替身，`:config` 在第一次的之後呼叫；這次的 `use` 沒有延後的話，就當場載入它。
- 載入後會拿掉 `big.load` 這類指令和等待那個語言檔案的函式，除非插件沒有把那些鍵綁到別的東西。按鍵或指令前輸入的次數會傳下去。

## 插件畫面

`med:plugins`（med 的範例之一，`:install_default_config` 寫的 init 檔裡有它）用一個自己的畫面顯示插件：`space P` 或 `:plugins.open`。`tab` 在兩個分頁之間切換，`escape` 關掉（`q` 也可以，但在搜尋分頁裡 `q` 是打字）。

- **已安裝**：init 檔用到的每個插件，和它的版本、狀態（已載入、停用、失敗、沒安裝）與載入耗時。`j`、`k` 移動，`enter` 顯示選取的插件的全部資料：它的 `module` 表單寫了什麼、export 了什麼、定義和綁定了什麼（以及之後是否被別人蓋掉）、改了什麼。`c` 向 GitHub 問每個插件改了什麼。`u` 在一個分頁裡列出選取的插件改了什麼和 diff（`:plugin.update`），之後 `:plugin.update!` 換過去（只適用於從 repo 來的插件）。`d` 停用或重新啟用（`:plugin.disable`、`:plugin.enable`），`x` 問過之後移除（`:plugin.remove`），`e` 複製到 init 檔旁邊（`:plugin.eject`），`R` 重新讀取。
- **搜尋**：在 GitHub 上帶有 topic `med-plugin` 的 repo 裡找輸入的字，星星最多的排前面。方向鍵（或 `ctrl-n`、`ctrl-p`）移動，`enter` 打開 init 檔並在最後加上 `(use "gh:owner/repo")`，但不存檔：看過之後 `:w`，再 `:plugin.install`。

## 找插件

GitHub 上的 repo 帶有 topic `med-plugin` 才會被找到：想讓別人找到你的插件，就加上這個 topic。只有在搜尋分頁才會搜尋，啟動時絕不搜尋。沒登入的話 GitHub 每分鐘只回答十次搜尋，所以會等輸入停下來才搜，找到的結果在 `state.json` 保留五分鐘。設定了 `GITHUB_TOKEN` 的話，每次搜尋都會帶上它，可以搜更多次。

## 給程式用的

想自己做一個畫面，可以用 `med:plugins` 用的這些函式：

- `(plugins)`：init 檔上次執行以來 `use` 收到的插件，每個寫成 `(:name :source :ref :sha :installed :enabled :loaded :put-off :error :load-ms)`，`:put-off` 為 true 表示延到需要時才載入、還沒載入。
- `(plugin-info name)`：一個插件的上述資料，加上它 `module` 表單寫的（`:description :requires :med`）、`:entry` 入口檔、`:exports` 的名稱，和它 `:did` 了什麼：每個是一個指令、鍵、panel、hook、選項或 `open-with` 的副檔名，寫成 `(:kind command :name "harpoon.mark" :counts true)`（鍵是 `:table` 和 `:keys`，副檔名寫成 `(:kind opener :extension "png")`），之後被別人做了同樣的事的話 `:counts` 是 false。沒有這個名稱的插件時回傳 `nil`。
- `(plugin-owner kind name)`：最後定義某個指令、panel 或選項、綁定某個鍵，或把某個副檔名交給 `open-with` 的是誰：`(:plugin :module :file)`，不是插件做的（例如 init 檔自己）時 `:plugin` 是 `nil`。kind 是 `'command`、`'panel`、`'option`、`'key` 或 `'opener`；鍵的寫法和 `bind` 相同，例如 `'(normal "<Space>g")`。沒有程式做過的話回傳 `nil`。
- `(plugin-updates function)`：在背景抓取從 repo 安裝的插件，用一個 `(:name :source :from :to :log)` 的串列（沒有改變的 `:log` 是 `nil`；抓取失敗的寫成 `(:name :source :error)`）和 `nil` 呼叫函式，或是用 `nil` 和出了什麼錯呼叫。它只是告知：`:plugin.update!` 只會換到 `:plugin.update` 列出過的。
- `(plugin-search query function)`：照上面說的找 repo，用 `(:repo :description :stars :updated :url)` 的串列和 `nil` 呼叫函式，或是用 `nil` 和出了什麼錯呼叫。和 `grep` 一樣，只回答最後一次的搜尋。
- `(plugin-add source)`：打開 init 檔並在最後加上 `(use source)`，但不存檔；`source` 是 `"gh:owner/repo"` 或 `"owner/repo"`。init 檔已經用了它的話回傳 `false`。
- `(plugin-load name)`：立刻載入 `use` 延後的插件 `name`，回傳這次是否載入了它：沒有被延後（例如之前已經載入）或載入失敗時回傳 `false`。再給一個檔案路徑的話，插件加到 `buffer-entered` 的函式會收到那個檔案，就像剛進入它一樣。
- `(modules)` 回傳目前所有 module 的名稱，`(module-exports name)` 回傳某個 module export 的名稱（沒有這個 module 時回傳 `nil`）。
