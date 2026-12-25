use fractalwm::layout::Rect;
use fractalwm::paint::{Canvas, icon_colour};

fn at(c: &Canvas, x: usize, y: usize) -> u32 {
    c.pixels[y * c.w + x]
}

#[test]
fn a_filled_shape_is_solid_inside_and_clear_at_its_rounded_corners() {
    let mut c = Canvas::new(40, 40);
    c.fill(
        Rect {
            x: 5.0,
            y: 5.0,
            w: 30.0,
            h: 30.0,
        },
        10.0,
        0x336699,
        1.0,
    );
    assert_eq!(at(&c, 20, 20), 0xff336699);
    assert_eq!(at(&c, 5, 20), 0xff336699);
    assert_eq!(at(&c, 5, 5), 0);
    assert_eq!(at(&c, 4, 20), 0);
}

#[test]
fn a_see_through_fill_is_already_multiplied_by_its_opacity() {
    let mut c = Canvas::new(10, 10);
    c.fill(
        Rect {
            x: 0.0,
            y: 0.0,
            w: 10.0,
            h: 10.0,
        },
        0.0,
        0xff8000,
        0.5,
    );
    assert_eq!(at(&c, 5, 5), 0x80804000);
}

#[test]
fn an_outline_leaves_the_middle_clear() {
    let mut c = Canvas::new(40, 40);
    c.outline(
        Rect {
            x: 0.0,
            y: 0.0,
            w: 40.0,
            h: 40.0,
        },
        6.0,
        3.0,
        0xffffff,
    );
    assert_eq!(at(&c, 1, 20), 0xffffffff);
    assert_eq!(at(&c, 20, 20), 0);
}

#[test]
fn shapes_and_pictures_that_leave_the_canvas_are_cut_off() {
    let mut c = Canvas::new(10, 10);
    c.fill(
        Rect {
            x: -20.0,
            y: -20.0,
            w: 100.0,
            h: 100.0,
        },
        0.0,
        0x112233,
        1.0,
    );
    c.picture(&[0xffffffff; 16], 4, (0.0, 0.0));
    assert_eq!(at(&c, 1, 1), 0xffffffff);
    assert_eq!(at(&c, 9, 9), 0xff112233);
}

#[test]
fn an_icon_colour_ignores_the_clear_parts() {
    assert_eq!(icon_colour(&[0, 0, 0xffc80000]), 0x6e0000);
    assert_eq!(
        icon_colour(&[0; 4]),
        0x4a5560,
        "an icon with nothing in it gets a plain colour"
    );
}

#[test]
fn a_mask_colours_only_what_it_covers() {
    let mut c = Canvas::new(4, 2);
    c.mask(&[255, 0, 128, 255], 2, (3.0, 0.0), 0x204060);
    assert_eq!(at(&c, 3, 0), 0xff204060);
    assert_eq!(at(&c, 3, 1) >> 24, 128);
    assert_eq!(at(&c, 2, 0), 0);
}
