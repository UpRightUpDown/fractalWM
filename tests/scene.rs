use fractalwm::camera::Camera;
use fractalwm::layout::{Layout, NodeId, Rect, Side, WindowId};
use fractalwm::scene::{
    Drop, Fit, Scene, behind_picture, close_button, drop_window, fit, float_home, float_place,
    keep_views, on_screen,
};

const AREA: Rect = Rect {
    x: 100.0,
    y: 50.0,
    w: 1200.0,
    h: 800.0,
};
const A: WindowId = 1;
const B: WindowId = 2;
const C: WindowId = 3;

fn r(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect { x, y, w, h }
}

fn close(a: Rect, b: Rect) -> bool {
    [a.x - b.x, a.y - b.y, a.w - b.w, a.h - b.h]
        .iter()
        .all(|d| d.abs() < 0.01)
}

/// A over B on the left half, the Desktop on the right half.
fn two() -> Layout {
    let mut l = Layout::new();
    l.dock(A, l.desktop(), Side::Left);
    l.dock(B, l.node_of(A).unwrap(), Side::Bottom);
    l
}

fn place(s: &Scene, id: NodeId) -> Rect {
    s.leaves.iter().find(|(n, _)| *n == id).unwrap().1
}

#[test]
fn everything_fits_the_area_with_the_same_gap_all_round() {
    let l = two();
    let s = Scene::new(&l, l.root(), AREA, 1.0);
    assert!(close(
        place(&s, l.node_of(A).unwrap()),
        r(108.0, 58.0, 588.0, 388.0)
    ));
    assert!(close(
        place(&s, l.node_of(B).unwrap()),
        r(108.0, 454.0, 588.0, 388.0)
    ));
    assert!(close(place(&s, l.desktop()), r(704.0, 58.0, 588.0, 784.0)));
}

#[test]
fn a_window_on_its_own_fills_the_area_and_the_rest_moves_out_of_view() {
    let l = two();
    let s = Scene::new(&l, l.node_of(B).unwrap(), AREA, 1.0);
    assert!(close(place(&s, l.node_of(B).unwrap()), AREA));
    for other in [l.node_of(A).unwrap(), l.desktop()] {
        assert!(!place(&s, other).intersects(&AREA));
    }
}

#[test]
fn a_space_fills_the_area_with_its_own_windows() {
    let l = two();
    let left = l.parent(l.node_of(A).unwrap()).unwrap();
    let s = Scene::new(&l, left, AREA, 1.0);
    assert!(close(
        place(&s, l.node_of(A).unwrap()),
        r(108.0, 58.0, 1184.0, 388.0)
    ));
}

#[test]
fn a_window_is_real_when_it_fits_then_a_picture_then_an_icon() {
    let min = (500.0, 300.0);
    assert_eq!(fit(r(0.0, 0.0, 500.0, 300.0), min, 1.0), Fit::Real);
    assert_eq!(
        fit(r(0.0, 0.0, 250.0, 300.0), min, 1.0),
        Fit::Picture { scale: 0.5 }
    );
    assert_eq!(
        fit(r(0.0, 0.0, 600.0, 100.0), min, 1.0),
        Fit::Picture { scale: 1.0 / 3.0 }
    );
    assert_eq!(fit(r(0.0, 0.0, 90.0, 300.0), min, 1.0), Fit::Icon);
    assert_eq!(
        fit(r(0.0, 0.0, 150.0, 300.0), min, 1.5),
        Fit::Icon,
        "sizes follow the display scale"
    );
}

#[test]
fn floating_windows_stay_put_on_a_full_desktop_and_shrink_only_if_they_must() {
    let home = r(400.0, 250.0, 300.0, 200.0);
    let (p, scale) = float_place(home, AREA, AREA);
    assert!(close(p, home));
    assert_eq!(scale, 1.0);

    let half = r(700.0, 50.0, 600.0, 800.0);
    let (p, scale) = float_place(home, AREA, half);
    assert_eq!(scale, 1.0, "it fits, so it stays real");
    assert!(p.x >= half.x && p.right() <= half.right());

    let big = r(100.0, 50.0, 1000.0, 700.0);
    let (p, scale) = float_place(big, AREA, half);
    assert!(scale < 0.61 && scale > 0.5);
    assert!(p.x >= half.x && p.right() <= half.right() + 0.01);
    assert!(
        (p.w / p.h - 1000.0 / 700.0).abs() < 0.01,
        "it keeps its shape"
    );
}

#[test]
fn a_floating_window_moved_in_a_small_desktop_keeps_that_spot_when_zoomed_back() {
    let pane = r(700.0, 50.0, 600.0, 800.0);
    let moved = r(900.0, 300.0, 300.0, 200.0);
    let home = float_home(moved, AREA, pane);
    let (again, _) = float_place(home, AREA, pane);
    assert!(close(again, moved));
    // Dropped so that most of it hangs over the edge.
    for x in [250.0, 1150.0] {
        let home = float_home(r(x, 600.0, 600.0, 400.0), AREA, pane);
        assert!(home.x >= AREA.x && home.right() <= AREA.right(), "{home:?}");
        assert!(
            home.y >= AREA.y && home.bottom() <= AREA.bottom(),
            "{home:?}"
        );
    }
}

#[test]
fn where_a_dragged_window_lands() {
    let l = two();
    let (a, d) = (l.node_of(A).unwrap(), l.desktop());
    let s = Scene::new(&l, l.root(), AREA, 1.0);
    let drop = |x, y| s.drop_at(&l, (x, y));
    // The edge of the screen wins over the window under it.
    assert_eq!(drop(101.0, 250.0), Some(Drop::Edge(Side::Left)));
    assert_eq!(drop(1298.0, 400.0), Some(Drop::Edge(Side::Right)));
    // The outer part of a window.
    assert_eq!(drop(640.0, 250.0), Some(Drop::Beside(a, Side::Right)));
    assert_eq!(drop(400.0, 420.0), Some(Drop::Beside(a, Side::Bottom)));
    // The gap counts as the edge of a window beside it.
    assert_eq!(drop(400.0, 449.0), Some(Drop::Beside(a, Side::Bottom)));
    // The middle shares the place. Just outside of that, the window goes back.
    assert_eq!(drop(400.0, 250.0), Some(Drop::Tab(a)));
    assert_eq!(drop(400.0, 58.0 + 0.3 * 388.0), None);
    // Most of the Desktop floats, its rim docks.
    assert_eq!(drop(1000.0, 400.0), Some(Drop::Float));
    assert_eq!(drop(712.0, 400.0), Some(Drop::Beside(d, Side::Left)));
    // Outside the area, as on another monitor.
    assert_eq!(drop(3000.0, 400.0), None);
}

#[test]
fn a_dropped_window_is_in_view_with_what_was_there() {
    let l = two();
    let (a, desktop) = (l.node_of(A).unwrap(), l.desktop());
    for at in [l.root(), a, desktop] {
        let seen: Vec<_> = Scene::new(&l, at, AREA, 1.0).leaves;
        let seen: Vec<_> = seen.iter().filter(|(_, r)| r.intersects(&AREA)).collect();
        for side in [Side::Left, Side::Right, Side::Top, Side::Bottom] {
            let beside = seen.iter().map(|(id, _)| Drop::Beside(*id, side));
            let tabs = seen.iter().map(|(id, _)| Drop::Tab(*id));
            for spot in beside.chain(tabs).chain([Drop::Edge(side)]) {
                let (mut after, mut camera) = (l.clone(), Camera::new(&l));
                camera.go(at);
                drop_window(&mut after, &mut camera, C, spot);
                let s = Scene::new(&after, camera.at(), AREA, 1.0);
                let new = after.node_of(C).filter(|_| spot != Drop::Tab(desktop));
                for id in seen.iter().map(|(id, _)| *id).chain(new) {
                    assert!(place(&s, id).intersects(&AREA), "{spot:?} from {at:?}");
                }
            }
        }
    }
}

#[test]
fn windows_that_share_a_place_get_a_row_of_tabs_above_them() {
    let mut l = two();
    let a = l.node_of(A).unwrap();
    assert!(Scene::new(&l, l.root(), AREA, 1.0).strips.is_empty());
    drop_window(&mut l, &mut Camera::new(&two()), C, Drop::Tab(a));
    let s = Scene::new(&l, l.root(), AREA, 1.0);
    let whole = r(108.0, 58.0, 588.0, 388.0);
    let (leaf, content) = s.place(a).unwrap();
    assert!(close(leaf, whole));
    assert!(close(content, r(108.0, 92.0, 588.0, 354.0)));
    let tabs = s.tabs(&l);
    assert_eq!(tabs.iter().map(|t| t.0).collect::<Vec<_>>(), vec![A, C]);
    assert!(close(tabs[0].1, r(108.0, 58.0, 220.0, 30.0)));
    assert!(close(tabs[1].1, r(328.0, 58.0, 220.0, 30.0)));
    // All of the row takes another tab.
    assert_eq!(s.drop_at(&l, (600.0, 77.0)), Some(Drop::Tab(a)));
    // Many tabs share the row, and a small place has no room for one.
    for w in 10..20 {
        l.add_tab(w, a);
    }
    let last = Scene::new(&l, l.root(), AREA, 1.0).tabs(&l)[11].1;
    assert!(close(last, r(108.0 + 11.0 * 49.0, 58.0, 49.0, 30.0)));
    let tiny = Scene::new(&l, l.root(), r(0.0, 0.0, 400.0, 300.0), 1.0);
    assert!(tiny.strips.is_empty());
}

#[test]
fn a_view_of_a_window_goes_along_when_the_window_is_dragged() {
    let was = two();
    let mut camera = Camera::new(&was);
    camera.go(was.node_of(A).unwrap());
    camera.save_view("A", camera.at());
    camera.go(was.root());
    let (mut l, mut c) = (was.clone(), camera.clone());
    l.undock(A);
    c.follow(&was, &l);
    assert!(c.views.is_empty());
    drop_window(&mut l, &mut c, A, Drop::Edge(Side::Right));
    keep_views((&was, &camera), &l, &mut c, A);
    assert_eq!(c.views[0].node, l.node_of(A).unwrap());
    // Floating it ends the view.
    let (mut l, mut c) = (was.clone(), camera.clone());
    l.undock(A);
    c.follow(&was, &l);
    keep_views((&was, &camera), &l, &mut c, A);
    assert!(c.views.is_empty());
}

#[test]
fn a_tab_that_is_dragged_along_its_row_takes_the_place_it_is_over() {
    let mut l = two();
    let a = l.node_of(A).unwrap();
    l.add_tab(C, a);
    l.add_tab(4, a);
    let s = Scene::new(&l, l.root(), AREA, 1.0);
    // The row starts at 108, and each tab is 588 / 3 = 196 wide.
    let slide = |x| s.slide(&l, A, x).unwrap();
    assert_eq!(slide(108.0), (r(108.0, 58.0, 196.0, 30.0), 0));
    assert_eq!(slide(190.0).1, 0, "until half of it is over the next one");
    assert_eq!(slide(210.0), (r(210.0, 58.0, 196.0, 30.0), 1));
    // It stays in the row.
    assert_eq!(slide(2000.0), (r(500.0, 58.0, 196.0, 30.0), 2));
    assert_eq!(slide(-50.0), (r(108.0, 58.0, 196.0, 30.0), 0));
    assert_eq!(s.slide(&l, B, 200.0), None, "it has no row");
}

#[test]
fn a_tab_has_a_close_button_where_there_is_room_for_it() {
    let button = close_button(r(100.0, 50.0, 220.0, 30.0), 1.0).unwrap();
    assert_eq!(button, r(294.0, 55.0, 20.0, 20.0));
    assert_eq!(close_button(r(100.0, 50.0, 60.0, 30.0), 1.0), None);
}

#[test]
fn the_window_behind_a_picture_is_no_larger_than_the_screen() {
    let min = (400.0, 240.0);
    let size = |place: Rect, min| {
        let Fit::Picture { scale } = fit(place, min, 1.0) else {
            panic!("a picture")
        };
        behind_picture(place, min, AREA, scale)
    };
    // As wide as the picture asks.
    assert_eq!(size(r(0.0, 0.0, 200.0, 200.0), min), (400.0, 400.0));
    // A high and narrow place would ask for 2400.
    assert_eq!(size(r(0.0, 0.0, 120.0, 720.0), min), (400.0, 800.0));
    // An app that wants more than there is gets it.
    let large = (1500.0, 900.0);
    assert_eq!(size(r(0.0, 0.0, 150.0, 100.0), large), large);
}

#[test]
fn a_window_that_is_too_large_sticks_out_where_there_is_no_monitor() {
    let right = r(1300.0, 50.0, 1000.0, 800.0);
    let left = r(-900.0, 50.0, 1000.0, 800.0);
    let wide = r(300.0, 100.0, 1500.0, 400.0);
    assert_eq!(on_screen(wide, AREA, &[AREA]).x, 100.0);
    assert_eq!(on_screen(wide, AREA, &[AREA, right]).x, -200.0);
    assert_eq!(on_screen(wide, AREA, &[AREA, left]).x, 100.0);
    assert_eq!(on_screen(wide, AREA, &[AREA, left, right]).x, 100.0);
    let below = r(100.0, 850.0, 1200.0, 800.0);
    let high = r(300.0, 100.0, 400.0, 1000.0);
    assert_eq!(on_screen(high, AREA, &[AREA, below]).y, -150.0);
    // One that fits is moved until all of it shows.
    let near = r(1200.0, 700.0, 300.0, 300.0);
    assert_eq!(
        on_screen(near, AREA, &[AREA, right]),
        r(1000.0, 550.0, 300.0, 300.0)
    );
}
