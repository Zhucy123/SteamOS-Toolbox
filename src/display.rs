//! Keep window sizing local to the Toolbox. A dense handheld panel can report an
//! XRandR scale that leaves less than 400 logical pixels of usable height.
use slint::{
    ComponentHandle, LogicalSize, PhysicalSize,
    platform::WindowEvent as SlintEvent,
    winit_030::{EventResult, WinitWindowAccessor, winit::event::WindowEvent},
};

#[derive(Clone, Copy, Debug)]
struct Layout {
    scale: f32,
    size: PhysicalSize,
}

fn layout(width: u32, height: u32, native: f32, explicit: bool) -> Layout {
    let (w, h) = (width as f32, height as f32);
    let scale = if explicit {
        native
    } else {
        // Leave room for a useful form on small displays. On large unscaled
        // monitors keep text readable, without multiplying existing HiDPI scaling.
        let ceiling = (w / 960.).min(h / 720.).max(1.);
        let floor = (w / 1920.).min(h / 1080.).clamp(1., 2.5);
        native.clamp(floor, ceiling)
    };
    let panel_width = (w * 0.92).min(w * 0.52 + 430. * scale).min(1480. * scale);
    let panel_height = (h * 0.83).min(940. * scale);
    Layout {
        scale,
        size: PhysicalSize::new(panel_width.round() as u32, panel_height.round() as u32),
    }
}

fn on_grip(size: PhysicalSize, edge: f32, x: f64, y: f64) -> bool {
    let (w, h) = (size.width as f64, size.height as f64);
    (w - edge as f64..w).contains(&x) && (h - edge as f64..h).contains(&y)
}

fn in_title(x: f32, y: f32, end: f32, height: f32, strip: f32) -> bool {
    x >= 0. && y >= 0. && y < height && (x < end || y < strip)
}

fn toggle_maximize(window: &slint::Window) {
    window.set_maximized(!window.is_maximized());
}

fn bind_controls(app: &super::Toolbox) {
    let weak = app.as_weak();
    app.on_minimize_window(move || {
        if let Some(app) = weak.upgrade() {
            app.window().set_minimized(true);
        }
    });
    let weak = app.as_weak();
    app.on_toggle_maximize(move || {
        if let Some(app) = weak.upgrade() {
            toggle_maximize(app.window());
        }
    });
    let weak = app.as_weak();
    app.on_close_window(move || {
        if let Some(app) = weak.upgrade() {
            // Follow the same close guard as Alt+F4 during an operation.
            app.window().dispatch_event(SlintEvent::CloseRequested);
        }
    });
}

pub fn adapt(app: &super::Toolbox) {
    use std::time::{Duration, Instant};
    bind_controls(app);
    let mut last_title: Option<(Instant, f32, f32)> = None;
    use slint::winit_030::winit::window::ResizeDirection;
    let minimum = LogicalSize::new(app.get_client_min_width(), app.get_client_min_height());
    use slint::winit_030::winit::event::{ElementState, MouseButton, TouchPhase};
    let mut cursor = None;
    let weak = app.as_weak();
    let window = app.window();
    let explicit = std::env::var("SLINT_SCALE_FACTOR")
        .ok()
        .and_then(|v| v.parse::<f32>().ok())
        .filter(|s| s.is_finite() && *s > 0.);
    let mut previous_screen = None;
    window.on_winit_window_event(move |window, event| {
        use EventResult::{PreventDefault, Propagate};
        // The compositor can consume the release after a native drag. Intercept
        // the initiating press before Slint grabs it, leaving the next click free.
        let press = match event {
            WindowEvent::CursorMoved { position, .. } => {
                cursor = Some(*position);
                None
            }
            WindowEvent::CursorLeft { .. } | WindowEvent::Focused(false) => {
                cursor = None;
                None
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => cursor,
            WindowEvent::Touch(touch) if touch.phase == TouchPhase::Started => Some(touch.location),
            _ => None,
        };
        if let Some(pos) = press
            && let Some(app) = weak.upgrade()
        {
            let previous = last_title.take();
            let scale = window.scale_factor();
            if on_grip(window.size(), app.get_grip_size() * scale, pos.x, pos.y) {
                window.with_winit_window(|native| {
                    if let Err(error) = native.drag_resize_window(ResizeDirection::SouthEast) {
                        eprintln!("Window resize unavailable: {error}");
                    }
                });
                return PreventDefault;
            }
            let (x, y) = (pos.x as f32 / scale, pos.y as f32 / scale);
            // Slint's winit backend handles the six physical pixels at each
            // border. Don't claim those presses for title movement.
            let border = app.get_resize_available()
                && (pos.x < 6. || pos.y < 6. || pos.x > window.size().width as f64 - 6.);
            if !border
                && in_title(
                    x,
                    y,
                    app.get_drag_end(),
                    app.get_drag_height(),
                    app.get_drag_strip(),
                )
            {
                if previous.is_some_and(|(time, px, py)| {
                    time.elapsed() < Duration::from_millis(400) && (x - px).hypot(y - py) < 6.
                }) {
                    toggle_maximize(window);
                } else {
                    last_title = Some((Instant::now(), x, y));
                    window.with_winit_window(|native| {
                        if let Err(error) = native.drag_window() {
                            eprintln!("Window move unavailable: {error}");
                        }
                    });
                }
                return PreventDefault;
            }
        }
        if matches!(event, WindowEvent::Moved(_) | WindowEvent::Resized(_)) {
            last_title = None;
        }
        if previous_screen.is_some()
            && !matches!(
                event,
                WindowEvent::Moved(_)
                    | WindowEvent::Resized(_)
                    | WindowEvent::ScaleFactorChanged { .. }
            )
        {
            return Propagate;
        }
        let Some((screen, layout, maximized, fullscreen)) = window
            .with_winit_window(|native| {
                let screen = native.current_monitor()?.size();
                if screen.width == 0 || screen.height == 0 {
                    return None;
                }
                let dpi = explicit.unwrap_or_else(|| native.scale_factor() as f32);
                Some((
                    screen,
                    layout(screen.width, screen.height, dpi, explicit.is_some()),
                    native.is_maximized(),
                    native.fullscreen().is_some(),
                ))
            })
            .flatten()
        else {
            return Propagate;
        };
        let fixed = maximized || fullscreen;
        if let Some(app) = weak.upgrade() {
            app.set_maximized(maximized);
            app.set_resize_available(!fixed);
        }
        if (window.scale_factor() - layout.scale).abs() > 0.001 {
            window.dispatch_event(SlintEvent::ScaleFactorChanged {
                scale_factor: layout.scale,
            });
            // Slint caches its logical minimum. Refresh the corresponding native
            // hint as well, otherwise X11 keeps the pre-correction minimum.
            // Round up so the smallest client still fits all logical controls.
            let min = PhysicalSize::new(
                (minimum.width * layout.scale).ceil() as u32,
                (minimum.height * layout.scale).ceil() as u32,
            );
            window.with_winit_window(|native| {
                native.set_min_inner_size(Some(slint::winit_030::winit::dpi::PhysicalSize::new(
                    min.width, min.height,
                )));
            });
            let size = window.size();
            if size.width > 0 && size.height > 0 {
                window.dispatch_event(SlintEvent::Resized {
                    size: size.to_logical(layout.scale),
                });
            }
        }
        // A resize by the desktop or the user must never be undone by a redraw.
        if !fixed && previous_screen != Some(screen) {
            let current = window.size();
            if previous_screen.is_none()
                || current.width > screen.width
                || current.height > screen.height
            {
                window.set_size(layout.size);
            }
        }
        previous_screen = Some(screen);
        if matches!(event, WindowEvent::ScaleFactorChanged { .. }) {
            PreventDefault
        } else {
            Propagate
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_drag_does_not_claim_selectors_or_page_controls() {
        for (end, height, strip) in [(540., 56., 20.), (145., 44., 12.)] {
            let hit = |x, y| in_title(x, y, end, height, strip);
            assert!(hit(40., 30.));
            assert!(hit(end + 40., 10.));
            assert!(!hit(end, strip));
            assert!(!hit(end + 30., 32.));
            assert!(!hit(60., height));
            assert!(!hit(45., 60.));
        }
    }

    #[test]
    fn only_the_visible_grip_intercepts_presses_after_resizing() {
        let size = PhysicalSize::new(923, 539);
        assert!(on_grip(size, 18.9, 915., 532.));
        for (x, y) in [(646., 72.), (914., 516.), (900., 530.), (1134., 655.)] {
            assert!(!on_grip(size, 18.9, x, y));
        }
        assert!(!on_grip(size, 0., 915., 532.));
    }

    #[test]
    fn initial_window_has_room_for_desktop_chrome_and_forms() {
        for (w, h) in [
            (1280, 800),
            (1920, 1080),
            (2048, 1080),
            (2560, 1440),
            (3840, 2160),
        ] {
            for dpi in [1., 1.25, 1.5, 2., 25. / 12., 3.] {
                let l = layout(w, h, dpi, false);
                let logical = l.size.to_logical(l.scale);
                assert!(
                    logical.width >= 880. && logical.height >= 540.,
                    "{w}x{h} {dpi} {l:?}"
                );
                assert!(l.size.width <= w - 64 && l.size.height <= h - 96);
            }
        }
        assert_eq!(layout(3840, 2160, 1., false).scale, 2.);
        assert_eq!(layout(3840, 2160, 2., false).scale, 2.);
        assert_eq!(layout(1280, 800, 2., true).scale, 2.);
    }
}
