//! Adapted from gpui-widgets 0.4.0 src/input/text_area.rs.
//! Copyright 2026 gpui-widgets contributors. Apache-2.0 (../licenses/gpui-widgets/LICENSE).
//! Modified for visual rows, double click, scrolling and assistant styling.
use std::{ops::Range, rc::Rc};

use gpui::{
    AccessibleAction, App, Bounds, ClipboardItem, ContentMask, Context, CursorStyle, Element,
    ElementId, ElementInputHandler, Entity, EntityInputHandler, FocusHandle, Focusable,
    GlobalElementId, InspectorElementId, IntoElement, LayoutId, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point, Role, ScrollDelta, ScrollEvent,
    ScrollHandle, ShapedLine, SharedString, StatefulInteractiveElement, Style, TextRun,
    UTF16Selection, UnderlineStyle, Window, accesskit, div, fill, point, prelude::*, px, relative,
    size,
};
use unicode_segmentation::UnicodeSegmentation;

use crate::theme;
use gpui_widgets::{
    Scrollbar,
    text_area::{
        Down, Enter, Indent, Newline, Outdent, SelectDown, SelectEnd, SelectHome, SelectUp, Up,
    },
};
struct TextAreaMetrics {
    line_height: f32,
    font_size: f32,
    pad_y: f32,
    border: f32,
}
pub struct TextArea {
    focus_handle: FocusHandle,
    content: SharedString,
    rows: Vec<Range<usize>>,
    measured: Option<Pixels>,
    height: Pixels,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    /// 每行的整形结果与起始字节偏移
    last_lines: Vec<(usize, ShapedLine)>,
    last_bounds: Option<Bounds<Pixels>>,
    scroll_y: Pixels,
    scroll_handle: ScrollHandle,
    /// 上次「光标带入视口」时的光标偏移。滚轮不改光标 ⇒ 与本值相等 ⇒ render 不再纠正滚动。
    scroll_anchor: Option<usize>,
    is_selecting: bool,
    /// 上下移动时保持的目标列（字节列）
    preferred_col: Option<usize>,
    on_change: Option<Rc<dyn Fn(&str, &mut Window, &mut App)>>,
    /// 提交模式：Enter 触发 on_submit 而非换行（Shift+Enter 仍换行）。
    on_submit: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    /// 代码模式：左侧行号栏
    tab_spaces: usize,
    /// 行号栏宽度（由 prepaint 计算，供命中测试使用）
    gutter: Pixels,
    disabled: bool,
}

impl TextArea {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            content: "".into(),
            rows: vec![0..0],
            measured: None,
            height: px(88.),
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            last_lines: Vec::new(),
            last_bounds: None,
            scroll_y: px(0.),
            scroll_handle: ScrollHandle::new(),
            scroll_anchor: None,
            is_selecting: false,
            preferred_col: None,
            on_change: None,
            on_submit: None,
            tab_spaces: 0,
            gutter: px(0.),
            disabled: false,
        }
    }
    fn offset_from_a11y_index(&self, index: usize) -> usize {
        self.content
            .char_indices()
            .nth(index)
            .map(|(offset, _)| offset)
            .unwrap_or(self.content.len())
    }

    fn set_value_from_a11y(
        &mut self,
        data: Option<&accesskit::ActionData>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.disabled {
            return;
        }
        let value = match data {
            Some(accesskit::ActionData::Value(value)) => value.to_string(),
            Some(accesskit::ActionData::NumericValue(value)) => value.to_string(),
            _ => return,
        };
        self.set_text(value, window, cx);
    }

    fn replace_selected_from_a11y(
        &mut self,
        data: Option<&accesskit::ActionData>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.disabled {
            return;
        }
        let Some(accesskit::ActionData::Value(value)) = data else {
            return;
        };
        self.replace_text_in_range(None, value, window, cx);
    }

    fn set_selection_from_a11y(
        &mut self,
        data: Option<&accesskit::ActionData>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.disabled {
            return;
        }
        let Some(accesskit::ActionData::SetTextSelection(selection)) = data else {
            return;
        };
        let anchor = self.offset_from_a11y_index(selection.anchor.character_index);
        let focus = self.offset_from_a11y_index(selection.focus.character_index);
        self.selection_reversed = anchor > focus;
        self.selected_range = anchor.min(focus)..anchor.max(focus);
        self.marked_range = None;
        self.preferred_col = None;
        cx.notify();
    }

    fn scroll_from_a11y(
        &mut self,
        down: bool,
        data: Option<&accesskit::ActionData>,
        cx: &mut Context<Self>,
    ) {
        if self.disabled {
            return;
        }
        let m = self.metrics();
        let amount = match data {
            Some(accesskit::ActionData::ScrollUnit(accesskit::ScrollUnit::Page)) => {
                f32::from(self.viewport_height(&m))
            }
            _ => m.line_height,
        };
        let delta = if down { -amount } else { amount };
        let next = Self::resolve_wheel_scroll(
            f32::from(self.scroll_y),
            delta,
            f32::from(self.max_scroll(&m)),
        );
        self.set_scroll_offset(px(next), cx);
    }

    fn set_scroll_from_a11y(
        &mut self,
        data: Option<&accesskit::ActionData>,
        cx: &mut Context<Self>,
    ) {
        if self.disabled {
            return;
        }
        if let Some(accesskit::ActionData::SetScrollOffset(offset)) = data {
            self.set_scroll_offset(px(-(offset.y as f32)), cx);
        }
    }

    /// 在承载焦点与 action 的 Div 上发布多行输入语义，绘制元素不重复暴露。
    pub(crate) fn with_a11y<T: StatefulInteractiveElement>(
        &self,
        element: T,
        cx: &Context<Self>,
    ) -> T {
        let entity = cx.entity();
        let mut element = element;
        if !self.disabled {
            element = element
                .on_a11y_action(AccessibleAction::SetValue, {
                    let entity = entity.clone();
                    move |data, window, cx| {
                        let _ = entity
                            .update(cx, |input, cx| input.set_value_from_a11y(data, window, cx));
                    }
                })
                .on_a11y_action(AccessibleAction::ReplaceSelectedText, {
                    let entity = entity.clone();
                    move |data, window, cx| {
                        let _ = entity.update(cx, |input, cx| {
                            input.replace_selected_from_a11y(data, window, cx)
                        });
                    }
                })
                .on_a11y_action(AccessibleAction::SetTextSelection, {
                    let entity = entity.clone();
                    move |data, window, cx| {
                        let _ = entity.update(cx, |input, cx| {
                            input.set_selection_from_a11y(data, window, cx)
                        });
                    }
                });
        }

        let text = self.content.clone();
        let disabled = self.disabled;
        let start = self.content[..self.selected_range.start.min(self.content.len())]
            .chars()
            .count();
        let end = self.content[..self.selected_range.end.min(self.content.len())]
            .chars()
            .count();
        let (anchor, focus) = if self.selection_reversed {
            (end, start)
        } else {
            (start, end)
        };
        element.a11y_synthetic_children(move |builder| {
            let parent = builder.parent_node();
            if disabled {
                parent.set_disabled();
            }
            let mut run = accesskit::Node::new(Role::TextRun);
            run.set_value(text.to_string());
            run.set_character_lengths(
                text.chars()
                    .map(|ch| ch.len_utf8() as u8)
                    .collect::<Vec<u8>>(),
            );
            let run_id = builder.synthetic_node_id(0);
            builder.push_child(run_id, run);
            builder
                .parent_node()
                .set_text_selection(accesskit::TextSelection {
                    anchor: accesskit::TextPosition {
                        node: run_id,
                        character_index: anchor,
                    },
                    focus: accesskit::TextPosition {
                        node: run_id,
                        character_index: focus,
                    },
                });
        })
    }

    fn metrics(&self) -> TextAreaMetrics {
        TextAreaMetrics {
            line_height: 22.,
            font_size: 15.,
            pad_y: 8.,
            border: 1.,
        }
    }
    pub fn on_change(mut self, listener: impl Fn(&str, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(listener));
        self
    }

    /// 提交模式：Enter 触发回调（不插换行），Shift+Enter 仍换行。
    /// 回调延迟到本效果周期结束执行，避免 TextArea 租约未释放时外层读取自身。
    pub fn on_submit(mut self, listener: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_submit = Some(Rc::new(listener));
        self
    }

    pub fn text(&self) -> &str {
        &self.content
    }

    pub fn set_scroll_offset(&mut self, offset: Pixels, cx: &mut Context<Self>) {
        let m = self.metrics();
        let offset = offset.clamp(px(0.), self.max_scroll(&m));
        self.scroll_y = offset;
        self.scroll_anchor = Some(self.cursor_offset());
        self.scroll_handle.set_offset(point(px(0.), -offset));
        cx.notify();
    }

    pub fn set_text(
        &mut self,
        text: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_text_silent(text, cx);
        self.notify_change(window, cx);
    }

    /// 程序化写入但不触发 on_change：供包装控件（Sender 等）在自身 update
    /// 期间写入内部文本框，避免回调反向 update 包装实体导致双重租约 panic。
    pub fn set_text_silent(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.content = text.into();
        self.dirty();
        self.selected_range = self.content.len()..self.content.len();
        self.selection_reversed = false;
        self.marked_range = None;
        self.preferred_col = None;
        cx.notify();
    }

    fn notify_change(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(on_change) = self.on_change.clone() {
            on_change(&self.content, window, cx);
        }
    }

    pub(super) fn line_count(&self) -> usize {
        self.rows.len()
    }
    fn line_of(&self, offset: usize) -> usize {
        self.rows
            .partition_point(|r| r.start <= offset)
            .saturating_sub(1)
    }
    fn line_start(&self, i: usize) -> usize {
        self.rows[i].start
    }
    fn line_end(&self, i: usize) -> usize {
        self.rows[i].end
    }
    fn dirty(&mut self) {
        self.measured = None;
        self.rows.clear();
        self.rows.push(0..self.content.len());
    }
    // Visual rows retain byte offsets into the original text, including IME composition.
    fn reflow(&mut self, width: Pixels, window: &Window, cx: &mut Context<Self>) {
        if self.measured == Some(width) {
            return;
        }
        let style = window.text_style();
        let mut base = 0;
        self.rows.clear();
        for part in self.content.split('\n') {
            let run = TextRun {
                len: part.len(),
                font: style.font(),
                color: style.color,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let shaped =
                window
                    .text_system()
                    .shape_line(part.to_owned().into(), px(15.), &[run], None);
            let mut start = 0;
            let mut left = px(0.);
            for (i, g) in part.grapheme_indices(true) {
                if i > start && shaped.x_for_index(i + g.len()) - left > width - px(3.) {
                    self.rows.push(base + start..base + i);
                    start = i;
                    left = shaped.x_for_index(i);
                }
            }
            self.rows.push(base + start..base + part.len());
            base += part.len() + 1;
        }
        self.measured = Some(width);
        self.scroll_anchor = None;
        let m = self.metrics();
        let handle_offset = self.scroll_handle.offset().y;
        let cursor = self.cursor_offset();
        let (scroll, anchor) = Self::resolve_scroll(
            self.scroll_anchor,
            cursor,
            self.line_of(cursor),
            m.line_height,
            (-handle_offset).max(px(0.)).into(),
            self.viewport_height(&m).into(),
            self.max_scroll(&m).into(),
        );
        self.scroll_y = px(scroll);
        self.scroll_anchor = Some(anchor);
        if handle_offset != px(-scroll) {
            self.scroll_handle.set_offset(point(px(0.), px(-scroll)));
        }
        cx.notify();
    }
    /// 可视内容高度：扣除上下内边距与边框，并向下取整到整行，
    /// 避免末行被裁掉一截
    fn viewport_height(&self, m: &TextAreaMetrics) -> Pixels {
        let raw = self.height - px(m.pad_y * 2. + m.border * 2.);
        let lines = (f32::from(raw) / m.line_height).floor().max(1.);
        px(lines * m.line_height)
    }

    /// 最大滚动量（对齐到整行，保证首末行都完整可见）
    fn max_scroll(&self, m: &TextAreaMetrics) -> Pixels {
        let content_h = px(m.line_height * self.line_count() as f32);
        let raw = content_h - self.viewport_height(m);
        if raw <= px(0.) {
            return px(0.);
        }
        px((f32::from(raw) / m.line_height).floor() * m.line_height)
    }

    /// 滚轮解算（纯函数）：GPUI 向下 delta 为负，结果始终夹在 `[0, max_scroll]`。
    fn resolve_wheel_scroll(scroll: f32, delta: f32, max_scroll: f32) -> f32 {
        (scroll - delta).clamp(0., max_scroll)
    }

    /// 解算下一帧滚动位置（纯函数）：**只有光标偏移变化时**才把光标行带入视口。
    ///
    /// `anchor` 是上次对齐过的光标偏移。滚轮只改 `scroll`、不改光标 ⇒ 两者相等 ⇒
    /// 原样返回，用户的滚动位置得以跨帧保持。clamp 则始终执行（视口变小时仍需收敛）。
    /// 返回 `(新滚动位置, 新锚点)`。
    fn resolve_scroll(
        anchor: Option<usize>,
        cursor: usize,
        cursor_line: usize,
        line_height: f32,
        scroll: f32,
        viewport: f32,
        max_scroll: f32,
    ) -> (f32, usize) {
        let mut scroll = scroll;
        if anchor != Some(cursor) {
            let cursor_y = line_height * cursor_line as f32;
            if cursor_y < scroll {
                scroll = cursor_y;
            }
            if cursor_y + line_height > scroll + viewport {
                scroll = cursor_y + line_height - viewport;
            }
        }
        (scroll.clamp(0., max_scroll), cursor)
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .rev()
            .find_map(|(idx, _)| (idx < offset).then_some(idx))
            .unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .find_map(|(idx, _)| (idx > offset).then_some(idx))
            .unwrap_or(self.content.len())
    }

    fn move_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.selected_range = offset..offset;
        self.selection_reversed = false;
        self.preferred_col = None;
        cx.notify();
    }

    fn select_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        if self.selection_reversed {
            self.selected_range.start = offset;
        } else {
            self.selected_range.end = offset;
        }
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        cx.notify();
    }

    /// 上下移动：保持目标列
    fn move_vertical(&mut self, down: bool, select: bool, cx: &mut Context<Self>) {
        let cursor = self.cursor_offset();
        let line = self.line_of(cursor);
        let col = self.preferred_col.unwrap_or(cursor - self.line_start(line));

        let target_line = if down {
            if line + 1 >= self.line_count() {
                // 已在末行：移到文末
                let end = self.content.len();
                if select {
                    self.select_to(end, cx);
                } else {
                    self.move_to(end, cx);
                }
                return;
            }
            line + 1
        } else {
            if line == 0 {
                if select {
                    self.select_to(0, cx);
                } else {
                    self.move_to(0, cx);
                }
                return;
            }
            line - 1
        };

        let start = self.line_start(target_line);
        let end = self.line_end(target_line);
        // 保持字节列时可能落在多字节字符中间，向左对齐到字符边界
        let mut target = (start + col).min(end);
        while target > start && !self.content.is_char_boundary(target) {
            target -= 1;
        }
        self.preferred_col = Some(col);
        if select {
            self.select_to(target, cx);
        } else {
            let reversed = self.selection_reversed;
            self.selected_range = target..target;
            self.selection_reversed = reversed;
            cx.notify();
        }
    }

    // ------------------------------------------------------------------
    // 编辑动作（复用 text_input 的动作类型）
    // ------------------------------------------------------------------

    fn enter(&mut self, _: &Enter, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(on_submit) = self.on_submit.clone() {
            // 提交模式：不插换行；延迟回调，释放 TextArea 租约后再让外层读取/清空
            window.defer(cx, move |window, cx| on_submit(window, cx));
            return;
        }
        self.replace_text_in_range(None, "\n", window, cx);
    }

    fn newline(&mut self, _: &Newline, window: &mut Window, cx: &mut Context<Self>) {
        self.replace_text_in_range(None, "\n", window, cx);
    }

    /// Tab：插入缩进（text_area::bind_keys 的 tab 绑定）
    fn indent(&mut self, _: &Indent, window: &mut Window, cx: &mut Context<Self>) {
        let spaces = if self.tab_spaces == 0 {
            "\t".to_string()
        } else {
            " ".repeat(self.tab_spaces)
        };
        self.replace_text_in_range(None, &spaces, window, cx);
    }

    /// Shift+Tab：删去光标前最多 tab_spaces 个空格（或一个制表符）
    fn outdent(&mut self, _: &Outdent, window: &mut Window, cx: &mut Context<Self>) {
        let cursor = self.cursor_offset();
        let start = self.line_start(self.line_of(cursor));
        let before = &self.content[start..cursor];
        let remove = if before.ends_with('\t') {
            1
        } else {
            before
                .chars()
                .rev()
                .take(self.tab_spaces.max(1))
                .take_while(|c| *c == ' ')
                .count()
        };
        if remove == 0 {
            return;
        }
        self.selected_range = cursor - remove..cursor;
        self.selection_reversed = false;
        self.replace_text_in_range(None, "", window, cx);
    }

    fn up(&mut self, _: &Up, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_vertical(false, false, cx);
    }

    fn down(&mut self, _: &Down, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_vertical(true, false, cx);
    }

    fn select_up(&mut self, _: &SelectUp, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_vertical(false, true, cx);
    }

    fn select_down(&mut self, _: &SelectDown, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_vertical(true, true, cx);
    }

    fn select_home(&mut self, _: &SelectHome, _window: &mut Window, cx: &mut Context<Self>) {
        let start = self.line_start(self.line_of(self.cursor_offset()));
        self.select_to(start, cx);
    }

    fn select_end(&mut self, _: &SelectEnd, _window: &mut Window, cx: &mut Context<Self>) {
        let end = self.line_end(self.line_of(self.cursor_offset()));
        self.select_to(end, cx);
    }

    fn left(
        &mut self,
        _: &gpui_widgets::text_input::Left,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selected_range.is_empty() {
            let prev = self.previous_boundary(self.cursor_offset());
            self.move_to(prev, cx);
        } else {
            let start = self.selected_range.start;
            self.move_to(start, cx);
        }
    }

    fn right(
        &mut self,
        _: &gpui_widgets::text_input::Right,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selected_range.is_empty() {
            let next = self.next_boundary(self.cursor_offset());
            self.move_to(next, cx);
        } else {
            let end = self.selected_range.end;
            self.move_to(end, cx);
        }
    }

    fn select_left(
        &mut self,
        _: &gpui_widgets::text_input::SelectLeft,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prev = self.previous_boundary(self.cursor_offset());
        self.select_to(prev, cx);
    }

    fn select_right(
        &mut self,
        _: &gpui_widgets::text_input::SelectRight,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let next = self.next_boundary(self.cursor_offset());
        self.select_to(next, cx);
    }

    fn select_all(
        &mut self,
        _: &gpui_widgets::text_input::SelectAll,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_range = 0..self.content.len();
        self.selection_reversed = false;
        cx.notify();
    }

    fn home(
        &mut self,
        _: &gpui_widgets::text_input::Home,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let start = self.line_start(self.line_of(self.cursor_offset()));
        self.move_to(start, cx);
    }

    fn end(
        &mut self,
        _: &gpui_widgets::text_input::End,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let end = self.line_end(self.line_of(self.cursor_offset()));
        self.move_to(end, cx);
    }

    fn backspace(
        &mut self,
        _: &gpui_widgets::text_input::Backspace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selected_range.is_empty() {
            let prev = self.previous_boundary(self.cursor_offset());
            if self.cursor_offset() == prev {
                return;
            }
            self.select_to(prev, cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn delete(
        &mut self,
        _: &gpui_widgets::text_input::Delete,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selected_range.is_empty() {
            let next = self.next_boundary(self.cursor_offset());
            if self.cursor_offset() == next {
                return;
            }
            self.select_to(next, cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn paste(
        &mut self,
        _: &gpui_widgets::text_input::Paste,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.replace_text_in_range(None, &text, window, cx);
        }
    }

    fn copy(
        &mut self,
        _: &gpui_widgets::text_input::Copy,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
        }
    }

    fn cut(
        &mut self,
        _: &gpui_widgets::text_input::Cut,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
            self.replace_text_in_range(None, "", window, cx);
        }
    }

    // ------------------------------------------------------------------
    // 鼠标
    // ------------------------------------------------------------------

    fn index_for_position(&self, position: Point<Pixels>) -> usize {
        let Some(bounds) = self.last_bounds.as_ref() else {
            return 0;
        };
        let m = self.metrics();
        let local_y = position.y - bounds.top() + self.scroll_y;
        let line = (f32::from(local_y) / m.line_height).floor().max(0.) as usize;
        let line = line.min(self.line_count() - 1);
        let start = self.line_start(line);
        let end = self.line_end(line);

        let local_x = position.x - bounds.left() - self.gutter;
        let shaped = self
            .last_lines
            .iter()
            .find(|(offset, _)| *offset == start)
            .map(|(_, shaped)| shaped);
        let Some(shaped) = shaped else {
            return start;
        };
        let index = shaped.closest_index_for_x(local_x);
        (start + index).min(end)
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.click_count == 2 {
            self.is_selecting = false;
            self.select_all(&gpui_widgets::text_input::SelectAll, _window, cx);
            return;
        }
        self.is_selecting = true;
        let index = self.index_for_position(event.position);
        if event.modifiers.shift {
            self.select_to(index, cx);
        } else {
            self.move_to(index, cx);
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _window: &mut Window, _cx: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_selecting {
            let index = self.index_for_position(event.position);
            self.select_to(index, cx);
        }
    }

    /// 滚轮在内框内滚动内容（不传递给外层页面）
    fn on_scroll(&mut self, event: &ScrollEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let m = self.metrics();
        let delta = match event.delta {
            ScrollDelta::Pixels(point) => f32::from(point.y),
            ScrollDelta::Lines(point) => point.y * m.line_height,
        };
        if delta == 0. {
            return;
        }
        let max_scroll = self.max_scroll(&m);
        if max_scroll <= px(0.) {
            return;
        }
        let before = -self.scroll_handle.offset().y;
        let after = px(Self::resolve_wheel_scroll(
            f32::from(before),
            delta,
            f32::from(max_scroll),
        ));
        if after != before {
            self.scroll_handle.set_offset(point(px(0.), -after));
            self.scroll_y = after;
            self.scroll_anchor = Some(self.cursor_offset());
            // 编辑器内已消费滚轮：不再传递给外层页面
            cx.stop_propagation();
            cx.notify();
        }
    }

    // ------------------------------------------------------------------
    // UTF-16 换算（IME）
    // ------------------------------------------------------------------

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut utf8_offset = 0;
        let mut utf16_count = 0;
        for ch in self.content.chars() {
            if utf16_count >= offset {
                break;
            }
            utf16_count += ch.len_utf16();
            utf8_offset += ch.len_utf8();
        }
        utf8_offset
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let mut utf16_offset = 0;
        let mut utf8_count = 0;
        for ch in self.content.chars() {
            if utf8_count >= offset {
                break;
            }
            utf8_count += ch.len_utf8();
            utf16_offset += ch.len_utf16();
        }
        utf16_offset
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn range_from_utf16(&self, range_utf16: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range_utf16.start)..self.offset_from_utf16(range_utf16.end)
    }
}
impl EntityInputHandler for TextArea {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.content[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected_range),
            reversed: self.selection_reversed,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.marked_range
            .as_ref()
            .map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.marked_range = None;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());

        self.content =
            (self.content[0..range.start].to_owned() + new_text + &self.content[range.end..])
                .into();
        self.dirty();
        self.selected_range = range.start + new_text.len()..range.start + new_text.len();
        self.selection_reversed = false;
        self.marked_range.take();
        self.preferred_col = None;
        self.notify_change(window, cx);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());

        self.content =
            (self.content[0..range.start].to_owned() + new_text + &self.content[range.end..])
                .into();
        self.dirty();
        if !new_text.is_empty() {
            self.marked_range = Some(range.start..range.start + new_text.len());
        } else {
            self.marked_range = None;
        }
        let insertion_start_utf16 = self.offset_to_utf16(range.start);
        let inserted_length_utf16 = new_text.encode_utf16().count();
        self.selected_range = new_selected_range_utf16
            .map(|selected| {
                self.range_from_utf16(
                    &(insertion_start_utf16 + selected.start.min(inserted_length_utf16)
                        ..insertion_start_utf16 + selected.end.min(inserted_length_utf16)),
                )
            })
            .unwrap_or_else(|| range.start + new_text.len()..range.start + new_text.len());
        self.selection_reversed = false;
        self.preferred_col = None;

        self.notify_change(window, cx);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = self.range_from_utf16(&range_utf16);
        let m = self.metrics();
        let line = self.line_of(range.start);
        let line_start = self.line_start(line);
        let shaped = self
            .last_lines
            .iter()
            .find(|(offset, _)| *offset == line_start)
            .map(|(_, shaped)| shaped)?;

        let y = bounds.top() + px(m.line_height * line as f32) - self.scroll_y;
        Some(Bounds::from_corners(
            point(
                bounds.left() + self.gutter + shaped.x_for_index(range.start - line_start),
                y,
            ),
            point(
                bounds.left()
                    + self.gutter
                    + shaped.x_for_index(range.end.saturating_sub(line_start)),
                y + px(m.line_height),
            ),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let local = self.last_bounds?.localize(&point)?;
        let m = self.metrics();
        let line = (f32::from(local.y + self.scroll_y) / m.line_height)
            .floor()
            .max(0.) as usize;
        let line = line.min(self.line_count() - 1);
        let line_start = self.line_start(line);
        let shaped = self
            .last_lines
            .iter()
            .find(|(offset, _)| *offset == line_start)
            .map(|(_, shaped)| shaped)?;
        let index = line_start + shaped.closest_index_for_x(local.x - self.gutter);
        Some(self.offset_to_utf16(index.min(self.content.len())))
    }
}

/// 负责多行整形与绘制的内部元素
struct TextAreaElement {
    input: Entity<TextArea>,
}

struct TextAreaPrepaint {
    lines: Vec<(usize, ShapedLine)>,
    selection: Vec<PaintQuad>,
    cursor: Option<PaintQuad>,
}

impl Element for TextAreaElement {
    type RequestLayoutState = ();
    type PrepaintState = TextAreaPrepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let input = self.input.read(cx);
        let m = input.metrics();
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = input.viewport_height(&m).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.input
            .update(cx, |input, cx| input.reflow(bounds.size.width, window, cx));
        let input = self.input.read(cx);
        let content = input.content.clone();
        let selected_range = input.selected_range.clone();
        let cursor = input.cursor_offset();
        let scroll_y = input.scroll_y;
        let m = input.metrics();
        let style = window.text_style();
        let font_size = px(m.font_size);
        let line_height = px(m.line_height);

        let mut lines: Vec<(usize, ShapedLine)> = Vec::new();
        let mut selection = Vec::new();
        let mut cursor_quad = None;
        let show_placeholder = false;
        let text_left = bounds.left();
        let cursor_line = input.line_of(cursor);
        for (line_ix, range) in input.rows.iter().enumerate() {
            let line_start = range.start;
            let line_end = range.end;
            let raw = &content[range.clone()];
            let text_color = style.color;
            let display: SharedString = raw.to_string().into();

            let run = TextRun {
                len: display.len(),
                font: style.font(),
                color: text_color,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            // IME 组合下划线（按行截取）；组合期间不做语法着色
            let runs = if let Some(marked) = input.marked_range.as_ref() {
                let m_start = marked.start.max(line_start);
                let m_end = marked.end.min(line_end);
                if m_start < m_end {
                    vec![
                        TextRun {
                            len: m_start - line_start,
                            ..run.clone()
                        },
                        TextRun {
                            len: m_end - m_start,
                            underline: Some(UnderlineStyle {
                                color: Some(run.color),
                                thickness: px(1.0),
                                wavy: false,
                            }),
                            ..run.clone()
                        },
                        TextRun {
                            len: line_end - m_end,
                            ..run
                        },
                    ]
                    .into_iter()
                    .filter(|r| r.len > 0)
                    .collect()
                } else {
                    vec![run]
                }
            } else {
                vec![run]
            };

            let shaped = window
                .text_system()
                .shape_line(display, font_size, &runs, None);

            let y = bounds.top() + line_height * line_ix as f32 - scroll_y;

            // 选区（跨行逐段绘制）
            if !selected_range.is_empty() && !show_placeholder {
                let s = selected_range.start.max(line_start);
                let e = selected_range.end.min(line_end);
                if s < e || (selected_range.start <= line_start && selected_range.end > line_end) {
                    let x1 = shaped.x_for_index(s - line_start);
                    let mut x2 = shaped.x_for_index(e - line_start);
                    // 选区越过行尾（含换行符）时补一小段示意
                    if selected_range.end > line_end {
                        x2 += px(4.);
                    }
                    if x2 > x1 {
                        selection.push(fill(
                            Bounds::from_corners(
                                point(text_left + x1, y),
                                point(text_left + x2, y + line_height),
                            ),
                            gpui::rgb(theme::PRIMARY),
                        ));
                    }
                }
            }

            // 光标
            if selected_range.is_empty() && line_ix == cursor_line {
                let x = shaped.x_for_index(cursor - line_start);
                cursor_quad = Some(fill(
                    Bounds::new(point(text_left + x, y), size(px(1.5), line_height)),
                    gpui::rgb(theme::BRAND),
                ));
            }

            lines.push((line_start, shaped));
        }
        TextAreaPrepaint {
            lines,
            selection,
            cursor: cursor_quad,
        }
    }
    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.input.read(cx).focus_handle.clone();
        let m = self.input.read(cx).metrics();
        let scroll_y = self.input.read(cx).scroll_y;
        let viewport = self.input.read(cx).viewport_height(&m);
        let line_height = px(m.line_height);
        let gutter = px(0.);
        // 内容视口：不含上下内边距，避免上一行渗到内边距里
        let content_bounds = Bounds::new(bounds.origin, size(bounds.size.width, viewport));
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(content_bounds, self.input.clone()),
            cx,
        );
        window.with_content_mask(
            Some(ContentMask {
                bounds: content_bounds,
            }),
            |window| {
                for quad in prepaint.selection.drain(..) {
                    window.paint_quad(quad);
                }
                for (ix, (_, line)) in prepaint.lines.iter().enumerate() {
                    let y = bounds.top() + line_height * ix as f32 - scroll_y;
                    // 视口外的行跳过绘制
                    if y + line_height < bounds.top() || y > bounds.top() + viewport {
                        continue;
                    }
                    let _ = line.paint(
                        point(bounds.left() + gutter, y),
                        line_height,
                        gpui::TextAlign::default(),
                        None,
                        window,
                        cx,
                    );
                }
                if focus_handle.is_focused(window)
                    && let Some(cursor) = prepaint.cursor.take()
                {
                    window.paint_quad(cursor);
                }
            },
        );
        let lines = std::mem::take(&mut prepaint.lines);
        self.input.update(cx, |input, _| {
            input.last_lines = lines;
            input.last_bounds = Some(content_bounds);
            input.gutter = gutter;
        });
    }
}

impl Render for TextArea {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus_handle.is_focused(window);
        let disabled = self.disabled;
        let m = self.metrics();
        let handle_offset = self.scroll_handle.offset().y;
        let cursor = self.cursor_offset();
        let (scroll, anchor) = Self::resolve_scroll(
            self.scroll_anchor,
            cursor,
            self.line_of(cursor),
            m.line_height,
            (-handle_offset).max(px(0.)).into(),
            self.viewport_height(&m).into(),
            self.max_scroll(&m).into(),
        );
        self.scroll_y = px(scroll);
        self.scroll_anchor = Some(anchor);
        if handle_offset != px(-scroll) {
            self.scroll_handle.set_offset(point(px(0.), px(-scroll)));
        }
        let viewport = self.viewport_height(&m);
        let max_scroll = self.max_scroll(&m);
        let mut root = div()
            .id("assistant-editor")
            .role(Role::MultilineTextInput)
            .aria_label("记一笔或查支出")
            .key_context("TextArea")
            .w_full()
            .h(self.height)
            .px(px(10.))
            .py(px(8.))
            .text_size(px(15.))
            .text_color(gpui::rgb(theme::INK))
            .bg(gpui::rgb(theme::BG))
            .border_1()
            .border_color(gpui::rgb(if focused { theme::BRAND } else { theme::LINE }))
            .rounded_md();
        if disabled {
            root = root.cursor(CursorStyle::Arrow);
        } else {
            root = root
                .track_focus(&self.focus_handle(cx))
                .cursor(CursorStyle::IBeam)
                .on_action(cx.listener(Self::enter))
                .on_action(cx.listener(Self::newline))
                .on_action(cx.listener(Self::indent))
                .on_action(cx.listener(Self::outdent))
                .on_action(cx.listener(Self::up))
                .on_action(cx.listener(Self::down))
                .on_action(cx.listener(Self::select_up))
                .on_action(cx.listener(Self::select_down))
                .on_action(cx.listener(Self::select_home))
                .on_action(cx.listener(Self::select_end))
                .on_action(cx.listener(Self::backspace))
                .on_action(cx.listener(Self::delete))
                .on_action(cx.listener(Self::left))
                .on_action(cx.listener(Self::right))
                .on_action(cx.listener(Self::select_left))
                .on_action(cx.listener(Self::select_right))
                .on_action(cx.listener(Self::select_all))
                .on_action(cx.listener(Self::home))
                .on_action(cx.listener(Self::end))
                .on_action(cx.listener(Self::paste))
                .on_action(cx.listener(Self::cut))
                .on_action(cx.listener(Self::copy))
                .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
                .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
                .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
                .on_mouse_move(cx.listener(Self::on_mouse_move));
        }
        let handle = self.scroll_handle.clone();
        let entity_tag = format!("{:?}", cx.entity_id());
        let mut scroll_view = div()
            .id(ElementId::Name(
                format!("textarea-scroll-{entity_tag}").into(),
            ))
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .overflow_hidden();
        if !disabled {
            scroll_view = scroll_view.on_scroll(cx.listener(Self::on_scroll));
        }
        let mut row = div()
            .flex()
            .flex_row()
            .w_full()
            .h(viewport)
            .child(scroll_view.child(TextAreaElement { input: cx.entity() }));
        if !disabled && max_scroll > px(0.) {
            row = row.child(Scrollbar::vertical_with_metrics(
                ElementId::Name(format!("textarea-scrollbar-{entity_tag}").into()),
                handle,
                viewport,
                max_scroll,
            ));
        }
        if !disabled && max_scroll > px(0.) {
            let entity = cx.entity();
            root = root
                .on_a11y_action(AccessibleAction::ScrollUp, {
                    let entity = entity.clone();
                    move |data, _, cx| {
                        let _ =
                            entity.update(cx, |input, cx| input.scroll_from_a11y(false, data, cx));
                    }
                })
                .on_a11y_action(AccessibleAction::ScrollDown, {
                    let entity = entity.clone();
                    move |data, _, cx| {
                        let _ =
                            entity.update(cx, |input, cx| input.scroll_from_a11y(true, data, cx));
                    }
                })
                .on_a11y_action(AccessibleAction::SetScrollOffset, {
                    let entity = entity.clone();
                    move |data, _, cx| {
                        let _ = entity.update(cx, |input, cx| input.set_scroll_from_a11y(data, cx));
                    }
                });
        }
        self.with_a11y(root.child(row), cx)
    }
}

impl Focusable for TextArea {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}
