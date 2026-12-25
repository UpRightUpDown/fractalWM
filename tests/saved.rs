use std::collections::HashMap;

use fractalwm::camera::View;
use fractalwm::layout::{Layout, Rect, Side, WindowId};
use fractalwm::saved::{App, Board, Known, pair, read, write};

const SCREEN: Rect = Rect {
    x: 0.0,
    y: 0.0,
    w: 1200.0,
    h: 800.0,
};

fn known(window: WindowId, title: &str) -> Known {
    Known {
        window,
        process: 40 + window as u32,
        started: 133_000_000_000_000_000,
        day: 20_000,
        app: App {
            program: r"C:\Program Files\Notes\notes.exe".into(),
            class: "Notes".into(),
            title: title.into(),
        },
    }
}

/// 1 beside (2 over tabs 3 and 4), and the Desktop. The camera is on the column.
fn board(monitor: &str) -> Board {
    let mut l = Layout::new();
    l.dock(1, l.desktop(), Side::Left);
    l.dock(2, l.node_of(1).unwrap(), Side::Right);
    l.dock(3, l.node_of(2).unwrap(), Side::Bottom);
    l.add_tab(4, l.node_of(3).unwrap());
    l.move_gap(l.root(), 0, 0.1);
    l.set_hidden(1, true);
    let titles = [
        "One",
        "Two\twith a tab",
        "back\\slash\nand line",
        "*\u{25cf} \u{65e5}\u{672c}",
    ];
    Board {
        desktop: "{8f3c}".into(),
        monitor: monitor.into(),
        at: l.parent(l.node_of(2).unwrap()).unwrap(),
        windows: (1..).zip(titles).map(|(w, t)| (w, known(w, t))).collect(),
        views: vec![
            View {
                name: "All\tof it".into(),
                node: l.root(),
            },
            View {
                name: "\u{65e5}\u{672c}".into(),
                node: l.node_of(3).unwrap(),
            },
        ],
        layout: l,
    }
}

#[test]
fn a_layout_comes_back_the_same_after_writing_and_reading_it() {
    let boards = [board("left"), board("right")];
    let again = read(&write(&boards));
    assert_eq!(again.len(), 2);
    for (was, mut is) in boards.into_iter().zip(again) {
        assert_eq!((&is.desktop, &is.monitor), (&was.desktop, &was.monitor));
        // Every window waits to be found. Once each is, nothing is different.
        assert_eq!(is.layout.sole(is.layout.root()), is.layout.desktop());
        let found: Vec<_> = is.windows.iter().map(|(&id, k)| (id, k.clone())).collect();
        for (id, k) in found {
            assert_eq!(k, was.windows[&k.window]);
            let hidden = k.window == 1;
            let window = k.window;
            is.layout
                .replace(id, fractalwm::layout::Tab { window, hidden });
        }
        let places = |b: &Board| {
            let leaves = b.layout.leaves(SCREEN).into_iter();
            leaves
                .map(|(id, r)| (b.layout.tabs(id), b.layout.window_of(id), r))
                .collect::<Vec<_>>()
        };
        assert_eq!(places(&is), places(&was));
        assert_eq!(is.layout.windows_in(is.at), vec![2, 3, 4]);
        let views = [
            ("All of it", is.layout.root()),
            ("\u{65e5}\u{672c}", is.layout.node_of(3).unwrap()),
        ];
        let read = is.views.iter().map(|v| (v.name.as_str(), v.node));
        assert_eq!(read.collect::<Vec<_>>(), views);
    }
}

#[test]
fn a_file_that_makes_no_sense_never_gives_a_broken_layout() {
    let good = write(&[board("left"), board("right")]);
    assert!(read("").is_empty());
    assert!(read("something else").is_empty());
    // The second board is still read when the first is damaged.
    let damaged = good.replacen("stack", "stock", 1);
    assert_eq!(read(&damaged).len(), 1);
    // Damage every byte in turn. Whatever is read must be usable.
    let good = write(&[board("left")]);
    let bytes = good.as_bytes();
    for i in 0..bytes.len() {
        for with in *b"\t\n09-" {
            let mut bytes = bytes.to_vec();
            bytes[i] = with;
            for b in read(&String::from_utf8_lossy(&bytes)) {
                assert!(b.layout.has(b.at) && b.layout.has(b.layout.desktop()));
                let is_good = |v: &View| b.layout.has(v.node) && !v.name.trim().is_empty();
                assert!(b.views.iter().all(is_good));
                for (_, r) in b.layout.leaves(SCREEN) {
                    assert!(r.w.is_finite() && r.w > 0.0 && r.h.is_finite() && r.h > 0.0);
                }
            }
        }
    }
    // Together these are more than a number can hold, and one of the others is too narrow to show.
    for shares in [["1e308", "1e308"], ["1", "1e-300"]] {
        let [a, b] = shares;
        let row = format!("row\t1\t2\ndesktop\t{a}\nstack\t{b}\t1\t0\n");
        let window = "window\tshown\t1\t2\t3\t4\tp\tc\tt\n";
        assert!(read(&format!("fractalWM layouts 1\nboard\t\t\t0\n{row}{window}")).is_empty());
    }
    let deep = "row\t1\t2\n".repeat(100_000);
    assert!(read(&format!("fractalWM layouts 1\nboard\t\t\t0\n{deep}")).is_empty());
}

#[test]
fn only_a_window_that_is_certainly_the_same_gets_its_place_back() {
    let saved = |ks: &[Known]| -> HashMap<WindowId, Known> {
        ks.iter().map(|k| (-k.window, k.clone())).collect()
    };
    let one = saved(&[known(1, "Plan.txt - Notes")]);
    // The same window, whatever its title is now.
    assert_eq!(pair(&one, &[known(1, "Other - Notes")]), [(-1, 1)]);
    // After a restart it is another window with the same title.
    let after = |window, title: &str| Known {
        process: 900,
        started: 5,
        ..known(window, title)
    };
    assert_eq!(pair(&one, &[after(7, "Plan.txt - Notes")]), [(-1, 7)]);
    assert_eq!(pair(&one, &[after(7, "*Plan.txt - Notes")]), [(-1, 7)]);
    assert_eq!(pair(&one, &[after(7, "(2) Plan.txt - Notes")]), [(-1, 7)]);
    // Another title, another program, or no title says too little.
    assert_eq!(pair(&one, &[after(7, "Other - Notes")]), []);
    let mut other = after(7, "Plan.txt - Notes");
    other.app.program = "other.exe".into();
    assert_eq!(pair(&one, &[other]), []);
    assert_eq!(pair(&saved(&[known(1, "")]), &[after(7, "")]), []);
    // A window number that Windows gave to another window since.
    let reused = Known {
        started: 6,
        ..known(1, "Other - Notes")
    };
    assert_eq!(pair(&one, &[reused]), []);
    // Two that look alike can't be told apart, on either side.
    let twice = [after(7, "Plan.txt - Notes"), after(8, "Plan.txt - Notes")];
    assert_eq!(pair(&one, &twice), []);
    let two = saved(&[known(1, "Plan.txt - Notes"), known(2, "Plan.txt - Notes")]);
    assert_eq!(pair(&two, &twice[..1]), []);
    // Being the same window settles one of them, which leaves no doubt about the other.
    let mixed = [known(1, "Plan.txt - Notes"), after(8, "Plan.txt - Notes")];
    let mut found = pair(&two, &mixed);
    found.sort();
    assert_eq!(found, [(-2, 8), (-1, 1)]);
}
