//! Modal viewport geometry calculations.

use ratatui::layout::Rect;

/// Compute a centered rectangle within an area.
pub fn centered_rect(width: u16, height: u16, area: Rect) -> Rect {
    let x = area.x + (area.width.saturating_sub(width)) / 2;
    let y = area.y + (area.height.saturating_sub(height)) / 2;
    Rect {
        x,
        y,
        width: width.min(area.width),
        height: height.min(area.height),
    }
}

/// Compute the centered area for standard dialog modals (file finder, key
/// bindings).
///
/// On large screens, the dialog occupies 50% of width and 60% of height,
/// centered horizontally and vertically. On small screens, it expands up to the
/// full screen dimensions.
#[must_use]
pub fn standard_modal_area(area: Rect) -> Rect {
    let modal_w = ((area.width as u32 * 50) / 100)
        .max(50)
        .min(area.width as u32) as u16;
    let modal_h = ((area.height as u32 * 60) / 100)
        .max(16)
        .min(area.height as u32) as u16;
    centered_rect(modal_w, modal_h, area)
}

/// Compute the centered area for the file finder modal.
#[must_use]
pub fn finder_modal_area(area: Rect) -> Rect {
    standard_modal_area(area)
}

/// Compute the centered area for the key-bindings help modal.
///
/// On tall terminals (`height >= 30`), matches [`standard_modal_area`]. On
/// short terminals, stretches vertically across the diff viewport between the
/// 2-row header and 1-row help ribbon so more bindings fit without scrolling.
#[must_use]
pub fn help_modal_area(area: Rect) -> Rect {
    let base = standard_modal_area(area);
    if area.height < 30 {
        let top_margin = 2u16;
        let bottom_margin = 1u16;
        let stretched_h = area.height.saturating_sub(top_margin + bottom_margin);
        if stretched_h > base.height {
            return Rect {
                x: base.x,
                y: area.y + top_margin,
                width: base.width,
                height: stretched_h,
            };
        }
    }
    base
}

#[cfg(test)]
mod tests {
    use ratatui::layout::Rect;

    use super::*;

    #[test]
    fn test_standard_modal_area_scaling_and_centering() {
        let cases = [
            // (input, expected)
            (Rect::new(0, 0, 200, 60), Rect::new(50, 12, 100, 36)),
            (Rect::new(0, 0, 160, 50), Rect::new(40, 10, 80, 30)),
            (Rect::new(0, 0, 100, 30), Rect::new(25, 6, 50, 18)),
            (Rect::new(0, 0, 80, 24), Rect::new(15, 4, 50, 16)),
            (Rect::new(0, 0, 44, 24), Rect::new(0, 4, 44, 16)),
            (Rect::new(0, 0, 80, 14), Rect::new(15, 0, 50, 14)),
            (Rect::new(0, 0, 50, 12), Rect::new(0, 0, 50, 12)),
        ];

        for (input, expected) in cases {
            assert_eq!(standard_modal_area(input), expected);
            assert_eq!(finder_modal_area(input), expected);
        }

        let help_cases = [
            // Tall terminals match standard_modal_area
            (Rect::new(0, 0, 200, 60), Rect::new(50, 12, 100, 36)),
            (Rect::new(0, 0, 160, 50), Rect::new(40, 10, 80, 30)),
            (Rect::new(0, 0, 100, 30), Rect::new(25, 6, 50, 18)),
            // Short terminals stretch across the diff viewport (top margin 2,
            // bottom margin 1)
            (Rect::new(0, 0, 80, 24), Rect::new(15, 2, 50, 21)),
            (Rect::new(0, 0, 50, 22), Rect::new(0, 2, 50, 19)),
            (Rect::new(0, 0, 44, 24), Rect::new(0, 2, 44, 21)),
            // Very short terminals fall back to standard_modal_area instead of
            // shrinking
            (Rect::new(0, 0, 80, 19), Rect::new(15, 1, 50, 16)),
            (Rect::new(0, 0, 80, 14), Rect::new(15, 0, 50, 14)),
            (Rect::new(0, 0, 50, 12), Rect::new(0, 0, 50, 12)),
        ];

        for (input, expected) in help_cases {
            assert_eq!(help_modal_area(input), expected, "input={input:?}");
        }
    }
}
