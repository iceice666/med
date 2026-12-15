# 當機復原與自動儲存規劃

> 狀態：M1–M6 都完成了（2026-12-15）；草案寫於 2026-12-08。各 milestone 在 §6 的清單中。
> §7 的 Q1–Q5 都已決定（2026-12-15）。其他決定見 §3。

## 1. 目標與不做的事

**目標**

- med 當掉、被 kill、或電腦斷電之後，還沒存檔的修改最多只損失幾秒鐘的份。
- 存檔到一半出事，硬碟上的檔案要嘛是舊的、要嘛是新的，不會是寫到一半的。
- 檔案在硬碟上被別的程式改過時，`:w` 不會悄悄蓋掉它。
- 當掉之後再打開，分頁和分割跟當掉前差不多，不是上一次正常結束時的樣子。
- 可以選擇自動儲存（預設關閉）。
- 當掉時留下紀錄，可以附在 issue 裡。

**不做（至少第一版不做）**

- 找出並修掉會當的地方。這份規劃只處理「當了之後怎麼辦」。
- 保存終端機的內容、panel tab、程式的 scratch tab。session 本來就不存這些。
- 同一個檔案在兩個 med 裡同時編輯時合併修改。只做到不互相蓋掉對方的復原檔（D4）。
- 檔案的歷史版本（local history）。復原檔在存檔後就刪掉。
- 自動把當機紀錄傳到任何地方。

## 2. 現況

- **存檔不是原子的。** `Editor::save`（`editor.rs:1542`）用 `std::fs::write` 直接寫在原本的檔案上。寫到一半當掉或斷電，檔案會被截斷。med 自己的狀態檔（session、undo、projects、plugin 的 lock）反而都是先寫到旁邊再 `rename`。
- **沒有復原檔，也沒有自動儲存。** 程式碼裡找不到 swap、autosave 之類的東西。還沒存的修改只存在記憶體裡。
- **沒有 panic hook。** `main` 只呼叫 `med::run()`。`Cargo.toml` 沒有設定 `panic`，所以是預設的 unwind。當掉時除了 stderr 之外什麼都不留下，從 Finder 或 Dock 啟動的話連 stderr 都看不到。
- **正常結束時有擋。** `Workspace::can_quit`（`workspace.rs:551`）在有未存檔的 tab 時擋住關視窗和 `:qa`，要加 `!` 才能丟掉修改。
- **session 只在正常結束時寫**（`on_window_should_close` 裡的 `session_on_quit` 和 `keep_session`，`workspace.rs:382`），另外就是 `:mksession`。當掉的話，下次看到的是上一次正常結束時的 session。指定檔案啟動的視窗不寫 session（`keeps_session`）。session 只存有路徑的檔案 tab。
- **硬碟上的檔案變了。** 視窗回到前景或 `workspace.sync` 時，`sync_with_disk`（`workspace.rs:655`）對每個 editor 呼叫 `reload_if_changed`（`editor.rs:1566`）：tab 沒有修改時重新載入；**有修改時直接 return，什麼都不說**。之後 `:w` 不比對修改時間就寫，別的程式的修改就不見了。`Editor` 有 `mtime` 欄位，載入和存檔時更新。
- **可以重用的東西：**
  - `undo_file.rs`：`undo-file` 選項（預設關閉）開著時，每次存檔把復原紀錄寫到 `<state>/undo/`。檔名由 `path_for` 決定（路徑的 FNV hash 加上檔名）；用文字的長度和 hash 確認紀錄屬於這份文字；先寫 `.partial` 再 `rename`。
  - `Buffer::set_text`（`buffer.rs:573`）：把整份文字換掉，只動真的不一樣的部分，而且是**一個可以復原的步驟**。
  - `Buffer::version()`：每次修改都會加一。`Buffer::is_dirty()`、`mark_saved()`。
  - `cx.background_executor().timer(...)`：`editor.rs` 裡好幾個延後執行的地方都用它（`editor.rs:1677` 等）。
  - `state_dir()`（`lib.rs:273`）：`MED_STATE_DIR`、`$XDG_STATE_HOME/med` 或 `~/.local/state/med`。
  - `cx.observe_window_activation`（`workspace.rs:427`）：視窗變成作用中或不作用中時被呼叫。
- 測試用的 `Settings`（`lib.rs:346` 附近）把 `session_dir`、`undo_dir` 等都設成 `None`，註解寫著「tests must not write to $HOME」。新的資料夾要照同樣的做法。
- 一個 med 程序可以有好幾個視窗（每個視窗一個 workspace）；也可以同時開好幾個 med 程序。session 的暫存檔名裡有 pid（`session.rs:161`）就是為了後者。
- hook 有 `buffer-changed`、`buffer-entered`、`cursor-moved`、`files-changed`、`opened` 等，沒有「視窗失去焦點」的 hook。

## 3. 設計決定

這份規劃有四件互相獨立的事：原子存檔（D1）、存檔前比對硬碟（D2）、復原檔（D3–D7）、自動儲存（D10）。另外兩件小的是 session（D8）和當機紀錄（D9）。

### D1. 原子存檔

`Editor::save` 改成：寫到同一個資料夾裡的暫存檔 → `sync_all` → 設成跟原檔一樣的權限 → `rename` 蓋過原檔。

暫存檔叫 `.<檔名>.med-<pid>.tmp`，放同一個資料夾才能保證 `rename` 是原子的（同一個檔案系統）。

`rename` 會換掉 inode，所以這幾種情況**退回現在的做法**（直接寫在原檔上），跟 vim 的 `backupcopy=auto` 一樣的想法：

- 路徑是 symlink：先 `canonicalize`，對真正的檔案做原子存檔，symlink 本身不動。
- 檔案有別的 hard link（`nlink > 1`）：直接寫，不然別的 link 會留在舊內容。
- 資料夾不能建立檔案（只有檔案本身可寫）：直接寫。
- 暫存檔寫不成功（磁碟滿了）：刪掉暫存檔，回報錯誤，原檔不動。這是原子存檔最大的好處。

存檔後檔案的擁有者會變成目前的使用者（如果原本不是）。一般情況下沒有差別；用 sudo 編輯別人的檔案不在 med 的使用情境裡。

做成 `crates/med/src/atomic.rs` 裡的一個函式 `write(path, bytes)`，`apply_workspace_edit`（`workspace.rs:2538`）寫沒開著的檔案時也用它。

跟 `plans/encodings.md` 的關係：那份規劃把存檔的內容從 `String` 改成 `Vec<u8>`。這裡的函式從一開始就收 `&[u8]`，哪一份先做都接得上。

### D2. 存檔前比對硬碟

`Editor::save` 一開始比對 `mtime(path)` 和 `self.mtime`。不一樣（或檔案不見了而原本有）時，`:w` 拒絕：

「a.rs changed on disk since it was read (`:w!` to write over it, `:e!` to take the file's)」

- `:w!` 照寫。目前 `workspace.save` 不看 `args.bang`，要加。
- `:e!` 丟掉 buffer 裡的修改，重新讀檔案。目前 `workspace.edit` 也不看 `bang`，要加（沒給路徑加 `!` 就是重讀目前的檔案）。
- `sync_with_disk` 遇到「有修改的 tab，硬碟上的檔案也變了」時，在狀態列說一次：「a.rs changed on disk, and has changes here too」。同一次變動只說一次（記下說過的 mtime）。
- 自動儲存（D10）遇到這種情況就跳過那個檔案，不會自己蓋掉。

只比修改時間、不比內容：`touch` 過但內容一樣的檔案也會被擋。可以接受；要更準的話，mtime 不一樣時再讀檔案比 hash，放到 M1 做完後看需不需要。

### D3. 復原檔的內容：整份文字

每個有修改的檔案 tab 對應一個復原檔，放在 `<state>/recovery/`，檔名用 `undo_file::path_for` 同一套規則（把它搬到兩邊都能用的地方）：

```rust
#[derive(Serialize, Deserialize)]
struct Recovery {
    format: u32,
    /// 這份修改屬於哪個檔案，絕對路徑。
    path: PathBuf,
    /// 修改開始時硬碟上的文字：長度和 FNV hash，跟 undo_file 一樣。
    base_len: usize,
    base_hash: u64,
    /// buffer 裡的文字（`\n` 換行）。
    text: String,
    /// 游標，char offset。
    cursor: usize,
    /// 寫這個檔案的程序，和它拿著的 lock 檔（D4）。
    pid: u32,
    /// 寫的時間，Unix 秒。顯示給使用者看的。
    written: u64,
}
```

存整份文字，不存「跟硬碟的差異」或復原紀錄：最簡單，而且不管硬碟上的檔案後來變成什麼樣子，這份文字都讀得出來。代價是每次寫的大小等於檔案大小，所以：

- 只在 `buf.version()` 跟上次寫的時候不一樣時才寫。
- 在背景執行緒寫（`cx.background_spawn`），主執行緒只做 `rope.to_string()`。
- 超過 `recovery-max-size`（預設 32 MB）的檔案不寫，第一次跳過時在狀態列說一次。
- 先寫 `.partial` 再 `rename`，跟 `undo_file` 一樣。

沒有選的做法見 Q2。

### D4. 什麼時候寫、什麼時候刪

**寫**：文字改變後，停下來 `recovery-delay`（預設 1000 毫秒）沒有再改就寫。一直在打字的話，最久每 15 秒也寫一次。每個 `Editor` 自己一個計時的 task，跟 `editor.rs` 裡其他延後執行的地方一樣的寫法。

**刪**：tab 回到沒有修改的狀態時——存檔、復原（`u`）到存檔時的樣子、用 `!` 關掉 tab 或視窗丟掉修改。

所以**開檔時發現有復原檔，就表示上次沒有存檔也沒有說要丟掉**：當掉、被 kill、斷電。只有一個例外：另一個還在執行的 med 正開著同一個檔案而且有修改。用 lock 檔來分辨：

- 每個 med 程序啟動時建立 `<state>/recovery/<pid>.lock`，用 `std::fs::File::lock` 鎖住，一直拿著到程序結束（程序怎麼結束的都一樣，作業系統會放掉鎖）。
- 看到一個復原檔時，對它記的 `pid` 的 lock 檔 `try_lock`：鎖得到（或檔案不存在）表示那個程序已經不在了，這是遺留下來的復原檔；鎖不到表示那個 med 還在執行，不碰它的復原檔，只在狀態列說「a.rs has unsaved changes in another med」。
- 鎖得到的 lock 檔順手刪掉。
- 只用 `std`，不用加 `libc` 之類的相依套件。`File::lock` 在 Rust 1.89 之後才有；flake 和 CI 的版本都夠新。

兩個 med 同時改同一個檔案時，復原檔是同一個路徑，後寫的會蓋掉先寫的。第一版接受：`pid` 欄位讓每個程序知道硬碟上那份是不是自己的，不是自己的就不刪。

### D5. 開檔時套用

`Workspace::read_file` 讀完硬碟上的文字、建立 `Editor` 之後，看有沒有遺留的復原檔：

| 情況 | 做什麼 |
| --- | --- |
| 沒有復原檔 | 跟現在一樣 |
| 復原檔的文字跟硬碟上的一樣 | 刪掉復原檔，什麼都不說 |
| `base_len`、`base_hash` 跟硬碟上的文字相符 | **自動套用**：`buf.set_text(recovery.text)`，游標放到 `cursor`。tab 是未存檔的狀態。狀態列：「a.rs: unsaved changes from 12-08 01:20 are back (`u` for the file as it is on disk)」 |
| 不相符（當掉之後檔案又被改過，例如 `git checkout`） | 不套用，打開硬碟上的版本。狀態列：「a.rs: unsaved changes from 12-08 01:20 were kept, but the file has changed since (`:recover` to take them, `:recover!` to drop them)」 |

- 自動套用是一個可以復原的步驟（`set_text` 的性質）：按 `u` 就回到硬碟上的版本，再按 `ctrl-r` 又回來。所以自動套用不會讓使用者失去任何東西。
- 套用之後復原檔留著，由這個程序接手（`pid` 改成自己的），直到存檔或丟掉。
- 指令 `workspace.recover`，ex 名稱是 `:recover`（照 med 的慣例，指令叫 `區域.名稱`，常用的另外在 `defaults.rs` 的 `EX` 給短名稱）。`:recover`：把遺留的復原檔套用到目前的 tab，不管 base 相不相符，一樣是一個可以復原的步驟。`:recover!`：刪掉復原檔。沒有復原檔時兩個都說「nothing was kept for a.rs」。
- 啟用了 `undo-file` 時，復原紀錄檔先讀（它對的是硬碟上的文字），然後才套用復原檔。所以當掉前的修改是最後一個步驟，之前存檔過的歷史都還在。

沒有選的做法（一律問、不自動套用）見 Q1。

### D6. 啟動時告知

還原 session 之後，如果 `<state>/recovery/` 裡有遺留的復原檔，屬於這個專案（路徑在 root 底下）、但檔案不在還原出來的 tab 裡，狀態列說：「2 files have unsaved changes kept from before: `:workspace.recover_list`」。

- 指令 `workspace.recover_list` 把這些檔案交給 `locations` hook，跟 LSP 一次給出好幾個位置時一樣（`workspace.rs:2484`），所以載入了 `picker.mlisp` 的話會出現在搜尋器裡，選一個就打開（打開時 D5 接手）。
- 新增 `(recovery-files)`：回傳 `((:path "src/a.rs" :time 1765300000 :stale false) ...)`，`:stale` 是 D5 表格裡「不相符」的那種。插件可以用它做自己的畫面。
- 不屬於目前專案的復原檔不管，等那個專案打開時再說。超過 30 天的遺留復原檔在啟動時刪掉。

### D7. 選項與關閉

- `(set-option 'recovery false)`：不寫也不讀復原檔。預設是開的。
- `recovery-delay`（毫秒，預設 1000）、`recovery-max-size`（byte，預設 32 MB）。
- 環境變數 `MED_NO_RECOVERY`，跟 `MED_NO_SESSION` 一樣。
- `Settings.recovery_dir: Option<PathBuf>`：`run` 裡才設定，測試用的 `Settings` 是 `None`（§2）。是 `None` 時所有跟復原檔有關的程式都不做事。
- 沒有路徑的 tab（`:enew` 之類開出來、還沒命名的）和 scratch tab 不寫復原檔。見 Q5。

### D8. session 不只在結束時寫

tab 的組成改變時（開、關、移動、分割、換作用中的 tab），延後 2 秒寫一次 session。

- 只有 `keeps_session` 是 `true` 的視窗才寫，「指定檔案啟動就不動專案的 session」的規則不變。
- 游標位置不會觸發寫入（太頻繁），所以當掉後還原的游標位置是上次 tab 有變動時的位置。有復原檔的檔案，游標用復原檔裡的。
- 結束時照舊再寫一次。

### D9. 當機紀錄

`run()` 一開始 `std::panic::set_hook`：

- 把 panic 的訊息、位置、`Backtrace::force_capture()`、med 的版本、作業系統寫到 `<state>/crash/<時間>.log`，然後呼叫原本的 hook（照常印到 stderr）。
- hook 裡**不碰任何 GPUI 的東西**，也不試著存檔：panic 的當下 entity 可能正被借用，資料可能只改到一半。未存檔的內容靠 D4 定時寫的復原檔，不靠 hook。
- 下次啟動時，如果有比上次啟動還新的紀錄，狀態列說：「med stopped unexpectedly last time: ~/.local/state/med/crash/2026-12-08T01-20-33.log」。只留最新的 10 個。
- 被 kill 或斷電不會經過 hook，沒有紀錄；復原檔照樣有用。

### D10. 自動儲存（預設關閉）

```lisp
(set-option 'auto-save 'focus)   ; 視窗失去焦點時
(set-option 'auto-save 'idle)    ; 停止打字一段時間後
(set-option 'auto-save false)    ; 預設
(set-option 'auto-save-delay 1000)  ; 'idle 用，毫秒
```

- `'focus`：`observe_window_activation` 裡視窗變成不作用中時，存所有有修改的檔案 tab。
- `'idle`：文字停下來 `auto-save-delay` 之後存那個 tab。只在 normal mode 存；在 insert mode 裡停下來不存，等離開 insert mode。
- 自動儲存**不跑 format-on-save**：`'idle` 時檔案會在你想事情的時候被重新排版。手動 `:w` 才排版。（Q3）
- 不存的情況：沒有路徑的 tab、scratch tab、硬碟上的檔案變了（D2）、`plans/encodings.md` 裡 `lossy` 或有表示不了的字元的檔案。這些情況不說話，等使用者自己 `:w` 時才看到原因。
- 自動儲存成功不在狀態列說話。
- 也可以用 `set-buffer-option` 對單一 tab 設定。
- 新增 `window-blurred` 和 `window-focused` 兩個 hook，插件想在這個時機做別的事時可以用。

自動儲存開著時復原檔照樣運作：兩次自動儲存之間，以及上面那些不存的情況，還是靠它。

## 4. 影響的檔案

| 檔案 | 改什麼 |
| --- | --- |
| `crates/med/src/atomic.rs` | 新增：原子寫入和退回直接寫的判斷（D1） |
| `crates/med/src/recovery.rs` | 新增：`Recovery`、寫、讀、刪、lock 檔、列出遺留的復原檔、清掉太舊的（D3、D4、D6） |
| `crates/med/src/crash.rs` | 新增：panic hook、紀錄檔、啟動時檢查（D9） |
| `crates/med/src/undo_file.rs` | `path_for` 和 `fnv` 搬到共用的地方 |
| `crates/med/src/editor.rs` | `save` 用 `atomic::write`、比對 mtime、收 `force`（D1、D2）；寫復原檔的計時和刪除（D4）；`'idle` 自動儲存（D10）；`auto-save` buffer 選項 |
| `crates/med/src/workspace.rs` | `workspace.save`、`workspace.edit` 看 `bang`（D2）；`sync_with_disk` 的訊息（D2）；`read_file` 套用復原檔（D5）；`:recover`、`:recover!`、`:workspace.recover_list`（D5、D6）；啟動時的訊息（D6、D9）；延後寫 session（D8）；`'focus` 自動儲存和兩個 hook（D10）；`apply_workspace_edit` 用 `atomic::write` |
| `crates/med/src/lib.rs` | `Settings` 的 `recovery`、`recovery_dir`、`crash_dir`、`auto_save` 等；`run` 裡設定資料夾、`MED_NO_RECOVERY`、裝 panic hook、建立 lock 檔 |
| `crates/med/src/script.rs` | 選項（D7、D10）；`(recovery-files)`；兩個新 hook |
| `crates/med/src/defaults.rs` | `EX` 加上 `recover` |
| `crates/med/src/tests.rs` | 見 §5 |
| `docs/keys.md`、`docs/lisp.md`（含 zh-TW）、兩份 README | 選項、指令、hook、環境變數、README 的 Session 那一節補上復原檔 |

## 5. 測試

單元測試：

1. `atomic::write`：寫完內容正確，資料夾裡沒有留下暫存檔；權限（例如 `0o600`、有執行權限的 script）跟原本一樣。
2. `atomic::write` 對 symlink：symlink 還是 symlink，指到的檔案內容更新了。對有兩個 hard link 的檔案：兩個名字讀到的都是新內容。
3. 暫存檔寫不成功時（用一個不能寫的資料夾加上能寫的檔案來做）：退回直接寫，內容正確。
4. `recovery`：寫了再讀是一樣的；`format` 不對或 JSON 壞掉的檔案當成沒有；lock 檔——同一個測試裡拿著鎖時 `try_lock` 失敗，放掉後成功。
5. `crash`：在子執行緒裡 `panic!`，紀錄檔出現，裡面有訊息和版本。只留最新的 10 個。

`tests.rs`，用暫存的專案和暫存的 `recovery_dir`：

6. 改一個檔案，讓計時器跑完（`advance_clock` 加 `run_until_parked`）：復原檔出現，內容是 buffer 的文字。`:w` 之後復原檔不見。改了再 `u` 回到沒有修改：復原檔不見。`:q!`：復原檔不見。
7. 模擬當掉：寫好復原檔之後不經過關閉的流程，直接丟掉 workspace，把 lock 檔放掉；再開一個 workspace 打開同一個檔案：文字是復原檔裡的，tab 是未存檔的，狀態列有說；按 `u` 回到硬碟上的文字。
8. 同 7，但中間改了硬碟上的檔案：打開的是硬碟上的版本，狀態列提到 `:recover`。`:recover` 套用；另一次用 `:recover!`，復原檔被刪掉，文字不變。
9. lock 還被拿著（模擬另一個 med 在執行）時打開檔案：不套用，不刪復原檔，狀態列說另一個 med 有未存檔的修改。
10. `recovery` 選項關掉、或 `recovery_dir` 是 `None`：什麼檔案都沒寫。超過 `recovery-max-size` 的檔案不寫，狀態列說一次。
11. `(recovery-files)` 列出專案裡遺留的復原檔，`:stale` 正確；專案外的不列。`:workspace.recover_list` 觸發 `locations` hook。
12. D2：打開檔案，在硬碟上改它，在 buffer 裡也改，`:w` 被擋，硬碟上的內容沒變；`:w!` 寫入。`:e!` 丟掉修改、讀進硬碟上的版本。`workspace.sync` 時狀態列說一次，再 sync 一次不重複說。
13. D8：開一個檔案後過 2 秒，session 檔裡有它；指定檔案啟動的 workspace 不寫。
14. D10 `'focus`：視窗變成不作用中，兩個有修改的檔案都存了，沒有路徑的 tab 沒事，硬碟上變了的那個沒被蓋掉。`'idle`：normal mode 停下來之後存了；insert mode 裡不存，離開後才存。`format-on-save` 開著時自動儲存沒有排版。`window-blurred` hook 有被呼叫。

真的當一次（不能放進自動測試）：用 `bundle.sh` 做的 app 加上暫存的 `MED_STATE_DIR`，打開檔案、打幾行字、等兩秒、`kill -9`；重開之後修改回來了。再用一個故意 `panic!` 的測試用指令（只在 debug build 裡有）確認紀錄檔和下次啟動的訊息。一個 100 MB 的檔案確認打字不會卡（應該被 `recovery-max-size` 擋掉），一個 20 MB 的檔案量寫一次復原檔要多久，寫進這份文件。

## 6. Milestones

- [x] **M1 存檔的安全**：`atomic.rs`（D1）；存檔前比對 mtime、`:w!`、`:e!`、`sync_with_disk` 的訊息（D2）。測試 1、2、3、12。這一步跟復原檔無關，可以單獨發布。
- [x] **M2 復原檔**：`recovery.rs`、lock 檔、寫和刪的時機（D3、D4）；開檔時套用、`:recover`、`:recover!`（D5）；選項和 `MED_NO_RECOVERY`（D7）。測試 4、6、7、8、9、10。`kill -9` 的實測。
- [x] **M3 啟動時告知與 session**：啟動時的訊息、`:workspace.recover_list`、`(recovery-files)`、清掉太舊的（D6）；延後寫 session（D8）。測試 11、13。
- [x] **M4 當機紀錄**：panic hook、紀錄檔、下次啟動的訊息（D9）。測試 5。故意 panic 的實測。
- [x] **M5（可選）自動儲存**：`auto-save`、`auto-save-delay`、兩個 hook（D10）。測試 14。看 Q3 決定做不做、放不放在這份規劃裡。照 Q4 的決定，做的是兩個 hook、`(save-files)` 和範例插件，沒有內建的選項，見下面。
- [x] **M6 文件與實測**：`docs/` 和 README 的兩個語言版本；§5 最後一段剩下的實測（大檔案）。

### M2 做的時候多決定的事

- 開檔時遇到不是自己的復原檔（另一個 med 還在執行，或檔案在當掉之後變了），這個 tab 不寫自己的復原檔，免得蓋掉它；直到 `:recover`、`:recover!` 處理了它，或它不見了。
- 刪復原檔和在背景寫復原檔用同一個鎖排順序：刪掉之後，還在寫的那一份不會再放上去。
- insert mode 裡打的字，在離開 insert mode 之前不算「未存檔」（`Buffer::is_dirty`）。復原檔改看 `Buffer::has_changes`，連還沒結束的那一步也算，所以一直在 insert mode 裡打字也會寫。
- 「檔案太大」的訊息在該寫的時候才說，不在打字時說：打字的下一個鍵會把狀態列的訊息清掉。
- 每個 med 拿自己的 lock 時，順手刪掉已經結束的 med 留下的 lock 檔。
- `kill -9` 實測（2026-12-15）：用 init 檔 `insert` 一行，約 1 秒後復原檔出現；`kill -9` 之後硬碟上的檔案沒變；再開一次，修改回來了，`:w` 寫入後復原檔被刪掉。`feed-keys` 在背景啟動的視窗裡不會進到 buffer，所以實測用 `insert`。

### M3 做的時候多決定的事

- 啟動時打開檔案（session 還原或指定的檔案）時套用了復原檔的訊息，以前會被啟動時的其他訊息蓋掉（M2 留下的問題）。現在留著，跟 D6 的訊息用「; 」接起來，兩個都看得到。指定檔案啟動時也說 D6 的訊息。
- 列出遺留的復原檔時，這個 med 裡任何一個視窗的 tab 已經接手的不列（接手後到重寫成自己的 pid 之前有一秒左右，復原檔裡還是舊的 pid）。打開了但不相符、還沒 `:recover` 的會列出來。
- `:workspace.recover_list` 沒有 `locations` hook 時打開第一個，停在復原檔的游標那一行，狀態列說「The first of N files with unsaved changes kept」。給 hook 的 `:text` 是「unsaved changes from 12-15 11:57」，不相符的加上「, the file changed since」。
- `(recovery-files)` 沒有的時候回傳 `nil`（空的 list）。
- 超過 30 天的遺留復原檔在 med 拿自己的 lock 時刪掉，只刪已經結束的 med 留下的。
- D8：每次 workspace 有變動（`observe_self`）時比較「開著哪些檔案、怎麼分割、哪個 tab 顯示、哪個 pane 有焦點」跟上次寫的 session 一不一樣，不一樣就 2 秒後寫。游標不算在比較裡，但寫的時候是當下的位置。寫不成功時狀態列會說。
- 還原 session 時，修改被套用回來的檔案用復原檔裡的游標，不再被 session 的游標蓋掉（D8 的要求；之前的順序是先套用、再跳到 session 的位置）。
- 實測（2026-12-15）：開 c.txt、a.txt、b.txt，在 c 和 b 打字，沒有結束就 `kill -9`。session 檔在 kill 之前已經有三個 tab，b 的游標在第 2 行。從 session 拿掉 c.txt 後再開：a、b 回來了，b 的修改回來了，`(recovery-files)` 回傳 `((:path "c.txt" :time … :stale false))`。

### M4 做的時候多決定的事

- 下次啟動的訊息改成「med ran into a bug last time; what it said is in ~/.local/state/med/crash/….log」，不說「stopped unexpectedly」：有些 panic（例如背景執行緒裡的）不一定讓 med 停下來。在 macOS 上，主執行緒的 panic 會讓 med 直接 abort（exit 134），實測就是這樣。
- 「上次啟動之後的紀錄」用 `crash/said` 檔記：裡面是最後一個說過的紀錄的檔名，比它新的才說，說完就更新。只有第一個視窗說。啟動時的訊息跟打開檔案時的訊息用「; 」接起來。
- 當機的訊息放在啟動時所有訊息的最前面：init 檔或 session 有話要說時也一樣會說，不會被它們蓋掉之後又被記成已經說過。
- `--state-dir` 的說明加上 crash logs。
- 同一秒有兩個 panic 時，第二個叫 `<時間>~01.log`，照檔名排還是在後面。
- panic hook 只在開 GUI 的 med 裡裝（`open_app`），只把檔案送給別的 med 的那個不裝。
- 故意 panic 的指令叫 `workspace.debug_panic`，只在 debug build 裡有。
- 測試 5 放在 `crates/med/tests/crash.rs`，自己一個程序：hook 是整個程序共用的，放在 lib 的測試裡會收到別的測試的 panic。
- 實測（2026-12-15）：init 檔執行 `workspace.debug_panic`，med abort，`crash/` 裡有紀錄（版本、系統、執行緒、位置、backtrace，131 行），stderr 最後一行說紀錄在哪；再開一次，`crash/said` 記下了那個紀錄。release build 預設沒有 debug info，backtrace 應該只有函式名稱、沒有行號（沒有用 release build 試過）。

### M5 做的時候多決定的事

- 照 Q4，沒有 `auto-save`、`auto-save-delay` 選項，也沒有 `'idle`。做的是：
  - `window-blurred`、`window-focused` 兩個 hook。視窗回到前景時先 `sync_with_disk`，再呼叫 `window-focused`。
  - `(save-files)`：把這個視窗裡有修改的檔案 tab 都存檔，回傳存了的路徑，不在狀態列說話。
  - `examples/auto-save.mlisp`：`(use "med:auto-save")` 之後，離開視窗時呼叫 `(save-files)`。`auto-save.toggle` 關掉或再打開，`auto-save/on` 是開關。不在 `:install_default_config` 的預設插件裡。
- 照 Q3，`(save-files)` 不跑 format-on-save，也不跑 code actions on save（`Editor::save_as_is`）。`tests/lsp.rs` 用 clangd 測：format-on-save 開著時，`save_as_is` 寫的是沒排版的文字，`save` 寫的是排版過的。
- 用 `!` 結束（`:qa!`、`workspace.quit_window!`）丟掉修改之後，`(save-files)` 什麼都不存：視窗在關掉的途中失去焦點時，不會把剛丟掉的修改寫進檔案。真的 app 裡關視窗會不會先失去焦點沒有試過，這個保護是以防萬一。
- `(save-files)` 不存這些，跟 D10 一樣不說話：沒有路徑的 tab、scratch tab、預覽、硬碟上變了的檔案（D2），還有 insert mode 打到一半的檔案（`Buffer::in_step`）。最後這個是新加的：在 insert mode 的那一步還沒結束時存檔，離開 insert mode 之後 tab 會又被當成未存檔。`encodings.md` 的 `lossy` 等那份規劃做了再加。
- 實測（2026-12-15）：init 檔 `(use "med:auto-save")`，打開檔案、`insert` 一行；視窗失去焦點時 `window-blurred` 被呼叫，檔案存了，內容就是打的字。從背景啟動的 med 視窗開起來後很快就會失去焦點，所以實測看到的是那一次失去焦點，不是切到 Finder 那一次。
- 同一個 state 資料夾連續實測時，前一次被 kill 的 med 留下的復原檔會在下一次打開時套用回來（M2 的行為），所以檔案裡會多出前幾次打的字。實測要每次用新的 state 資料夾。
- `cargo test --workspace` 裡 `lsp_rust` 偶爾會失敗（rust-analyzer 回 `content modified`），M4 的 commit 上也一樣（5 次裡 1 次），跟這次的修改無關。

### M6 做的時候多決定的事

- 文件：`docs/keys.md` 在 `:w` 那一段後面加一段講未存檔的修改、`:recover`、`:workspace.recover_list` 和三個選項；`docs/cli.md` 的 `--state-dir` 和 `MED_NO_RECOVERY`；`docs/lisp.md` 的 `(recovery-files)`、`(save-files)` 和兩個 hook；`docs/examples.md` 的 `auto-save.mlisp`；README 的 Sessions 後面加「When med stops」一節（原子存檔、復原檔、session 隨時寫、當機紀錄）。每份都有 zh-TW 版。
- `workspace.debug_panic` 只在 debug build 裡有，不寫進文件。
- 大檔案實測（2026-12-15，dev build：med 本身 `opt-level = 1`）：
  - 20 MB 的檔案：打字後 1.06–1.13 秒復原檔出現在硬碟上（等 1 秒，加上複製、寫入、fsync 約 21 MB 的時間）。同時每 50 毫秒觸發一次的 timer 間隔最長 55 毫秒，看不出主執行緒被卡住。
  - 100 MB 的檔案：超過 `recovery-max-size`，沒有寫復原檔；timer 一樣沒有變慢。狀態列的「too large」訊息在真的 app 裡讀不到，由 GUI 測試確認。

## 7. 待確認

- **Q1** 遺留的復原檔，base 相符時自動套用（D5），還是一律只說「有保留，`:recover` 取回」？**決定（2026-12-15）：自動套用。**建議：自動套用。它是一個可以復原的步驟，按 `u` 就是硬碟上的版本；而只告知的話，使用者沒注意到狀態列那一行就直接開始編輯，之後再 `:recover` 會蓋掉新打的東西。
- **Q2** 復原檔存整份文字（D3），還是存「硬碟上的文字加上復原紀錄」？**決定（2026-12-15）：整份文字。**後者小很多（`History` 已經可以序列化），但當掉之後檔案被改過就完全套不上去，前者還能用 `:recover` 取回。建議：整份文字。
- **Q3** 自動儲存要不要跑 format-on-save？**決定（2026-12-15）：不要。**建議：不要（D10）。另一個選擇是 `'focus` 時排版、`'idle` 時不排版。
- **Q4** 自動儲存（M5）要放在這份規劃裡，還是 M1–M4 做完後另外寫一份？**決定（2026-12-15）：只做 hook 和範例插件。**有了 `window-blurred` hook，`'focus` 那種其實可以用十行 Lisp 寫成插件（對每個有修改的 tab 存檔需要一個新的宿主函式）。建議：先只做 hook 和一個範例插件，內建的選項等有人要再說。
- **Q5** 還沒命名的 tab（沒有路徑）要不要也有復原檔？**決定（2026-12-15）：這一版不做。**它們沒有路徑可以當 key，session 也不存它們，所以要另外設計「屬於哪個專案的第幾個未命名 tab」和啟動時怎麼還原。建議：第一版不做，另外規劃。
