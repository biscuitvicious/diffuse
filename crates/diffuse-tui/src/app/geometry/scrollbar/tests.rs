use super::*;
use crate::app::AppState;

#[test]
fn test_scrollbar_thumb_snaps_only_at_edges() {
    // Pure thumb geometry over a full-height track (taller than the
    // viewport: chrome rows included).
    let (track_h, vh, total) = (14, 10, 60);
    let max_scroll = total - vh;
    let header_vis = 1;
    let geom = |scroll: usize| {
        AppState::scrollbar_thumb_for(track_h, vh, total, scroll, header_vis)
            .expect("scrollbar must apply")
    };

    let (_, size) = geom(0);
    assert!(size >= 2, "thumb must be at least 2 lines high, got {size}");

    let (off_top, _) = geom(0);
    assert_eq!(off_top, 0, "header in view must put thumb at top");

    let (off_high, size_high) = geom(1);
    assert!(
        off_high >= 1,
        "header out of view must keep thumb strictly below the top, got {off_high}"
    );
    assert!(
        off_high + size_high < track_h,
        "thumb near top must not touch the last row"
    );

    let (off_low, size_low) = geom(max_scroll - 1);
    assert!(
        off_low + size_low < track_h,
        "one row still hidden must keep thumb off the last row, got {}",
        off_low + size_low
    );

    let (off_bottom, size_bottom) = geom(max_scroll);
    assert_eq!(
        off_bottom + size_bottom,
        track_h,
        "final line in view must put thumb at the bottom"
    );
    assert_eq!(
        off_bottom - off_low,
        1,
        "scrolling 1 line up from bottom must move thumb by exactly 1 row, got jump from {off_bottom} to {off_low}"
    );
}

#[test]
fn test_scrollbar_thumb_large_content_smooth_at_bottom() {
    let (track_h, vh, total) = (25, 20, 4000);
    let max_scroll = total - vh;
    let header_vis = 1;
    let geom = |scroll: usize| {
        AppState::scrollbar_thumb_for(track_h, vh, total, scroll, header_vis)
            .expect("scrollbar must apply")
    };

    let (off_bottom, size) = geom(max_scroll);
    assert_eq!(off_bottom + size, track_h);

    let (off_prev, _) = geom(max_scroll - 1);
    assert_eq!(
        off_bottom - off_prev,
        1,
        "scrolling 1 line up in large file must move thumb by exactly 1 row, got jump from {off_bottom} to {off_prev}"
    );
}

#[test]
fn test_scrollbar_thumb_minimum_twelve_percent() {
    // Large document where proportional thumb would be < 1 row:
    // thumb must occupy at least 12% of track height.
    let size = AppState::scrollbar_thumb_size(25, 20, 4000).expect("scrollbar must apply");
    assert_eq!(size, 3, "25-row track must have at least 3-row thumb (12%)");

    let size_50 = AppState::scrollbar_thumb_size(50, 40, 10000).expect("scrollbar must apply");
    assert_eq!(
        size_50, 6,
        "50-row track must have at least 6-row thumb (12%)"
    );

    // Short track clamps to at least 2 rows:
    let size_short = AppState::scrollbar_thumb_size(8, 6, 1000).expect("scrollbar must apply");
    assert!(
        size_short >= 2,
        "short track must have at least 2-row thumb"
    );

    // When content is small, proportional thumb > 12% is preserved:
    let size_prop = AppState::scrollbar_thumb_size(25, 20, 25).expect("scrollbar must apply");
    assert_eq!(
        size_prop, 20,
        "small document preserves proportional thumb size"
    );

    // Track too short to fit the minimum thumb plus 1 line of travel returns
    // None:
    assert!(AppState::scrollbar_thumb_size(2, 1, 10).is_none());

    // Track of height 3 gives thumb of 2 rows (leaving 1 row room to travel):
    assert_eq!(AppState::scrollbar_thumb_size(3, 2, 10), Some(2));
}

#[test]
fn test_scrollbar_scroll_for_row_formula() {
    // Proportional core: row 0 yields 0, the last row yields max_scroll,
    // everything between is exact. Live-log scale: 2672-line content on
    // a 74-row track.
    let (track_h, vh, total, header_vis) = (74, 50, 2722, 1);
    let max_scroll = total - vh;
    assert_eq!(
        AppState::scrollbar_scroll_for_row(track_h, vh, total, header_vis, 0),
        0
    );
    assert_eq!(
        AppState::scrollbar_scroll_for_row(track_h, vh, total, header_vis, 73),
        max_scroll
    );
    // Pointer past the end clamps to the last row.
    assert_eq!(
        AppState::scrollbar_scroll_for_row(track_h, vh, total, header_vis, 1000),
        max_scroll
    );
    // Degenerate inputs yield 0, never divide by zero.
    assert_eq!(AppState::scrollbar_scroll_for_row(74, 50, 50, 1, 5), 0);
    assert_eq!(AppState::scrollbar_scroll_for_row(1, 1, 100, 1, 0), 0);
    // Monotone across the track.
    let mut prev = 0;
    for r in 1..74 {
        let s = AppState::scrollbar_scroll_for_row(track_h, vh, total, header_vis, r);
        assert!(s >= prev, "mapping must not go backwards at row {r}");
        prev = s;
    }
}

#[test]
fn test_scrollbar_scroll_for_row_no_edge_snapping() {
    // 25-row screen, 20-row viewport, 1000 lines content.
    let (track_h, vh, total, header_vis) = (25, 20, 1000, 1);
    let max_scroll = total - vh;
    let thumb_size = AppState::scrollbar_thumb_size(track_h, vh, total).unwrap();
    let span = track_h - thumb_size;

    // Row 0 (top track line) -> thumb at 0:
    let s0 = AppState::scrollbar_scroll_for_row(track_h, vh, total, header_vis, 0);
    assert_eq!(s0, 0);
    let (off0, _) = AppState::scrollbar_thumb_for(track_h, vh, total, s0, header_vis).unwrap();
    assert_eq!(off0, 0);

    // Row 1 (one line down from top) -> thumb moves down by exactly 1 line to
    // offset 1:
    let s1 = AppState::scrollbar_scroll_for_row(track_h, vh, total, header_vis, 1);
    let (off1, _) = AppState::scrollbar_thumb_for(track_h, vh, total, s1, header_vis).unwrap();
    assert_eq!(
        off1, 1,
        "clicking 1 line down from top must yield offset 1, not 2"
    );

    // Penultimate row (one line up from bottom) -> thumb moves up by exactly 1
    // line:
    let s_pen = AppState::scrollbar_scroll_for_row(track_h, vh, total, header_vis, track_h - 2);
    let (off_pen, _) =
        AppState::scrollbar_thumb_for(track_h, vh, total, s_pen, header_vis).unwrap();
    assert_eq!(
        off_pen,
        span - 1,
        "clicking 1 line up from bottom must yield offset span - 1"
    );

    // Last row (bottom track line) -> thumb at bottom:
    let s_last = AppState::scrollbar_scroll_for_row(track_h, vh, total, header_vis, track_h - 1);
    assert_eq!(s_last, max_scroll);
    let (off_last, _) =
        AppState::scrollbar_thumb_for(track_h, vh, total, s_last, header_vis).unwrap();
    assert_eq!(off_last, span);

    // Every pointer row maps monotonically to thumb offsets with step at most
    // 1:
    let mut prev_off = 0;
    for r in 0..track_h {
        let s = AppState::scrollbar_scroll_for_row(track_h, vh, total, header_vis, r);
        let (off, _) = AppState::scrollbar_thumb_for(track_h, vh, total, s, header_vis).unwrap();
        assert!(off >= prev_off, "thumb must move monotonically, row {r}");
        assert!(
            off - prev_off <= 1,
            "thumb step must never exceed 1 row, got jump from {prev_off} to {off} at row {r}"
        );
        prev_off = off;
    }
}

#[test]
fn test_scrollbar_scroll_wheel_smooth_on_small_screen() {
    // Phone-sized terminal viewport (e.g. 25-row screen, 20-row viewport)
    // with typical medium diff (e.g. 80 visual lines).
    let (track_h, vh, total, header_vis) = (25, 20, 80, 1);
    let max_scroll = total - vh;

    // Scrolling down by 3 lines (standard mouse wheel tick):
    let mut prev_off = 0;
    for scroll in (0..=max_scroll).step_by(3) {
        let (off, _) =
            AppState::scrollbar_thumb_for(track_h, vh, total, scroll, header_vis).unwrap();
        assert!(
            off >= prev_off,
            "thumb must move monotonically down, scroll {scroll}"
        );
        assert!(
            off - prev_off <= 1,
            "wheel tick must never jump by 2, got jump from {prev_off} to {off} at scroll {scroll}"
        );
        prev_off = off;
    }

    // Scrolling up by 3 lines from the bottom:
    let (mut prev_up_off, _) =
        AppState::scrollbar_thumb_for(track_h, vh, total, max_scroll, header_vis).unwrap();
    let mut cur_scroll = max_scroll;
    while cur_scroll > 0 {
        cur_scroll = cur_scroll.saturating_sub(3);
        let (off, _) =
            AppState::scrollbar_thumb_for(track_h, vh, total, cur_scroll, header_vis).unwrap();
        assert!(
            off <= prev_up_off,
            "thumb must move monotonically up, scroll {cur_scroll}"
        );
        assert!(
            prev_up_off - off <= 1,
            "wheel tick up must never jump by 2, got jump from {prev_up_off} to {off} at scroll {cur_scroll}"
        );
        prev_up_off = off;
    }
}

#[test]
fn test_scrollbar_step_kinematic_scaling() {
    // 1. Zero max scroll returns min_step
    assert_eq!(AppState::scrollbar_step(24, 20, 20, 3), 3);
    assert_eq!(AppState::scrollbar_step(24, 20, 15, 3), 3);

    // 2. track_h <= 1 returns min_step
    assert_eq!(AppState::scrollbar_step(1, 20, 100, 3), 3);
    assert_eq!(AppState::scrollbar_step(0, 20, 100, 3), 3);

    // 3. Track too short for thumb (track_h=2) uses fallback track_h = 2:
    //    max_scroll=80, round(80 / 2) = 40
    assert_eq!(AppState::scrollbar_step(2, 20, 100, 3), 40);

    // 4. Medium diff: track_h=24, vh=20, total=100 -> thumb_size=5, span=19,
    //    max_scroll=80 -> round(80 / 19) = 4 (1:1 row travel)
    assert_eq!(AppState::scrollbar_step(24, 20, 100, 3), 4);

    // 5. Large diff: track_h=24, vh=20, total=500 -> thumb_size=3, span=21,
    //    max_scroll=480 -> round(480 / 21) = 23 (1:1 row travel)
    assert_eq!(AppState::scrollbar_step(24, 20, 500, 3), 23);

    // 6. Short diff with small max_scroll clamps to min_step: track_h=24,
    //    vh=20, total=25 -> max_scroll=5, span=5, round(5 / 5) = 1 -> clamped
    //    to 3
    assert_eq!(AppState::scrollbar_step(24, 20, 25, 3), 3);
}

#[test]
fn test_scrollbar_subcell_geometry_conservation() {
    let (track_h, vh, total, header_vis) = (24, 20, 100, 1);
    let max_scroll = total - vh;

    for scroll in 0..=max_scroll {
        let sub = AppState::scrollbar_subcell_for(track_h, vh, total, scroll, header_vis)
            .expect("must produce subcell thumb");
        let mut total_halves = 0;
        for r in 0..track_h {
            match sub.cell_at(r) {
                ScrollbarCell::Track => {}
                ScrollbarCell::Full => total_halves += 2,
                ScrollbarCell::TopHalf | ScrollbarCell::BottomHalf => {
                    total_halves += 1;
                }
            }
        }
        assert_eq!(
            total_halves, sub.size_halves,
            "total halves must exactly equal size_halves at scroll {scroll}"
        );
    }
}

#[test]
fn test_scrollbar_subcell_boundary_conditions() {
    let (track_h, vh, total, header_vis) = (24, 20, 100, 1);
    let max_scroll = total - vh;
    let thumb_size = AppState::scrollbar_thumb_size(track_h, vh, total).unwrap();
    let span = track_h - thumb_size;

    // 1. Top boundary (scroll = 0):
    let top = AppState::scrollbar_subcell_for(track_h, vh, total, 0, header_vis).unwrap();
    assert_eq!(top.start_halves, 0);
    assert_eq!(top.cell_at(0), ScrollbarCell::Full);
    assert_eq!(top.cell_at(thumb_size - 1), ScrollbarCell::Full);
    assert_eq!(top.cell_at(thumb_size), ScrollbarCell::Track);

    // 2. Immediate scroll feedback (scroll = 1): With max_scroll = 80 and
    //    span_halves = 38, round(1/80 * 38) = 0 -> clamped to 1 (TopHalf +
    //    BottomHalf).
    let sc1 = AppState::scrollbar_subcell_for(track_h, vh, total, 1, header_vis).unwrap();
    assert_eq!(sc1.start_halves, 1);
    assert_eq!(sc1.cell_at(0), ScrollbarCell::TopHalf);
    assert_eq!(sc1.cell_at(thumb_size), ScrollbarCell::BottomHalf);

    // 3. Penultimate scroll (scroll = max_scroll - 1):
    let pen =
        AppState::scrollbar_subcell_for(track_h, vh, total, max_scroll - 1, header_vis).unwrap();
    assert_eq!(pen.start_halves, span * 2 - 1);
    assert_eq!(pen.cell_at(track_h - 1), ScrollbarCell::BottomHalf);

    // 4. Bottom boundary (scroll = max_scroll):
    let bot = AppState::scrollbar_subcell_for(track_h, vh, total, max_scroll, header_vis).unwrap();
    assert_eq!(bot.start_halves, span * 2);
    assert_eq!(bot.cell_at(track_h - 1), ScrollbarCell::Full);
    assert_eq!(bot.cell_at(span), ScrollbarCell::Full);
    if span > 0 {
        assert_eq!(bot.cell_at(span - 1), ScrollbarCell::Track);
    }
}

#[test]
fn test_scrollbar_subcell_glyphs_non_inverted() {
    use crate::render::{ColorExt, DiffuseTheme};

    let p = &DiffuseTheme::dark().palette.ui;

    // Track
    let track = ScrollbarCell::Track;
    assert_eq!(track.glyph(), '│');
    let ansi_track = track.render_ansi(p);
    assert!(ansi_track.contains('│'));

    // Full
    let full = ScrollbarCell::Full;
    assert_eq!(full.glyph(), '█');
    let ansi_full = full.render_ansi(p);
    assert!(ansi_full.contains('█'));
    assert!(ansi_full.contains(&p.scrollbar_thumb.fg_code()));

    // TopHalf ('▄') and BottomHalf ('▀') are both non-inverted (FG = thumb, BG
    // = track)
    let top_half = ScrollbarCell::TopHalf;
    assert_eq!(top_half.glyph(), '▄');
    let ansi_top = top_half.render_ansi(p);
    assert!(ansi_top.contains('▄'));
    assert!(ansi_top.contains(&p.scrollbar_thumb.fg_code()));
    assert!(ansi_top.contains(&p.scrollbar_track.bg_code()));

    let bot_half = ScrollbarCell::BottomHalf;
    assert_eq!(bot_half.glyph(), '▀');
    let ansi_bot = bot_half.render_ansi(p);
    assert!(ansi_bot.contains('▀'));
    assert!(ansi_bot.contains(&p.scrollbar_thumb.fg_code()));
    assert!(ansi_bot.contains(&p.scrollbar_track.bg_code()));
}

#[test]
fn test_scrollbar_subcell_to_ratatui_line_and_edge_branches() {
    use ratatui::style::Color;

    let thumb_c = Color::White;
    let track_c = Color::Black;

    // 1. Track
    let l_track = ScrollbarCell::Track.to_ratatui_line(thumb_c, track_c);
    assert_eq!(l_track.spans[0].content, "│");
    assert_eq!(l_track.spans[0].style.fg, Some(track_c));
    assert_eq!(l_track.spans[0].style.bg, Some(track_c));

    // 2. Full
    let l_full = ScrollbarCell::Full.to_ratatui_line(thumb_c, track_c);
    assert_eq!(l_full.spans[0].content, "█");
    assert_eq!(l_full.spans[0].style.fg, Some(thumb_c));
    assert_eq!(l_full.spans[0].style.bg, Some(thumb_c));

    // 3. TopHalf ('▄', non-inverted)
    let l_top = ScrollbarCell::TopHalf.to_ratatui_line(thumb_c, track_c);
    assert_eq!(l_top.spans[0].content, "▄");
    assert_eq!(l_top.spans[0].style.fg, Some(thumb_c));
    assert_eq!(l_top.spans[0].style.bg, Some(track_c));

    // 4. BottomHalf ('▀', non-inverted)
    let l_bot = ScrollbarCell::BottomHalf.to_ratatui_line(thumb_c, track_c);
    assert_eq!(l_bot.spans[0].content, "▀");
    assert_eq!(l_bot.spans[0].style.fg, Some(thumb_c));
    assert_eq!(l_bot.spans[0].style.bg, Some(track_c));

    // 5. Geometry edge branches:
    // None when max_scroll == 0
    assert!(AppState::scrollbar_subcell_for(20, 20, 20, 0, 1).is_none());
    // None when track_h <= 1
    assert!(AppState::scrollbar_subcell_for(1, 10, 100, 0, 1).is_none());

    // Minimal max_scroll == 1: snaps to span_halves
    let sub_single = AppState::scrollbar_subcell_for(10, 5, 6, 1, 1).unwrap();
    assert_eq!(
        sub_single.start_halves,
        (10 - sub_single.size_halves / 2) * 2
    );

    // Track cell way past track height
    assert_eq!(sub_single.cell_at(99), ScrollbarCell::Track);
}

#[test]
fn test_scrollbar_scroll_for_halves_exact_inverse_and_branches() {
    // Degenerate / boundary branches:
    assert_eq!(AppState::scrollbar_scroll_for_halves(24, 20, 20, 2), 0);
    assert_eq!(AppState::scrollbar_scroll_for_halves(1, 20, 100, 2), 0);
    assert_eq!(AppState::scrollbar_scroll_for_halves(2, 1, 10, 2), 0);
    assert_eq!(AppState::scrollbar_scroll_for_halves(24, 20, 100, 0), 0);
    assert_eq!(AppState::scrollbar_scroll_for_halves(24, 20, 100, 9999), 80);

    // max_scroll == 1 splits cleanly at the midpoint of span_halves:
    let (track_h, vh, total_1) = (10, 5, 6);
    let thumb_1 = AppState::scrollbar_thumb_size(track_h, vh, total_1).unwrap();
    let span_1 = (track_h - thumb_1) * 2;
    assert_eq!(
        AppState::scrollbar_scroll_for_halves(track_h, vh, total_1, 1),
        0
    );
    assert_eq!(
        AppState::scrollbar_scroll_for_halves(track_h, vh, total_1, span_1 / 2),
        1
    );
    assert_eq!(
        AppState::scrollbar_scroll_for_row(track_h, vh, total_1, 1, 0),
        0
    );
    assert_eq!(
        AppState::scrollbar_scroll_for_row(track_h, vh, total_1, 1, track_h - 1),
        1
    );
    // Track too short for thumb in scrollbar_scroll_for_row:
    assert_eq!(AppState::scrollbar_scroll_for_row(2, 1, 10, 1, 1), 0);

    // max_scroll == 2 maps interior scroll = 1 to the exact visual midpoint:
    let mid = AppState::scrollbar_subcell_for(10, 5, 7, 1, 1).unwrap();
    let mid_span = (10 - mid.size_halves / 2) * 2;
    assert_eq!(mid.start_halves, mid_span / 2);

    // Exact left-inverse across EVERY 1/2-cell position when max_scroll >=
    // span_halves:
    let (th, vh, total) = (25, 20, 1000);
    let thumb = AppState::scrollbar_thumb_size(th, vh, total).unwrap();
    let span_halves = (th - thumb) * 2;
    for h in 0..=span_halves {
        let s = AppState::scrollbar_scroll_for_halves(th, vh, total, h);
        let sub = AppState::scrollbar_subcell_for(th, vh, total, s, 1).unwrap();
        assert_eq!(
            sub.start_halves, h,
            "scrollbar_subcell_for(scrollbar_scroll_for_halves({h})) must round-trip exactly"
        );
    }

    // Track row click lands on half-cell boundaries when thumb takes half the
    // track (span < track_h - 1):
    let (th_tall, vh_tall, total_tall) = (25, 20, 40);
    let mut prev_h = 0;
    let mut seen_half = false;
    for r in 1..th_tall {
        let s = AppState::scrollbar_scroll_for_row(th_tall, vh_tall, total_tall, 1, r);
        let sub = AppState::scrollbar_subcell_for(th_tall, vh_tall, total_tall, s, 1).unwrap();
        assert!(
            sub.start_halves >= prev_h,
            "row {r} must be monotonic in halves"
        );
        if !sub.start_halves.is_multiple_of(2) {
            seen_half = true;
        }
        prev_h = sub.start_halves;
    }
    assert!(seen_half, "track clicks must land on half-cell boundaries");
}
