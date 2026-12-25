use fractalwm::camera::Camera;
use fractalwm::layout::{Layout, NodeId, Rect, Side, WindowId};
use fractalwm::scene::{Drop, Fit, Scene, drop_window, fit, float_home, float_place};

const AREA: Rect = Rect {
    x: 100.0,
    y: 50.0,
    w: 1200.0,
    h: 800.0,
};
const GAP: f64 = 8.0;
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
    let s = Scene::new(&l, l.root(), AREA, GAP);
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
    let s = Scene::new(&l, l.node_of(B).unwrap(), AREA, GAP);
    assert!(close(place(&s, l.node_of(B).unwrap()), AREA));
    for other in [l.node_of(A).unwrap(), l.desktop()] {
        assert!(!place(&s, other).intersects(&AREA));
    }
}

#[test]
fn a_space_fills_the_area_with_its_own_windows() {
    let l = two();
    let left = l.parent(l.node_of(A).unwrap()).unwrap();
    let s = Scene::new(&l, left, AREA, GAP);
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
}

#[test]
fn where_a_dragged_window_lands() {
    let l = two();
    let (a, d) = (l.node_of(A).unwrap(), l.desktop());
    let s = Scene::new(&l, l.root(), AREA, GAP);
    let drop = |x, y| s.drop_at(&l, (x, y), 1.0);
    // The edge of the screen wins over the window under it.
    assert_eq!(drop(101.0, 250.0), Some(Drop::Edge(Side::Left)));
    assert_eq!(drop(1298.0, 400.0), Some(Drop::Edge(Side::Right)));
    // The outer part of a window.
    assert_eq!(drop(640.0, 250.0), Some(Drop::Beside(a, Side::Right)));
    assert_eq!(drop(400.0, 420.0), Some(Drop::Beside(a, Side::Bottom)));
    // The gap counts as the edge of a window beside it.
    assert_eq!(drop(400.0, 449.0), Some(Drop::Beside(a, Side::Bottom)));
    // The middle of a window is not a place to dock.
    assert_eq!(drop(400.0, 250.0), None);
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
        let seen: Vec<_> = Scene::new(&l, at, AREA, GAP).leaves;
        let seen: Vec<_> = seen.iter().filter(|(_, r)| r.intersects(&AREA)).collect();
        for side in [Side::Left, Side::Right, Side::Top, Side::Bottom] {
            let beside = seen.iter().map(|(id, _)| Drop::Beside(*id, side));
            for spot in beside.chain([Drop::Edge(side)]) {
                let (mut after, mut camera) = (l.clone(), Camera::new(&l));
                camera.go(at);
                drop_window(&mut after, &mut camera, C, spot);
                let s = Scene::new(&after, camera.at(), AREA, GAP);
                for id in seen.iter().map(|(id, _)| *id).chain(after.node_of(C)) {
                    assert!(place(&s, id).intersects(&AREA), "{spot:?} from {at:?}");
                }
            }
        }
    }
}
