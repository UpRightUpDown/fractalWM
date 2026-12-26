use fractalwm::acts::{Act, SIZE};

fn message(numbers: [i64; 7]) -> [u8; SIZE] {
    numbers.map(i64::to_le_bytes).concat().try_into().unwrap()
}

#[test]
fn the_helper_reads_what_fractalwm_writes() {
    // Windows gives some windows a negative number.
    let w = -0x6f5f_04ee;
    for act in [
        Act::Place {
            w,
            at: [-1920, 40],
            size: Some([800, 600]),
        },
        Act::Place {
            w,
            at: [5, 6],
            size: None,
        },
        Act::Below {
            w,
            above: 0x10010,
            later: 0x20020,
        },
        Act::Show { w, maximised: true },
        Act::PutBack {
            w,
            maximised: false,
            normal: [-7, 150, 993, 750],
        },
    ] {
        assert_eq!(Act::read(&act.write()), Some(act));
    }
    // Past the edge of several wide screens. Windows moves it as far as it can.
    let at = |x| Act::Place {
        w,
        at: [x, 0],
        size: None,
    };
    assert_eq!(Act::read(&at(38_400).write()), Some(at(32_767)));
}

#[test]
fn the_helper_refuses_what_is_not_about_a_window_on_a_screen() {
    let refused = [
        // Nothing it knows.
        [0, 0x10010, 0, 0, 0, 0, 0],
        [5, 0x10010, 0, 0, 0, 0, 0],
        // No window, and every window at once.
        [3, 0, 1, 0, 0, 0, 0],
        [3, -1, 1, 0, 0, 0, 0],
        // Windows reads these as "on top of everything", "at the bottom" and so on.
        [2, 0x10010, -1, 0x20020, 0, 0, 0],
        [2, 0x10010, 0x20020, 1, 0, 0, 0],
        [2, 0x10010, 0, 0x20020, 0, 0, 0],
        [2, 0x10010, -2, 0x20020, 0, 0, 0],
        // Too far, too large, and less than nothing.
        [1, 0x10010, 1 << 40, 0, 1, 800, 600],
        [1, 0x10010, 0, 0, 1, 40_000, 600],
        [1, 0x10010, 0, 0, 1, -800, 600],
        [4, 0x10010, 0, i64::MIN, 0, 800, 600],
        // Neither yes nor no.
        [3, 0x10010, 2, 0, 0, 0, 0],
    ];
    for numbers in refused {
        assert_eq!(Act::read(&message(numbers)), None, "{numbers:?}");
    }
}

/// Windows only has these when something else installed them. It looks for a missing one in folders
/// that every program of the user can write to, and the helper runs as administrator.
#[test]
fn the_programs_load_nothing_that_windows_may_not_have() {
    for program in [
        env!("CARGO_BIN_EXE_fractalwm"),
        env!("CARGO_BIN_EXE_fractalwm-helper"),
    ] {
        let program = std::fs::read(program).unwrap();
        let has = |name: &[u8]| {
            let mut parts = program.windows(name.len());
            parts.any(|part| part.eq_ignore_ascii_case(name))
        };
        assert!(has(b"user32.dll"));
        assert!(!has(b"vcruntime140.dll"));
        assert!(!has(b"api-ms-win-crt-runtime-l1-1-0.dll"));
    }
}
