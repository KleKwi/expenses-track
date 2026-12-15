pub const BG: u32 = 0x10141d;
pub const SURFACE: u32 = 0x191f2b;
pub const NAV: u32 = 0x151b26;
pub const INK: u32 = 0xeef3fd;
pub const MUTED: u32 = 0xa0aec4;
pub const LINE: u32 = 0x2c3444;
pub const BRAND: u32 = 0x91b2ff;
pub const PRIMARY: u32 = 0x345ed1;
pub const ON_PRIMARY: u32 = 0xffffff;
pub const SELECTED: u32 = 0x22355d;
pub const ERROR: u32 = 0xff958c;
pub const FONT: &str = "Microsoft YaHei";
pub const SIDEBAR: f32 = 228.;
pub const RADIUS: f32 = 12.;

pub fn widgets() -> gpui_widgets::Theme {
    use gpui::rgb;
    let mut theme = gpui_widgets::Theme::dark().with_accent(rgb(BRAND));
    let t = &mut theme.tokens;
    t.color_bg_container = rgb(SURFACE).into();
    t.color_bg_elevated = rgb(NAV).into();
    t.color_border = rgb(0x52617a).into();
    t.color_border_secondary = rgb(LINE).into();
    t.color_text = rgb(INK).into();
    t.color_text_placeholder = rgb(MUTED).into();
    t.color_text_quaternary = rgb(MUTED).into();
    t.color_icon = rgb(MUTED).into();
    t.color_primary_bg = rgb(SELECTED).into();
    t.color_bg_text_hover = rgb(SELECTED).into();
    theme
}
