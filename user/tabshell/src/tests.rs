//! Host tests for the pure model. No syscall is issued: every function here
//! is data-in/data-out, so the whole file runs on the build host.

use super::*;

/// `mmpolicy::text_scale` + `console_band_rows` reproduced exactly (the kernel
/// host-tests the originals; duplicating the *bounded* formula here lets the
/// ring-3 crate pin its geometry without depending on a kernel crate).
fn band_rows(width: usize, height: usize) -> i32 {
    let scale = (width / 640).min(height / 400).clamp(1, 2);
    (25 * 8 * scale).min(height) as i32
}

#[test]
fn layout_rectangles_are_band_safe_on_both_machines() {
    for (width, height) in [(1024usize, 768usize), (1280, 800)] {
        let band = band_rows(width, height);
        assert!(
            BAR_Y >= band,
            "bar top {BAR_Y} intersects the {band}px band on {width}x{height}"
        );
        assert!(
            CONTENT_Y >= band,
            "content top {CONTENT_Y} intersects the {band}px band on {width}x{height}"
        );
        assert!(
            BAR_X + BAR_FRAME_W as i32 <= width as i32,
            "bar frame overflows {width}x{height}"
        );
        assert!(
            CONTENT_X + CONTENT_FRAME_W as i32 <= width as i32,
            "content frame overflows {width}x{height}"
        );
        assert!(
            BAR_Y + BAR_FRAME_H as i32 <= height as i32,
            "bar bottom overflows {width}x{height}"
        );
        assert!(
            CONTENT_Y + CONTENT_FRAME_H as i32 <= height as i32,
            "content bottom overflows {width}x{height}"
        );
        // The client arithmetic the compositor applies: two 2 px borders and a
        // 22 px title bar around the surface.
        assert_eq!(BAR_FRAME_W, CLIENT_W + 2 * 2);
        assert_eq!(BAR_FRAME_H, BAR_CLIENT_H + 2 * 2 + 22);
        assert_eq!(CONTENT_FRAME_W, CLIENT_W + 2 * 2);
        assert_eq!(CONTENT_FRAME_H, CONTENT_CLIENT_H + 2 * 2 + 22);
    }
    assert_eq!(band_rows(1024, 768), 200);
    assert_eq!(band_rows(1280, 800), 400);
}

#[test]
fn the_maximum_tab_count_matches_the_global_surface_budget() {
    // The shell owns the bar's and Home's surfaces; one per app tab; the
    // registry admits four globally (gfx_surface::MAX_SURFACES).
    assert_eq!(MAX_APP_TABS + 2, 4);
}

#[test]
fn chip_probes_are_inside_the_chip_and_past_the_label() {
    let labels = [
        "Inicio".to_string(),
        Role::App.chip_label().to_string(),
        Role::Crash.chip_label().to_string(),
    ];
    for (index, label) in labels.iter().enumerate() {
        let (x, y, width, height) = chip_client_rect(index);
        let (probe_x, probe_y) = chip_probe(index);
        let client_x = probe_x - (BAR_X + 2);
        let client_y = probe_y - (BAR_Y + 24);
        assert!(
            client_x >= x && client_x < x + width,
            "chip {index} probe x {client_x} is outside {x}..{}",
            x + width
        );
        assert!(
            client_y >= y && client_y < y + height,
            "chip {index} probe y {client_y} is outside {y}..{}",
            y + height
        );
        // The label is drawn opaque from `x + LABEL_INSET` at CHIP_SCALE.
        let label_end = x + LABEL_INSET + (label.len() as i32) * 8 * CHIP_SCALE as i32;
        assert!(
            client_x > label_end + 4,
            "chip {index} probe {client_x} would sit on the label (ends {label_end})"
        );
        assert!(
            x + width <= CLIENT_W as i32,
            "chip {index} overflows the bar"
        );
    }
    // The bar-background probe must clear the last chip.
    let last_chip_end = BAR_X + 2 + chip_client_x(MAX_APP_TABS) + CHIP_W;
    assert!(
        PROBE_BAR_BG.0 > last_chip_end,
        "bar background probe would sit on the last chip"
    );
    assert!(PROBE_BAR_BG.0 < BAR_X + 2 + CLIENT_W as i32);
    // Every launcher row's probe is inside the row, past its label, and the
    // content probe clears the last row.
    let mut last_row_bottom = 0;
    for (index, role) in Role::ALL.iter().enumerate() {
        let (x, y, width, height) = list_row_rect(index);
        let (probe_x, probe_y) = list_row_probe(index);
        let client_x = probe_x - (CONTENT_X + 2);
        let client_y = probe_y - (CONTENT_Y + 24);
        assert!(client_x >= x && client_x < x + width, "row {index} probe x");
        assert!(
            client_y >= y && client_y < y + height,
            "row {index} probe y"
        );
        let label_end = x + LIST_TEXT_INSET + (role.chip_label().len() as i32) * 8;
        assert!(
            client_x > label_end + 4,
            "row {index} probe would sit on the label"
        );
        assert!(
            x + width <= CLIENT_W as i32,
            "row {index} overflows content"
        );
        last_row_bottom = y + height;
    }
    assert!(
        last_row_bottom < CONTENT_CLIENT_H as i32,
        "the launcher list overflows the content client"
    );
    let content_probe_client_y = PROBE_CONTENT.1 - (CONTENT_Y + 24);
    assert!(
        content_probe_client_y > last_row_bottom,
        "content probe would sit on the launcher list (ends {last_row_bottom})"
    );
    assert!(PROBE_CONTENT.1 < CONTENT_Y + 24 + CONTENT_CLIENT_H as i32);
    assert!(PROBE_CONTENT.0 > CONTENT_X + 2 && PROBE_CONTENT.0 < CONTENT_X + 2 + CLIENT_W as i32);
    assert_eq!(list_row_probe(0), (414, 535));
    assert_eq!(list_row_probe(1), (414, 571));
}

#[test]
fn startup_classification_reads_argc_then_argv_zero() {
    assert_eq!(classify_startup(0, b""), Startup::Shell);
    assert_eq!(classify_startup(0, b"app"), Startup::Shell);
    assert_eq!(classify_startup(1, b"app"), Startup::Child(Child::App));
    assert_eq!(classify_startup(1, b"crash"), Startup::Child(Child::Crash));
    assert_eq!(
        classify_startup(1, b"selftest"),
        Startup::Child(Child::SelfTest)
    );
    // Anything else is loud, never a silent fallback to a role.
    assert_eq!(classify_startup(1, b"git"), Startup::Unknown);
    assert_eq!(classify_startup(1, b"App"), Startup::Unknown);
    assert_eq!(classify_startup(2, b""), Startup::Unknown);
}

#[test]
fn role_argv_titles_and_backgrounds_are_distinct() {
    assert_eq!(Role::ALL.len(), 4);
    assert_eq!(Role::App.argv(), b"app\0");
    assert_eq!(Role::Crash.argv(), b"crash\0");
    assert_eq!(Role::Editor.argv(), b"editor\0");
    assert_eq!(Role::Agent.argv(), b"agent\0");
    let mut bgs = [0u32; 4];
    let mut labels: [&str; 4] = [""; 4];
    for (i, role) in Role::ALL.iter().enumerate() {
        bgs[i] = role.background();
        labels[i] = role.label();
        // The follow-up argument is already NUL-terminated: `Spawn` validates
        // exactly this and counts `argc` from the NULs.
        assert_eq!(role.argv().last(), Some(&0));
        assert!(role.window_title().len() <= 24);
        assert!(role.chip_label().len() < CHIP_W as usize);
        assert_eq!(role.path(), SPAWN_IMAGE);
        assert!(role.singleton());
    }
    // Distinct backgrounds and labels.
    for i in 0..4 {
        for j in (i + 1)..4 {
            assert_ne!(bgs[i], bgs[j], "bg collision");
            assert_ne!(labels[i], labels[j], "label collision");
        }
    }
}

#[test]
fn tabs_open_a_singleton_and_refuse_the_cap_before_spawning() {
    let mut tabs = Tabs::new();
    assert_eq!(tabs.plan_open(Role::App), OpenOutcome::Opened(0));
    assert!(tabs.commit_open(0, Role::App, 42));
    assert_eq!(tabs.focus(), Focus::Tab(0));
    // Singleton: the second open focuses the existing tab; nothing spawns.
    assert_eq!(tabs.plan_open(Role::App), OpenOutcome::Existing(0));
    assert_eq!(tabs.plan_open(Role::Crash), OpenOutcome::Opened(1));
    assert!(tabs.commit_open(1, Role::Crash, 43));
    // Both slots are taken; the singleton rule answers first for both roles.
    assert!(tabs.is_full());
    assert_eq!(tabs.len(), 2);
    assert_eq!(tabs.plan_open(Role::App), OpenOutcome::Existing(0));
    assert_eq!(tabs.plan_open(Role::Crash), OpenOutcome::Existing(1));
}

#[test]
fn manifest_is_compiled_in_singleton_and_spawn_path_ready() {
    assert_eq!(MANIFEST.len(), Role::ALL.len());
    for (i, spec) in MANIFEST.iter().enumerate() {
        assert_eq!(spec.role, Role::ALL[i]);
        assert!(spec.singleton, "quota: singleton per role");
        assert_eq!(spec.path, SPAWN_IMAGE);
        assert_eq!(spec.argv, spec.role.argv());
        // Path is a non-empty absolute path suitable for spawn_path(61).
        assert!(!spec.path.is_empty());
        assert_eq!(spec.path[0], b'/');
    }
}

#[test]
fn tabs_cap_guard_rejects_third_distinct_role() {
    // F2: manifest has 4 roles but global cap is 2 tabs (singleton + 2 app tabs).
    // Opening a third distinct role on a full table must be refused by cap.
    let mut tabs = Tabs::new();
    assert!(tabs.commit_open(0, Role::App, 10));
    assert!(tabs.commit_open(1, Role::Crash, 11));
    assert!(tabs.is_full());
    assert_eq!(tabs.plan_open(Role::Editor), OpenOutcome::CapReached);
    assert_eq!(tabs.plan_open(Role::Agent), OpenOutcome::CapReached);
    // Existing singletons still resolve to Existing (singleton before cap).
    assert_eq!(tabs.plan_open(Role::App), OpenOutcome::Existing(0));
    assert_eq!(tabs.plan_open(Role::Crash), OpenOutcome::Existing(1));
    assert!(!tabs.commit_open(0, Role::App, 12));
    assert!(!tabs.commit_open(MAX_APP_TABS, Role::App, 13));
}

#[test]
fn tabs_cycle_and_close_focus_the_neighbour() {
    let mut tabs = Tabs::new();
    // Home is always part of the cycle.
    tabs.cycle(1);
    assert_eq!(tabs.focus(), Focus::Home);
    assert!(tabs.commit_open(0, Role::App, 10));
    assert!(tabs.commit_open(1, Role::Crash, 11));
    assert_eq!(tabs.focus(), Focus::Tab(1));
    tabs.cycle(1);
    assert_eq!(tabs.focus(), Focus::Home, "Home wraps the cycle");
    tabs.cycle(-1);
    assert_eq!(tabs.focus(), Focus::Tab(1));
    tabs.cycle(-1);
    assert_eq!(tabs.focus(), Focus::Tab(0));
    // Closing the focused tab with a previous neighbour focuses it.
    assert_eq!(
        tabs.close(1),
        Some(Tab {
            role: Role::Crash,
            pid: 11
        })
    );
    assert_eq!(tabs.focus(), Focus::Tab(0));
    assert_eq!(tabs.len(), 1);
    assert_eq!(
        tabs.tab(0),
        Some(Tab {
            role: Role::App,
            pid: 10
        })
    );
    // Closing the last tab returns focus to Home.
    assert_eq!(
        tabs.close(0),
        Some(Tab {
            role: Role::App,
            pid: 10
        })
    );
    assert_eq!(tabs.focus(), Focus::Home);
    assert!(tabs.is_empty());
    assert_eq!(tabs.close(0), None);
}

#[test]
fn tabs_close_without_focus_keeps_the_focused_index_correct() {
    let mut tabs = Tabs::new();
    assert!(tabs.commit_open(0, Role::App, 10));
    assert!(tabs.commit_open(1, Role::Crash, 11));
    assert!(tabs.activate(1));
    // Closing the unfocused slot shifts the focused index down with it.
    assert_eq!(
        tabs.close(0),
        Some(Tab {
            role: Role::App,
            pid: 10
        })
    );
    assert_eq!(tabs.focus(), Focus::Tab(0));
    assert_eq!(tabs.focused().map(|tab| tab.role), Some(Role::Crash));
}

#[test]
fn tabs_commit_open_refuses_an_occupied_slot() {
    let mut tabs = Tabs::new();
    assert!(tabs.commit_open(0, Role::App, 10));
    assert!(!tabs.commit_open(0, Role::Crash, 11));
    assert_eq!(tabs.len(), 1);
    assert!(!tabs.commit_open(MAX_APP_TABS, Role::Crash, 12));
}

#[test]
fn tabs_focus_home_keeps_the_slots_and_clears_the_focus() {
    let mut tabs = Tabs::new();
    assert!(tabs.commit_open(0, Role::App, 10));
    assert!(tabs.commit_open(1, Role::Crash, 11));
    assert_eq!(tabs.focus(), Focus::Tab(1));
    tabs.focus_home();
    assert_eq!(tabs.focus(), Focus::Home);
    assert_eq!(tabs.len(), 2, "Esc never closes a tab");
    assert_eq!(
        tabs.tab(0),
        Some(Tab {
            role: Role::App,
            pid: 10
        })
    );
}

#[test]
fn launcher_selection_wraps_and_resets() {
    let mut launcher = Launcher::new();
    assert_eq!(launcher.selected(), Role::App);
    launcher.move_by(1);
    assert_eq!(launcher.selected(), Role::Crash);
    launcher.move_by(1);
    assert_eq!(launcher.selected(), Role::Editor);
    launcher.move_by(1);
    assert_eq!(launcher.selected(), Role::Agent);
    launcher.move_by(1);
    assert_eq!(
        launcher.selected(),
        Role::App,
        "Down wraps to the first row"
    );
    launcher.move_by(-1);
    assert_eq!(launcher.selected(), Role::Agent, "Up wraps to the last row");
    launcher.move_by(0);
    assert_eq!(launcher.selected(), Role::Agent);
    launcher.reset();
    assert_eq!(launcher.selected(), Role::App);
}

#[test]
fn key_map_matches_the_v1_table() {
    let home = Focus::Home;
    let app = Focus::Tab(0);
    assert_eq!(shell_key(home, KEY_UP), KeyAction::MoveSelection(-1));
    assert_eq!(shell_key(home, KEY_DOWN), KeyAction::MoveSelection(1));
    assert_eq!(shell_key(home, KEY_ENTER), KeyAction::OpenSelected);
    assert_eq!(shell_key(home, KEY_LEFT), KeyAction::CycleTab(-1));
    assert_eq!(shell_key(home, KEY_RIGHT), KeyAction::CycleTab(1));
    // Esc on Home is already Home; Delete on Home has nothing to close.
    assert_eq!(shell_key(home, KEY_ESC), KeyAction::Ignore);
    assert_eq!(shell_key(home, KEY_DELETE), KeyAction::Ignore);
    assert_eq!(shell_key(home, b'x' as i64), KeyAction::Ignore);
    // App focused: navigation and closing are the shell's; printable keys go
    // to the app; Home's Up/Down/Enter mean nothing there.
    assert_eq!(shell_key(app, KEY_UP), KeyAction::Ignore);
    assert_eq!(shell_key(app, KEY_DOWN), KeyAction::Ignore);
    assert_eq!(shell_key(app, KEY_ENTER), KeyAction::Ignore);
    assert_eq!(shell_key(app, KEY_ESC), KeyAction::FocusHome);
    assert_eq!(shell_key(app, KEY_DELETE), KeyAction::CloseFocused);
    assert_eq!(shell_key(app, KEY_LEFT), KeyAction::CycleTab(-1));
    assert_eq!(shell_key(app, KEY_RIGHT), KeyAction::CycleTab(1));
    assert_eq!(shell_key(app, b'x' as i64), KeyAction::Forward(b'x'));
    assert_eq!(shell_key(app, b' ' as i64), KeyAction::Forward(b' '));
    assert_eq!(shell_key(app, b'~' as i64), KeyAction::Forward(b'~'));
    // Non-printable, non-navigation codes never reach an app.
    assert_eq!(shell_key(app, KEY_NONE), KeyAction::Ignore);
    assert_eq!(shell_key(app, KEY_BACKSPACE), KeyAction::Ignore);
    assert_eq!(shell_key(app, KEY_TAB), KeyAction::Ignore);
    assert_eq!(shell_key(app, KEY_HOME), KeyAction::Ignore);
    assert_eq!(shell_key(app, 0x7E_1234), KeyAction::Ignore);
}

#[test]
fn key_codes_match_the_shared_abi_constants() {
    // The model mirrors `userlib` (which mirrors the kernel); a drift here
    // would silently misroute every key, so it is pinned against the crate.
    assert_eq!(KEY_NONE, userlib::KEY_NONE);
    assert_eq!(KEY_ENTER, userlib::KEY_ENTER);
    assert_eq!(KEY_ESC, userlib::KEY_ESC);
    assert_eq!(KEY_BACKSPACE, userlib::KEY_BACKSPACE);
    assert_eq!(KEY_TAB, userlib::KEY_TAB);
    assert_eq!(KEY_DELETE, userlib::KEY_DELETE);
    assert_eq!(KEY_UP, userlib::KEY_UP);
    assert_eq!(KEY_DOWN, userlib::KEY_DOWN);
    assert_eq!(KEY_LEFT, userlib::KEY_LEFT);
    assert_eq!(KEY_RIGHT, userlib::KEY_RIGHT);
    assert_eq!(KEY_HOME, userlib::KEY_HOME);
    assert_eq!(KEY_END, userlib::KEY_END);
    assert_eq!(KEY_PGUP, userlib::KEY_PGUP);
    assert_eq!(KEY_PGDN, userlib::KEY_PGDN);
}

#[test]
fn ipc_codec_round_trips_every_message() {
    for msg in [
        AppMsg::Show,
        AppMsg::Hide,
        AppMsg::Key(b'x'),
        AppMsg::Key(0xFF),
    ] {
        let (bytes, len) = encode_app(msg);
        assert!(len <= MSG_MAX);
        let mut parser = AppParser::new();
        let mut decoded = None;
        for &byte in &bytes[..len] {
            match parser.feed(byte) {
                AppFeed::Pending => {}
                AppFeed::Message(message) => decoded = Some(message),
                AppFeed::Unknown(byte) => panic!("known message byte {byte:#x} rejected"),
            }
        }
        assert_eq!(decoded, Some(msg));
    }
    // The single-byte messages keep their classic forms too.
    assert_eq!(encode_parent(ParentMsg::Show), [b's']);
    assert_eq!(decode_parent(b"h"), Some(ParentMsg::Hide));

    for (msg, expected) in [
        (ChildMsg::Shown, 1usize),
        (ChildMsg::Hidden, 1),
        (ChildMsg::Failed(-13), 2),
        (ChildMsg::Failed(-38), 2),
        (ChildMsg::Key(b'x'), 2),
        (ChildMsg::Key(0xFF), 2),
    ] {
        let (bytes, len) = encode_child(msg);
        assert_eq!(len, expected);
        assert!(len <= MSG_MAX);
        let mut parser = ChildParser::new();
        let mut decoded = None;
        for &byte in &bytes[..len] {
            match parser.feed(byte) {
                Feed::Pending => {}
                Feed::Message(message) => decoded = Some(message),
                Feed::Unknown(byte) => panic!("known message byte {byte:#x} rejected"),
            }
        }
        assert_eq!(decoded, Some(msg));
    }
}

#[test]
fn ipc_stream_parser_keeps_message_boundaries_across_one_read() {
    // `ipc_recv` is a byte stream: `S` and `kx` can arrive in a single read,
    // and their payload bytes must not be mistaken for opcodes.
    let stream = b"SkxH";
    let mut parser = ChildParser::new();
    let mut messages = Vec::new();
    for &byte in stream {
        match parser.feed(byte) {
            Feed::Pending => {}
            Feed::Message(message) => messages.push(message),
            Feed::Unknown(byte) => panic!("unexpected unknown opcode {byte:#x}"),
        }
    }
    assert_eq!(
        messages,
        vec![ChildMsg::Shown, ChildMsg::Key(b'x'), ChildMsg::Hidden]
    );

    // Same invariant in the shell → app direction.
    let stream = b"ksh";
    let mut parser = AppParser::new();
    let mut messages = Vec::new();
    for &byte in stream {
        match parser.feed(byte) {
            AppFeed::Pending => {}
            AppFeed::Message(message) => messages.push(message),
            AppFeed::Unknown(byte) => panic!("unexpected unknown opcode {byte:#x}"),
        }
    }
    assert_eq!(messages, vec![AppMsg::Key(b's'), AppMsg::Hide]);
}

#[test]
fn ipc_parser_reports_an_unknown_opcode_once_and_recovers() {
    let mut parser = ChildParser::new();
    assert_eq!(parser.feed(b'?'), Feed::Unknown(b'?'));
    // A following valid message still decodes: the unknown byte is dropped
    // with one diagnostic, never treated as a payload.
    assert_eq!(parser.feed(MSG_SHOWN), Feed::Message(ChildMsg::Shown));
}

#[test]
fn marker_formats_are_pinned_byte_exact() {
    let mut line = key_routed(b'x');
    assert_eq!(line.finish(), "TABSHELL_KEY_ROUTED 78\n");
    let mut line = crash_closed(1);
    assert_eq!(line.finish(), "TABSHELL_CRASH_TAB_CLOSED code=1\n");
    let mut line = role_line(MARK_OPEN, Role::App);
    assert_eq!(line.finish(), "TABSHELL_OPEN_OK app\n");
    let mut line = role_line(MARK_SINGLETON, Role::Crash);
    assert_eq!(line.finish(), "TABSHELL_SINGLETON_OK crash\n");
    let mut line = role_line(MARK_TAB_ACTIVE, Role::App);
    assert_eq!(line.finish(), "TABSHELL_TAB_ACTIVE app\n");
    let mut line = open_failed(-13);
    assert_eq!(line.finish(), "TABSHELL_OPEN_FAILED -13\n");
    let mut line = protocol_error(0x3C);
    assert_eq!(line.finish(), "TABSHELL_PROTOCOL_ERROR 3c\n");
    let mut line = key_dropped(-13);
    assert_eq!(line.finish(), "TABSHELL_KEY_DROPPED -13\n");
    let mut line = close_failed(-13);
    assert_eq!(line.finish(), "TABSHELL_CLOSE_FAILED -13\n");
    // Uppercase-free marker text: the lane matches these substrings.
    for marker in [
        MARK_LAUNCH,
        MARK_FAULT_RESUME,
        MARK_OPEN,
        MARK_SINGLETON,
        MARK_CLOSE,
        MARK_CRASH_CLOSED,
        MARK_SHELL_ALIVE,
        MARK_KEY_ROUTED,
        MARK_FOCUS_HOME,
        MARK_TAB_ACTIVE,
        MARK_OPEN_FAILED,
        MARK_TAB_CAP,
        MARK_TAB_WEDGED,
        MARK_PROTOCOL_ERROR,
    ] {
        assert!(marker.starts_with("TABSHELL_"), "{marker}");
    }
}

#[test]
fn a_refused_start_reports_its_errno_and_a_crash_its_code() {
    assert_eq!(start_error(0, Some(-12)), -12);
    assert_eq!(start_error(0, None), 0);
    assert_eq!(start_error(1, None), 1);
    assert_eq!(start_error(1, Some(-12)), 1);
}

#[test]
fn line_builder_is_bounded_and_decimal_is_exact() {
    let mut line = Line::new();
    line.dec(0);
    assert_eq!(line.finish(), "0\n");
    let mut line = Line::new();
    line.dec(-1);
    assert_eq!(line.finish(), "-1\n");
    let mut line = Line::new();
    line.dec(255).space().hex_byte(0xFF);
    assert_eq!(line.finish(), "255 ff\n");
    let mut line = Line::new();
    line.dec(i64::MIN);
    assert_eq!(line.finish(), "-9223372036854775808\n");
    // Over-long input truncates at the compile-time cap but still ends in a
    // newline, so a marker is never glued to the next line.
    let mut line = Line::new();
    for _ in 0..(LINE_CAP * 2) {
        line.text("0123456789");
    }
    let finished = line.finish().to_string();
    assert_eq!(finished.len(), LINE_CAP);
    assert_eq!(finished.as_bytes().last(), Some(&b'\n'));
}

#[test]
fn chip_screen_rects_match_probes_and_are_disjoint() {
    // The screen rect is the probe's source of truth: the probe must land
    // inside its chip's screen rect.
    for index in 0..=2 {
        let (x, y, w, h) = chip_screen_rect(index);
        let (px, py) = chip_probe(index);
        assert!(
            px >= x && px < x + w && py >= y && py < y + h,
            "chip {index} probe ({px},{py}) outside screen rect ({x},{y},{w},{h})"
        );
    }
    let (hx, _, hw, _) = chip_screen_rect(HOME_CHIP_INDEX);
    let (tx, _, _, _) = chip_screen_rect(tab_chip_index(0));
    assert!(hx + hw <= tx, "home and first tab chips must not overlap");
}

#[test]
fn hit_bar_maps_clicks_to_home_and_live_tabs_only() {
    let (hx, hy, hw, hh) = chip_screen_rect(HOME_CHIP_INDEX);
    let home_click = (hx + hw / 2, hy + hh / 2);
    assert_eq!(hit_bar(home_click.0, home_click.1, 0), Some(BarHit::Home));
    assert_eq!(hit_bar(home_click.0, home_click.1, 2), Some(BarHit::Home));

    // Demo tab slot 0 exists only when tab_count >= 1.
    let (dx, dy, dw, dh) = chip_screen_rect(tab_chip_index(0));
    let demo_click = (dx + dw / 2, dy + dh / 2);
    assert_eq!(hit_bar(demo_click.0, demo_click.1, 0), None);
    assert_eq!(hit_bar(demo_click.0, demo_click.1, 1), Some(BarHit::Tab(0)));

    // Crash tab slot 1 exists only when tab_count == 2.
    let (cx, cy, cw, ch) = chip_screen_rect(tab_chip_index(1));
    let crash_click = (cx + cw / 2, cy + ch / 2);
    assert_eq!(hit_bar(crash_click.0, crash_click.1, 1), None);
    assert_eq!(
        hit_bar(crash_click.0, crash_click.1, 2),
        Some(BarHit::Tab(1))
    );

    // A point outside every chip hits nothing.
    assert_eq!(hit_bar(PROBE_BAR_BG.0, PROBE_BAR_BG.1, 2), None);
}

#[test]
fn hit_home_row_maps_launcher_rows_and_ignores_empty_space() {
    for (index, _role) in Role::ALL.iter().enumerate() {
        let (x, y, w, h) = list_row_screen_rect(index);
        assert_eq!(hit_home_row(x + w / 2, y + h / 2), Some(index));
        // The lane's probe point sits inside the row too.
        let (px, py) = list_row_probe(index);
        assert_eq!(hit_home_row(px, py), Some(index));
    }
    // The content probe is below the rows: not a launcher click.
    assert_eq!(hit_home_row(PROBE_CONTENT.0, PROBE_CONTENT.1), None);
    // Just above the first row.
    let (x, y, w, _) = list_row_screen_rect(0);
    assert_eq!(hit_home_row(x + w / 2, y - 1), None);
}

#[test]
fn launcher_select_is_bounded() {
    let mut launcher = Launcher::new();
    launcher.select(1);
    assert_eq!(launcher.selection(), 1);
    assert_eq!(launcher.selected(), Role::Crash);
    // Out of range is ignored (no panic, no wrap).
    launcher.select(99);
    assert_eq!(launcher.selection(), 1);
}
