use alacritty_terminal::grid::ReflowMode;
use tuic_terminal::terminal_grid::{ROW_PARTIAL_FLAG, ROW_WRAPPED_FLAG, TerminalGrid};

fn u16_at(bytes: &[u8], at: usize) -> usize {
    u16::from_le_bytes([bytes[at], bytes[at + 1]]) as usize
}

fn viewport(grid: &mut TerminalGrid) -> Vec<String> {
    grid.force_full_damage();
    let frame = grid.serialize_dirty_rows();
    assert_eq!(u16_at(&frame, 0), grid.screen_lines());
    let mut at = 26;
    let mut rows = vec![String::new(); grid.screen_lines()];
    for _ in 0..rows.len() {
        let index = u16_at(&frame, at);
        let raw = u16_at(&frame, at + 2) as u16;
        assert_eq!(raw & ROW_PARTIAL_FLAG, 0, "full frame has partial row");
        let count = (raw & !(ROW_PARTIAL_FLAG | ROW_WRAPPED_FLAG)) as usize;
        at += 4;
        let mut row = String::new();
        for _ in 0..count {
            let code = u32::from_le_bytes(frame[at..at + 4].try_into().unwrap());
            if let Some(c) = char::from_u32(code).filter(|c| *c != '\0') {
                row.push(c);
            }
            at += 11;
        }
        rows[index] = row.trim_end().to_owned();
    }
    rows
}

/// Catches a viewport that skips or duplicates history rows across resize repaints.
#[test]
fn recorded_scrolled_viewport_is_contiguous_across_resizes() {
    let bytes = include_bytes!("fixtures/resize-viewport/window.raw");
    let resizes = [(110_223, 35, 98), (153_002, 40, 98)];
    let mut grid = TerminalGrid::new(40, 98, 10_000);
    let mut pos = 0;
    let mut frames = Vec::new();
    let mut resize_count = 0;
    while pos < bytes.len() {
        let mut end = (pos + 4096).min(bytes.len());
        for (at, _, _) in resizes {
            if at > pos {
                end = end.min(at);
            }
        }
        grid.process(&bytes[pos..end]);
        pos = end;
        if pos == 110_223 {
            // In the recorded replay this offset puts the stop-hook row at row 20.
            assert_eq!(grid.scrollback_count(), 49);
            grid.scroll_to_offset(43);
        }
        for (at, rows, cols) in resizes {
            if pos == at {
                grid.resize_with_mode(rows, cols, ReflowMode::All);
                resize_count += 1;
            }
        }
        if pos >= 110_223 {
            let history_rows = grid.display_offset().min(grid.screen_lines());
            frames.push((pos, viewport(&mut grid)[..history_rows].to_vec()));
        }
    }
    assert_eq!(resize_count, 2);
    assert_ne!(
        frames,
        [] as [(usize, Vec<String>); 0],
        "no viewport frames captured"
    );
    let history = grid.read_rows_in_range(0, grid.total_lines() - 1);
    for (at, rows) in frames {
        assert!(!rows.is_empty(), "no scrolled rows at byte {at}");
        assert!(
            history.windows(rows.len()).any(|window| window == rows),
            "viewport is not a contiguous final-history slice at byte {at}"
        );
    }
}
