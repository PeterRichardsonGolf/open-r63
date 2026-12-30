//! The test card's host panel: a third panel beside the dev overlay and the pad's wheel.

mod common;

use d3d8::Image;

fn img(w: u32, h: u32) -> Image {
    Image { w, h, rgba: vec![0xff; (w * h * 4) as usize] }
}

#[test]
fn the_card_is_set_moved_and_cleared() {
    let mut e = common::env(None);
    assert_eq!(d3d8::card_state(&e.m), None);
    d3d8::set_card(&mut e.m, Some(&img(100, 40)), 500, 20);
    assert_eq!(d3d8::card_state(&e.m), Some((500, 20, 100, 40)));
    d3d8::set_card(&mut e.m, Some(&img(64, 32)), 8, 400);
    assert_eq!(d3d8::card_state(&e.m), Some((8, 400, 64, 32)));
    d3d8::set_card(&mut e.m, None, 0, 0);
    assert_eq!(d3d8::card_state(&e.m), None);
    assert_eq!(e.log.borrow().card_sets, 3, "every change reaches the renderer");
}

#[test]
fn the_card_leaves_the_other_panels_alone() {
    let mut e = common::env(None);
    d3d8::set_overlay(&mut e.m, Some(&img(16, 8)));
    d3d8::set_wheel(&mut e.m, Some(&img(32, 32)), 10, 10);
    assert_eq!(d3d8::card_state(&e.m), None, "the overlay and the wheel are not the card");
    d3d8::set_counter(&mut e.m, Some(&img(60, 10)), 700, 20);
    assert_eq!(d3d8::card_state(&e.m), None, "nor is the FPS counter");
    d3d8::set_card(&mut e.m, Some(&img(100, 40)), 500, 20);
    d3d8::set_card(&mut e.m, None, 0, 0);
    let log = e.log.borrow();
    assert_eq!(
        (
            log.overlay_sets,
            log.wheel_sets,
            log.counter_sets,
            log.card_sets
        ),
        (1, 1, 1, 2)
    );
}
