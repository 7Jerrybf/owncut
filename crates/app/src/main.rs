//! OwnCut：不帶參數啟動圖形介面，帶參數則以命令列執行。

mod cli;
mod gui;

fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        None => {
            close_own_console();
            gui::run(None)
        }
        // 直接開啟專案檔。
        Some(path) if args.len() == 1 && path.ends_with(".json") => {
            close_own_console();
            gui::run(Some(path.into()))
        }
        Some(_) => cli::run(&args),
    };
    match result {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("錯誤：{e:#}");
            std::process::ExitCode::FAILURE
        }
    }
}

/// 從檔案總管啟動時會多出一個空白主控台，開介面前關掉它。
/// 若主控台是終端機共用的（行程數大於 1）則保留。
fn close_own_console() {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetConsoleProcessList(list: *mut u32, count: u32) -> u32;
            fn FreeConsole() -> i32;
        }
        let mut ids = [0u32; 2];
        // SAFETY: 傳入長度與緩衝區一致；兩個函式都沒有其他前置條件。
        unsafe {
            if GetConsoleProcessList(ids.as_mut_ptr(), ids.len() as u32) == 1 {
                FreeConsole();
            }
        }
    }
}
