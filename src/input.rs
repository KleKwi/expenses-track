use gpui::Context;
use gpui_widgets::TextInput;

// gpui-widgets 0.4.0 rejects caret bounds when the shaped placeholder
// differs from the empty buffer. Keep hints outside the editable text.
pub(crate) fn ime_input(cx: &mut Context<TextInput>) -> TextInput {
    TextInput::new(cx).on_change(|_, window, _| {
        // Composition updates arrive before the new line is painted.
        // Re-query the active input handler after layout, in window coordinates.
        window.on_next_frame(|window, _| window.invalidate_character_coordinates());
    })
}
