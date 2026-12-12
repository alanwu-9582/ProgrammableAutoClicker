# AutoClicker（Rust 版）

用積木組腳本的自動點擊器：以群組平行執行、影像辨識（等待影像出現/畫面變動）、變數與函式、時段排程、裝配輪盤。
腳本格式與舊的 Python 版相同（`.atc`，schema v5），可以直接開啟舊腳本。舊版完整備份在 `python_backup/`。

## 執行

需要 Rust（MSVC 工具鏈）。

```powershell
cargo run            # 開發版
cargo build --release  # 最佳化版本，輸出 target\release\autoclicker.exe
cargo test           # 測試
```

程式把資料放在 exe 旁邊（用 `cargo run` 時則是專案資料夾）：`assets/`、`config.json`、`screenshots/`、`imports/`、`logs/`。

## 預設快捷鍵

| 按鍵 | 功能 |
|---|---|
| F6 | 執行所有啟用的群組；按住開啟裝配輪盤 |
| F7 / F8 | 暫停‧繼續 / 停止全部 |
| F9 | 把游標座標填入選取的積木（或複製） |
| F10（視窗內也可按 Ctrl+Shift+K） | 擷取螢幕區域成影像物件 |

視窗內另有：Ctrl+Shift+M 錄製巨集（Esc 結束）、Ctrl+1…6 切換頁面、Ctrl+, 偏好設定、F1 說明。

可在「偏好設定」修改。

## 程式結構

| 檔案 | 內容 |
|---|---|
| `src/model.rs` | 腳本資料結構與舊格式轉換 |
| `src/actions.rs` | 35 種積木的定義與說明文字 |
| `src/engine.rs` | 直譯器與每個群組的執行緒 |
| `src/variables.rs` | 變數與運算式（Python 子集） |
| `src/vision.rs` | 影像比對（FFT 正規化相關）與畫面變動偵測 |
| `src/win.rs` | Win32：截圖、滑鼠鍵盤、全域鍵盤鉤子、錄製用滑鼠鉤子 |
| `src/recorder.rs` | 把錄到的輸入轉成積木 |
| `src/storage.rs` | 設定、存檔、zip 匯出匯入 |
| `src/ui/theme.rs` | 依《介面設計規範》的色彩、元件樣式與開關、分段控制等元件 |
| `src/ui/` | egui 介面（編輯器、流程圖、各頁面、擷取／選點覆蓋層、輪盤與清單） |

## 與 Python 版的差異

尚未移植：系統匣圖示、AutoIt 後端（改用 SendInput）。流程圖不會像 Python 版那樣在太長時分欄，改為捲動。
