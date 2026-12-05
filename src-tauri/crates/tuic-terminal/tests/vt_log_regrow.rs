use tuic_terminal::vt_log::VtLogBuffer;

// Catches: the final resize re-commits wrapped history, including a line whose
// head left the screen but whose continuation had not yet entered the log.
#[test]
fn wrapped_history_regrow_preserves_log_order_and_repeated_output() {
    const BODY: &str = "— 中🙂 abcdefghijklmnopqrstuvwxyz ABCDEFGHIJKLMNOPQRSTUVWXYZ 0123456789";
    for (shrink, narrow, regrow) in [(38, 59, 100), (39, 60, 101)] {
        let mut log = VtLogBuffer::new(30, 120, 512);
        let mut expected = Vec::new();
        for n in 1..=150 {
            let line = if n == regrow + 1 {
                // The first newly printed line deliberately repeats real history.
                format!("ROW{repeat:03} {BODY}", repeat = regrow - 5)
            } else {
                format!("ROW{n:03} {BODY}")
            };
            log.process(format!("{line}\r\n").as_bytes());
            expected.push(line);
            if n == shrink {
                log.resize(10, 120);
            } else if n == narrow {
                log.resize(10, 60);
            } else if n == regrow {
                log.resize(30, 120);
            }
        }
        for _ in 0..40 {
            log.process(b"padding\r\n");
        }
        let (lines, _) = log.lines_since_owned(0, 512);
        let mut actual = Vec::new();
        let mut logical_row = String::new();
        for row in lines {
            logical_row.push_str(&row.text());
            if !row.wrapped {
                if logical_row.starts_with("ROW") {
                    actual.push(std::mem::take(&mut logical_row));
                }
                logical_row.clear();
            }
        }
        let mismatch = actual.iter().zip(&expected).position(|(a, b)| a != b);
        assert_eq!(
            (
                actual.len(),
                mismatch.map(|i| (i + 1, &actual[i], &expected[i]))
            ),
            (expected.len(), None),
            "shrink={shrink} narrow={narrow} regrow={regrow}"
        );
    }
}

#[test]
fn second_resize_keeps_already_logged_rows_out_of_log() {
    let mut log = tuic_terminal::vt_log::VtLogBuffer::new(3, 8, 100);
    log.process(b"one\r\ntwo\r\nthree\r\nfour\r\nfive\r\nsix\r\n");
    log.resize(5, 16);
    log.resize(6, 16);
    log.process(b"seven\r\neight\r\nnine\r\nten\r\neleven\r\ntwelve\r\n");

    let rows: Vec<_> = log.lines().iter().map(|line| line.text()).collect();
    assert_eq!(&rows[..6], ["one", "two", "three", "four", "five", "six"]);
}

#[test]
fn repaint_of_one_regrown_row_does_not_duplicate_unchanged_neighbors() {
    let mut log = tuic_terminal::vt_log::VtLogBuffer::new(3, 8, 100);
    log.process(b"one\r\ntwo\r\nthree\r\nfour\r\nfive\r\nsix\r\n");
    log.resize(5, 16);
    log.process(b"\x1b7\x1b[1;1H\x1b[2Kchanged\x1b8");
    log.process(b"seven\r\neight\r\nnine\r\nten\r\neleven\r\ntwelve\r\n");

    let rows: Vec<_> = log.lines().iter().map(|line| line.text()).collect();
    assert_eq!(
        rows.iter().filter(|row| row.as_str() == "changed").count(),
        1
    );
    assert_eq!(rows.iter().filter(|row| row.as_str() == "four").count(), 1);
}
