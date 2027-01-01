//! Cursor- and diff-kind-indexed theme palette.
//!
//! Replaces flat color permutations with two orthogonal axes: containment
//! [`Cursor`] and semantic [`DiffKind`]. Lookup is $O(1)$ pointer arithmetic:
//! `palette[Cursor::Row][DiffKind::Add].surface.bg`.
//!
//! [`ThemePalette`] is the complete resolved theme: one [`CursorPalette`] per
//! cursor tier plus the cursor-independent [`UiPalette`] chrome.

use std::ops;

use diffuse_core::parse::RowKind;
use diffuse_syntax::color::TokenColor;
use yansi::Color;

use super::{
    cursor::{Cursor, FocusCategory},
    diff::{DiffKind, DiffPalette},
    surface::SurfaceColors,
};

/// Styling for one cursor tier: banner surfaces, the visual-selection band
/// surface, and one [`DiffPalette`] per diff kind, dual-indexed by
/// `palette[cursor][kind]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct CursorPalette {
    /// File header banner surface.
    pub file_header: SurfaceColors,
    /// Hunk divider banner surface.
    pub hunk_divider: SurfaceColors,
    /// Visual-selection band surface for diff rows at this tier.
    pub band: SurfaceColors,
    /// Per-kind diff styling, indexed by [`DiffKind`].
    pub diffs: [DiffPalette; DiffKind::COUNT],
}

impl ops::Index<DiffKind> for CursorPalette {
    type Output = DiffPalette;

    #[inline]
    fn index(&self, kind: DiffKind) -> &Self::Output {
        &self.diffs[kind as usize]
    }
}

impl CursorPalette {
    /// Construct a cursor-tier palette from its banner surfaces, band
    /// surface, and diff palettes.
    #[inline]
    #[must_use]
    pub const fn new(
        file_header: SurfaceColors,
        hunk_divider: SurfaceColors,
        band: SurfaceColors,
        diffs: [DiffPalette; DiffKind::COUNT],
    ) -> Self {
        Self {
            file_header,
            hunk_divider,
            band,
            diffs,
        }
    }
}

/// UI chrome and status surface colors outside the diff-grid cursor axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct UiPalette {
    /// Application background canvas.
    pub bg_base: Color,
    /// Base diff text foreground (always an explicit theme color).
    pub text: Color,
    /// Modal / overlay background canvas.
    pub bg_modal: Color,

    /// Warning indicator color.
    pub warning: Color,
    /// Review note indicator color.
    pub note: Color,
    /// General accent color.
    pub accent: Color,

    // Status bar & ribbon
    /// Status bar background.
    pub status_bar_bg: Color,
    /// Status bar text foreground.
    pub status_bar_fg: Color,
    /// Status bar dimmed text.
    pub status_bar_dim: Color,
    /// Status bar accent highlights.
    pub status_bar_accent: Color,
    /// Ribbon divider glyph color.
    pub ribbon_divider: Color,
    /// Ribbon text color.
    pub ribbon_text: Color,

    // Header bar
    /// Header bar background.
    pub header_bar_bg: Color,
    /// Header bar foreground.
    pub header_bar_fg: Color,
    /// Repository name color.
    pub header_repo: Color,
    /// Branch name color.
    pub header_branch: Color,
    /// Header dimmed text.
    pub header_dim: Color,
    /// Staged indicator color.
    pub header_staged: Color,
    /// Header path prefix color.
    pub header_prefix: Color,

    // Scrollbar
    /// Scrollbar thumb color.
    pub scrollbar_thumb: Color,
    /// Scrollbar track color.
    pub scrollbar_track: Color,

    // Modals & overlays
    /// Modal border color.
    pub modal_border: Color,
    /// Modal title color.
    pub modal_title: Color,
    /// Modal body text color.
    pub modal_text: Color,
    /// Modal dimmed text color.
    pub modal_dim: Color,
    /// Modal selection background.
    pub modal_selected_bg: Color,
    /// Modal selection foreground.
    pub modal_selected_fg: Color,

    // Count highlights
    /// Deletion count highlight.
    pub count_dels: Color,
    /// Addition count highlight.
    pub count_adds: Color,
    /// Modification count highlight.
    pub count_mods: Color,
    /// Relocation count highlight.
    pub count_movs: Color,
    /// Note count highlight.
    pub count_notes: Color,

    // Search highlights
    /// Non-active search match background.
    pub search_match_bg: Color,
    /// Non-active search match foreground.
    pub search_match_fg: Color,
    /// Active search match background.
    pub search_active_bg: Color,
    /// Active search match foreground.
    pub search_active_fg: Color,
}

/// Complete theme palette: one [`CursorPalette`] per cursor tier plus UI
/// chrome, resolved at load time into flat, `Copy`, array-indexed storage for
/// zero-allocation rendering.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct ThemePalette {
    /// One palette per cursor tier, ordered by [`Cursor`] discriminant.
    pub tiers: [CursorPalette; Cursor::COUNT],
    /// One palette per hover tier, ordered by [`Cursor`] discriminant.
    pub hover: [CursorPalette; Cursor::COUNT],
    /// UI chrome outside the cursor axis.
    pub ui: UiPalette,
}

impl ops::Index<Cursor> for ThemePalette {
    type Output = CursorPalette;

    #[inline]
    fn index(&self, cursor: Cursor) -> &Self::Output {
        &self.tiers[cursor as usize]
    }
}

impl ThemePalette {
    /// Construct a theme palette from its cursor-tier arrays and UI chrome,
    /// mirroring the cursor tiers for hover.
    #[inline]
    #[must_use]
    pub const fn new(tiers: [CursorPalette; Cursor::COUNT], ui: UiPalette) -> Self {
        Self {
            tiers,
            hover: tiers,
            ui,
        }
    }

    /// Construct a theme palette with distinct cursor and hover tier arrays.
    #[inline]
    #[must_use]
    pub const fn with_hover(
        tiers: [CursorPalette; Cursor::COUNT],
        hover: [CursorPalette; Cursor::COUNT],
        ui: UiPalette,
    ) -> Self {
        Self { tiers, hover, ui }
    }

    /// The palette for a cursor tier.
    #[inline]
    #[must_use]
    pub const fn tier(&self, cursor: Cursor) -> &CursorPalette {
        &self.tiers[cursor as usize]
    }

    /// The palette for a hover tier.
    #[inline]
    #[must_use]
    pub const fn hover(&self, cursor: Cursor) -> &CursorPalette {
        &self.hover[cursor as usize]
    }

    /// The palette for a focus category (`Cursor` or `Hover`) at `cursor`.
    #[inline]
    #[must_use]
    pub const fn tier_for(&self, category: FocusCategory, cursor: Cursor) -> &CursorPalette {
        match category {
            FocusCategory::Cursor => &self.tiers[cursor as usize],
            FocusCategory::Hover => &self.hover[cursor as usize],
        }
    }

    /// The palette for a diff kind within a cursor tier, resolving the
    /// double axis in a single call.
    #[inline]
    #[must_use]
    pub const fn diff(&self, cursor: Cursor, kind: DiffKind) -> &DiffPalette {
        &self.tiers[cursor as usize].diffs[kind as usize]
    }

    /// Resolve syntax / markdown token color in the context of a specific row
    /// kind at the canonical rest tier ([`Cursor::Rest`]).
    #[inline]
    #[must_use]
    pub fn token_color(&self, color: TokenColor, row_kind: RowKind) -> Option<Color> {
        let kind = DiffKind::from_row(row_kind);
        self.tiers[Cursor::Rest as usize].diffs[kind as usize]
            .syntax
            .token_color(color)
    }
}

#[cfg(test)]
mod tests {
    use crate::theme::styled_color::{GutterColors, StyledColor};

    use super::*;

    #[test]
    fn test_cursor_palette_indexes_each_diff_kind() {
        let mut palette = CursorPalette::default();
        palette.diffs[DiffKind::Add as usize].surface =
            SurfaceColors::new(Color::Fixed(30), Color::Fixed(120));
        assert_eq!(
            palette[DiffKind::Add].surface.bg,
            Color::Fixed(30),
            "DiffKind discriminant indexes the matching slot"
        );
        assert_eq!(
            palette[DiffKind::Ctx],
            DiffPalette::default(),
            "untouched slots stay at default"
        );
    }

    #[test]
    fn test_theme_palette_cursor_and_diff_accessors_agree() {
        let mut tiers = [CursorPalette::default(); Cursor::COUNT];
        tiers[Cursor::Row as usize].file_header =
            SurfaceColors::new(Color::Fixed(234), Color::Fixed(231));
        tiers[Cursor::Hunk as usize].diffs[DiffKind::Del as usize].gutter =
            GutterColors::from_styled(
                StyledColor::new(Color::Fixed(203)),
                StyledColor::new(Color::Fixed(88)),
            );
        let palette = ThemePalette::new(tiers, UiPalette::default());

        assert_eq!(
            palette[Cursor::Row].file_header.bg,
            Color::Fixed(234),
            "acceptance: direct, zero-allocation double-axis access"
        );
        assert_eq!(
            palette[Cursor::Row].file_header,
            palette.tier(Cursor::Row).file_header,
            "Index<Cursor> and tier() resolve identically"
        );
        assert_eq!(
            &palette[Cursor::Hunk][DiffKind::Del],
            palette.diff(Cursor::Hunk, DiffKind::Del),
            "double indexing and diff() resolve identically"
        );
        assert_eq!(
            palette[Cursor::Hunk][DiffKind::Del].gutter.num.color,
            Color::Fixed(203)
        );
        assert_eq!(
            palette[Cursor::Hunk][DiffKind::Del].gutter.icon.color,
            Color::Fixed(88)
        );
        assert_eq!(
            palette[Cursor::Rest][DiffKind::MovSrc],
            DiffPalette::default()
        );
        assert_eq!(
            palette[Cursor::Rest][DiffKind::MovTgt],
            DiffPalette::default()
        );
        assert_eq!(palette[Cursor::File][DiffKind::Mod], DiffPalette::default());
    }

    #[test]
    fn test_theme_palette_is_copy_and_flat() {
        let palette = ThemePalette::default();
        // Copy semantics: the palette is a flat value, safe to pass by value
        // into renderers with zero heap allocation.
        let copy = palette;
        assert_eq!(copy, palette);
        // The storage is a flat array: every cursor-tier slot is contiguous
        // and the discriminant is the index.
        for (i, cursor) in Cursor::cascade().into_iter().enumerate().rev() {
            assert_eq!(copy.tiers[i], palette[cursor]);
        }
    }

    #[test]
    fn test_theme_palette_hover_tiers_resolve_independently() {
        let mut tiers = [CursorPalette::default(); Cursor::COUNT];
        tiers[Cursor::Row as usize].file_header =
            SurfaceColors::new(Color::Fixed(238), Color::Fixed(221));
        let mut hover = tiers;
        hover[Cursor::Row as usize].file_header =
            SurfaceColors::new(Color::Fixed(236), Color::Fixed(220));
        let palette = ThemePalette::with_hover(tiers, hover, UiPalette::default());

        assert_eq!(
            palette
                .tier_for(FocusCategory::Cursor, Cursor::Row)
                .file_header
                .bg,
            Color::Fixed(238)
        );
        assert_eq!(
            palette
                .tier_for(FocusCategory::Hover, Cursor::Row)
                .file_header
                .bg,
            Color::Fixed(236)
        );
        assert_eq!(palette.hover(Cursor::Row).file_header.bg, Color::Fixed(236));
    }

    #[test]
    fn test_ui_palette_default_fields() {
        let ui = UiPalette::default();
        assert_eq!(ui.bg_base, Color::Primary);
        assert_eq!(ui.scrollbar_thumb, Color::Primary);
        assert_eq!(ui.count_adds, Color::Primary);
        assert_eq!(ui.modal_selected_fg, Color::Primary);
    }

    #[test]
    fn test_palette_semantic_ui_fields() {
        use crate::theme::DiffuseTheme;

        let p = DiffuseTheme::dark().palette.ui;
        assert_eq!(p.status_bar_fg, Color::Fixed(231));
        assert_eq!(p.status_bar_dim, Color::Fixed(244));
        assert_eq!(p.status_bar_accent, Color::Fixed(220));
        assert_eq!(p.header_repo, Color::Fixed(117));
        assert_eq!(p.header_branch, Color::Fixed(231));
        assert_eq!(p.header_staged, Color::Fixed(120));
        assert_eq!(p.header_prefix, Color::Fixed(152));
        assert_eq!(p.ribbon_divider, Color::Fixed(244));
        assert_eq!(p.ribbon_text, Color::Fixed(244));
        assert_eq!(p.bg_modal, Color::Fixed(236));
        assert_eq!(p.modal_border, Color::Fixed(240));
        assert_eq!(p.modal_title, Color::Fixed(231));
        assert_eq!(p.count_dels, Color::Fixed(203));
        assert_eq!(p.count_adds, Color::Fixed(120));
        assert_eq!(p.count_mods, Color::Fixed(214));
        assert_eq!(p.count_movs, Color::Fixed(147));
        assert_eq!(p.count_notes, Color::Fixed(220));
    }

    fn srgb_to_linear(val: u8) -> f64 {
        let c = val as f64 / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }

    fn color_luminance(c: Color) -> f64 {
        let rgb = match c {
            Color::Rgb(r, g, b) => Some((r, g, b)),
            Color::Fixed(idx @ 16..=231) => {
                const LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
                let n = usize::from(idx - 16);
                Some((LEVELS[n / 36], LEVELS[(n / 6) % 6], LEVELS[n % 6]))
            }
            Color::Fixed(idx @ 232..=255) => {
                let v = 8 + (idx - 232) * 10;
                Some((v, v, v))
            }
            _ => None,
        };
        match rgb {
            Some((r, g, b)) => {
                0.2126 * srgb_to_linear(r) + 0.7152 * srgb_to_linear(g) + 0.0722 * srgb_to_linear(b)
            }
            None => 0.5,
        }
    }

    fn contrast_ratio(c1: Color, c2: Color) -> f64 {
        let l1 = color_luminance(c1);
        let l2 = color_luminance(c2);
        let (lighter, darker) = if l1 > l2 { (l1, l2) } else { (l2, l1) };
        (lighter + 0.05) / (darker + 0.05)
    }

    #[test]
    fn test_light_palette_contrast_ratios() {
        use crate::theme::DiffuseTheme;

        let t = DiffuseTheme::light();
        let bg_base = t.palette.ui.bg_base;
        let ctx = t.palette[Cursor::Rest][DiffKind::Ctx].syntax;
        let add = t.palette[Cursor::Rest][DiffKind::Add].syntax;
        let del = t.palette[Cursor::Rest][DiffKind::Del].syntax;
        let add_tint = t.palette[Cursor::Rest][DiffKind::Add].surface.bg;
        let del_tint = t.palette[Cursor::Rest][DiffKind::Del].surface.bg;

        // WCAG AA requirement for normal text is >= 4.5:1
        macro_rules! ratio {
            ($expr:expr, $name:literal) => {
                assert!(
                    contrast_ratio($expr, bg_base) >= 4.5,
                    concat!($name, " must have >= 4.5 contrast")
                );
            };
        }
        assert!(
            contrast_ratio(t.palette[Cursor::Rest][DiffKind::Ctx].surface.fg, bg_base) >= 4.5,
            "ctx fg must have >= 4.5 contrast"
        );
        assert!(
            contrast_ratio(t.palette[Cursor::Rest][DiffKind::Add].surface.fg, bg_base) >= 4.5,
            "add fg must have >= 4.5 contrast"
        );
        assert!(
            contrast_ratio(t.palette[Cursor::Rest][DiffKind::Del].surface.fg, bg_base) >= 4.5,
            "del fg must have >= 4.5 contrast"
        );
        ratio!(ctx.keyword, "keyword");
        ratio!(ctx.function, "function");
        ratio!(ctx.attribute, "attribute");
        ratio!(ctx.regex, "regex");
        ratio!(ctx.string, "string");
        ratio!(ctx.code, "code");
        ratio!(ctx.table_border, "table_border");
        ratio!(ctx.table_header, "table_header");
        ratio!(ctx.number, "number");
        ratio!(ctx.typ, "typ");
        assert!(
            contrast_ratio(t.palette.ui.modal_text, t.palette.ui.bg_modal) >= 4.5,
            "modal_text must have >= 4.5 contrast against bg_modal"
        );
        assert!(
            contrast_ratio(t.palette.ui.status_bar_fg, t.palette.ui.status_bar_bg) >= 4.5,
            "status_bar_fg must have >= 4.5 contrast against status_bar_bg"
        );
        ratio!(t.palette.ui.count_adds, "count_adds");
        ratio!(t.palette.ui.count_dels, "count_dels");
        ratio!(t.palette.ui.text, "text");
        assert!(
            contrast_ratio(add.text, add_tint) >= 4.5,
            "add text must have >= 4.5 contrast against the add tint"
        );
        assert!(
            contrast_ratio(del.text, del_tint) >= 4.5,
            "del text must have >= 4.5 contrast against the del tint"
        );
        let movsrc_rest = t.palette[Cursor::Rest][DiffKind::MovSrc].surface;
        let movsrc_row = t.palette[Cursor::Row][DiffKind::MovSrc].surface;
        assert!(
            contrast_ratio(movsrc_rest.fg, movsrc_rest.bg) >= 4.5,
            "light movsrc fg must have >= 4.5 contrast against movsrc tint"
        );
        assert!(
            contrast_ratio(movsrc_rest.fg, movsrc_rest.fill.unwrap()) >= 4.5,
            "light movsrc fg must have >= 4.5 contrast against movsrc fill"
        );
        assert!(
            contrast_ratio(movsrc_row.fg, movsrc_row.bg) >= 4.5,
            "light movsrc fg must have >= 4.5 contrast against movsrc cursor bg"
        );

        let d = DiffuseTheme::dark();
        let d_movsrc_rest = d.palette[Cursor::Rest][DiffKind::MovSrc].surface;
        let d_movsrc_row = d.palette[Cursor::Row][DiffKind::MovSrc].surface;
        assert!(
            contrast_ratio(d_movsrc_rest.fg, d_movsrc_rest.bg) >= 4.5,
            "dark movsrc fg must have >= 4.5 contrast against movsrc tint"
        );
        assert!(
            contrast_ratio(d_movsrc_rest.fill_fg_or_fg(), d_movsrc_rest.fill.unwrap()) >= 4.5,
            "dark movsrc fill_fg must have >= 4.5 contrast against movsrc fill"
        );
        assert!(
            contrast_ratio(d_movsrc_row.fg, d_movsrc_row.bg) >= 4.5,
            "dark movsrc fg must have >= 4.5 contrast against movsrc cursor bg"
        );
    }

    #[test]
    fn test_dark_del_and_movsrc_background_luminance_parity() {
        use crate::theme::DiffuseTheme;

        let d = DiffuseTheme::dark();
        let base_lum = color_luminance(d.palette.ui.bg_base);
        let del_rest = d.palette[Cursor::Rest][DiffKind::Del].surface;
        let del_row = d.palette[Cursor::Row][DiffKind::Del].surface;
        let mov_rest = d.palette[Cursor::Rest][DiffKind::MovSrc].surface;
        let mov_row = d.palette[Cursor::Row][DiffKind::MovSrc].surface;

        let del_lum = color_luminance(del_rest.bg);
        let del_cursor_lum = color_luminance(del_row.bg);
        let del_fill_lum = color_luminance(del_rest.fill.expect("del fill"));
        let mov_lum = color_luminance(mov_rest.bg);
        let mov_cursor_lum = color_luminance(mov_row.bg);
        let mov_fill_lum = color_luminance(mov_rest.fill.expect("movsrc fill"));

        // Both `del` and `movsrc` tints sit visibly above `ui.bg_base`, with
        // `movsrc` stepping brighter than `del` across rest, cursor, and fill
        // tiers.
        assert!(
            del_lum > base_lum * 1.5,
            "dark del bg ({del_lum:.4}) must lift cleanly above bg_base ({base_lum:.4})"
        );
        assert!(
            mov_lum > del_lum,
            "dark movsrc bg ({mov_lum:.4}) must sit cleanly above dark del bg ({del_lum:.4})"
        );
        assert!(
            mov_cursor_lum > del_cursor_lum,
            "dark movsrc cursor ({mov_cursor_lum:.4}) must sit cleanly above dark del cursor ({del_cursor_lum:.4})"
        );
        assert!(
            mov_fill_lum > del_fill_lum,
            "dark movsrc fill ({mov_fill_lum:.4}) must sit cleanly above dark del fill ({del_fill_lum:.4})"
        );
        assert!(
            contrast_ratio(del_rest.fg, del_rest.bg) >= 4.5,
            "dark del fg must maintain >= 4.5 contrast on del bg"
        );
        assert!(
            contrast_ratio(del_rest.fill_fg_or_fg(), del_rest.fill.expect("del fill")) >= 4.5,
            "dark del fill_fg must maintain >= 4.5 contrast on del fill"
        );
        let del_fill_fg = del_rest.fill_fg_or_fg();
        assert!(
            matches!(del_fill_fg, Color::Rgb(255, g, b) if g > b),
            "dark del fill_fg ({del_fill_fg:?}) must use full red channel without a blue/pink cast"
        );
        assert!(
            color_luminance(del_fill_fg) >= 0.41,
            "dark del fill_fg luminance ({:.4}) must remain >= 0.41",
            color_luminance(del_fill_fg)
        );

        // Cursor row and inline strike fill must step cleanly brighter than the
        // resting line tint for both `del` and `movsrc`.
        assert!(
            del_lum < del_cursor_lum && del_cursor_lum < del_fill_lum,
            "expected monotonic del luminance: rest={del_lum:.4} < cursor={del_cursor_lum:.4} < fill={del_fill_lum:.4}"
        );
        assert!(
            mov_lum < mov_cursor_lum && mov_cursor_lum < mov_fill_lum,
            "expected monotonic movsrc luminance: rest={mov_lum:.4} < cursor={mov_cursor_lum:.4} < fill={mov_fill_lum:.4}"
        );
    }

    #[test]
    fn test_dark_hunk_divider_purple_ramp_and_contrast() {
        use crate::theme::DiffuseTheme;

        let d = DiffuseTheme::dark();
        let bg_base = d.palette.ui.bg_base;
        let rest_fg = d.palette[Cursor::Rest].hunk_divider.fg;
        let file_fg = d.palette[Cursor::File].hunk_divider.fg;
        let row_fg = d.palette[Cursor::Row].hunk_divider.fg;
        let row_bg = d.palette[Cursor::Row].hunk_divider.bg;

        for (tier, fg) in [("rest", rest_fg), ("file", file_fg), ("row", row_fg)] {
            assert!(
                matches!(fg, Color::Rgb(r, g, b) if b > r && r > g),
                "dark {tier} hunk_divider.fg ({fg:?}) must be true purple (b > r > g)"
            );
        }

        let rest_lum = color_luminance(rest_fg);
        let file_lum = color_luminance(file_fg);
        let row_lum = color_luminance(row_fg);
        assert!(
            rest_lum < file_lum && file_lum < row_lum,
            "expected monotonic hunk_divider luminance: rest={rest_lum:.4} < file={file_lum:.4} < row={row_lum:.4}"
        );

        assert!(
            contrast_ratio(rest_fg, bg_base) >= 4.5,
            "dark rest hunk_divider.fg must have >= 4.5 contrast on bg_base"
        );
        assert!(
            contrast_ratio(file_fg, bg_base) >= 4.5,
            "dark file hunk_divider.fg must have >= 4.5 contrast on bg_base"
        );
        assert!(
            contrast_ratio(row_fg, row_bg) >= 4.5,
            "dark row hunk_divider.fg must have >= 4.5 contrast on row.hunk_divider.bg"
        );
    }

    #[test]
    fn test_builtin_themes_hover_matches_cursor_initially() {
        use crate::theme::DiffuseTheme;

        for theme in [DiffuseTheme::dark(), DiffuseTheme::light()] {
            for tier in [Cursor::Rest, Cursor::File, Cursor::Hunk, Cursor::Row] {
                assert_eq!(
                    theme.palette.hover(tier),
                    theme.palette.tier(tier),
                    "{:?} hover.{tier:?} must match cursor.{tier:?} initially",
                    theme.mode
                );
            }
        }
    }
}
