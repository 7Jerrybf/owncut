//! SVG 圖示（assets/icons）。圖示為白色，顯示時依文字顏色著色。

use eframe::egui::{self, Color32, ImageSource, Response, Ui, vec2};

macro_rules! icons {
    ($($variant:ident => $file:literal,)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Icon {
            $($variant,)*
        }

        impl Icon {
            #[cfg(test)]
            pub const ALL: &[Icon] = &[$(Icon::$variant,)*];

            pub fn source(self) -> ImageSource<'static> {
                match self {
                    $(Icon::$variant => egui::include_image!(concat!("../../assets/icons/", $file, ".svg")),)*
                }
            }
        }
    };
}

icons! {
    FilePlus => "file-plus",
    Folder => "folder",
    Save => "save",
    SaveAs => "save-as",
    Undo => "undo",
    Redo => "redo",
    Export => "export",
    Download => "download",
    Camera => "camera",
    Film => "film",
    Type => "type",
    Captions => "captions",
    Mic => "mic",
    Play => "play",
    Pause => "pause",
    SkipStart => "skip-start",
    SkipEnd => "skip-end",
    StepBack => "step-back",
    StepForward => "step-forward",
    Scissors => "scissors",
    Trash => "trash",
    Ripple => "ripple",
    Copy => "copy",
    Magnet => "magnet",
    ZoomIn => "zoom-in",
    ZoomOut => "zoom-out",
    Fit => "fit",
    Volume => "volume",
    VolumeOff => "volume-off",
    Eye => "eye",
    EyeOff => "eye-off",
    Lock => "lock",
    Unlock => "unlock",
    Plus => "plus",
    Close => "close",
    Diamond => "diamond",
    DiamondFilled => "diamond-filled",
    Image => "image",
    Music => "music",
    Square => "square",
    Person => "person",
    Cube => "cube",
    Waveform => "waveform",
    Sparkle => "sparkle",
    Check => "check",
    Alert => "alert",
    Transition => "transition",
    Move => "move",
}

/// 一般圖示邊長。
pub const SIZE: f32 = 20.0;

pub fn image(icon: Icon, size: f32) -> egui::Image<'static> {
    egui::Image::new(icon.source()).fit_to_exact_size(vec2(size, size))
}

/// 單純顯示（不可點擊）。
pub fn show(ui: &mut Ui, icon: Icon, size: f32, color: Color32) -> Response {
    ui.add(image(icon, size).tint(color))
}

/// 只有圖示的按鈕。
pub fn button(icon: Icon) -> egui::Button<'static> {
    egui::Button::image(image(icon, SIZE)).image_tint_follows_text_color(true).min_size(vec2(34.0, 34.0))
}

/// 圖示加文字的按鈕。
pub fn labeled(icon: Icon, text: impl Into<egui::WidgetText>) -> egui::Button<'static> {
    egui::Button::image_and_text(image(icon, SIZE), text.into())
        .image_tint_follows_text_color(true)
        .min_size(vec2(0.0, 34.0))
}
