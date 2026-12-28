use ratatui::{
    Terminal,
    backend::TestBackend,
    buffer::{Buffer, Cell},
    layout::Rect,
    style::{Color, Modifier, Style},
};

use super::{
    ScrollDirection, ScrollPlan, apply_scroll_to_buffer, cell_wire_bytes, parse_scroll_region_env,
    plan_scroll_region, write_scroll_region,
};

/// Build a synthetic screen buffer representing a typical diffuse layout:
/// - row 0: header bar
/// - row 1: status bar
/// - rows 2..2+sticky: sticky file/hunk headers
/// - rows 2+sticky..height-1: scrollable diff lines starting at `scroll`
/// - last column (`width - 1`): scrollbar thumb moving with `scroll`
/// - row `height - 1`: bottom ribbon
fn make_diffuse_screen(
    width: u16,
    height: u16,
    sticky: u16,
    scroll: usize,
    cursor_screen_row: Option<u16>,
) -> Buffer {
    let mut buf = Buffer::empty(Rect::new(0, 0, width, height));
    let bg_base = Color::Indexed(233);
    let fg_text = Color::Indexed(231);
    let content_w = width.saturating_sub(1);

    let paint_row = |buf: &mut Buffer, y: u16, text: &str, fg: Color, bg: Color, bold: bool| {
        let mut style = Style::default().fg(fg).bg(bg);
        if bold {
            style = style.add_modifier(Modifier::BOLD);
        }
        for x in 0..content_w {
            buf[(x, y)].set_symbol(" ").set_style(style);
        }
        for (i, ch) in text.chars().enumerate() {
            let x = i as u16;
            if x >= content_w {
                break;
            }
            buf[(x, y)].set_symbol(&ch.to_string()).set_style(style);
        }
    };

    paint_row(
        &mut buf,
        0,
        " diffuse main 4 files +120 -40",
        fg_text,
        Color::Indexed(234),
        true,
    );
    paint_row(
        &mut buf,
        1,
        " File 1/4  Hunk 1/3",
        Color::Indexed(244),
        Color::Indexed(234),
        false,
    );
    for s in 0..sticky {
        paint_row(
            &mut buf,
            2 + s,
            &format!("════ ▼ sticky_header_{s}.rs ════════"),
            Color::Indexed(221),
            Color::Indexed(238),
            true,
        );
    }

    let body_top = 2 + sticky;
    let body_bottom = height - 1;
    for y in body_top..body_bottom {
        let doc_line = scroll + (y - body_top) as usize;
        let is_cursor = cursor_screen_row == Some(y);
        let bg = if is_cursor {
            Color::Indexed(237)
        } else if doc_line.is_multiple_of(5) {
            Color::Rgb(28, 50, 30)
        } else {
            bg_base
        };
        let indent = " ".repeat((doc_line * 3) % 12);
        let stmt = match doc_line % 4 {
            0 => format!("let value_{doc_line} = compute_alpha(state, {doc_line});"),
            1 => format!("if entry_{doc_line}.is_valid() {{ emit_token({doc_line}); }}"),
            2 => format!("self.cache.insert(key_{doc_line}, row_{doc_line});"),
            _ => format!("return Ok(FrameMetrics::from_count({doc_line}));"),
        };
        paint_row(
            &mut buf,
            y,
            &format!(" {doc_line:4} | {indent}{stmt}"),
            fg_text,
            bg,
            false,
        );
    }

    paint_row(
        &mut buf,
        height - 1,
        " [h]help [q]uit [↑/↓]move [j/k]hunk [n/p]file",
        Color::Indexed(244),
        bg_base,
        false,
    );

    // Paint scrollbar in rightmost column.
    let thumb_y = ((scroll / 2) as u16).min(height.saturating_sub(4));
    for y in 0..height {
        let is_thumb = y >= thumb_y && y < thumb_y + 4;
        let sym = if is_thumb { "█" } else { " " };
        let fg = if is_thumb {
            Color::Indexed(244)
        } else {
            bg_base
        };
        buf[(width - 1, y)]
            .set_symbol(sym)
            .set_style(Style::default().fg(fg).bg(bg_base));
    }

    buf
}

/// Simulate a real terminal grid executing `DECSTBM + CUP + DL/IL + reset`
/// with a hostile BCE background color (`Color::Magenta`) on newly exposed
/// rows, then applying every cell update emitted by `Buffer::diff_iter`.
fn simulate_terminal_with_scroll(
    prev: &Buffer,
    next: &Buffer,
    plan: ScrollPlan,
) -> (Buffer, usize) {
    // 1. Verify emitted ANSI matches DECSTBM + CUP + DL/IL + reset.
    let mut ansi = Vec::new();
    write_scroll_region(&mut ansi, plan).unwrap();
    let ansi_str = String::from_utf8(ansi).unwrap();
    let top1 = plan.top + 1;
    let bot1 = plan.bottom;
    let op = match plan.direction {
        ScrollDirection::Up => 'M',
        ScrollDirection::Down => 'L',
    };
    let expected_ansi = format!(
        "\x1b[0m\x1b[{top1};{bot1}r\x1b[{top1};1H\x1b[{}{op}\x1b[r",
        plan.lines
    );
    assert_eq!(ansi_str, expected_ansi);

    // 2. Execute the terminal hardware scroll on a hostile-BCE virtual screen.
    let mut vscreen = prev.clone();
    let w = vscreen.area.width as usize;
    let top = plan.top as usize;
    let bot = plan.bottom as usize;
    let n = plan.lines as usize;
    let hostile_bce = Cell::EMPTY
        .clone()
        .set_style(Style::default().bg(Color::Magenta))
        .clone();
    match plan.direction {
        ScrollDirection::Up => {
            for y in top..(bot - n) {
                let src = (y + n) * w;
                let dst = y * w;
                for x in 0..w {
                    vscreen.content[dst + x] = vscreen.content[src + x].clone();
                }
            }
            for y in (bot - n)..bot {
                for x in 0..w {
                    vscreen.content[y * w + x] = hostile_bce.clone();
                }
            }
        }
        ScrollDirection::Down => {
            for y in ((top + n)..bot).rev() {
                let src = (y - n) * w;
                let dst = y * w;
                for x in 0..w {
                    vscreen.content[dst + x] = vscreen.content[src + x].clone();
                }
            }
            for y in top..(top + n) {
                for x in 0..w {
                    vscreen.content[y * w + x] = hostile_bce.clone();
                }
            }
        }
    }

    // 3. Apply the shadow-buffer shift and diff against `next`.
    let mut shadow = prev.clone();
    apply_scroll_to_buffer(&mut shadow, plan);
    let mut emitted_cells = 0usize;
    for (x, y, cell) in shadow.diff_iter(next) {
        vscreen[(x, y)] = cell.clone();
        emitted_cells += 1;
    }
    (vscreen, emitted_cells)
}

#[test]
fn test_parse_scroll_region_env() {
    assert!(parse_scroll_region_env(None));
    assert!(parse_scroll_region_env(Some("")));
    assert!(parse_scroll_region_env(Some("1")));
    assert!(parse_scroll_region_env(Some("true")));
    assert!(!parse_scroll_region_env(Some("0")));
    assert!(!parse_scroll_region_env(Some("false")));
    assert!(!parse_scroll_region_env(Some("OFF")));
    assert!(!parse_scroll_region_env(Some(" no ")));
}

#[test]
fn test_scroll_down_through_diff_excludes_chrome_and_sticky_headers() {
    let prev = make_diffuse_screen(100, 30, 2, 10, Some(15));
    let next = make_diffuse_screen(100, 30, 2, 13, Some(15));

    let plan = plan_scroll_region(&prev, &next).expect("3-line scroll must emit a ScrollPlan");
    assert_eq!(plan.direction, ScrollDirection::Up);
    assert_eq!(plan.lines, 3);
    assert_eq!(
        plan.top, 4,
        "header, status, and 2 sticky rows stay outside region"
    );
    assert_eq!(plan.bottom, 29, "bottom ribbon stays outside region");
    assert_eq!(plan.signed_delta(), 3);

    let full_cells = prev.diff_iter(&next).count();
    let (vscreen, shifted_cells) = simulate_terminal_with_scroll(&prev, &next, plan);
    assert_eq!(
        vscreen, next,
        "virtual terminal screen after DECSTBM + diff must match target buffer cell-for-cell"
    );
    assert!(
        shifted_cells * 3 < full_cells,
        "expected >66% cell reduction: shifted={shifted_cells}, full={full_cells}"
    );
}

#[test]
fn test_scroll_up_through_diff_is_pixel_identical_and_saves_cells() {
    let prev = make_diffuse_screen(100, 30, 1, 20, Some(12));
    let next = make_diffuse_screen(100, 30, 1, 15, Some(12));

    let plan = plan_scroll_region(&prev, &next).expect("5-line scroll up must emit a ScrollPlan");
    assert_eq!(plan.direction, ScrollDirection::Down);
    assert_eq!(plan.lines, 5);
    assert_eq!(
        plan.top, 3,
        "header, status, and 1 sticky row stay outside region"
    );
    assert_eq!(plan.bottom, 29);
    assert_eq!(plan.signed_delta(), -5);

    let full_cells = prev.diff_iter(&next).count();
    let (vscreen, shifted_cells) = simulate_terminal_with_scroll(&prev, &next, plan);
    assert_eq!(vscreen, next);
    assert!(
        shifted_cells * 3 < full_cells * 2,
        "expected substantial cell reduction on 5-line scroll: shifted={shifted_cells}, full={full_cells}"
    );
}

#[test]
fn test_skips_scroll_region_when_unshifted_diff_is_cheaper() {
    // When consecutive rows are nearly identical boilerplate, an unshifted diff
    // only updates a handful of differing digits per row; repainting full newly
    // exposed rows via DECSTBM would emit more cells, so the planner declines.
    let make_boilerplate = |scroll: usize| {
        let mut buf = Buffer::empty(Rect::new(0, 0, 100, 24));
        let style = Style::default()
            .fg(Color::Indexed(231))
            .bg(Color::Indexed(233));
        for y in 0..24u16 {
            let line = format!(
                " {:02} | constant_boilerplate_payload_that_never_changes()",
                scroll + y as usize
            );
            for x in 0..100u16 {
                buf[(x, y)].set_symbol(" ").set_style(style);
            }
            for (i, ch) in line.chars().enumerate() {
                buf[(i as u16, y)]
                    .set_symbol(&ch.to_string())
                    .set_style(style);
            }
        }
        buf
    };
    let prev = make_boilerplate(10);
    let next = make_boilerplate(15);
    assert!(
        plan_scroll_region(&prev, &next).is_none(),
        "planner must reject DECSTBM when unshifted cell diff is cheaper"
    );
}

#[test]
fn test_skips_scroll_region_on_full_page_jump_or_identical_frame() {
    let a = make_diffuse_screen(80, 24, 0, 0, Some(5));
    assert!(plan_scroll_region(&a, &a).is_none());

    let jumped = make_diffuse_screen(80, 24, 0, 40, Some(5));
    assert!(
        plan_scroll_region(&a, &jumped).is_none(),
        "non-overlapping page jump must fall back to normal diff"
    );
}

#[test]
fn test_skips_scroll_region_on_mismatched_dimensions_or_tiny_screen() {
    let a = Buffer::empty(Rect::new(0, 0, 80, 24));
    let b = Buffer::empty(Rect::new(0, 0, 100, 24));
    assert!(plan_scroll_region(&a, &b).is_none());

    let tiny = Buffer::empty(Rect::new(0, 0, 10, 3));
    assert!(plan_scroll_region(&tiny, &tiny).is_none());
}

#[test]
fn test_real_diffuse_render_scroll_is_pixel_identical_and_cuts_cells() {
    use diffuse_core::{
        DEFAULT_EXPAND_LINES, PipelineOptions, ReviewSpec, pipeline::run_pipeline_full,
    };
    use diffuse_render::DiffuseTheme;

    use crate::{AppState, TuiCommand};

    // Build a realistic 120-line multi-hunk diff and drive AppState's real
    // Ratatui renderer across multi-line scrolls.
    let mut diff = String::from(
        "diff --git a/src/engine.rs b/src/engine.rs\n--- a/src/engine.rs\n+++ b/src/engine.rs\n@@ -1,80 +1,80 @@\n",
    );
    for i in 0..80 {
        if i % 7 == 0 {
            diff.push_str(&format!(
                "-    let old_val_{i} = compute_legacy({i}, alpha);\n"
            ));
            diff.push_str(&format!(
                "+    let new_val_{i} = compute_modern({i}, beta);\n"
            ));
        } else {
            diff.push_str(&format!(
                "     let ctx_{i} = process_item(input_{i}, state);\n"
            ));
        }
    }
    let output = run_pipeline_full(&diff, None, None, PipelineOptions::default());
    let mut state = AppState::from_spec(
        output,
        ReviewSpec::diff_stream("diffuse", vec![], None),
        DiffuseTheme::dark(),
    )
    .with_expand_lines(DEFAULT_EXPAND_LINES);

    let mut term = Terminal::new(TestBackend::new(140, 36)).unwrap();
    term.draw(|f| state.render_ratatui_frame(f)).unwrap();
    let frame0 = term.backend().buffer().clone();

    // Scroll down by 3 lines via real command dispatch (simulating two-finger
    // scroll over the diff viewport).
    let diff_col = state.last_diff_x + 10;
    state.execute(TuiCommand::MouseScrollDown {
        n: 3,
        row: 15,
        col: diff_col,
    });
    term.draw(|f| state.render_ratatui_frame(f)).unwrap();
    let frame1 = term.backend().buffer().clone();

    let plan = plan_scroll_region(&frame0, &frame1)
        .expect("real diffuse 3-line scroll must select a DECSTBM scroll region");
    assert_eq!(plan.direction, ScrollDirection::Up);
    assert_eq!(plan.lines, 3);
    let full_cells = frame0.diff_iter(&frame1).count();
    let (vscreen, shifted_cells) = simulate_terminal_with_scroll(&frame0, &frame1, plan);
    assert_eq!(vscreen, frame1);
    assert!(
        shifted_cells * 2 < full_cells,
        "expected >50% cell reduction on real diffuse frame: shifted={shifted_cells}, full={full_cells}"
    );

    // Measure actual ANSI wire bytes through TerminaBackend: scroll-region
    // shifting should cut real wire bytes by well over 60%.
    let (full_wire, shifted_wire) = measure_termina_wire_bytes(&frame0, &frame1, plan);
    assert!(
        shifted_wire.len() * 3 < full_wire.len(),
        "expected >66% ANSI wire-byte reduction on 3-line scroll: shifted={}B, full={}B",
        shifted_wire.len(),
        full_wire.len()
    );

    // Scroll back up by 2 lines.
    state.execute(TuiCommand::MouseScrollUp {
        n: 2,
        row: 15,
        col: diff_col,
    });
    term.draw(|f| state.render_ratatui_frame(f)).unwrap();
    let frame2 = term.backend().buffer().clone();

    let plan_up = plan_scroll_region(&frame1, &frame2)
        .expect("real diffuse 2-line scroll up must select a DECSTBM scroll region");
    assert_eq!(plan_up.direction, ScrollDirection::Down);
    assert_eq!(plan_up.lines, 2);
    let (vscreen2, shifted_up) = simulate_terminal_with_scroll(&frame1, &frame2, plan_up);
    assert_eq!(vscreen2, frame2);
    assert!(shifted_up * 2 < frame1.diff_iter(&frame2).count());
}

#[test]
fn test_wide_screen_page_down_selects_scroll_region_and_cuts_wire_bytes() {
    use diffuse_core::{
        DEFAULT_EXPAND_LINES, PipelineOptions, ReviewSpec, pipeline::run_pipeline_full,
    };
    use diffuse_render::DiffuseTheme;

    use crate::{AppState, TuiCommand};

    // Reproduce a wide 425x97 monitor rendering real syntax-highlighted Rust
    // code (~70-col code + ~350 trailing blank spaces per row) across a
    // PageDown jump. Wire-cost weighting must select DECSTBM and slash real
    // ANSI wire bytes.
    let mut diff = String::from(
        "diff --git a/src/wide.rs b/src/wide.rs\n--- a/src/wide.rs\n+++ a/src/wide.rs\n@@ -1,220 +1,220 @@\n",
    );
    for i in 0..220 {
        if i % 5 == 0 {
            diff.push_str(&format!(
                "-    let legacy_{i}: usize = compute_old_value(cfg, {i}, \"old_{i}\");\n"
            ));
            diff.push_str(&format!(
                "+    let modern_{i}: usize = compute_new_value(cfg, {i}, \"new_{i}\");\n"
            ));
        } else {
            diff.push_str(&format!(
                "     let item_{i}: Option<&str> = registry.lookup_entry({i}, \"key_{i}\");\n"
            ));
        }
    }
    let output = run_pipeline_full(&diff, None, None, PipelineOptions::default());
    let mut state = AppState::from_spec(
        output,
        ReviewSpec::diff_stream("diffuse", vec![], None),
        DiffuseTheme::dark(),
    )
    .with_expand_lines(DEFAULT_EXPAND_LINES);

    let mut term = Terminal::new(TestBackend::new(425, 97)).unwrap();
    term.draw(|f| state.render_ratatui_frame(f)).unwrap();
    // First PageDown moves the cursor to the bottom of the first page; second
    // PageDown scrolls the viewport by 1/3 page (~31 rows, 63 rows
    // overlapping).
    state.execute(TuiCommand::PageDown);
    term.draw(|f| state.render_ratatui_frame(f)).unwrap();
    let frame0 = term.backend().buffer().clone();

    state.execute(TuiCommand::PageDown);
    term.draw(|f| state.render_ratatui_frame(f)).unwrap();
    let frame1 = term.backend().buffer().clone();

    let plan = plan_scroll_region(&frame0, &frame1)
        .expect("PageDown on 425x97 syntax-highlighted diff must select DECSTBM");
    assert_eq!(plan.direction, ScrollDirection::Up);
    assert!(
        plan.saved_bytes > 1000,
        "expected substantial saved_bytes, got {}",
        plan.saved_bytes
    );
    let (vscreen, _) = simulate_terminal_with_scroll(&frame0, &frame1, plan);
    assert_eq!(vscreen, frame1);

    let (full_wire, shifted_wire) = measure_termina_wire_bytes(&frame0, &frame1, plan);
    assert!(
        shifted_wire.len() * 3 < full_wire.len() * 2,
        "wide-screen PgDn with DECSTBM must cut real wire bytes: shifted={}B, full={}B",
        shifted_wire.len(),
        full_wire.len()
    );
}

fn measure_termina_wire_bytes(
    prev: &Buffer,
    next: &Buffer,
    plan: ScrollPlan,
) -> (Vec<u8>, Vec<u8>) {
    use std::{cell::RefCell, rc::Rc};

    use ratatui::{
        backend::{Backend, TerminaBackend},
        termina::{self, EventReader, PlatformHandle, Terminal as TerminaTerminal},
    };

    struct BufferTerminal(Rc<RefCell<Vec<u8>>>);

    impl std::io::Write for BufferTerminal {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.borrow_mut().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl TerminaTerminal for BufferTerminal {
        fn enter_raw_mode(&mut self) -> std::io::Result<()> {
            Ok(())
        }
        fn enter_cooked_mode(&mut self) -> std::io::Result<()> {
            Ok(())
        }
        fn get_dimensions(&self) -> std::io::Result<termina::WindowSize> {
            Ok(termina::WindowSize {
                cols: 80,
                rows: 24,
                pixel_width: None,
                pixel_height: None,
            })
        }
        fn event_reader(&self) -> EventReader {
            unimplemented!()
        }
        fn poll<F: Fn(&termina::Event) -> bool>(
            &self,
            _filter: F,
            _timeout: Option<std::time::Duration>,
        ) -> std::io::Result<bool> {
            Ok(false)
        }
        fn read<F: Fn(&termina::Event) -> bool>(
            &self,
            _filter: F,
        ) -> std::io::Result<termina::Event> {
            unimplemented!()
        }
        fn set_panic_hook(&mut self, _f: impl Fn(&mut PlatformHandle) + Send + Sync + 'static) {}
    }

    let full_buf = Rc::new(RefCell::new(Vec::new()));
    let mut full_backend = TerminaBackend::new(BufferTerminal(Rc::clone(&full_buf)));
    full_backend.draw(prev.diff_iter(next)).unwrap();
    let full_wire = full_buf.borrow().clone();

    let shifted_buf = Rc::new(RefCell::new(Vec::new()));
    let mut shifted_backend = TerminaBackend::new(BufferTerminal(Rc::clone(&shifted_buf)));
    write_scroll_region(&mut shifted_backend, plan).unwrap();
    let mut shadow = prev.clone();
    apply_scroll_to_buffer(&mut shadow, plan);
    shifted_backend.draw(shadow.diff_iter(next)).unwrap();
    let shifted_wire = shifted_buf.borrow().clone();

    (full_wire, shifted_wire)
}

#[test]
fn test_cell_wire_bytes_accounts_for_utf8_and_sgr_transitions() {
    let base = Style::default()
        .fg(Color::Indexed(231))
        .bg(Color::Indexed(233));
    let rgb_bold = Style::default()
        .fg(Color::Rgb(120, 200, 140))
        .bg(Color::Rgb(28, 50, 30))
        .add_modifier(Modifier::BOLD);
    let mut row = vec![Cell::EMPTY; 4];
    row[0].set_symbol("a").set_style(base);
    row[1].set_symbol(" ").set_style(base);
    row[2].set_symbol("═").set_style(base);
    row[3].set_symbol("x").set_style(rgb_bold);

    // Same-style space costs 1 byte; 3-byte UTF-8 glyph costs 3 bytes;
    // RGB fg+bg+bold transition costs much more than a plain space.
    assert_eq!(cell_wire_bytes(&row, 1), 1);
    assert_eq!(cell_wire_bytes(&row, 2), 3);
    assert!(cell_wire_bytes(&row, 3) >= 30);
    assert!(cell_wire_bytes(&row, 0) > cell_wire_bytes(&row, 1));
}
