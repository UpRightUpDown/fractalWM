use fractalwm::camera::Camera;
use fractalwm::layout::{Layout, NodeId, Side, WindowId};

const A: WindowId = 1;
const B: WindowId = 2;
const C: WindowId = 3;

/// A over (B beside C) on the left, the Desktop on the right.
fn nested() -> Layout {
    let mut l = Layout::new();
    l.dock(A, l.desktop(), Side::Left);
    l.dock(B, l.node_of(A).unwrap(), Side::Bottom);
    l.dock(C, l.node_of(B).unwrap(), Side::Right);
    l
}

fn node(l: &Layout, w: WindowId) -> NodeId {
    l.node_of(w).unwrap()
}

#[test]
fn stepping_in_follows_the_window_down_and_stepping_out_climbs_back() {
    let l = nested();
    let mut c = Camera::new(&l);
    let path = l.path(node(&l, C));
    assert_eq!(path.len(), 4);
    for &step in &path[1..] {
        c.step_in(&l, node(&l, C));
        assert_eq!(c.at(), step);
    }
    c.step_in(&l, node(&l, C));
    assert_eq!(c.at(), path[3], "a window is as deep as it goes");
    for &step in path[..3].iter().rev() {
        c.step_out(&l);
        assert_eq!(c.at(), step);
    }
    c.step_out(&l);
    assert_eq!(c.at(), l.root());
}

#[test]
fn everything_and_a_window_on_its_own_both_go_back_the_second_time() {
    let l = nested();
    let mut c = Camera::new(&l);
    c.toggle(node(&l, B), &l);
    assert_eq!(c.at(), node(&l, B));
    c.toggle(l.root(), &l);
    assert_eq!(c.at(), l.root());
    c.toggle(l.root(), &l);
    assert_eq!(c.at(), node(&l, B));
    c.toggle(node(&l, B), &l);
    assert_eq!(c.at(), l.root());
}

#[test]
fn history_works_like_a_browser_and_skips_windows_that_closed() {
    let mut l = nested();
    let mut c = Camera::new(&l);
    let (a, b, d) = (node(&l, A), node(&l, B), l.desktop());
    c.go(a);
    c.go(b);
    c.go(d);
    c.back(&l);
    assert_eq!(c.at(), b);
    c.forward(&l);
    assert_eq!(c.at(), d);
    let before = l.clone();
    l.undock(B);
    c.follow(&before, &l);
    c.back(&l);
    assert_eq!(c.at(), a);
    c.go(d);
    c.forward(&l);
    assert_eq!(c.at(), d, "going somewhere new forgets the way forward");
}

#[test]
fn moving_sideways_goes_to_the_nearest_neighbour_of_the_same_kind() {
    let l = nested();
    let mut c = Camera::new(&l);
    c.go(node(&l, B));
    c.sideways(&l, Side::Right);
    assert_eq!(c.at(), node(&l, C));
    c.sideways(&l, Side::Right);
    assert_eq!(
        c.at(),
        l.desktop(),
        "leaves the inner space when it has no more neighbours"
    );
    c.sideways(&l, Side::Left);
    assert!(
        [A, B, C].map(|w| node(&l, w)).contains(&c.at()),
        "from a window to a window"
    );
    c.go(node(&l, C));
    c.sideways(&l, Side::Top);
    assert_eq!(c.at(), node(&l, A));
    c.sideways(&l, Side::Top);
    assert_eq!(c.at(), node(&l, A), "nothing further up");
    // A space moves to the space beside it.
    c.go(l.parent(node(&l, B)).unwrap());
    c.sideways(&l, Side::Top);
    assert_eq!(c.at(), node(&l, A));
}

#[test]
fn everything_stays_everything_when_the_tree_gets_a_new_root() {
    let mut l = Layout::new();
    let mut c = Camera::new(&l);
    let before = l.clone();
    l.dock(A, l.desktop(), Side::Left);
    c.follow(&before, &l);
    assert_eq!(c.at(), l.root());
}

#[test]
fn when_a_space_dissolves_the_camera_stays_on_what_is_left_of_it() {
    let mut l = nested();
    let mut c = Camera::new(&l);
    c.go(l.parent(node(&l, B)).unwrap());
    let before = l.clone();
    l.undock(B);
    c.follow(&before, &l);
    assert_eq!(c.at(), node(&l, C));
    let before = l.clone();
    l.undock(C);
    c.follow(&before, &l);
    assert_eq!(c.at(), l.root(), "nothing is left, so the space around it");
}

#[test]
fn minimising_the_only_window_in_view_shows_the_space_around_it() {
    let mut l = nested();
    let mut c = Camera::new(&l);
    c.go(node(&l, C));
    let around = l.parent(node(&l, C)).unwrap();
    let before = l.clone();
    l.set_hidden(C, true);
    c.follow(&before, &l);
    assert_eq!(c.at(), around);
}

#[test]
fn stepping_out_skips_levels_that_look_the_same() {
    let mut l = nested();
    let mut c = Camera::new(&l);
    c.go(node(&l, B));
    l.set_hidden(C, true);
    c.step_out(&l);
    assert_eq!(c.at(), l.parent(node(&l, A)).unwrap());
    c.step_in(&l, node(&l, B));
    assert_eq!(l.sole(c.at()), node(&l, B));
}

#[test]
fn a_saved_view_stays_with_a_window_that_is_minimised() {
    let mut l = nested();
    let mut c = Camera::new(&l);
    let b = node(&l, B);
    c.save_view("Row", l.parent(b).unwrap());
    l.set_hidden(B, true);
    let before = l.clone();
    l.undock(C);
    c.follow(&before, &l);
    assert_eq!(c.views.len(), 1);
    assert_eq!(c.views[0].node, b);
}

#[test]
fn saved_views_follow_their_place_until_it_is_gone() {
    let mut l = nested();
    let mut c = Camera::new(&l);
    let (a, b) = (node(&l, A), node(&l, B));
    let row = l.parent(b).unwrap();
    for (id, name) in [(l.root(), "All"), (row, "Row"), (a, "A"), (b, "B")] {
        c.go(id);
        c.save_view(name, c.at());
    }
    let nodes = |c: &Camera| -> Vec<_> { c.views.iter().map(|v| v.node).collect() };
    let mut change = |c: &mut Camera, f: &dyn Fn(&mut Layout)| {
        let before = l.clone();
        f(&mut l);
        c.follow(&before, &l);
        l.clone()
    };
    // Around everything there is a new space now, and that is everything.
    let l1 = change(&mut c, &|l| {
        l.dock_beside_group(9, l.root(), Side::Top);
    });
    assert_eq!(nodes(&c), vec![l1.root(), row, a, b]);
    // Minimising keeps a view.
    change(&mut c, &|l| l.set_hidden(A, true));
    assert_eq!(nodes(&c).len(), 4);
    // The row was B and C. Without C it is only B.
    change(&mut c, &|l| {
        l.undock(C);
    });
    assert_eq!(nodes(&c), vec![l1.root(), b, a, b]);
    change(&mut c, &|l| {
        l.undock(B);
    });
    assert_eq!(nodes(&c), vec![l1.root(), a]);
    // A name that is taken moves.
    c.go(a);
    c.save_view("All", c.at());
    assert_eq!(nodes(&c), vec![a, a]);
}

#[test]
fn leaving_a_window_on_its_own_goes_back_to_the_view_it_was_in() {
    let l = nested();
    let mut c = Camera::new(&l);
    let (b, d) = (node(&l, B), node(&l, C));
    let row = l.parent(b).unwrap();
    // From the row to one window, and sideways to the other. Both were seen in the row.
    c.go(row);
    c.go(b);
    c.sideways(&l, Side::Right);
    assert_eq!(c.at(), d);
    c.leave(&l);
    assert_eq!(c.at(), row);
    // Nothing the camera came from has it, so the space around it.
    let mut c = Camera::new(&l);
    c.widen(b);
    c.leave(&l);
    assert_eq!(c.at(), row);
    // That space looks the same while the others in it are minimised.
    let mut l = nested();
    l.set_hidden(C, true);
    let mut c = Camera::new(&l);
    c.go(row);
    c.go(b);
    c.leave(&l);
    assert_eq!(c.at(), l.root());
}
