# OwnCut

用 Rust 寫的桌面影片編輯器。影像合成自行實作（預覽與匯出走同一條路徑），解碼與編碼交給 FFmpeg。

## 下載（Windows 10／11，64 位元）

到 [最新版本](https://github.com/7Jerrybf/owncut/releases/latest) 下載其中一個：

| 檔案 | 用法 |
|---|---|
| `OwnCut-Setup-版本.exe` | 按兩下安裝到目前使用者（不需管理員權限），建立開始功能表捷徑 |
| `OwnCut-版本-win64.zip` | 免安裝：解壓縮到可寫入的資料夾後執行 `owncut.exe` |

- **安裝版：** 安裝時預設下載 FFmpeg（約 105 MB）與 Deno（約 43 MB），需要網路；可取消勾選，電腦上已有的會略過。
- **免安裝版：** 電腦上沒有 FFmpeg 時，第一次啟動會詢問是否下載；Deno 在下載面板安裝。
- **網址下載：** 已附帶 yt-dlp；下載失敗時按下載面板的「更新 yt-dlp」。YouTube 另需 [Deno](https://deno.com) 或 Node.js，下載面板可直接安裝 Deno。
- **自動更新：** 啟動時檢查 GitHub 上的新版本，按「立即更新」下載、核對 SHA-256 後重新啟動。免安裝版請保留 `owncut-portable.txt`。
- **安全提示：** 程式沒有數位簽章，Windows SmartScreen 可能顯示警告，按「其他資訊 → 仍要執行」。
- 解除安裝不會刪除 `%LOCALAPPDATA%\OwnCut`（下載的 FFmpeg、Deno、AI 模型與產生的素材）。

## 需求

| 工具 | 用途 | 安裝（Windows） |
|---|---|---|
| FFmpeg 8 以上（需含 `whisper` 濾鏡，Gyan full build） | 必要 | 首次啟動時下載，或 `owncut setup-ffmpeg`、`winget install Gyan.FFmpeg` |
| yt-dlp | 網址下載 | 下載版已附帶；自行建置用 `winget install yt-dlp.yt-dlp` |
| Node.js 或 Deno | YouTube 下載 | 安裝版預設下載，或 `owncut setup deno`、`winget install DenoLand.Deno` |
| Python + edge-tts（選用） | 最自然的線上語音 | 配音面板按「安裝 edge-tts」，或 `owncut install-edge-tts` |

自行建置需要 Rust 1.93 以上。`owncut doctor` 可檢查環境。

## 建置與執行

```powershell
cargo build --release
.\target\release\owncut.exe                         # 圖形介面
.\target\release\owncut.exe run examples\showcase.rhai
.\target\release\owncut.exe help                    # 命令列用法
cargo test
powershell -File packaging\package.ps1              # 打包到 dist\（安裝檔需要 Inno Setup 6）
```

### 發行新版本

1. 修改 `Cargo.toml` 的 `version`，執行 `cargo build` 更新 `Cargo.lock`，提交。
2. `git tag v版本號`，再 `git push origin main v版本號`。
3. GitHub Actions 會測試、打包並建立 Release；使用中的 OwnCut 下次啟動就會看到更新。

## 功能

- **多軌剪輯**：影像／音訊軌、匯入影片時影像與聲音分軌、多選批次操作、拖曳移動、跨軌、裁切、分割、波紋刪除、吸附、軌道靜音／隱藏／鎖定、變速（聲音不變調）、復原重做
- **關鍵影格**：位置、縮放、旋轉、透明度、音量與每個特效強度；線性、漸快、漸慢、平滑、定格、回彈、彈跳
- **動畫**：13 種入場／出場、7 種循環
- **轉場**（左側「轉場」面板）：交叉溶接、淡入黑場、閃白、三向擦除、左／上推移、圓形展開、縮放進入、模糊過渡；加在兩段緊鄰畫面的交界。套用後在右側面板調整長度、節奏、對齊，以及各轉場專屬的方向、柔邊、中心、顏色、停留、強度與反向，可拖曳預覽位置或試播；時間軸上拖曳轉場長條的兩端改長度、拖曳中間改位置
- **特效**（左側「特效」面板即時預覽、調整參數、拖到片段套用）：亮度、對比、飽和度、色相、色溫、黑白、復古棕、負片、模糊、銳化、暗角、馬賽克、色彩分離、故障風、雜訊、鏡像、翻轉、綠幕去背
- **標題與字幕**：大標題、副標題、下方名條、字幕、霓虹樣式；外框、陰影、底色、自訂字型、打字機動畫；SRT 匯入匯出
- **自動字幕**：本機辨識，預設用台灣中文模型 Breeze-ASR-25（可選 large-v3-turbo／small／base），在停頓處自動切段
- **人聲分離**：本機 MDX-Net，輸出人聲與伴奏兩條音軌
- **背景移除**：本機 Robust Video Matting（人像）或 U²-Net（一般物體），支援影片與圖片
- **文字轉語音**：可選 Edge 線上語音（可調語速、音調、換行停頓）、本機 Breeze2-VITS 台灣女聲（離線）或 Windows 內建語音
- **網址下載**：透過 yt-dlp，下載後自動匯入
- **匯出**：MP4／MOV／MKV／WebM／GIF，或只匯出聲音（MP3／WAV）；最高 4K，H.264／H.265／AV1／VP9，支援 NVIDIA NVENC；YouTube、Shorts、Instagram、Discord 等一鍵預設；可選畫面比例（補黑邊或裁切）、自訂尺寸、指定檔案大小；也可擷取單一畫面
- **腳本**：Rhai，供 AI 或自動化工具透過命令列使用（圖形介面不顯示）

## 介面操作

- 左側圖示列切換媒體庫、特效、轉場、標題、下載、字幕、配音；右側是所選片段的屬性，分成「畫面／聲音／動畫／特效」分頁。媒體庫可用名稱搜尋素材。
- 預覽畫面下方有進度列、逐格與播放控制、擷取畫面、預覽畫質。
- 時間軸的影片與圖片片段顯示素材縮圖，聲音顯示波形。
- 圖示為 `crates/app/assets/icons` 內的 SVG。

| 操作 | 方式 |
|---|---|
| 多選素材或片段 | Ctrl+點擊加選／取消，Shift+點擊範圍選取 |
| 套用特效 | 從左側特效面板拖到片段（多選時整組套用），或按兩下套用到選取片段 |
| 播放／暫停 | 空白鍵 |
| 分割 | S |
| 刪除／波紋刪除 | Delete／Shift+Delete |
| 複製／剪下／貼上 | Ctrl+C／Ctrl+X／Ctrl+V（貼到播放點，優先放回原軌道） |
| 再製片段（接在原片段後） | Ctrl+D |
| 全選／多選 | Ctrl+A；Shift+點擊範圍選取，Ctrl+點擊加選。選取多段後右側面板可一起改轉場、動畫、變形與聲音 |
| 影像與聲音連動 | 匯入影片分出的聲音預設跟影像一起選取、移動、裁切、分割、刪除；只用 Ctrl+點擊單一片段時可分開調整 |
| 片段選單 | 在片段上按右鍵：分割、剪下、複製、貼上、再製、刪除、波紋刪除、轉場、動畫、靜音 |
| 復原／重做 | Ctrl+Z／Ctrl+Y |
| 逐格移動 | ← → |
| 開啟／儲存／匯入 | Ctrl+O／Ctrl+S／Ctrl+I |
| 時間軸縮放／平移 | Ctrl+滾輪／Shift+滾輪 |
| 套用轉場 | 從左側轉場面板拖到兩段畫面的交界，或按「全部接點」；時間軸標記可點選編輯、右鍵移除 |
| 調整轉場時間 | 拖曳時間軸轉場長條的兩端（長度）或中間（位置，接近置中時吸附，Alt 暫停吸附） |
| 移動畫面中的片段 | 預設鎖定；開啟預覽下方的移動模式後拖曳、滾輪縮放，會顯示輔助線並吸附中心與邊緣（Alt 暫停吸附） |
| 軌道音量 | 音訊軌標頭的滑桿（0～200%，按兩下回到 100%），與片段音量相乘 |
| 刪除軌道 | 軌道標頭的垃圾桶圖示 |
| 軌道選項 | 在軌道標頭或時間軸空白處按右鍵：改名、靜音／隱藏／鎖定、全選片段、上下新增、複製、排序、刪除 |

關鍵影格：把播放點移到目標時間，按屬性旁的 ◇ 建立；之後在其他時間修改數值會自動新增關鍵影格。

## 腳本 API

腳本是提供 AI 接入的介面，以 `owncut run <腳本>` 執行。相對路徑以腳本所在資料夾為準。腳本的 `add` 不會分離影片聲音，影像與聲音仍是同一個片段。**腳本可讀寫檔案與下載，請只執行信任的腳本。**

| 類別 | 函式 |
|---|---|
| 專案 | `new_project(w, h, fps)`、`load(path)`、`save(path)`、`background("#RRGGBB")`、`duration()`、`clips()`、`add_track("video"\|"audio", name)` |
| 片段 | `add(path [, start [, track]])`、`add_text(text, start, dur)`、`add_title(style, text, start, dur)`、`add_color(color, start, dur)` |
| 編輯 | `split(id, t)`、`trim(id, start, end)`、`move_to(id, track, start)`、`remove(id)`、`ripple_delete(id)` |
| 屬性 | `set(id, prop, value)`、`keyframe(id, prop, t, v [, easing])` |
| 外觀 | `transition(id, name [, secs [, 參數]])`、`effect(id, name [, amount])`、`animate_in/animate_out(id, name, secs)`、`animate_loop(id, name, period)` |
| AI | `auto_subtitle(id [, lang [, model]])`、`separate_vocals(id)`、`remove_background(id [, "person"\|"general"])`、`tts(text [, voice], start)`、`tts(text, voice, start, #{rate, pitch, pause})`、`voices()` |
| 字幕 | `import_srt(path)`、`export_srt(path)` |
| 輸出入 | `download(url [, max_height])`、`export_video(path [, preset [, codec]])`、`snapshot(t, path)` |

- `style`：`title`、`subtitle`、`lower_third`、`caption`、`neon`
- `prop`：`x y scale rotation opacity volume start duration speed source_in fade_in fade_out muted name`；文字片段另有 `text size color outline outline_color background bold shadow font`。特效名稱也可用於 `keyframe`（需先 `effect`）
- 動畫：`none fade slide_left slide_right slide_up slide_down zoom_in zoom_out spin pop bounce wipe blur typewriter`
- 循環：`none pulse shake float spin swing blink jump`
- 特效：`brightness contrast saturation hue temperature grayscale sepia invert blur sharpen vignette pixelate rgb_split glitch noise mirror flip chroma_key`
- 轉場（加在 `id` 與前一段的交界，`none` 移除）：`dissolve fade_black fade_white wipe_left wipe_right wipe_up push_left push_up circle zoom blur`
- 轉場參數寫法：`transition(id, "circle", 1.2, #{ x: 0.2, y: 0.8, softness: 0.1, easing: "linear" })`。共通 `easing`、`align`（-1～1）；擦除 `angle softness`；推移 `reverse`；圓形 `x y softness reverse`；縮放 `x y strength reverse`；淡場 `color hold`；模糊 `strength`
- 緩動：`linear ease_in ease_out ease_in_out hold back bounce`
- 匯出：副檔名決定格式（`mp4 mov mkv webm gif mp3 wav`）；解析度預設：`4k 1440p 1080p 720p 480p`；編碼：`h264 h265 av1 vp9`
- 匯出選項：`export_video("a.mp4", #{ platform: "shorts", fit: "crop" })`。可用 `platform`（`youtube youtube4k shorts instagram discord gif`）、`preset`、`aspect`（`"9:16"`）、`size`（`"1080x1920"`）、`fit`（`pad crop`）、`fps`、`codec`、`quality`、`target_mb`；命令列為同名的 `--` 參數（`--target-mb`）
- `keyframe` 的時間是相對於片段開頭的秒數；`x`、`y` 以畫布寬高為 1，原點在中心

## 字幕與配音

**字幕模型**（第一次使用時下載）：

| 模型 | 大小 | 適合 |
|---|---|---|
| `breeze`（預設） | 1.1 GB | 台灣中文、中英夾雜 |
| `large` | 1.6 GB | 其他語言 |
| `small` | 488 MB | 翻譯成英文（選 Breeze 或 large 翻譯時自動改用） |
| `base` | 148 MB | 快速草稿 |

開發時以 Edge 語音合成的 3 段中文（含中英夾雜，另加粉紅噪音與合成配樂版本，共 9 個檔案）量測字元錯誤率：base 4.6%（有噪音 7.7%）、large-v3-turbo 1.2%（1.9%）、Breeze 0.4%。這是合成語音，真人錄音、多人對話與真實配樂的錯誤率會比較高。

**配音**：

| 引擎 | 網路 | 說明 |
|---|---|---|
| Edge 線上（有安裝時預設） | 需要 | 最自然；**文字會傳送到 Microsoft**。非官方介面，個別語音可能暫時無法使用 |
| 本機模型 | 首次下載約 124 MB | Breeze2-VITS 台灣女聲，22 kHz；以中文為主，英文逐字母唸出 |
| 系統語音 | 不需要 | Windows 內建語音 |

腳本的 `tts(text, start)` 未指定語音時，有安裝 edge-tts 就使用 Edge 線上語音，否則使用本機模型。

## 模型與資料

模型在第一次使用該功能時下載到 `%LOCALAPPDATA%\OwnCut\models`（可用 `OWNCUT_DATA` 改位置），AI 運算都在本機。產生的配音、分離音軌與遮罩放在 `generated` 資料夾；專案檔以絕對路徑引用它們，清除該資料夾會使舊專案缺素材。下載的影片預設存在「影片\OwnCut」。

工具路徑可用環境變數指定，例如 `OWNCUT_FFMPEG`、`OWNCUT_YT_DLP`。

## 目前限制

- 合成在 CPU 上執行。測試機（i5-13400F + RTX 5060 Ti）多圖層 4K 匯出約 12 fps，較簡單的畫面約 21 fps。
- 轉場只作用在畫面，聲音不會自動交叉淡化；素材沒有多餘長度時，轉場期間停在首格或末格。
- 關鍵影格沒有曲線編輯器，也不能在時間軸上拖曳。
- 預覽往回拖曳時需要重啟解碼器，長片段會有短暫延遲。
- 下載的模型只檢查檔案長度，沒有比對雜湊值。
- 只在 Windows 上測試過。

## 結構

```
crates/core   專案模型、合成、混音、匯出、AI、下載、腳本（不相依 GUI）
crates/app    egui 介面與命令列
```

## 第三方授權

本專案程式碼為 MIT。執行時使用的外部元件各有授權，散布或商用前請自行確認：FFmpeg（所用建置為 GPL）、yt-dlp、ONNX Runtime、Whisper 模型、Breeze-ASR-25（Apache-2.0，ggml 檔由第三方轉換）、Breeze2-VITS（**模型卡未標示授權**，散布或商用前請向 MediaTek Research 確認）、Robust Video Matting（GPL-3.0）、U²-Net、UVR MDX-Net 模型、Microsoft 語音服務。

下載網路影片時，請只下載您擁有權利或獲授權使用的內容，並遵守來源網站的服務條款。
