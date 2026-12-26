use fractalwm::layout::{Layout, NodeId, Rect, Side, WindowId};

const SCREEN: Rect = Rect {
    x: 0.0,
    y: 0.0,
    w: 1200.0,
    h: 800.0,
};
const A: WindowId = 1;
const B: WindowId = 2;
const C: WindowId = 3;

fn node(l: &Layout, w: WindowId) -> NodeId {
    l.node_of(w).expect("window is docked")
}

fn at(l: &Layout, w: WindowId) -> (i32, i32, i32, i32) {
    round(l.rect_of(node(l, w), SCREEN).expect("window has a place"))
}

fn desktop(l: &Layout) -> (i32, i32, i32, i32) {
    round(
        l.rect_of(l.desktop(), SCREEN)
            .expect("the Desktop has a place"),
    )
}

fn round(r: Rect) -> (i32, i32, i32, i32) {
    (
        r.x.round() as i32,
        r.y.round() as i32,
        r.w.round() as i32,
        r.h.round() as i32,
    )
}

#[test]
fn a_new_layout_is_only_the_desktop() {
    let l = Layout::new();
    assert_eq!(desktop(&l), (0, 0, 1200, 800));
    assert_eq!(l.windows(), Vec::<WindowId>::new());
}

#[test]
fn docking_beside_a_window_or_the_desktop_halves_its_space() {
    let mut l = Layout::new();
    l.dock(A, l.desktop(), Side::Left);
    assert_eq!(at(&l, A), (0, 0, 600, 800));
    assert_eq!(desktop(&l), (600, 0, 600, 800));

    l.dock(B, node(&l, A), Side::Bottom);
    assert_eq!(at(&l, A), (0, 0, 600, 400));
    assert_eq!(at(&l, B), (0, 400, 600, 400));
    assert_eq!(
        desktop(&l),
        (600, 0, 600, 800),
        "windows outside the split stay put"
    );
}

#[test]
fn docking_along_a_row_joins_it_and_only_the_neighbour_shrinks() {
    let mut l = Layout::new();
    l.dock(A, l.desktop(), Side::Left);
    l.dock(B, node(&l, A), Side::Right);
    assert_eq!(at(&l, A), (0, 0, 300, 800));
    assert_eq!(at(&l, B), (300, 0, 300, 800));
    assert_eq!(desktop(&l), (600, 0, 600, 800));
    let row = l.parent(node(&l, A)).unwrap();
    assert_eq!(
        l.parent(node(&l, B)),
        Some(row),
        "joins the row instead of nesting"
    );
    assert_eq!(l.parent(l.desktop()), Some(row));
}

#[test]
fn docking_beside_a_group_goes_along_its_whole_edge() {
    let mut l = Layout::new();
    l.dock(A, l.desktop(), Side::Left);
    l.dock_beside_group(B, l.root(), Side::Bottom);
    assert_eq!(at(&l, B), (0, 533, 1200, 267));
    assert_eq!(at(&l, A), (0, 0, 600, 533));

    // Along the group's own direction it joins with an equal share.
    let mut l = Layout::new();
    l.dock(A, l.desktop(), Side::Left);
    let group = l.dock_beside_group(B, l.root(), Side::Right);
    assert_eq!(at(&l, B), (800, 0, 400, 800));
    assert_eq!(at(&l, A), (0, 0, 400, 800));
    assert_eq!(group, l.root());
}

#[test]
fn docking_beside_a_nested_group_leaves_the_rest_alone() {
    let mut l = Layout::new();
    l.dock(A, l.desktop(), Side::Left);
    let a = node(&l, A);
    let group = l.dock_beside_group(B, a, Side::Right);
    assert_eq!(l.parent(node(&l, B)), Some(group));
    assert_ne!(group, l.root(), "a space of its own, inside the row");
    assert_eq!(at(&l, A), (0, 0, 300, 800));
    assert_eq!(desktop(&l), (600, 0, 600, 800));
}

#[test]
fn undocking_gives_the_space_to_the_neighbours_and_drops_empty_levels() {
    let mut l = Layout::new();
    l.dock(A, l.desktop(), Side::Left);
    l.dock(B, node(&l, A), Side::Bottom);
    assert!(l.undock(B));
    assert_eq!(at(&l, A), (0, 0, 600, 800));
    assert_eq!(l.parent(node(&l, A)), Some(l.root()));
    assert!(l.undock(A));
    assert_eq!(l.root(), l.desktop());
    assert!(!l.undock(A), "already gone");
}

#[test]
fn a_minimised_window_lends_its_space_and_gets_it_back() {
    let mut l = Layout::new();
    l.dock(A, l.desktop(), Side::Left);
    l.dock(B, node(&l, A), Side::Bottom);
    l.dock(C, node(&l, B), Side::Right);
    let before = (at(&l, A), at(&l, B), at(&l, C));
    l.set_hidden(B, true);
    assert_eq!(at(&l, C), (0, 400, 600, 400));
    assert_eq!(l.rect_of(node(&l, B), SCREEN), None);
    l.set_hidden(C, true);
    assert_eq!(
        at(&l, A),
        (0, 0, 600, 800),
        "a group with nothing showing takes no space"
    );
    l.set_hidden(B, false);
    l.set_hidden(C, false);
    assert_eq!((at(&l, A), at(&l, B), at(&l, C)), before);
}

#[test]
fn moving_a_gap_resizes_only_the_two_sides_and_stops_at_a_limit() {
    let mut l = Layout::new();
    l.dock(A, l.desktop(), Side::Left);
    l.dock(B, node(&l, A), Side::Right);
    let row = l.root();
    l.move_gap(row, 0, 0.1);
    assert_eq!(at(&l, A), (0, 0, 420, 800));
    assert_eq!(at(&l, B), (420, 0, 180, 800));
    assert_eq!(desktop(&l), (600, 0, 600, 800));
    l.move_gap(row, 0, 5.0);
    let (_, _, w, _) = at(&l, B);
    assert!(w > 0, "a window never loses all its space");
    assert_eq!(desktop(&l), (600, 0, 600, 800));
}

#[test]
fn moving_a_gap_skips_minimised_windows() {
    let mut l = Layout::new();
    l.dock(A, l.desktop(), Side::Left);
    l.dock(B, node(&l, A), Side::Right);
    l.set_hidden(B, true);
    // The only gap that shows is between A and the Desktop.
    let gaps = l.gaps(SCREEN);
    assert_eq!(gaps.len(), 1);
    let before = at(&l, A).2;
    l.move_gap(gaps[0].split, gaps[0].index, 0.1);
    assert_eq!(at(&l, A).2, before + 120);
}

#[test]
fn windows_can_share_a_place_as_tabs() {
    let mut l = Layout::new();
    l.dock(A, l.desktop(), Side::Left);
    let a = node(&l, A);
    l.add_tab(B, a);
    l.add_tab(C, a);
    assert_eq!(l.tabs(a), vec![A, B, C]);
    assert_eq!(l.window_of(a), Some(C), "a new tab shows");
    assert_eq!(at(&l, A), (0, 0, 600, 800));
    l.bring(B);
    assert_eq!(l.window_of(a), Some(B));
    // Minimising or closing the one in front shows its neighbour.
    l.set_hidden(B, true);
    assert_eq!((l.window_of(a), l.tabs(a)), (Some(C), vec![A, C]));
    l.set_hidden(B, false);
    assert_eq!(l.window_of(a), Some(B));
    l.undock(B);
    assert_eq!(l.window_of(a), Some(C));
    l.undock(C);
    assert_eq!(l.window_of(a), Some(A));
    assert_eq!(l.node_of(A), Some(a), "the place itself never changed");
    l.undock(A);
    assert_eq!(l.root(), l.desktop());
}

#[test]
fn a_tab_can_get_another_place_in_its_row() {
    let mut l = Layout::new();
    l.dock(A, l.desktop(), Side::Left);
    let a = node(&l, A);
    l.add_tab(B, a);
    l.add_tab(C, a);
    l.add_tab(4, a);
    l.bring(B);
    l.move_tab(A, 2);
    assert_eq!(l.tabs(a), vec![B, C, A, 4]);
    assert_eq!(l.window_of(a), Some(B), "the one in front stays in front");
    l.move_tab(B, 9);
    assert_eq!(l.tabs(a), vec![C, A, 4, B]);
    assert_eq!(l.window_of(a), Some(B));
    // A minimised one is not in the row, so it does not count.
    l.set_hidden(C, true);
    l.move_tab(B, 0);
    assert_eq!(l.tabs(a), vec![B, A, 4]);
    l.set_hidden(C, false);
    assert_eq!(l.tabs(a).len(), 4);
}
