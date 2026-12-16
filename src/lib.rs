pub mod ai;
pub mod authorization;
pub mod draft;
pub mod import;
pub mod money;
pub mod question;
pub mod storage;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    Overview,
    Ledger,
    Assistant,
    Import,
    Settings,
    Statistics,
}

impl Page {
    pub const ALL: [Self; 6] = [
        Self::Overview,
        Self::Ledger,
        Self::Assistant,
        Self::Import,
        Self::Settings,
        Self::Statistics,
    ];
    pub fn title(self) -> &'static str {
        match self {
            Self::Overview => "总览",
            Self::Ledger => "账单",
            Self::Assistant => "AI 助手",
            Self::Import => "导入中心",
            Self::Settings => "设置",
            Self::Statistics => "统计",
        }
    }
}

#[test]
fn navigation_matches_desktop_design() {
    assert_eq!(Page::default(), Page::Overview);
    assert_eq!(
        Page::ALL.map(Page::title),
        ["总览", "账单", "AI 助手", "导入中心", "设置", "统计"]
    );
}
