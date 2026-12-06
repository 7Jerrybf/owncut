//! 命令列介面。

use anyhow::{Context, Result, bail};
use owncut_core::ai::{matting, separate, subtitles};
use owncut_core::export::{self, Codec, ExportOptions, ExportSettings};
use owncut_core::{Project, Task, download, ffmpeg, script, setup, srt, tts, update};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Instant;

const HELP: &str = "OwnCut 影片編輯器

  owncut                                開啟圖形介面
  owncut <專案.json>                     以圖形介面開啟專案
  owncut run <腳本.rhai> [專案.json]      執行腳本
  owncut export <專案.json> <輸出檔>     副檔名決定格式：mp4 mov mkv webm gif mp3 wav
                [--platform youtube|youtube4k|shorts|instagram|discord|gif]
                [--preset 4k|1440p|1080p|720p|480p] [--aspect 16:9] [--size 寬x高]
                [--fit pad|crop] [--fps 30] [--codec h264|h265|av1|vp9]
                [--quality 0-51] [--target-mb 25] [--software]
  owncut download <網址> [資料夾] [--height 1080] [--audio]
  owncut subtitle <媒體> [輸出.srt] [--lang auto|zh|en] [--model breeze|large|small|base]
  owncut separate <媒體>                  分離人聲與伴奏
  owncut matte <媒體> [--model person|general]  產生去背遮罩
  owncut tts <文字> [--voice 名稱] [--rate -10..10] [--pitch -50..50] [--pause 秒]
  owncut install-edge-tts                安裝 Edge 線上語音（pip）
  owncut voices                          列出語音
  owncut doctor                          檢查外部工具
  owncut setup [ffmpeg] [deno]           下載缺少的依賴（不指定時兩者都裝）
  owncut setup-ffmpeg                    重新下載 FFmpeg 到 OwnCut 資料夾
  owncut update-ytdlp                    更新 yt-dlp
  owncut sign-keygen <私鑰檔>             （發行用）產生更新簽章金鑰
  owncut sign <私鑰檔> <檔案>              （發行用）簽署發行檔
  owncut version                         顯示版本並檢查更新";

/// 取出 `--name value`。
fn option(args: &mut Vec<String>, name: &str) -> Result<Option<String>> {
    let Some(i) = args.iter().position(|a| a == name) else { return Ok(None) };
    if i + 1 >= args.len() {
        bail!("{name} 需要一個值");
    }
    let value = args.remove(i + 1);
    args.remove(i);
    Ok(Some(value))
}

fn flag(args: &mut Vec<String>, name: &str) -> bool {
    let before = args.len();
    args.retain(|a| a != name);
    args.len() != before
}

fn console_task() -> Task {
    let last = Mutex::new((String::new(), Instant::now()));
    Task::with_listener(move |fraction, message| {
        let mut last = last.lock().unwrap();
        let line = if fraction >= 0.0 { format!("{message} {:3.0}%", fraction * 100.0) } else { message.to_string() };
        // 限制更新頻率，但完成訊息一定顯示。
        if line != last.0 && (last.1.elapsed().as_millis() > 200 || fraction >= 1.0) {
            eprint!("\r{line:<70}");
            let _ = std::io::stderr().flush();
            *last = (line, Instant::now());
        }
    })
}

fn arg<'a>(args: &'a [String], i: usize, what: &str) -> Result<&'a str> {
    args.get(i).map(String::as_str).with_context(|| format!("缺少參數：{what}\n\n{HELP}"))
}

pub fn run(args: &[String]) -> Result<()> {
    let mut args = args.to_vec();
    let command = args.remove(0);
    let task = console_task();
    match command.as_str() {
        "run" => {
            let path = PathBuf::from(arg(&args, 0, "腳本")?);
            let source = std::fs::read_to_string(&path).with_context(|| format!("無法讀取 {}", path.display()))?;
            let project = match args.get(1) {
                Some(p) => Project::load(Path::new(p))?,
                None => Project::default(),
            };
            // 腳本內的相對路徑以腳本所在資料夾為準。
            let base = std::path::absolute(&path)?.parent().map(Path::to_path_buf).context("無效路徑")?;
            script::run(&source, project, &base, &task, |s| println!("{s}"))?;
        }
        "export" => {
            let mut values = Vec::new();
            for key in ExportOptions::KEYS {
                if let Some(value) = option(&mut args, &format!("--{}", key.replace('_', "-")))? {
                    values.push((key, value));
                }
            }
            let software = flag(&mut args, "--software");
            if let Some(unknown) = args.iter().find(|a| a.starts_with("--")) {
                bail!("未知的匯出選項：{unknown}\n\n{HELP}");
            }
            let mut options = ExportOptions::default();
            for (key, value) in values {
                options.set(key, &value)?;
            }
            let project = Project::load(Path::new(arg(&args, 0, "專案檔")?))?;
            let mut settings: ExportSettings = options.build(&project, arg(&args, 1, "輸出檔")?)?;
            settings.hardware = !software;
            export::export(&project, &settings, &task)?;
            eprintln!();
            println!("{}", settings.output.display());
        }
        "download" => {
            let height = option(&mut args, "--height")?;
            let audio_only = flag(&mut args, "--audio");
            let mut options = download::Options { audio_only, ..Default::default() };
            if let Some(h) = height {
                options.max_height = Some(h.parse().context("--height 需為整數")?);
            }
            let dir = args.get(1).map(PathBuf::from).unwrap_or_else(download::default_dir);
            let file = download::download(arg(&args, 0, "網址")?, &dir, &options, &task)?;
            eprintln!();
            println!("{}", file.display());
        }
        "subtitle" => {
            let mut options = subtitles::Options::default();
            if let Some(l) = option(&mut args, "--lang")? {
                options.language = l;
            }
            if let Some(m) = option(&mut args, "--model")? {
                options.model = subtitles::WhisperModel::from_key(&m).context("未知模型")?;
            }
            let input = PathBuf::from(arg(&args, 0, "媒體檔")?);
            let output = args.get(1).map(PathBuf::from).unwrap_or_else(|| input.with_extension("srt"));
            let info = ffmpeg::probe(&input)?;
            let segments = subtitles::transcribe(&input, 0.0, info.duration, &options, &task)?;
            std::fs::write(&output, srt::write(&segments))?;
            eprintln!();
            println!("{}（{} 段）", output.display(), segments.len());
        }
        "separate" => {
            let stems = separate::separate(Path::new(arg(&args, 0, "媒體檔")?), true, &task)?;
            eprintln!();
            println!("{}\n{}", stems.vocals.display(), stems.instrumental.display());
        }
        "matte" => {
            let model = option(&mut args, "--model")?.unwrap_or_else(|| "person".into());
            let model = matting::MatteModel::from_key(&model).context("未知模型")?;
            let input = Path::new(arg(&args, 0, "媒體檔")?);
            let info = ffmpeg::probe(input)?;
            let matte = matting::remove_background(input, 0.0, info.duration, model, true, &task)?;
            eprintln!();
            println!("{}", matte.path.display());
        }
        "tts" => {
            let mut options = tts::Options { voice: option(&mut args, "--voice")?.unwrap_or_default(), ..Default::default() };
            if let Some(v) = option(&mut args, "--rate")? {
                options.rate = v.parse().context("--rate 需為整數")?;
            }
            if let Some(v) = option(&mut args, "--pitch")? {
                options.pitch = v.parse().context("--pitch 需為整數")?;
            }
            if let Some(v) = option(&mut args, "--pause")? {
                options.pause = v.parse().context("--pause 需為秒數")?;
            }
            let path = tts::synthesize(arg(&args, 0, "文字")?, &options, &task)?;
            eprintln!();
            println!("{}", path.display());
        }
        "install-edge-tts" => {
            tts::install_edge(&task)?;
            eprintln!();
            println!("edge-tts 已可使用");
        }
        "voices" => {
            for v in tts::voices() {
                println!("{}\t{}", v.id, v.label);
            }
        }
        "doctor" => doctor(),
        "setup-ffmpeg" => {
            setup::install_ffmpeg(&task)?;
            eprintln!();
            println!("{}", setup::ffmpeg_dir().display());
        }
        "setup" => install_dependencies(&args, &task)?,
        "update-ytdlp" => {
            let result = download::update_yt_dlp(&task)?;
            eprintln!();
            println!("{result}");
        }
        "version" | "--version" => {
            println!("OwnCut {}", update::CURRENT_VERSION);
            match update::check()? {
                Some(r) => println!("有新版本 {}：{}", r.version, r.page),
                None => println!("沒有更新的版本"),
            }
        }
        // 發行用：產生更新簽章金鑰、簽署發行檔。密碼由環境變數 OWNCUT_SIGN_PASSWORD 提供。
        "sign-keygen" => sign_keygen(Path::new(arg(&args, 0, "私鑰檔")?))?,
        "sign" => sign_file(Path::new(arg(&args, 0, "私鑰檔")?), Path::new(arg(&args, 1, "要簽署的檔案")?))?,
        "help" | "--help" | "-h" => println!("{HELP}"),
        other => bail!("未知指令：{other}\n\n{HELP}"),
    }
    Ok(())
}

fn sign_password() -> Option<String> {
    std::env::var("OWNCUT_SIGN_PASSWORD").ok().filter(|p| !p.is_empty())
}

/// 產生簽章金鑰：私鑰（以密碼加密）寫到 `key_file`，公鑰印出來放進 `update.rs`。
fn sign_keygen(key_file: &Path) -> Result<()> {
    if key_file.exists() {
        bail!("{} 已存在，不覆蓋（私鑰遺失或被換掉，已安裝的使用者就收不到更新）", key_file.display());
    }
    let password = sign_password().context("請先設定環境變數 OWNCUT_SIGN_PASSWORD（私鑰密碼）")?;
    let pair = minisign::KeyPair::generate_encrypted_keypair(Some(password))?;
    if let Some(dir) = key_file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(key_file, pair.sk.to_box(Some("OwnCut update key"))?.to_string())?;
    let public = pair.pk.to_box()?.to_string();
    std::fs::write(key_file.with_extension("pub"), &public)?;
    println!("私鑰：{}（請另外備份，不要進 git）", key_file.display());
    println!("公鑰（填進 crates/core/src/update.rs 的 UPDATE_PUBLIC_KEY）：");
    println!("{}", public.lines().nth(1).unwrap_or_default());
    Ok(())
}

/// 簽署檔案，簽章寫到「檔名.minisig」。
fn sign_file(key_file: &Path, file: &Path) -> Result<()> {
    let text = std::fs::read_to_string(key_file).with_context(|| format!("無法讀取私鑰 {}", key_file.display()))?;
    let key = minisign::SecretKeyBox::from_string(&text)?.into_secret_key(sign_password())?;
    let data = std::fs::File::open(file).with_context(|| format!("無法讀取 {}", file.display()))?;
    let name = file.file_name().map(|n| n.to_string_lossy().into_owned());
    let signature = minisign::sign(None, &key, data, None, name.as_deref())?;
    let mut out = file.as_os_str().to_owned();
    out.push(".minisig");
    std::fs::write(&out, signature.into_string())?;
    println!("已簽署 {}", file.display());
    Ok(())
}

/// 下載缺少的依賴；一項失敗仍會嘗試其他項目。安裝程式用 `--pause-on-error`
/// 讓視窗停住，使用者才看得到錯誤。
fn install_dependencies(args: &[String], task: &Task) -> Result<()> {
    type Dependency = (&'static str, fn() -> bool, fn(&Task) -> Result<()>);
    const ALL: [Dependency; 2] = [
        ("ffmpeg", setup::ffmpeg_available, setup::install_ffmpeg),
        ("deno", setup::deno_available, setup::install_deno),
    ];
    let pause = args.iter().any(|a| a == "--pause-on-error");
    let wanted: Vec<&str> = args.iter().map(String::as_str).filter(|a| *a != "--pause-on-error").collect();
    if let Some(unknown) = wanted.iter().find(|w| !ALL.iter().any(|d| d.0 == **w)) {
        bail!("不認得的項目：{unknown}（可用 ffmpeg、deno）");
    }
    let mut failed = Vec::new();
    for (name, available, install) in ALL {
        if !wanted.is_empty() && !wanted.contains(&name) {
            continue;
        }
        if available() {
            println!("{name} 已經可以使用，略過");
            continue;
        }
        let result = install(task);
        eprintln!();
        if let Err(e) = result {
            eprintln!("{name} 安裝失敗：{e:#}");
            failed.push(name);
        }
    }
    if failed.is_empty() {
        return Ok(());
    }
    if pause {
        eprintln!("可以稍後在 OwnCut 裡重新下載。按 Enter 關閉視窗。");
        let _ = std::io::stdin().read_line(&mut String::new());
    }
    bail!("安裝失敗：{}", failed.join("、"))
}

fn doctor() {
    for (name, version_flag, need) in [
        ("ffmpeg", "-version", "必要"),
        ("ffprobe", "-version", "必要"),
        ("yt-dlp", "--version", "網址下載"),
        ("node", "--version", "YouTube 下載（或 deno）"),
        ("deno", "--version", "YouTube 下載（或 node）"),
    ] {
        let found = ffmpeg::command(ffmpeg::tool(name)).arg(version_flag).output().ok().filter(|o| o.status.success());
        match found {
            Some(o) => println!("✔ {name:<9} {}", String::from_utf8_lossy(&o.stdout).lines().next().unwrap_or("")),
            None => println!("✘ {name:<9} 未安裝（{need}）"),
        }
    }
    let whisper = ffmpeg::ffmpeg()
        .args(["-h", "filter=whisper"])
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("model"));
    println!("{} ffmpeg whisper 濾鏡（自動字幕）", if whisper { "✔" } else { "✘" });
    if tts::edge_available() {
        println!("✔ edge-tts（線上語音）");
    } else {
        println!("✘ edge-tts  未安裝（選用：線上語音；執行 owncut install-edge-tts）");
    }
    for codec in Codec::ALL.into_iter().filter(|c| c.has_hardware()) {
        let ok = export::nvenc_available(codec);
        println!("{} NVENC {}", if ok { "✔" } else { "－" }, codec.label());
    }
    println!("資料目錄：{}", owncut_core::ai::data_dir().display());
}
