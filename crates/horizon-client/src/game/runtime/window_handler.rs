//! winit's `ApplicationHandler` for the game window: window and device events, shutting down,
//! and the idle step (`about_to_wait`).
use super::*;

// Amethyst persists GLFW keycodes in its touch-control layouts. Translate those stable values to
// Winit physical keys so Horizon processes them through its ordinary keybinding pipeline.
#[cfg(target_os = "ios")]
fn amethyst_glfw_key(code: i32) -> Option<winit::keyboard::KeyCode> {
    use winit::keyboard::KeyCode as K;
    Some(match code {
        32 => K::Space, 39 => K::Quote, 44 => K::Comma, 45 => K::Minus,
        46 => K::Period, 47 => K::Slash,
        48 => K::Digit0, 49 => K::Digit1, 50 => K::Digit2, 51 => K::Digit3,
        52 => K::Digit4, 53 => K::Digit5, 54 => K::Digit6, 55 => K::Digit7,
        56 => K::Digit8, 57 => K::Digit9, 59 => K::Semicolon, 61 => K::Equal,
        65 => K::KeyA, 66 => K::KeyB, 67 => K::KeyC, 68 => K::KeyD,
        69 => K::KeyE, 70 => K::KeyF, 71 => K::KeyG, 72 => K::KeyH,
        73 => K::KeyI, 74 => K::KeyJ, 75 => K::KeyK, 76 => K::KeyL,
        77 => K::KeyM, 78 => K::KeyN, 79 => K::KeyO, 80 => K::KeyP,
        81 => K::KeyQ, 82 => K::KeyR, 83 => K::KeyS, 84 => K::KeyT,
        85 => K::KeyU, 86 => K::KeyV, 87 => K::KeyW, 88 => K::KeyX,
        89 => K::KeyY, 90 => K::KeyZ, 91 => K::BracketLeft,
        92 => K::Backslash, 93 => K::BracketRight, 96 => K::Backquote,
        161 => K::IntlBackslash, 162 => K::IntlRo,
        256 => K::Escape, 257 => K::Enter, 258 => K::Tab, 259 => K::Backspace,
        260 => K::Insert, 261 => K::Delete, 262 => K::ArrowRight,
        263 => K::ArrowLeft, 264 => K::ArrowDown, 265 => K::ArrowUp,
        266 => K::PageUp, 267 => K::PageDown, 268 => K::Home, 269 => K::End,
        280 => K::CapsLock, 281 => K::ScrollLock, 282 => K::NumLock,
        283 => K::PrintScreen, 284 => K::Pause,
        290 => K::F1, 291 => K::F2, 292 => K::F3, 293 => K::F4,
        294 => K::F5, 295 => K::F6, 296 => K::F7, 297 => K::F8,
        298 => K::F9, 299 => K::F10, 300 => K::F11, 301 => K::F12,
        302 => K::F13, 303 => K::F14, 304 => K::F15, 305 => K::F16,
        306 => K::F17, 307 => K::F18, 308 => K::F19, 309 => K::F20,
        310 => K::F21, 311 => K::F22, 312 => K::F23, 313 => K::F24,
        314 => K::F25,
        320 => K::Numpad0, 321 => K::Numpad1, 322 => K::Numpad2,
        323 => K::Numpad3, 324 => K::Numpad4, 325 => K::Numpad5,
        326 => K::Numpad6, 327 => K::Numpad7, 328 => K::Numpad8,
        329 => K::Numpad9, 330 => K::NumpadDecimal, 331 => K::NumpadDivide,
        332 => K::NumpadMultiply, 333 => K::NumpadSubtract,
        334 => K::NumpadAdd, 335 => K::NumpadEnter, 336 => K::NumpadEqual,
        340 => K::ShiftLeft, 341 => K::ControlLeft, 342 => K::AltLeft,
        343 => K::SuperLeft, 344 => K::ShiftRight, 345 => K::ControlRight,
        346 => K::AltRight, 347 => K::SuperRight, 348 => K::ContextMenu,
        _ => return None,
    })
}

impl Game<'_> {
    /// A run that a person's stray key, click or mouse move would spoil: a screenshot sequence, a
    /// `HORIZON_TICK_SCRIPT` scenario or a `record-replay`. While one runs, the keyboard, mouse
    /// and pad at this computer don't reach the game (`locks_out`, `poll_pads`), the window's
    /// focus stays as the run found it (`held_focus`) and its pointer grab stays inside the game
    /// (`internal_grab`).
    pub(super) fn scripted_run(&self) -> bool {
        self.screenshot_sequence.is_some() || self.tick_script.playing() || self.repro.replaying()
    }
}

/// A key, a modifier, a click, the wheel, the pointer or the input method. Resize and close are
/// not, so a person can still close the window. A modifier change counts: `reconcile` would
/// release a Shift or Ctrl the run holds.
/// `event`'s key without the modifiers held (winit's modifier supplement). Starling: Android's winit has
/// none, and the logical key is the nearest; a function apart so `window_event`, which mods target, has no
/// cfg in its body (horizon-mixins refuses one).
fn key_without_modifiers(event: &winit::event::KeyEvent) -> winit::keyboard::Key {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
        event.key_without_modifiers()
    }
    // Nor has winit's UIKit backend.
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        event.logical_key.clone()
    }
}

fn is_input(event: &WindowEvent) -> bool {
    matches!(
        event,
        WindowEvent::KeyboardInput { .. }
            | WindowEvent::ModifiersChanged(_)
            | WindowEvent::MouseInput { .. }
            | WindowEvent::MouseWheel { .. }
            | WindowEvent::CursorMoved { .. }
            | WindowEvent::Ime(_)
    )
}

/// A person's input during a scripted run is dropped. What the run itself sends (the control
/// socket, a replay, the game's own) still plays.
fn locks_out(origin: input_trace::InputOrigin, scripted: bool, event: &WindowEvent) -> bool {
    scripted && origin == input_trace::InputOrigin::User && is_input(event)
}

/// A person clicking into the window or away from it during a scripted run. A replay's look and
/// clicks act by the focus and the pointer grab, which that would change mid-run: the run keeps
/// the focus it started with, and the last change applies once it ends (`settle_after_run`).
fn held_focus(
    origin: input_trace::InputOrigin,
    scripted: bool,
    event: &WindowEvent,
) -> Option<bool> {
    match event {
        WindowEvent::Focused(focused) if scripted && origin == input_trace::InputOrigin::User => {
            Some(*focused)
        }
        _ => None,
    }
}

impl Game<'_> {
    /// winit's `window_event`. The control socket and the pad menu call it too, with the
    /// input they make up.
    pub(super) fn handle_window_event(
        &mut self,
        event_loop: &dyn EventLoopCtl,
        id: WindowId,
        event: WindowEvent,
        origin: input_trace::InputOrigin,
    ) {
        let input = matches!(
            event,
            WindowEvent::KeyboardInput { .. }
                | WindowEvent::MouseInput { .. }
                | WindowEvent::MouseWheel { .. }
                | WindowEvent::Ime(_)
        );
        self.with_user_input(input, |game| {
            game.handle_window_event_as(event_loop, id, event, origin);
        });
    }

    pub(super) fn handle_window_event_as(
        &mut self,
        event_loop: &dyn EventLoopCtl,
        id: WindowId,
        mut event: WindowEvent,
        origin: input_trace::InputOrigin,
    ) {
        // A headless game has no window: its events (the frame, the control socket's input)
        // carry `WindowId::dummy()`.
        let ours = match &self.window {
            Some(w) => w.id() == id,
            None => self.options.headless,
        };
        if !ours {
            return;
        }
        if locks_out(origin, self.scripted_run(), &event) {
            return;
        }
        if let Some(focused) = held_focus(origin, self.scripted_run(), &event) {
            self.focus_after_run = Some(focused);
            return;
        }
        self.save_when_focus_leaves(&event);
        #[cfg(any(target_os = "android", target_os = "ios"))]
        self.sync_interface_cursor(self.touch_size());
        if self.touch_event(event_loop, id, &event) {
            return;
        }
        if let WindowEvent::KeyboardInput { event, .. } = &event
            && self.touch_back_key(event)
        {
            return;
        }
        follow_keymap(&mut event);
        // MacosUtil.setCtrlClickEmulatesRightClick: Control + left click is a right click.
        if let WindowEvent::MouseInput { state, button, .. } = &mut event
            && *button == MouseButton::Left
            && self.right_click_emulation.is_right_click(
                *state == ElementState::Pressed,
                self.modifiers.control_key(),
                MACOS_PLATFORM && self.settings.ctrl_click_emulates_right_click,
            )
        {
            *button = MouseButton::Right;
        }
        // Who caused it, before the event is handled: the trace wants the
        // window's own keys, never the ones the socket made up.
        self.trace_window_event(origin, &event);
        if let WindowEvent::KeyboardInput { event, .. } = &event
            && let PhysicalKey::Code(key) = event.physical_key
        {
            if event.state == ElementState::Pressed {
                self.physical_keys.insert(key);
                horizon_client::keybinds::learn_layout(event);
            } else {
                self.physical_keys.remove(&key);
            }
        }
        if matches!(
            &event,
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                ..
            }
        ) && !self.input_made_pointer_event()
        {
            self.pad.keyboard_took_over = true;
        }
        if let WindowEvent::MouseInput { state, button, .. } = &event {
            if *state == ElementState::Pressed {
                self.physical_buttons.insert(*button);
            } else {
                self.physical_buttons.remove(button);
            }
        }
        let mouse = if !self.pad_synthetic_input()
            && let WindowEvent::MouseInput { state, button, .. } = &event
        {
            Some((
                glfw_button(*button),
                *state == ElementState::Pressed,
                glfw_modifiers(self.modifiers),
            ))
        } else {
            None
        };
        if let Some((button, pressed, modifiers)) = mouse {
            let mut canceled = false;
            self.native_mouse_button_pre(button, pressed, modifiers, &mut canceled);
            if canceled {
                return;
            }
        }
        if mouse.is_some()
            && let WindowEvent::MouseInput { state, button, .. } = &event
        {
            self.mod_mappings_button(*button, *state == ElementState::Pressed);
        }
        let resized = matches!(event, WindowEvent::Resized(_));
        self.handle_window_event_inner(event_loop, event);
        if resized {
            self.notify_window_resize();
        }
        // A title screen the event asked for opens before the next event.
        self.settle_title_mode();
        if let Some((button, pressed, modifiers)) = mouse {
            self.native_mouse_button_post(button, pressed, modifiers);
        }
    }

    /// The loop ended: close the pads' output, save the world.
    pub(super) fn shut_down(&mut self) {
        if self.error.is_none()
            && let Some(renderer) = &mut self.renderer
        {
            renderer.drop_hdr_marker();
        }
        self.end_screenshot_sequence(Err("cancelled: the game is closing".into()));
        self.pad_close_output();
        if let Err(e) = self.save_for_exit() {
            log::warn!("Horizon: failed to save the world on exit: {e}");
        }
        self.finish_profile();
        // The client's last moment: its world is left and saved, its options and
        // resources are still held. A dedicated server and a splitscreen guest skip
        // it, as `client_setup` does.
        if self.options.is_client_start() {
            self.native_client_stopping();
        }
    }

    /// winit's `about_to_wait`: what happens between frames (stop requests, the closing
    /// save, world entry, the control socket, pads), then the next frame.
    pub(super) fn idle(&mut self, event_loop: &dyn EventLoopCtl) {
        // Apply Amethyst controls on the game-owning thread, directly to Horizon's pad state.
        for input in take_amethyst_inputs() {
            #[cfg(target_os = "ios")]
            {
                let window_id = self.window.as_ref().map(|window| window.id());
                match input {
                    crate::game::AmethystInput::Key(code, down) => {
                        if let (Some(window_id), Some(key)) = (window_id, amethyst_glfw_key(code)) {
                            let event = winit::event::WindowEvent::KeyboardInput {
                                device_id: winit::event::DeviceId::dummy(),
                                event: winit::event::KeyEvent::amethyst_key_event(
                                    winit::keyboard::PhysicalKey::Code(key),
                                    if down {
                                        winit::event::ElementState::Pressed
                                    } else {
                                        winit::event::ElementState::Released
                                    },
                                ),
                                is_synthetic: false,
                            };
                            self.handle_window_event(
                                event_loop,
                                window_id,
                                event,
                                input_trace::InputOrigin::User,
                            );

                            // Winit normally sends modifier-state changes alongside hardware
                            // keyboard events. Amethyst's HUD sends key edges directly, so keep
                            // Horizon's modifier state in sync with the physical-key set.
                            let mut modifiers = self.modifiers;
                            modifiers.set(
                                winit::keyboard::ModifiersState::SHIFT,
                                self.physical_keys.contains(&winit::keyboard::KeyCode::ShiftLeft)
                                    || self.physical_keys.contains(&winit::keyboard::KeyCode::ShiftRight),
                            );
                            modifiers.set(
                                winit::keyboard::ModifiersState::CONTROL,
                                self.physical_keys.contains(&winit::keyboard::KeyCode::ControlLeft)
                                    || self.physical_keys.contains(&winit::keyboard::KeyCode::ControlRight),
                            );
                            modifiers.set(
                                winit::keyboard::ModifiersState::ALT,
                                self.physical_keys.contains(&winit::keyboard::KeyCode::AltLeft)
                                    || self.physical_keys.contains(&winit::keyboard::KeyCode::AltRight),
                            );
                            modifiers.set(
                                winit::keyboard::ModifiersState::SUPER,
                                self.physical_keys.contains(&winit::keyboard::KeyCode::SuperLeft)
                                    || self.physical_keys.contains(&winit::keyboard::KeyCode::SuperRight),
                            );
                            self.handle_window_event(
                                event_loop,
                                window_id,
                                winit::event::WindowEvent::ModifiersChanged(modifiers.into()),
                                input_trace::InputOrigin::User,
                            );
                        }
                        continue;
                    }
                    crate::game::AmethystInput::Text(codepoint) => {
                        if let (Some(window_id), Some(character)) =
                            (window_id, char::from_u32(codepoint))
                        {
                            self.handle_window_event(
                                event_loop,
                                window_id,
                                winit::event::WindowEvent::Ime(
                                    winit::event::Ime::Commit(character.to_string()),
                                ),
                                input_trace::InputOrigin::User,
                            );
                        }
                        continue;
                    }
                    crate::game::AmethystInput::CursorMoved(x, y) => {
                        if let Some(window_id) = window_id {
                            self.handle_window_event(
                                event_loop,
                                window_id,
                                winit::event::WindowEvent::CursorMoved {
                                    device_id: winit::event::DeviceId::dummy(),
                                    position: winit::dpi::PhysicalPosition::new(x, y),
                                },
                                input_trace::InputOrigin::User,
                            );
                        }
                        continue;
                    }
                    crate::game::AmethystInput::MouseMotion(x, y) => {
                        if self.pending_save.is_none()
                            && !self.scripted_run()
                            && self.captured
                            && self.focused
                            && self.keyboard_mouse
                            && (!self.options.offscreen || self.split_window)
                            && self.screen == Screen::Playing
                        {
                            if !self.pad_radial_captures() {
                                if x != 0.0 || y != 0.0 {
                                    self.pad_yield_input(event_loop);
                                }
                                self.grabbed_mouse_motion(x, y);
                            }
                        }
                        continue;
                    }
                    crate::game::AmethystInput::MouseButton(button, down) => {
                        use winit::event::MouseButton as Button;
                        let button = match button {
                            0 => Button::Left,
                            1 => Button::Right,
                            2 => Button::Middle,
                            3 => Button::Back,
                            4 => Button::Forward,
                            n if n >= 5 => Button::Other(n as u16),
                            _ => continue,
                        };
                        if let Some(window_id) = window_id {
                            self.handle_window_event(
                                event_loop,
                                window_id,
                                winit::event::WindowEvent::MouseInput {
                                    device_id: winit::event::DeviceId::dummy(),
                                    state: if down { winit::event::ElementState::Pressed } else { winit::event::ElementState::Released },
                                    button,
                                },
                                input_trace::InputOrigin::User,
                            );
                        }
                        continue;
                    }
                    crate::game::AmethystInput::Scroll(x, y) => {
                        if let Some(window_id) = window_id {
                            self.handle_window_event(
                                event_loop,
                                window_id,
                                winit::event::WindowEvent::MouseWheel {
                                    device_id: winit::event::DeviceId::dummy(),
                                    delta: winit::event::MouseScrollDelta::LineDelta(x, y),
                                    phase: winit::event::TouchPhase::Moved,
                                },
                                input_trace::InputOrigin::User,
                            );
                        }
                        continue;
                    }
                    _ => {}
                }
            }
            self.pad.amethyst_input(input);
        }
        // A splitscreen player's game has nothing to save: P1's shuts the process down.
        if horizon_threads::stop_requests() > 0
            && !self.options.split_guest
            && self.pending_save.as_ref().is_none_or(|save| !save.quit)
        {
            // SIGTERM, SIGINT or SIGHUP: the shutdown hook's server halt, as a window close.
            if let Err(error) = self.begin_closing_save(true) {
                self.error = Some(error);
                event_loop.exit();
                return;
            }
        }
        if self.pending_save.is_some() {
            match self.poll_closing_save() {
                Ok(true) => event_loop.exit(),
                Ok(false) => {
                    if let Some(window) = &self.window {
                        window.request_redraw();
                    }
                    // Yield between polls even when disk I/O is slow.
                    event_loop.set_control_flow(ControlFlow::WaitUntil(
                        Instant::now() + Duration::from_millis(4),
                    ));
                }
                Err(error) => {
                    self.error = Some(error);
                    self.exit_on_error(event_loop);
                }
            }
            return;
        }
        if let Err(error) = horizon_client::spans::time("world_entry", || self.resume_world_entry())
        {
            self.error = Some(error);
            self.exit_on_error(event_loop);
            return;
        }
        // The world a backup made before its upgrade opens (EditWorldScreen's callback).
        if let Some(folder) = self.title.as_mut().and_then(|t| t.take_open_request())
            && let Err(error) = self.open_world(&folder, None, None, false, None)
        {
            self.error = Some(error);
            event_loop.exit();
            return;
        }
        // A Realm's address came back (GetServerDetailsTask hands over to ConnectScreen).
        if let Some(action) = self.title.as_mut().and_then(|t| t.take_connect_request())
            && let Err(error) = self.title_action(event_loop, action)
        {
            self.error = Some(error);
            event_loop.exit();
            return;
        }
        horizon_client::spans::time("server_packs", || self.tick_server_packs());
        horizon_client::spans::time("control", || self.poll_control(event_loop));
        if self.pending_save.is_some() {
            return;
        }
        // The mouse and the keyboard as Android's input hook saw them (game/input_mode.rs).
        #[cfg(target_os = "android")]
        self.android_input_frame(event_loop);
        self.touch_frame(event_loop);
        self.poll_imports();
        if let Some(folder) = &self.content_record
            && world_content::record(folder, &world_content::running())
        {
            self.content_record = None;
        }
        #[cfg(target_os = "android")]
        {
            self.poll_files_offer();
            self.poll_update_offer();
            self.poll_native_builds();
        }
        // iOS: no offer of a folder (the Files app shows the game's).
        #[cfg(target_os = "ios")]
        {
            self.poll_update_offer();
            self.poll_native_builds();
        }
        #[cfg(any(target_os = "android", target_os = "ios"))]
        self.poll_catalog();
        horizon_client::spans::time("pads", || self.poll_pads(event_loop));
        self.settle_after_run(event_loop);
        self.pause_if_inactive();
        if let Some(limit) = self.options.time_limit()
            && self.started.elapsed() > limit
        {
            self.error = Some(format!("run timed out after {} s", limit.as_secs()).into());
            event_loop.exit();
            return;
        }
        if self.renderer.as_ref().is_some_and(|r| r.detached) {
            // No window to draw in (Android in the background): wake now and then for the
            // control socket instead of spinning.
            event_loop.set_control_flow(ControlFlow::WaitUntil(
                Instant::now() + Duration::from_millis(100),
            ));
            return;
        }
        if let Some(w) = &self.window {
            if self.options.offscreen {
                // Offscreen frames don't wait for the window to be drawn: an
                // occluded window (a locked macOS session) gets no redraws.
                let id = w.id();
                self.handle_window_event(
                    event_loop,
                    id,
                    WindowEvent::RedrawRequested,
                    input_trace::InputOrigin::Game,
                );
            } else {
                w.request_redraw();
            }
        } else if self.options.headless {
            // The headless loop paces the frames itself (`run_headless`).
            self.handle_window_event(
                event_loop,
                WindowId::dummy(),
                WindowEvent::RedrawRequested,
                input_trace::InputOrigin::Game,
            );
            return;
        }
        // Consume the last frame's result: a hidden compositor may stop sending
        // redraws altogether, leaving a successful result stale indefinitely.
        event_loop.set_control_flow(event_loop::redraw_flow(
            &mut self.frame_drawn,
            self.options.offscreen,
            Instant::now(),
        ));
    }
}

impl ApplicationHandler for Game<'_> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(window) = &self.window {
            // Back from the background (Android): the same window, a new native surface.
            let size = window.inner_size();
            if let Some(r) = &mut self.renderer
                && let Err(e) = r.resume(size.width, size.height)
            {
                log::warn!("Horizon: the window's surface did not come back: {e}");
            }
            self.audio.resume_output();
            window.request_redraw();
            // The next time it goes, it saves again.
            self.saved_for_background = false;
            return;
        }
        debug_keys::warm_debug_cpu();
        // The Window constructor: created fullscreen when options.txt or --fullscreen says so.
        let fullscreen = self.settings.fullscreen || self.options.fullscreen;
        let size = self.options.window_size.map(f64::from);
        self.fullscreen = horizon_client::window::FullscreenState::new(fullscreen);
        let attributes =
            horizon_client::window::with_icon(Window::default_attributes().with_title("Horizon"));
        // Wayland names the window by its app id, which the horizon.desktop entry matches.
        #[cfg(target_os = "linux")]
        let attributes = winit::platform::wayland::WindowAttributesExtWayland::with_name(
            attributes, "horizon", "horizon",
        );
        // iOS: the home bar fades and the screen's edges go to the game first (ios.rs).
        #[cfg(target_os = "ios")]
        let attributes = crate::ios::window_attributes(attributes);
        // A game an agent started opens without the focus, as splitscreen's windows do: the
        // person keeps their keyboard and pointer until they click it (`unclaimed_window`).
        // X11 activates it anyway, and says so with a `Focused`.
        let agent_started = self.options.control.is_some();
        self.unclaimed_window = agent_started && !self.options.offscreen;
        // `--offscreen` renders into a texture: its window would only show white.
        let window_step = startup::step("window.create");
        let window = match event_loop.create_window(
            attributes
                .with_inner_size(winit::dpi::LogicalSize::new(size[0], size[1]))
                .with_fullscreen(fullscreen.then_some(winit::window::Fullscreen::Borderless(None)))
                .with_visible(!self.options.offscreen)
                .with_active(!agent_started),
        ) {
            Ok(w) => Arc::new(w),
            Err(e) => {
                self.error = Some(e.into());
                event_loop.exit();
                return;
            }
        };
        horizon_client::window::settle_created_fullscreen(&window, fullscreen);
        #[cfg(target_os = "windows")]
        if let Some(hwnd) = hwnd(&window) {
            horizon_threads::system_menu::suppress(hwnd);
        }
        drop(window_step);
        match self.new_renderer(window.clone()) {
            Ok(r) => {
                self.renderer = Some(r);
                self.world_renderer_ready = true;
            }
            Err(e) => {
                self.error = Some(e);
                event_loop.exit();
                return;
            }
        }
        self.resize_state = Some(self.resize_state_of(window.inner_size()));
        self.window = Some(window);
        self.ime_allowed = false;
        self.ime_area = None;
        self.apply_settings();
        self.previous = Instant::now();
    }
    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let key = if self.window.as_ref().is_some_and(|w| w.id() == id)
            && !self.scripted_run()
            && let WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } = &event
        {
            Some((event.clone(), glfw_modifiers(self.modifiers)))
        } else {
            None
        };
        // iOS: what a keyboard or a pointer sent says the player went to them. Only here, where the
        // window's own events come: the control system makes pointer events of its own for the
        // menus, which are fingers, not a mouse.
        #[cfg(target_os = "ios")]
        self.ios_input(&event);
        self.handle_window_event(event_loop, id, event, input_trace::InputOrigin::User);
        if let Some((event, modifiers)) = key {
            let name = match event.physical_key {
                PhysicalKey::Code(code) => horizon_client::keybinds::key_name(code),
                PhysicalKey::Unidentified(_) => None,
            };
            let layout_key = horizon_client::keybinds::layout_key_name(
                event.physical_key,
                &key_without_modifiers(&event),
            );
            let raw_code = horizon_client::keybinds::raw_key_code(event.physical_key);
            let action = match (event.state, event.repeat) {
                (winit::event::ElementState::Released, _) => mod_api::KeyAction::Release,
                (_, false) => mod_api::KeyAction::Press,
                (_, true) => mod_api::KeyAction::Repeat,
            };
            // Still the key's handling: a mod's key hook may reach the clipboard.
            self.with_user_input(true, |game| {
                game.key_input(name, layout_key, raw_code, action, modifiers);
                // Starling: the old hook, which had the window's event (native_compat.rs).
                game.native_input_key_old(&event, modifiers);
            });
        }
    }
    fn device_event(&mut self, event_loop: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        #[cfg(target_os = "ios")]
        self.ios_mouse_used(&event);
        // A composited view renders offscreen but its keyboard/mouse owner still
        // controls a visible native window. A headless offscreen run never does.
        if self.pending_save.is_none()
            && !self.scripted_run()
            && self.captured
            && self.focused
            && self.keyboard_mouse
            && (!self.options.offscreen || self.split_window)
            && self.screen == Screen::Playing
            && let DeviceEvent::MouseMotion { delta: (x, y) } = event
        {
            if self.pad_radial_captures() {
                return;
            }
            if x != 0.0 || y != 0.0 {
                self.pad_yield_input(event_loop);
            }
            self.grabbed_mouse_motion(x, y);
        }
    }
    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        // Every event-loop pass, drawn or not: a window that stops redrawing (a lost
        // device, an occluded window) must still end after a server crash.
        self.exit_after_server_crash();
        self.idle(event_loop);
    }
    /// Android took the window away (the app went to the background, the screen went off): its
    /// surface goes now, the sound stops, and the world is saved unless losing the focus saved it
    /// already, since the system may end the process at any time from here on. Android's UI
    /// thread waits for this to return, so nothing here waits for the world's writes.
    fn suspended(&mut self, _event_loop: &ActiveEventLoop) {
        #[cfg(any(target_os = "android", target_os = "ios"))]
        {
            crate::diagnostics::heartbeat("suspended", || serde_json::json!({}));
            crate::diagnostics::request_flush();
        }
        if let Some(r) = &mut self.renderer {
            // Pipelines made since the start (a world's, a shader pack's) are kept too: Android
            // may end the process in the background without another word.
            r.save_pipeline_cache();
            r.suspend();
        }
        self.audio.suspend_output();
        self.touch_release_all();
        self.save_for_background();
    }
    /// The application is ending. On macOS, Quit (Cmd+Q) ends it through
    /// applicationWillTerminate without a CloseRequested; vanilla's GLFW
    /// window turns it into a window close, so Minecraft.stop saves the world.
    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        self.shut_down();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use input_trace::InputOrigin;
    use winit::dpi::{PhysicalPosition, PhysicalSize};
    use winit::event::{Ime, Modifiers, TouchPhase};
    use winit::keyboard::ModifiersState;

    // A key's `KeyEvent` can't be made outside winit; these are the person's other inputs.
    fn inputs() -> Vec<WindowEvent> {
        let device_id = DeviceId::dummy();
        vec![
            WindowEvent::MouseInput {
                device_id,
                state: ElementState::Pressed,
                button: MouseButton::Left,
            },
            WindowEvent::MouseWheel {
                device_id,
                delta: MouseScrollDelta::LineDelta(0.0, 1.0),
                phase: TouchPhase::Moved,
            },
            WindowEvent::CursorMoved {
                device_id,
                position: PhysicalPosition::new(10.0, 20.0),
            },
            WindowEvent::ModifiersChanged(Modifiers::from(ModifiersState::empty())),
            WindowEvent::Ime(Ime::Commit("a".into())),
        ]
    }

    #[test]
    fn a_person_is_locked_out_of_a_scripted_run_only() {
        for event in inputs() {
            assert!(locks_out(InputOrigin::User, true, &event), "{event:?}");
            assert!(!locks_out(InputOrigin::User, false, &event), "{event:?}");
        }
    }

    #[test]
    fn what_the_run_sends_still_plays() {
        for event in inputs() {
            assert!(!locks_out(InputOrigin::Agent, true, &event), "{event:?}");
            assert!(!locks_out(InputOrigin::Game, true, &event), "{event:?}");
        }
    }

    #[test]
    fn a_person_can_still_close_the_window() {
        for event in [
            WindowEvent::CloseRequested,
            WindowEvent::Resized(PhysicalSize::new(854, 480)),
        ] {
            assert!(!locks_out(InputOrigin::User, true, &event), "{event:?}");
            assert_eq!(
                held_focus(InputOrigin::User, true, &event),
                None,
                "{event:?}"
            );
        }
    }

    #[test]
    fn a_persons_focus_change_waits_for_the_run_to_end() {
        for focused in [true, false] {
            let event = WindowEvent::Focused(focused);
            assert_eq!(held_focus(InputOrigin::User, true, &event), Some(focused));
            assert_eq!(held_focus(InputOrigin::User, false, &event), None);
            assert!(!locks_out(InputOrigin::User, true, &event));
        }
    }
}


#[cfg(all(test, target_os = "ios"))]
mod amethyst_key_tests {
    use super::amethyst_glfw_key;
    use winit::keyboard::KeyCode;

    #[test]
    fn amethyst_glfw_key_maps_common_gameplay_keys() {
        assert_eq!(amethyst_glfw_key(32), Some(KeyCode::Space));
        assert_eq!(amethyst_glfw_key(65), Some(KeyCode::KeyA));
        assert_eq!(amethyst_glfw_key(87), Some(KeyCode::KeyW));
        assert_eq!(amethyst_glfw_key(256), Some(KeyCode::Escape));
        assert_eq!(amethyst_glfw_key(340), Some(KeyCode::ShiftLeft));
        assert_eq!(amethyst_glfw_key(341), Some(KeyCode::ControlLeft));
        assert_eq!(amethyst_glfw_key(294), Some(KeyCode::F5));
        assert_eq!(amethyst_glfw_key(49), Some(KeyCode::Digit1));
        assert_eq!(amethyst_glfw_key(0), None);
        assert_eq!(amethyst_glfw_key(-1), None);
    }
}
