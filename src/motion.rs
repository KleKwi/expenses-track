//! Paint-only motion: keep the original button's layout, ID, accessibility and handlers.
use gpui::{
    A11ySubtreeBuilder, App, Bounds, DispatchPhase, Div, Element, ElementId, GlobalElementId,
    Hitbox, InspectorElementId, InteractiveElement, LayoutId, MouseButton, MouseMoveEvent,
    MouseUpEvent, Pixels, Rgba, Stateful, Styled, Window, accesskit, rgb,
};
#[cfg(test)]
use std::time::Duration;
use std::{cell::Cell, rc::Rc, time::Instant};

/// Keep the outgoing tree mounted for this long; the owner controls removal and input.
pub const EXIT_MS: u64 = 120;

/// Only route changes animate. Keep the element tree stable for scroll, IME and focus.
#[derive(Default)]
pub struct PageFade(Option<(&'static str, Instant, f32)>);
impl PageFade {
    pub fn sample(&mut self, route: &'static str, now: Instant) -> (f32, bool) {
        let Some((previous, start, from)) = self.0 else {
            self.0 = Some((route, now, 1.));
            return (1., false);
        };
        let t = (now.saturating_duration_since(start).as_secs_f32() / 0.16).min(1.);
        let current = from + (1. - from) * ease(t);
        if route != previous {
            // Rapid navigation never darkens an already transitioning page again.
            let initial = if t < 1. && from < 1. { current } else { 0.78 };
            self.0 = Some((route, now, initial));
            return (initial, initial < 1.);
        }
        (current, current < 1.)
    }
}
#[cfg(test)]
#[test]
fn route_changes_do_not_flash_or_restart_on_data_updates() {
    let mut page = PageFade::default();
    let now = Instant::now();
    assert_eq!(page.sample("home", now), (1., false));
    let first = page.sample("ledger", now);
    assert!(first.1 && first.0 > 0.7);
    let mid = now + Duration::from_millis(45);
    let active = page.sample("ledger", mid);
    assert!(active.0 > first.0);
    assert_eq!(page.sample("export", mid), active);
    assert_eq!(
        page.sample("export", mid + Duration::from_millis(161)),
        (1., false)
    );
}

/// A local clock, not a delayed close callback: reopening cancels the outgoing frame.
#[derive(Default)]
pub struct Reveal {
    state: Option<(bool, Instant, f32)>,
}
impl Reveal {
    pub fn sample(&mut self, open: bool, now: Instant) -> (f32, bool) {
        let (was, start, from) = *self.state.get_or_insert((open, now, 0.));
        let ms = if was { 160. } else { EXIT_MS as f32 };
        let t = (now.saturating_duration_since(start).as_secs_f32() * 1000. / ms).min(1.);
        let alpha = if was {
            from + (1. - from) * ease(t)
        } else {
            from * (1. - t * t * (3. - 2. * t))
        };
        if was != open {
            self.state = Some((open, now, alpha));
        }
        (alpha, if open { alpha < 1. } else { alpha > 0. })
    }
}
#[cfg(test)]
#[test]
fn reveal_reverses_from_current_frame() {
    let now = Instant::now();
    let mut fade = Reveal::default();
    assert_eq!(fade.sample(false, now), (0., false));
    fade.sample(true, now);
    let mid = now + Duration::from_millis(55);
    let a = fade.sample(true, mid);
    assert!(a.0 > 0. && a.0 < 1.);
    assert_eq!(fade.sample(false, mid), a);
    let later = mid + Duration::from_millis(55);
    let b = fade.sample(false, later);
    assert!(b.0 < a.0);
    assert_eq!(fade.sample(true, later), b);
    assert_eq!(
        fade.sample(true, later + Duration::from_millis(160)),
        (1., false)
    );
}

fn ease(t: f32) -> f32 {
    1. - (1. - t).powi(3)
}

/// The original element ID scopes this tween, including repeated list rows.
pub fn feedback(el: Stateful<Div>, base: u32) -> Button {
    use crate::theme;
    let (hover, pressed) = match base {
        theme::PRIMARY => (0x426fef, 0x2448b0),
        theme::SELECTED => (0x304a78, 0x1b2b4e),
        _ => (theme::SELECTED, 0x304a78),
    };
    button("feedback", el, base, hover, pressed)
}
/// Inline actions inherit the row background until hovered.
pub fn quiet(el: Stateful<Div>) -> Button {
    let mut b = button("inline", el, 0x557eda, 0x557eda, 0x557eda);
    b.colors[0].a = 0.;
    b.colors[1].a = 0.22;
    b.colors[2].a = 0.4;
    b
}
impl Styled for Button {
    fn style(&mut self) -> &mut gpui::StyleRefinement {
        self.el.style()
    }
}

pub fn button(
    id: impl Into<ElementId>,
    el: Stateful<Div>,
    normal: u32,
    hover: u32,
    pressed: u32,
) -> Button {
    Button {
        key: id.into(),
        el,
        colors: [normal, hover, pressed].map(rgb),
    }
}

pub struct Button {
    key: ElementId,
    el: Stateful<Div>,
    colors: [Rgba; 3],
}

struct Tween {
    down: Rc<Cell<bool>>,
    from: Rgba,
    target: Rgba,
    start: Instant,
    millis: f32,
}

impl Tween {
    fn new(normal: Rgba, now: Instant) -> Self {
        Self {
            down: Rc::default(),
            from: normal,
            target: normal,
            start: now,
            millis: 110.,
        }
    }

    fn sample(&self, now: Instant) -> (Rgba, bool) {
        let t = now.saturating_duration_since(self.start).as_secs_f32() * 1000. / self.millis;
        if t >= 1. || self.from == self.target {
            return (self.target, false);
        }
        let mix = |a: f32, b: f32| a + (b - a) * ease(t);
        let color = Rgba {
            r: mix(self.from.r, self.target.r),
            g: mix(self.from.g, self.target.g),
            b: mix(self.from.b, self.target.b),
            a: mix(self.from.a, self.target.a),
        };
        (color, true)
    }

    fn advance(&mut self, now: Instant, target: Rgba, pressed: bool) -> (Rgba, bool) {
        if self.target != target {
            self.from = self.sample(now).0;
            self.target = target;
            self.start = now;
            self.millis = if pressed { 65. } else { 110. };
        }
        self.sample(now)
    }
}

// Delegate directly instead of nesting a div or occupying GPUI's single on_hover slot.
impl Element for Button {
    type RequestLayoutState = <Stateful<Div> as Element>::RequestLayoutState;
    type PrepaintState = Option<Hitbox>;

    fn id(&self) -> Option<ElementId> {
        Element::id(&self.el)
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        self.el.source_location()
    }

    fn a11y_role(&self) -> Option<accesskit::Role> {
        self.el.a11y_role()
    }

    fn write_a11y_info(&self, node: &mut accesskit::Node) {
        self.el.write_a11y_info(node);
    }

    fn a11y_synthetic_children(
        &mut self,
        prepaint: &mut Self::PrepaintState,
        builder: &mut A11ySubtreeBuilder,
    ) {
        self.el.a11y_synthetic_children(prepaint, builder);
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let now = cx.background_executor().now();
        let down = window.with_global_id(self.key.clone(), |key, window| {
            window.with_element_state(key, |state: Option<Tween>, _| {
                let state = state.unwrap_or_else(|| Tween::new(self.colors[0], now));
                (state.down.clone(), state)
            })
        });
        let view = window.current_view();
        self.el
            .interactivity()
            .capture_any_mouse_down(move |ev, _, cx| {
                if ev.button == MouseButton::Left && !down.replace(true) {
                    cx.notify(view);
                }
            });
        self.el.request_layout(id, inspector, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.el.prepaint(id, inspector, bounds, layout, window, cx)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(hitbox) = prepaint.as_ref() {
            let hovered = hitbox.is_hovered(window);
            let now = cx.background_executor().now();
            let (color, moving, down) = window.with_global_id(self.key.clone(), |key, window| {
                window.with_element_state(key, |state: Option<Tween>, _| {
                    let mut state = state.unwrap_or_else(|| Tween::new(self.colors[0], now));
                    let pressed = hovered && state.down.get();
                    let target = self.colors[usize::from(hovered) + usize::from(pressed)];
                    let (color, moving) = state.advance(now, target, pressed);
                    ((color, moving, state.down.clone()), state)
                })
            });
            self.el.style().background = Some(color.into());
            if moving {
                window.request_animation_frame();
            }
            let view = window.current_view();
            let hitbox = hitbox.clone();
            let held = down.clone();
            window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture {
                    let released =
                        ev.pressed_button != Some(MouseButton::Left) && held.replace(false);
                    if released || hovered != hitbox.is_hovered(window) {
                        cx.notify(view);
                    }
                }
            });
            // Capture release outside the hitbox as well, including a drag off the button.
            window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture
                    && ev.button == MouseButton::Left
                    && down.replace(false)
                {
                    cx.notify(view);
                }
            });
        }
        self.el
            .paint(id, inspector, bounds, layout, prepaint, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interrupted_transition_is_continuous_and_stops() {
        let start = Instant::now();
        let mut tween = Tween::new(rgb(0), start);
        assert_eq!(tween.advance(start, rgb(0), false), (rgb(0), false));
        assert!(tween.advance(start, rgb(0xffffff), false).1);
        let mid = start + Duration::from_millis(50);
        let before = tween.sample(mid);
        assert!(before.0.r > 0. && before.0.r < 1.);
        assert_eq!(tween.advance(mid, rgb(0), true), before);
        let end = mid + Duration::from_millis(66);
        assert_eq!(tween.advance(end, rgb(0), true), (rgb(0), false));
    }
}
